using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;
using Microsoft.Win32;

namespace GameShelf
{
    public class ScanResult
    {
        public List<GameEntry> Found = new List<GameEntry>();
    }

    public static class Scanner
    {
        // Executables that are never the game itself (installers, crash reporters, tools...)
        public static readonly Regex ExcludedExe = new Regex(
            @"^(unins\d*|uninstall.*|.*setup.*|.*redist.*|dxweb.*|dotnet.*|ndp\d.*|.*crash.*|.*report.*|.*helper.*|.*update.*|" +
            @".*install.*|quicksfv|.*cef.*|.*anticheat.*|start_protected_game|.*language ?selector.*|.*config.*|.*benchmark.*|" +
            @".*editor.*|.*server.*|crs-.*|.*cracktro.*|.*uploader.*|.*prereq.*|.*steamloader.*|.*artbook.*|.*soundtrack.*|" +
            @".*adventure guide.*|.*activation.*|.*register.*|oalinst|physx.*|.*directx.*|.*support.*|.*error.*|.*diagnos.*|" +
            @".*repair.*|.*overlay.*|.*webview.*|.*eossdk.*)\.exe$",
            RegexOptions.IgnoreCase);

        static readonly Regex SkipDir = new Regex(
            @"^(_.*|\..*|redist|redistributables?|directx|dotnet|vcredist|support|installers?|easyanticheat|battleye|" +
            @"commonredist|prerequisites|crashpad|nodvd|engine|__installer|.*crackfix.*|docs?|manuals?|soundtrack|ost|" +
            @"artbook|extras?|bonus|mods?|logs?|screenshots|saves?)$",
            RegexOptions.IgnoreCase);

        static readonly HashSet<string> SteamSkip = new HashSet<string>
        {
            "228980", "1070560", "1391110", "1628350", "1493710", "250820", "1826330", "2180100"
        };

        static readonly Regex SteamSkipName = new Regex(
            "redistributable|steam linux runtime|proton|steamworks|steamvr|dedicated server|soundtrack|\\bsdk\\b",
            RegexOptions.IgnoreCase);

        class Cand { public string FilePath; public int Depth; public long Size; }

        public static ScanResult ScanAll(List<string> folders)
        {
            var r = new ScanResult();
            Try(() => ScanSteam(r));
            Try(() => ScanEpic(r));
            Try(() => ScanRiot(r));
            var claimed = r.Found.Where(g => !string.IsNullOrEmpty(g.InstallDir)).Select(g => g.InstallDir).ToList();
            Try(() => ScanFolders(r, folders ?? new List<string>(), claimed));
            return r;
        }

        static void Try(Action a)
        {
            try { a(); } catch (Exception ex) { Log.Error(ex); }
        }

        public static IEnumerable<string> FixedDrives()
        {
            var list = new List<string>();
            try
            {
                foreach (var d in DriveInfo.GetDrives())
                {
                    try { if (d.DriveType == DriveType.Fixed && d.IsReady) list.Add(d.RootDirectory.FullName); } catch { }
                }
            }
            catch { }
            return list;
        }

        public static List<string> DefaultFolders()
        {
            var l = new List<string>();
            foreach (var d in FixedDrives())
            {
                foreach (var n in new[] { "Games", "Game", "My Games" })
                {
                    var p = Path.Combine(d, n);
                    if (Directory.Exists(p) && !l.Contains(p, StringComparer.OrdinalIgnoreCase)) l.Add(p);
                }
            }
            return l;
        }

        // ---------------- Steam ----------------
        public static string SteamPath()
        {
            string p = null;
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam"))
                    if (k != null) p = k.GetValue("SteamPath") as string;
            }
            catch { }
            if (string.IsNullOrEmpty(p))
            {
                try
                {
                    using (var k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\Valve\Steam"))
                        if (k != null) p = k.GetValue("InstallPath") as string;
                }
                catch { }
            }
            if (string.IsNullOrEmpty(p)) p = @"C:\Program Files (x86)\Steam";
            p = p.Replace('/', '\\');
            return Directory.Exists(p) ? p : null;
        }

        static void ScanSteam(ScanResult r)
        {
            var steam = SteamPath();
            if (steam == null) return;
            var libs = new List<string> { steam };
            var vdf = Path.Combine(steam, @"steamapps\libraryfolders.vdf");
            if (File.Exists(vdf))
            {
                foreach (Match m in Regex.Matches(File.ReadAllText(vdf), "\"path\"\\s+\"([^\"]+)\""))
                {
                    var lp = m.Groups[1].Value.Replace(@"\\", @"\");
                    if (!libs.Any(x => string.Equals(x.TrimEnd('\\'), lp.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)))
                        libs.Add(lp);
                }
            }
            foreach (var lib in libs)
            {
                var sa = Path.Combine(lib, "steamapps");
                if (!Directory.Exists(sa)) continue;
                foreach (var acf in Directory.GetFiles(sa, "appmanifest_*.acf"))
                {
                    try
                    {
                        var t = File.ReadAllText(acf);
                        var id = Val(t, "appid");
                        var name = Val(t, "name");
                        var dir = Val(t, "installdir");
                        if (id == null || name == null) continue;
                        if (SteamSkip.Contains(id) || SteamSkipName.IsMatch(name)) continue;
                        var g = new GameEntry();
                        g.Id = "steam:" + id;
                        g.Name = CleanName(name);
                        g.Source = "Steam";
                        g.SteamAppId = id;
                        g.LaunchTarget = "steam://rungameid/" + id;
                        g.InstallDir = dir == null ? null : Path.Combine(sa, "common", dir);
                        r.Found.Add(g);
                    }
                    catch { }
                }
            }
        }

        static string Val(string text, string key)
        {
            var m = Regex.Match(text, "\"" + key + "\"\\s+\"([^\"]*)\"", RegexOptions.IgnoreCase);
            return m.Success ? m.Groups[1].Value : null;
        }

        // ---------------- Epic ----------------
        static void ScanEpic(ScanResult r)
        {
            var dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
                @"Epic\EpicGamesLauncher\Data\Manifests");
            if (!Directory.Exists(dir)) return;
            var js = new JavaScriptSerializer();
            foreach (var f in Directory.GetFiles(dir, "*.item"))
            {
                try
                {
                    var o = js.Deserialize<Dictionary<string, object>>(File.ReadAllText(f));
                    string name = S(o, "DisplayName"), app = S(o, "AppName"), ns = S(o, "CatalogNamespace"),
                           item = S(o, "CatalogItemId"), loc = S(o, "InstallLocation");
                    if (name == null || app == null || loc == null || !Directory.Exists(loc)) continue;
                    if (name.IndexOf("Unreal Engine", StringComparison.OrdinalIgnoreCase) >= 0) continue;
                    object cats;
                    if (o.TryGetValue("AppCategories", out cats))
                    {
                        var en = cats as IEnumerable;
                        if (en != null && !(cats is string))
                        {
                            bool isGame = false;
                            foreach (var c in en)
                                if (string.Equals(Convert.ToString(c), "games", StringComparison.OrdinalIgnoreCase)) isGame = true;
                            if (!isGame) continue;
                        }
                    }
                    var g = new GameEntry();
                    g.Id = "epic:" + app;
                    g.Name = CleanName(name);
                    g.Source = "Epic";
                    g.InstallDir = loc;
                    g.LaunchTarget = "com.epicgames.launcher://apps/" + Uri.EscapeDataString(ns + ":" + item + ":" + app) +
                                     "?action=launch&silent=true";
                    r.Found.Add(g);
                }
                catch { }
            }
        }

        static string S(Dictionary<string, object> o, string k)
        {
            object v;
            return o != null && o.TryGetValue(k, out v) && v != null ? Convert.ToString(v) : null;
        }

        // ---------------- Riot ----------------
        static void ScanRiot(ScanResult r)
        {
            foreach (var d in FixedDrives())
            {
                var root = Path.Combine(d, "Riot Games");
                if (!Directory.Exists(root)) continue;
                var client = Path.Combine(root, @"Riot Client\RiotClientServices.exe");
                if (!File.Exists(client)) continue;
                AddRiot(r, root, client, "VALORANT", "valorant", "VALORANT");
                AddRiot(r, root, client, "League of Legends", "league_of_legends", "League of Legends");
                AddRiot(r, root, client, "LoR", "bacon", "Legends of Runeterra");
            }
        }

        static void AddRiot(ScanResult r, string root, string client, string folder, string product, string name)
        {
            var dir = Path.Combine(root, folder);
            if (!Directory.Exists(dir)) return;
            var g = new GameEntry();
            g.Id = "riot:" + product;
            g.Name = name;
            g.Source = "Riot";
            g.LaunchTarget = client;
            g.LaunchArgs = "--launch-product=" + product + " --launch-patchline=live";
            g.InstallDir = dir;
            r.Found.Add(g);
        }

        // ---------------- Game folders ----------------
        static void ScanFolders(ScanResult r, IEnumerable<string> folders, List<string> claimed)
        {
            foreach (var root in folders.Where(f => !string.IsNullOrWhiteSpace(f)).Distinct(StringComparer.OrdinalIgnoreCase))
            {
                if (!Directory.Exists(root)) continue;
                string[] subs;
                try { subs = Directory.GetDirectories(root); } catch { continue; }
                bool any = false;
                foreach (var gameDir in subs)
                {
                    var dn = Path.GetFileName(gameDir);
                    if (SkipDir.IsMatch(dn) || IsClaimed(gameDir, claimed)) continue;
                    if (Directory.Exists(Path.Combine(gameDir, "steamapps"))) continue;
                    if (Regex.IsMatch(dn, "^(riot games|steam|epic games|steamlibrary|xboxgames|windowsapps)$", RegexOptions.IgnoreCase)) continue;
                    var exe = BestExe(gameDir);
                    if (exe == null) continue;
                    any = true;
                    AddFolderGame(r, gameDir, exe);
                }
                if (!any && !IsClaimed(root, claimed))
                {
                    var exe = BestExe(root);
                    if (exe != null) AddFolderGame(r, root, exe);
                }
            }
        }

        static void AddFolderGame(ScanResult r, string gameDir, string exe)
        {
            var g = new GameEntry();
            g.Id = "folder:" + gameDir.TrimEnd('\\').ToLowerInvariant();
            g.Name = CleanName(Path.GetFileName(gameDir.TrimEnd('\\')));
            g.Source = "PC";
            g.LaunchTarget = exe;
            g.InstallDir = gameDir;
            r.Found.Add(g);
        }

        static bool IsClaimed(string dir, List<string> claimed)
        {
            var d = dir.TrimEnd('\\') + "\\";
            foreach (var c in claimed)
            {
                var cc = c.TrimEnd('\\') + "\\";
                if (d.StartsWith(cc, StringComparison.OrdinalIgnoreCase) || cc.StartsWith(d, StringComparison.OrdinalIgnoreCase)) return true;
            }
            return false;
        }

        static void Collect(string dir, int depth, List<Cand> list)
        {
            if (depth > 4 || list.Count > 400) return;
            try
            {
                foreach (var f in Directory.GetFiles(dir, "*.exe"))
                {
                    if (ExcludedExe.IsMatch(Path.GetFileName(f))) continue;
                    long size;
                    try { size = new FileInfo(f).Length; } catch { continue; }
                    if (size < 30 * 1024) continue;
                    var c = new Cand();
                    c.FilePath = f; c.Depth = depth; c.Size = size;
                    list.Add(c);
                }
                foreach (var d in Directory.GetDirectories(dir))
                {
                    if (SkipDir.IsMatch(Path.GetFileName(d))) continue;
                    try { if ((new DirectoryInfo(d).Attributes & FileAttributes.ReparsePoint) != 0) continue; } catch { continue; }
                    Collect(d, depth + 1, list);
                }
            }
            catch { }
        }

        public static List<string> ExeNames(string dir)
        {
            var list = new List<Cand>();
            Collect(dir, 0, list);
            return list.Select(c => Path.GetFileNameWithoutExtension(c.FilePath)).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        }

        // Picks the most likely game executable inside a game folder.
        public static string BestExe(string gameDir)
        {
            var cands = new List<Cand>();
            Collect(gameDir, 0, cands);
            if (cands.Count == 0) return null;
            var folderName = Path.GetFileName(gameDir.TrimEnd('\\'));
            var folderN = Norm(folderName);
            var initials = Initials(folderName);
            string best = null;
            double bestScore = double.MinValue;
            foreach (var c in cands)
            {
                var nm = Norm(Path.GetFileNameWithoutExtension(c.FilePath));
                double s = Math.Min(c.Size / 1048576.0, 200) / 4.0 - c.Depth * 8 - nm.Length * 0.2;
                if (nm.Length >= 3 && folderN.Length >= 3 && (folderN.Contains(nm) || nm.Contains(folderN))) s += 30;
                else if (nm.Length >= 3 && initials.Length >= 3 &&
                         (nm.StartsWith(initials.Substring(0, Math.Min(4, initials.Length))) || initials.StartsWith(nm))) s += 25;
                var lp = c.FilePath.ToLowerInvariant();
                if (lp.Contains("\\x86\\") || lp.Contains("win32\\")) s -= 10;
                if (nm.Contains("launcher")) s -= 6;
                if (s > bestScore || (Math.Abs(s - bestScore) < 0.0001 && best != null && c.FilePath.Length < best.Length))
                {
                    bestScore = s;
                    best = c.FilePath;
                }
            }
            return best;
        }

        public static string Norm(string s)
        {
            if (s == null) return "";
            var sb = new StringBuilder();
            foreach (var ch in s.ToLowerInvariant())
                if ((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9')) sb.Append(ch);
            return sb.ToString();
        }

        static string Initials(string s)
        {
            var sb = new StringBuilder();
            foreach (var w in Regex.Split(s.ToLowerInvariant(), "[^a-z0-9]+"))
            {
                if (w.Length == 0) continue;
                if (Regex.IsMatch(w, "^[0-9]+$")) sb.Append(w); else sb.Append(w[0]);
            }
            return sb.ToString();
        }

        public static string CleanName(string s)
        {
            if (s == null) return "";
            s = Regex.Replace(s, "[\u2122\u00AE\u00A9]", "");
            s = Regex.Replace(s, @"\s*[\[\(][^\]\)]*[\]\)]\s*", " ");
            int i = s.IndexOf(" - ", StringComparison.Ordinal);
            if (i > 0) s = s.Substring(0, i) + ": " + s.Substring(i + 3);
            s = Regex.Replace(s, @"\s+", " ").Trim();
            return s;
        }

        // ---------------- Merge into library ----------------
        public static void Merge(LibraryData lib, ScanResult r, out int added, out int removed)
        {
            added = 0;
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var f in r.Found)
            {
                if (!seen.Add(f.Id)) continue;
                var ex = lib.Games.FirstOrDefault(g => string.Equals(g.Id, f.Id, StringComparison.OrdinalIgnoreCase));
                if (ex == null)
                {
                    f.ControllerMode = "Xbox";
                    f.Added = DateTime.UtcNow;
                    lib.Games.Add(f);
                    added++;
                    continue;
                }
                if (!ex.CustomExe) { ex.LaunchTarget = f.LaunchTarget; ex.LaunchArgs = f.LaunchArgs; }
                if (!ex.CustomName) ex.Name = f.Name;
                ex.InstallDir = f.InstallDir;
                ex.Source = f.Source;
                if (string.IsNullOrEmpty(ex.SteamAppId)) ex.SteamAppId = f.SteamAppId;
            }
            removed = lib.Games.RemoveAll(g => g.Source != "Manual" && !seen.Contains(g.Id) && DriveAvailable(g.InstallDir));
        }

        static bool DriveAvailable(string dir)
        {
            try
            {
                if (string.IsNullOrEmpty(dir)) return true;
                return Directory.Exists(Path.GetPathRoot(dir));
            }
            catch { return true; }
        }
    }
}
