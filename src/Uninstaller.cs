using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using Microsoft.Win32;

namespace GameShelf
{
    // What uninstalling one game will do. Built on a background thread before anything is touched,
    // so the user sees exactly what goes before confirming.
    public class UninstallPlan
    {
        public GameEntry Game;
        public string Method;               // "steam", "riot", "uninstaller" (the game's own, run silently) or "delete"
        public string RunExe, RunArgs;      // for steam/riot/uninstaller
        public string GameDir;              // the folder that gets deleted (null if there is none on disk)
        public long GameBytes;
        public int GameFiles;
        public List<string> Leftovers = new List<string>();   // saves, settings and caches found elsewhere
        public long LeftoverBytes;
        public List<string> Shortcuts = new List<string>();   // .lnk / .url files that open this game
        public List<string> RegistryKeys = new List<string>(); // "HKCU|64|<subkey>" entries in Windows' installed apps list
        public string EpicManifest;
        public string Blocker;              // set when it can't be done right now (game running, unsafe folder...)

        public long TotalBytes(bool leftovers) { return GameBytes + (leftovers ? LeftoverBytes : 0); }
    }

    public class UninstallProgress
    {
        public string Stage;
        public long Done, Total;
    }

    public class UninstallResult
    {
        public long Freed;
        public int Failed;
        public bool GameGone;
        public bool Cancelled;
        public string Error;
        public string BackupPath;      // where the saves were zipped (null if not backed up)
        public bool BackupFailed;      // the backup didn't work, so the saves were kept
    }

    public static class Uninstaller
    {
        // ------------------------------------------------------------------ safety

        static string Full(string p)
        {
            try { return Path.GetFullPath(p.Trim().TrimEnd('\\', '/')).TrimEnd('\\'); } catch { return null; }
        }

        static bool Same(string a, string b) { return string.Equals(Full(a), Full(b), StringComparison.OrdinalIgnoreCase); }

        // true if 'inner' is 'outer' itself or somewhere inside it
        public static bool IsInside(string inner, string outer)
        {
            var i = Full(inner); var o = Full(outer);
            if (i == null || o == null) return false;
            return string.Equals(i, o, StringComparison.OrdinalIgnoreCase) || i.StartsWith(o + "\\", StringComparison.OrdinalIgnoreCase);
        }

        static string Env(Environment.SpecialFolder f) { try { return Environment.GetFolderPath(f); } catch { return null; } }

        static string Profile { get { return Env(Environment.SpecialFolder.UserProfile); } }

        // Folders that are never deleted, and never deleted from above (a game folder can live inside them).
        public static List<string> ProtectedDirs()
        {
            var l = new List<string>();
            Action<string> add = p => { if (!string.IsNullOrEmpty(p)) { var f = Full(p); if (f != null) l.Add(f); } };
            add(Env(Environment.SpecialFolder.Windows));
            add(Env(Environment.SpecialFolder.ProgramFiles));
            add(Env(Environment.SpecialFolder.ProgramFilesX86));
            add(Environment.GetEnvironmentVariable("ProgramW6432"));
            add(Env(Environment.SpecialFolder.CommonApplicationData));
            add(Env(Environment.SpecialFolder.CommonProgramFiles));
            add(Profile);
            if (Profile != null) { add(Path.GetDirectoryName(Profile)); add(Path.Combine(Profile, "AppData")); add(Path.Combine(Profile, "AppData", "LocalLow")); add(Path.Combine(Profile, "Saved Games")); add(Path.Combine(Profile, "Downloads")); add(Path.Combine(Profile, "OneDrive")); }
            add(Env(Environment.SpecialFolder.ApplicationData));
            add(Env(Environment.SpecialFolder.LocalApplicationData));
            if (Env(Environment.SpecialFolder.LocalApplicationData) != null) add(Path.Combine(Env(Environment.SpecialFolder.LocalApplicationData), "Programs"));
            add(Env(Environment.SpecialFolder.MyDocuments));
            add(Env(Environment.SpecialFolder.Desktop));
            add(Env(Environment.SpecialFolder.CommonDocuments));
            add(Env(Environment.SpecialFolder.CommonDesktopDirectory));
            add(Env(Environment.SpecialFolder.StartMenu));
            add(Env(Environment.SpecialFolder.CommonStartMenu));
            add(Env(Environment.SpecialFolder.Programs));
            add(Env(Environment.SpecialFolder.CommonPrograms));
            add(Path.GetTempPath());
            add(Store.Dir);
            try { add(Path.GetDirectoryName(Program.ExePath)); } catch { }
            if (Env(Environment.SpecialFolder.MyDocuments) != null) add(Path.Combine(Env(Environment.SpecialFolder.MyDocuments), "My Games"));
            // every drive root, plus the stores' own folders on each drive
            foreach (var d in DriveInfo.GetDrives())
            {
                string root;
                try { if (!d.IsReady) continue; root = d.RootDirectory.FullName; } catch { continue; }
                add(root);
                foreach (var n in new[] { "Games", "Steam", "SteamLibrary", "Epic Games", "Riot Games", "XboxGames", "Program Files", "Program Files (x86)",
                                          "Program Files\\Steam", "Program Files (x86)\\Steam", "Program Files\\Epic Games", "Program Files (x86)\\Epic Games",
                                          "Users", "Windows", "ProgramData", "WindowsApps", "GOG Games", "Origin Games", "EA Games", "Ubisoft" })
                    add(Path.Combine(root, n));
            }
            return l;
        }

        static readonly Regex StoreFolder = new Regex(@"^(steamapps|common|steam|steamlibrary|epic games|riot games|riot client|xboxgames|windowsapps|games|program files( \(x86\))?|users|windows|appdata|local|roaming|locallow|documents|my documents|my games|saved games|desktop|downloads|onedrive|pictures|videos|music|system32|programdata)$", RegexOptions.IgnoreCase);

        // Returns null when 'dir' is safe to delete as part of uninstalling 'self', otherwise why not.
        public static string SafetyProblem(string dir, LibraryData lib, GameEntry self, List<string> prot)
        {
            var f = Full(dir);
            if (f == null) return "The folder path isn't valid";
            if (f.Length < 4 || Path.GetPathRoot(f).TrimEnd('\\').Equals(f, StringComparison.OrdinalIgnoreCase)) return "That's a whole drive";
            if (f.StartsWith(@"\\")) return "Network folders aren't deleted";
            foreach (var p in prot)
            {
                if (string.Equals(p, f, StringComparison.OrdinalIgnoreCase)) return "That's a system or shared folder (" + f + ")";
                if (IsInside(p, f)) return "That folder contains " + p;
            }
            if (StoreFolder.IsMatch(Path.GetFileName(f))) return "That's a store or library folder (" + f + ")";
            if (lib != null)
            {
                foreach (var g in lib.Games)
                {
                    if (g == self) continue;
                    if (!string.IsNullOrEmpty(g.InstallDir) && (IsInside(g.InstallDir, f) || IsInside(f, g.InstallDir))) return "It shares files with " + g.Name;
                    if (!string.IsNullOrEmpty(g.LaunchTarget) && g.LaunchTarget.Contains(":\\") && IsInside(g.LaunchTarget, f)) return "It contains " + g.Name;
                }
                foreach (var sf in lib.ScanFolders ?? new List<string>())
                    if (!string.IsNullOrEmpty(sf) && IsInside(sf, f) && !Same(sf, f)) return "It contains your game folder " + sf;
            }
            return null;
        }

        // ------------------------------------------------------------------ finding things

        // The folder that holds the whole game. For games added by .exe this climbs out of bin\x64 style folders.
        public static string GameRoot(GameEntry g)
        {
            var dir = g.InstallDir;
            if (string.IsNullOrEmpty(dir) && !string.IsNullOrEmpty(g.LaunchTarget) && g.LaunchTarget.Contains(":\\"))
                try { dir = Path.GetDirectoryName(g.LaunchTarget); } catch { }
            if (string.IsNullOrEmpty(dir)) return null;
            dir = Full(dir);
            if (g.Source == "Manual")
            {
                var sub = new Regex(@"^(bin|bin32|bin64|binaries|win64|win32|wingdk|x64|x86|retail|shipping|game|exe)$", RegexOptions.IgnoreCase);
                for (int i = 0; i < 4; i++)
                {
                    var parent = Path.GetDirectoryName(dir);
                    if (parent == null || !sub.IsMatch(Path.GetFileName(dir))) break;
                    dir = parent;
                }
                // Unreal games: <Game>\<Project>\Binaries\Win64 -> <Game> (it has an Engine folder next to the project)
                var up = Path.GetDirectoryName(dir);
                if (up != null && Directory.Exists(Path.Combine(up, "Engine")) && Directory.Exists(Path.Combine(dir, "Content"))) dir = up;
            }
            return dir;
        }

        public static string Norm(string s)
        {
            if (s == null) return "";
            var sb = new StringBuilder();
            foreach (var c in s.ToLowerInvariant()) if (char.IsLetterOrDigit(c)) sb.Append(c);
            return sb.ToString();
        }

        static readonly HashSet<string> Generic = new HashSet<string>(new[] {
            "launcher", "game", "games", "setup", "start", "play", "client", "bin", "binaries", "win64", "win32", "shipping",
            "unity", "unreal", "engine", "common", "steam", "epic", "riot", "microsoft", "nvidia", "amd", "intel", "google",
            "windows", "temp", "cache", "packages", "programs", "documents", "settings", "config", "saves", "save", "data",
            "local", "roaming", "locallow", "mygames", "savedgames", "crashdumps", "crashreportclient", "logs", "user", "users",
            "default", "public", "program", "application", "app", "main", "release", "retail", "x64", "x86", "dx11", "dx12",
            "vulkan", "unityplayer", "unitycrashhandler64", "easyanticheat", "battleye", "redist", "directx", "vcredist" });

        // Names a game's own leftover folders are likely to have (normalized).
        static HashSet<string> LeftoverNames(GameEntry g, string gameDir)
        {
            var names = new HashSet<string>();
            Action<string> add = s => { var n = Norm(s); if (n.Length >= 4 && !Generic.Contains(n)) names.Add(n); };
            add(g.Name);
            // without a trailing edition/subtitle: "Game: Deluxe Edition" -> "Game"
            if (g.Name != null)
            {
                var m = Regex.Match(g.Name, @"^(.+?)\s*[:\-–—]\s*(deluxe|ultimate|definitive|complete|gold|goty|game of the year|digital|standard|remastered|director'?s cut|enhanced|anniversary)\b.*$", RegexOptions.IgnoreCase);
                if (m.Success) add(m.Groups[1].Value);
                add(Regex.Replace(g.Name, @"[™®©]", ""));
            }
            if (!string.IsNullOrEmpty(gameDir)) add(Path.GetFileName(gameDir));
            if (!string.IsNullOrEmpty(g.LaunchTarget) && g.LaunchTarget.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            {
                var exe = Path.GetFileNameWithoutExtension(g.LaunchTarget);
                if (Norm(exe).Length >= 5) add(exe);
            }
            // Unreal Engine games keep their saves under %LOCALAPPDATA%\<ProjectName>
            if (!string.IsNullOrEmpty(gameDir) && Directory.Exists(gameDir))
            {
                try
                {
                    foreach (var proj in Directory.GetDirectories(gameDir))
                    {
                        var w = Path.Combine(proj, @"Binaries\Win64");
                        if (!Directory.Exists(w)) continue;
                        foreach (var f in Directory.GetFiles(w, "*-Win64-Shipping.exe")) add(Path.GetFileName(f).Replace("-Win64-Shipping.exe", ""));
                        add(Path.GetFileName(proj));
                    }
                }
                catch { }
            }
            return names;
        }

        public static List<string> LeftoverRoots()
        {
            var r = new List<string>();
            Action<string> add = p => { if (!string.IsNullOrEmpty(p) && Directory.Exists(p)) r.Add(Full(p)); };
            add(Env(Environment.SpecialFolder.ApplicationData));
            add(Env(Environment.SpecialFolder.LocalApplicationData));
            if (Profile != null) { add(Path.Combine(Profile, @"AppData\LocalLow")); add(Path.Combine(Profile, "Saved Games")); }
            var docs = Env(Environment.SpecialFolder.MyDocuments);
            add(docs);
            if (docs != null) add(Path.Combine(docs, "My Games"));
            add(Env(Environment.SpecialFolder.CommonDocuments));
            return r.Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        }

        // Folders some games and Steam emulators keep saves in, named by the Steam app id.
        static IEnumerable<string> AppIdFolders(string id)
        {
            var ad = Env(Environment.SpecialFolder.ApplicationData);
            var pub = Env(Environment.SpecialFolder.CommonDocuments);
            var lad = Env(Environment.SpecialFolder.LocalApplicationData);
            if (ad != null)
            {
                yield return Path.Combine(ad, "Goldberg SteamEmu Saves", id);
                yield return Path.Combine(ad, "GSE Saves", id);
                yield return Path.Combine(ad, "EMPRESS", id);
                yield return Path.Combine(ad, @"Steam\CODEX", id);
                yield return Path.Combine(ad, "SmartSteamEmu", id);
                yield return Path.Combine(ad, "CreamAPI", id);
            }
            if (pub != null)
            {
                yield return Path.Combine(pub, @"Steam\CODEX", id);
                yield return Path.Combine(pub, @"Steam\RUNE", id);
                yield return Path.Combine(pub, @"Steam\EMPRESS", id);
                yield return Path.Combine(pub, "OnlineFix", id);
                yield return Path.Combine(pub, "EMPRESS", id);
            }
            if (lad != null) yield return Path.Combine(lad, @"SKIDROW", id);
        }

        public static List<string> FindLeftovers(GameEntry g, string gameDir, LibraryData lib, List<string> roots, List<string> prot)
        {
            var found = new List<string>();
            var names = LeftoverNames(g, gameDir);
            // names that belong to other games are never matched (e.g. two games from one series)
            var others = new HashSet<string>(lib.Games.Where(x => x != g).Select(x => Norm(x.Name)));
            names.ExceptWith(others);
            Action<string> consider = d =>
            {
                if (found.Any(x => IsInside(d, x))) return;
                if (!string.IsNullOrEmpty(gameDir) && IsInside(d, gameDir)) return;
                if (SafetyProblem(d, lib, g, prot) != null) return;
                found.RemoveAll(x => IsInside(x, d));
                found.Add(Full(d));
            };
            foreach (var root in roots)
            {
                string[] level1;
                try { level1 = Directory.GetDirectories(root); } catch { continue; }
                foreach (var d1 in level1)
                {
                    if (IsReparse(d1)) continue;
                    var n1 = Norm(Path.GetFileName(d1));
                    if (names.Contains(n1)) { consider(d1); continue; }
                    // one level down: <Publisher>\<Game>
                    string[] level2;
                    try { level2 = Directory.GetDirectories(d1); } catch { continue; }
                    if (level2.Length > 400) continue;
                    foreach (var d2 in level2)
                        if (!IsReparse(d2) && names.Contains(Norm(Path.GetFileName(d2)))) consider(d2);
                }
            }
            foreach (var id in new[] { g.SteamAppId, g.StoreAppId }.Where(x => !string.IsNullOrEmpty(x) && Regex.IsMatch(x, @"^\d{3,}$")).Distinct())
                foreach (var d in AppIdFolders(id))
                    if (Directory.Exists(d)) consider(d);
            return found;
        }

        static bool IsReparse(string path)
        {
            try { return (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0; } catch { return true; }
        }

        // Desktop and Start menu shortcuts that open this game.
        public static List<string> FindShortcuts(GameEntry g, string gameDir)
        {
            var hits = new List<string>();
            var places = new[] { Env(Environment.SpecialFolder.Desktop), Env(Environment.SpecialFolder.CommonDesktopDirectory),
                                 Env(Environment.SpecialFolder.Programs), Env(Environment.SpecialFolder.CommonPrograms) };
            Type shType = null; object shell = null;
            try { shType = Type.GetTypeFromProgID("WScript.Shell"); shell = Activator.CreateInstance(shType); } catch { }
            string steamUrl = string.IsNullOrEmpty(g.SteamAppId) ? null : "steam://rungameid/" + g.SteamAppId;
            foreach (var place in places.Where(p => !string.IsNullOrEmpty(p) && Directory.Exists(p)))
            {
                IEnumerable<string> files;
                bool desk = place == places[0] || place == places[1];
                try { files = Directory.EnumerateFiles(place, "*.*", desk ? SearchOption.TopDirectoryOnly : SearchOption.AllDirectories).Where(f => f.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) || f.EndsWith(".url", StringComparison.OrdinalIgnoreCase)).ToList(); }
                catch { continue; }
                foreach (var f in files)
                {
                    try
                    {
                        string target = null;
                        if (f.EndsWith(".url", StringComparison.OrdinalIgnoreCase))
                        {
                            var m = Regex.Match(File.ReadAllText(f), @"^URL=(.+)$", RegexOptions.Multiline);
                            if (!m.Success) continue;
                            target = m.Groups[1].Value.Trim();
                            if (steamUrl != null && target.Equals(steamUrl, StringComparison.OrdinalIgnoreCase)) { hits.Add(f); continue; }
                            if (target.StartsWith("file:", StringComparison.OrdinalIgnoreCase)) target = new Uri(target).LocalPath; else continue;
                        }
                        else if (shell != null)
                        {
                            var lnk = shType.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { f });
                            target = lnk.GetType().InvokeMember("TargetPath", BindingFlags.GetProperty, null, lnk, null) as string;
                            Marshal.FinalReleaseComObject(lnk);
                        }
                        if (!string.IsNullOrEmpty(target) && !string.IsNullOrEmpty(gameDir) && target.Contains(":\\") && IsInside(target, gameDir)) hits.Add(f);
                    }
                    catch { }
                }
            }
            if (shell != null) try { Marshal.FinalReleaseComObject(shell); } catch { }
            return hits;
        }

        // Entries in Windows' installed apps list that point into the game folder.
        static List<KeyValuePair<string, RegistryKey>> UninstallEntries(string gameDir)
        {
            var hits = new List<KeyValuePair<string, RegistryKey>>();
            if (string.IsNullOrEmpty(gameDir)) return hits;
            var views = new[] { RegistryHive.CurrentUser, RegistryHive.LocalMachine };
            foreach (var hive in views)
                foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 })
                {
                    try
                    {
                        using (var b = RegistryKey.OpenBaseKey(hive, view))
                        using (var u = b.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"))
                        {
                            if (u == null) continue;
                            foreach (var name in u.GetSubKeyNames())
                            {
                                var k = u.OpenSubKey(name);
                                if (k == null) continue;
                                var loc = k.GetValue("InstallLocation") as string;
                                var un = k.GetValue("UninstallString") as string;
                                var icon = k.GetValue("DisplayIcon") as string;
                                bool match = (!string.IsNullOrEmpty(loc) && Same(loc.Trim('"'), gameDir))
                                          || (!string.IsNullOrEmpty(un) && PathIn(un, gameDir))
                                          || (!string.IsNullOrEmpty(icon) && PathIn(icon, gameDir) && string.IsNullOrEmpty(loc));
                                if (!match) { k.Dispose(); continue; }
                                string tag = (hive == RegistryHive.CurrentUser ? "HKCU" : "HKLM") + "|" + (view == RegistryView.Registry64 ? "64" : "32") + "|" + @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\" + name;
                                if (hits.Any(h => h.Key.Equals(tag, StringComparison.OrdinalIgnoreCase))) { k.Dispose(); continue; }
                                hits.Add(new KeyValuePair<string, RegistryKey>(tag, k));
                            }
                        }
                    }
                    catch { }
                }
            return hits;
        }

        static bool PathIn(string cmd, string dir)
        {
            var m = Regex.Match(cmd.Trim(), "^\"([^\"]+)\"|^([^,]+?\\.exe)", RegexOptions.IgnoreCase);
            if (!m.Success) return false;
            var p = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
            return p.Contains(":\\") && IsInside(p, dir);
        }

        static void SplitCommand(string cmd, out string exe, out string args)
        {
            cmd = cmd.Trim();
            var m = Regex.Match(cmd, "^\"([^\"]+)\"\\s*(.*)$");
            if (!m.Success) m = Regex.Match(cmd, @"^(.+?\.exe)\s*(.*)$", RegexOptions.IgnoreCase);
            if (m.Success) { exe = m.Groups[1].Value; args = m.Groups[2].Value; }
            else { exe = cmd; args = ""; }
        }

        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(int access, bool inherit, int pid);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageName(IntPtr h, int flags, StringBuilder name, ref int size);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        // A program running from inside the folder (the game itself, usually).
        public static string RunningFrom(string dir)
        {
            if (string.IsNullOrEmpty(dir)) return null;
            foreach (var p in Process.GetProcesses())
            {
                try
                {
                    var h = OpenProcess(0x1000, false, p.Id);   // PROCESS_QUERY_LIMITED_INFORMATION
                    if (h == IntPtr.Zero) continue;
                    try
                    {
                        var sb = new StringBuilder(1024); int n = sb.Capacity;
                        if (QueryFullProcessImageName(h, 0, sb, ref n) && IsInside(sb.ToString(), dir)) return Path.GetFileName(sb.ToString());
                    }
                    finally { CloseHandle(h); }
                }
                catch { }
                finally { p.Dispose(); }
            }
            return null;
        }

        static void Measure(string dir, ref long bytes, ref int files)
        {
            var stack = new Stack<string>();
            stack.Push(dir);
            while (stack.Count > 0)
            {
                var d = stack.Pop();
                try
                {
                    foreach (var f in new DirectoryInfo(d).EnumerateFileSystemInfos())
                    {
                        if ((f.Attributes & FileAttributes.Directory) != 0) { if ((f.Attributes & FileAttributes.ReparsePoint) == 0) stack.Push(f.FullName); }
                        else { bytes += ((FileInfo)f).Length; files++; }
                    }
                }
                catch { }
            }
        }

        public static long SizeOf(string dir) { long b = 0; int n = 0; if (Directory.Exists(dir)) Measure(dir, ref b, ref n); return b; }

        // ------------------------------------------------------------------ plan

        public static UninstallPlan Plan(GameEntry g, LibraryData lib)
        {
            var p = new UninstallPlan { Game = g };
            var prot = ProtectedDirs();
            var dir = GameRoot(g);
            if (dir != null && Directory.Exists(dir))
            {
                var why = SafetyProblem(dir, lib, g, prot);
                if (why != null) { p.Blocker = "GameShelf won't delete " + dir + ". " + why + "."; return p; }
                if (IsReparse(dir)) { p.Blocker = dir + " is a link to another folder, so GameShelf won't delete it."; return p; }
                p.GameDir = dir;
                Measure(dir, ref p.GameBytes, ref p.GameFiles);
                var running = RunningFrom(dir);
                if (running != null) { p.Blocker = "Close " + g.Name + " first (" + running + " is running)."; return p; }
            }

            if (g.Source == "Steam" && !string.IsNullOrEmpty(g.SteamAppId) && SteamExe() != null && SteamManifest(g) != null)
            {
                p.Method = "steam";
                p.RunExe = "steam://uninstall/" + g.SteamAppId;
            }
            else if (g.Source == "Riot" && !string.IsNullOrEmpty(g.LaunchTarget) && File.Exists(g.LaunchTarget))
            {
                var product = Regex.Match(g.LaunchArgs ?? "", @"--launch-product=(\S+)").Groups[1].Value;
                if (product.Length > 0)
                {
                    p.Method = "riot";
                    p.RunExe = g.LaunchTarget;
                    p.RunArgs = "--uninstall-product=" + product + " --uninstall-patchline=live";
                }
            }
            if (p.Method == null && p.GameDir == null) { p.Blocker = "The game's folder isn't on this PC any more. Use Remove from GameShelf instead."; return p; }

            if (p.Method == null && p.GameDir != null)
            {
                // the game's own uninstaller, when it can run without questions (it also cleans its registry entries)
                foreach (var e in UninstallEntries(p.GameDir))
                {
                    var k = e.Value;
                    var quiet = k.GetValue("QuietUninstallString") as string;
                    var un = k.GetValue("UninstallString") as string;
                    string exe = null, args = null;
                    if (!string.IsNullOrEmpty(quiet)) SplitCommand(quiet, out exe, out args);
                    if (exe != null && Regex.IsMatch(Path.GetFileName(exe), @"^unins\d+\.exe$", RegexOptions.IgnoreCase)) args = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART";
                    else if (!string.IsNullOrEmpty(un))
                    {
                        SplitCommand(un, out exe, out args);
                        if (Regex.IsMatch(Path.GetFileName(exe), @"^unins\d+\.exe$", RegexOptions.IgnoreCase)) args = (args + " /VERYSILENT /SUPPRESSMSGBOXES /NORESTART").Trim();
                        else if (Path.GetFileName(exe).Equals("msiexec.exe", StringComparison.OrdinalIgnoreCase)) args = Regex.Replace(args, @"/I\{", "/X{", RegexOptions.IgnoreCase) + " /qb- /norestart";
                        else exe = null;   // unknown uninstaller with its own wizard: delete directly instead
                    }
                    if (exe != null && p.Method == null && (File.Exists(exe) || exe.Equals("msiexec.exe", StringComparison.OrdinalIgnoreCase) || exe.EndsWith("\\msiexec.exe", StringComparison.OrdinalIgnoreCase)))
                    {
                        p.Method = "uninstaller"; p.RunExe = exe; p.RunArgs = args;
                    }
                    p.RegistryKeys.Add(e.Key);
                    k.Dispose();
                }
                if (p.Method == null)
                {
                    // Inno Setup uninstaller sitting in the game folder (common for repacks and indie installers)
                    try
                    {
                        var unins = Directory.GetFiles(p.GameDir, "unins*.exe").FirstOrDefault(f => Regex.IsMatch(Path.GetFileName(f), @"^unins\d+\.exe$", RegexOptions.IgnoreCase) && File.Exists(Path.ChangeExtension(f, ".dat")));
                        if (unins != null) { p.Method = "uninstaller"; p.RunExe = unins; p.RunArgs = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"; }
                    }
                    catch { }
                }
                if (p.Method == null) p.Method = "delete";
            }

            if (g.Source == "Epic" && p.GameDir != null)
            {
                var md = Path.Combine(Env(Environment.SpecialFolder.CommonApplicationData) ?? "", @"Epic\EpicGamesLauncher\Data\Manifests");
                try
                {
                    foreach (var f in Directory.GetFiles(md, "*.item"))
                    {
                        var m = Regex.Match(File.ReadAllText(f), "\"InstallLocation\"\\s*:\\s*\"([^\"]+)\"");
                        if (m.Success && Same(m.Groups[1].Value.Replace(@"\\", @"\").Replace("/", "\\"), p.GameDir)) p.EpicManifest = f;
                    }
                }
                catch { }
            }

            p.Leftovers = FindLeftovers(g, p.GameDir, lib, LeftoverRoots(), prot);
            foreach (var l in p.Leftovers) p.LeftoverBytes += SizeOf(l);
            p.Shortcuts = FindShortcuts(g, p.GameDir);
            return p;
        }

        public static string SteamExe()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam"))
                {
                    var exe = k == null ? null : k.GetValue("SteamExe") as string;
                    if (!string.IsNullOrEmpty(exe) && File.Exists(exe.Replace('/', '\\'))) return exe.Replace('/', '\\');
                }
            }
            catch { }
            return null;
        }

        // ------------------------------------------------------------------ doing it

        public static UninstallResult Run(UninstallPlan p, bool withLeftovers, LibraryData lib, Action<UninstallProgress> report, Func<bool> cancelled, bool backupSaves = false)
        {
            var res = new UninstallResult();
            var prog = new UninstallProgress { Total = p.TotalBytes(withLeftovers) };
            Action<string> stage = s => { prog.Stage = s; report(prog); };
            var prot = ProtectedDirs();
            var needAdmin = new List<string>();

            // 1. the store's or the game's own uninstaller, if there is one
            if (p.Method == "steam" || p.Method == "riot" || p.Method == "uninstaller")
            {
                stage(p.Method == "steam" ? "confirm-steam" : p.Method == "riot" ? "confirm-riot" : "Running the game's uninstaller");
                Process proc = null;
                try
                {
                    var psi = new ProcessStartInfo(p.RunExe, p.RunArgs ?? "") { UseShellExecute = true };
                    if (p.Method == "uninstaller") psi.WorkingDirectory = Path.GetTempPath();
                    proc = Process.Start(psi);
                }
                catch (Win32Exception ex)
                {
                    // 1223 = the user said No to Windows' admin prompt
                    if (ex.NativeErrorCode == 1223) { res.Cancelled = true; res.Error = "Cancelled"; return res; }
                    if (p.Method != "uninstaller") { res.Error = ex.Message; return res; }
                }
                catch (Exception ex) { if (p.Method != "uninstaller") { res.Error = ex.Message; return res; } }

                var started = DateTime.UtcNow;
                int tick = 0;
                while (true)
                {
                    if (cancelled()) { res.Cancelled = true; return res; }
                    bool done;
                    if (p.Method == "steam") done = SteamManifest(p.Game) == null;
                    else if (p.Method == "riot") done = tick % 4 == 0 && !HasExe(p.GameDir);
                    else
                    {
                        // the uninstaller has finished once its process is gone and the game's .exe is gone,
                        // or a minute after it exits (Inno Setup hands over to a copy of itself in temp)
                        bool exited = proc == null || proc.HasExited;
                        done = exited && (!File.Exists(p.Game.LaunchTarget ?? "") || DateTime.UtcNow - started > TimeSpan.FromSeconds(60));
                        if (DateTime.UtcNow - started > TimeSpan.FromMinutes(10)) done = true;
                    }
                    if (done) break;
                    tick++;
                    Thread.Sleep(750);
                }
                if (p.Method == "uninstaller") Thread.Sleep(1500);   // let it release its own files
            }

            // 1b. zip the saves first; if that fails, the saves are kept
            if (withLeftovers && backupSaves && p.Leftovers.Any(Directory.Exists))
            {
                stage("Backing up your saves");
                try { res.BackupPath = SaveBackups.Create(p.Game, p.Leftovers.Where(Directory.Exists).ToList()).ZipPath; }
                catch (Exception ex) { Log.Error(ex); res.BackupFailed = true; withLeftovers = false; prog.Total = p.GameBytes; }
            }

            // 2. whatever is left of the game folder, plus saves/settings
            var dirs = new List<string>();
            if (p.GameDir != null && Directory.Exists(p.GameDir)) dirs.Add(p.GameDir);
            if (withLeftovers) dirs.AddRange(p.Leftovers.Where(Directory.Exists));
            stage("Deleting files");
            var lastReport = DateTime.UtcNow;
            // what the store/uninstaller already removed counts as progress
            long remainingAtStart = dirs.Sum(d => SizeOf(d));
            long head = Math.Max(0, prog.Total - remainingAtStart);
            long deleted = 0; int failedDummy = 0;
            foreach (var d in dirs)
            {
                if (SafetyProblem(d, lib, p.Game, prot) != null) continue;   // checked again right before deleting
                DeleteTree(d, ref deleted, ref failedDummy, needAdmin, b =>
                {
                    prog.Done = head + b;
                    if ((DateTime.UtcNow - lastReport).TotalMilliseconds > 80) { lastReport = DateTime.UtcNow; report(prog); }
                });
            }

            // 3. shortcuts, store records and Windows' installed apps list
            stage("Cleaning up");
            foreach (var s in p.Shortcuts)
            {
                try { File.SetAttributes(s, FileAttributes.Normal); File.Delete(s); TryRemoveEmptyParent(s); }
                catch (UnauthorizedAccessException) { needAdmin.Add("file|" + s); }
                catch { }
            }
            if (p.EpicManifest != null && File.Exists(p.EpicManifest))
            {
                try { File.Delete(p.EpicManifest); } catch (UnauthorizedAccessException) { needAdmin.Add("file|" + p.EpicManifest); } catch { }
            }
            if (p.GameDir == null || !Directory.Exists(p.GameDir))
                foreach (var key in p.RegistryKeys)
                    if (!DeleteUninstallKey(key)) needAdmin.Add("reg|" + key);

            // 4. anything Windows wouldn't let us touch: one admin prompt for all of it
            if (needAdmin.Count > 0)
            {
                stage("Allow GameShelf to remove the protected files");
                RunElevated(needAdmin);
            }

            // 5. the honest tally: measure what's actually left
            long leftBytes = 0; int leftFiles = 0;
            foreach (var d in dirs) if (Directory.Exists(d)) Measure(d, ref leftBytes, ref leftFiles);
            res.Failed = leftFiles;
            res.Freed = Math.Max(0, prog.Total - leftBytes);
            prog.Done = res.Freed;
            report(prog);
            res.GameGone = (p.GameDir == null || !HasExe(p.GameDir)) && (p.Method != "steam" || SteamManifest(p.Game) == null);
            return res;
        }

        static bool HasExe(string dir)
        {
            if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir)) return false;
            try { return Directory.EnumerateFiles(dir, "*.exe", SearchOption.AllDirectories).Any(); } catch { return true; }
        }

        static string SteamManifest(GameEntry g)
        {
            if (string.IsNullOrEmpty(g.InstallDir) || string.IsNullOrEmpty(g.SteamAppId)) return null;
            try
            {
                var steamapps = Path.GetDirectoryName(Path.GetDirectoryName(Full(g.InstallDir)));
                var f = Path.Combine(steamapps, "appmanifest_" + g.SteamAppId + ".acf");
                return File.Exists(f) ? f : null;
            }
            catch { return null; }
        }

        static void TryRemoveEmptyParent(string file)
        {
            try
            {
                var d = Path.GetDirectoryName(file);
                var progs = new[] { Env(Environment.SpecialFolder.Programs), Env(Environment.SpecialFolder.CommonPrograms) };
                if (d != null && progs.Any(x => x != null && IsInside(d, x) && !Same(d, x)) && !Directory.EnumerateFileSystemEntries(d).Any())
                    Directory.Delete(d);
            }
            catch { }
        }

        // Deletes a folder tree file by file (so progress can be shown), never following links into other folders.
        // Files Windows refuses for permission reasons are collected for the admin step.
        public static void DeleteTree(string root, ref long freed, ref int failed, List<string> needAdmin, Action<long> progress)
        {
            var dirsInOrder = new List<string>();
            var stack = new Stack<string>();
            stack.Push(root);
            long f = freed; int bad = failed;
            bool deniedHere = false;
            while (stack.Count > 0)
            {
                var d = stack.Pop();
                dirsInOrder.Add(d);
                FileSystemInfo[] entries;
                try { entries = new DirectoryInfo(d).GetFileSystemInfos(); }
                catch (UnauthorizedAccessException) { deniedHere = true; continue; }
                catch { bad++; continue; }
                foreach (var e in entries)
                {
                    if ((e.Attributes & FileAttributes.Directory) != 0)
                    {
                        if ((e.Attributes & FileAttributes.ReparsePoint) != 0)
                        {
                            // a link: remove the link itself, never what it points to
                            try { Directory.Delete(e.FullName, false); } catch { bad++; }
                        }
                        else stack.Push(e.FullName);
                        continue;
                    }
                    long len = 0;
                    try { len = ((FileInfo)e).Length; } catch { }
                    if (DeleteFile(e.FullName)) { f += len; progress(f); }
                    else if (File.Exists(e.FullName))
                    {
                        try { File.OpenRead(e.FullName).Dispose(); bad++; }    // readable but not deletable: in use
                        catch (UnauthorizedAccessException) { deniedHere = true; }
                        catch { bad++; }
                    }
                }
            }
            for (int i = dirsInOrder.Count - 1; i >= 0; i--)
            {
                try { var di = new DirectoryInfo(dirsInOrder[i]); di.Attributes = FileAttributes.Directory; di.Delete(false); }
                catch { }
            }
            if (deniedHere && Directory.Exists(root)) needAdmin.Add("dir|" + root);
            freed = f; failed = bad;
        }

        static bool DeleteFile(string path)
        {
            for (int attempt = 0; attempt < 3; attempt++)
            {
                try
                {
                    var a = File.GetAttributes(path);
                    if ((a & (FileAttributes.ReadOnly | FileAttributes.System | FileAttributes.Hidden)) != 0) File.SetAttributes(path, FileAttributes.Normal);
                    File.Delete(path);
                    return true;
                }
                catch (UnauthorizedAccessException) { return false; }
                catch (IOException) { Thread.Sleep(150); }
                catch { return false; }
            }
            return false;
        }

        static bool DeleteUninstallKey(string tag)
        {
            try
            {
                var parts = tag.Split('|');
                if (parts.Length != 3 || !parts[2].StartsWith(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\", StringComparison.OrdinalIgnoreCase)) return true;
                var name = parts[2].Substring(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\".Length);
                if (name.Length == 0 || name.Contains("\\")) return true;
                using (var b = RegistryKey.OpenBaseKey(parts[0] == "HKCU" ? RegistryHive.CurrentUser : RegistryHive.LocalMachine, parts[1] == "64" ? RegistryView.Registry64 : RegistryView.Registry32))
                {
                    using (var r = b.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\" + name)) if (r == null) return true;   // already gone (the uninstaller removed it)
                }
                using (var b2 = RegistryKey.OpenBaseKey(parts[0] == "HKCU" ? RegistryHive.CurrentUser : RegistryHive.LocalMachine, parts[1] == "64" ? RegistryView.Registry64 : RegistryView.Registry32))
                using (var u = b2.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", true))
                {
                    if (u == null) return true;
                    if (u.OpenSubKey(name) == null) return true;
                    u.DeleteSubKeyTree(name, false);
                    return true;
                }
            }
            catch { return false; }
        }

        // ------------------------------------------------------------------ admin step

        static void RunElevated(List<string> items)
        {
            var list = Path.Combine(Path.GetTempPath(), "GameShelf-uninstall-" + Guid.NewGuid().ToString("N") + ".txt");
            var result = list + ".result";
            try
            {
                File.WriteAllLines(list, items, Encoding.UTF8);
                var psi = new ProcessStartInfo(Program.ExePath, "--elevated-delete \"" + list + "\"") { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden };
                using (var pr = Process.Start(psi)) pr.WaitForExit();
            }
            catch { }   // includes the user saying No to the admin prompt
            finally { try { File.Delete(list); } catch { } try { File.Delete(result); } catch { } }
        }

        // Runs in the admin copy of GameShelf. Re-checks every path itself rather than trusting the list.
        public static int ElevatedDelete(string listFile)
        {
            long freed = 0; int failed = 0;
            try
            {
                var lib = Store.Load();
                var prot = ProtectedDirs();
                var tmp = Full(Path.GetTempPath());
                if (!IsInside(listFile, tmp) || !Path.GetFileName(listFile).StartsWith("GameShelf-uninstall-")) return 2;
                var lines = File.ReadAllLines(listFile);
                var programs = new[] { Env(Environment.SpecialFolder.CommonPrograms), Env(Environment.SpecialFolder.CommonDesktopDirectory), Env(Environment.SpecialFolder.Programs), Env(Environment.SpecialFolder.Desktop) };
                var epic = Path.Combine(Env(Environment.SpecialFolder.CommonApplicationData) ?? "", @"Epic\EpicGamesLauncher\Data\Manifests");
                foreach (var line in lines)
                {
                    var i = line.IndexOf('|');
                    if (i < 0) continue;
                    var kind = line.Substring(0, i); var val = line.Substring(i + 1);
                    if (kind == "dir")
                    {
                        if (SafetyProblem(val, lib, null, prot) != null && SafetyProblemIgnoringSelf(val, lib, prot) != null) { failed++; continue; }
                        var dummy = new List<string>();
                        DeleteTree(val, ref freed, ref failed, dummy, b => { });
                        if (dummy.Count > 0) failed++;
                    }
                    else if (kind == "file")
                    {
                        bool ok = (val.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) || val.EndsWith(".url", StringComparison.OrdinalIgnoreCase)) && programs.Any(pp => pp != null && IsInside(val, pp));
                        ok = ok || (val.EndsWith(".item", StringComparison.OrdinalIgnoreCase) && IsInside(val, epic));
                        if (!ok) { failed++; continue; }
                        try { File.SetAttributes(val, FileAttributes.Normal); File.Delete(val); TryRemoveEmptyParent(val); } catch { failed++; }
                    }
                    else if (kind == "reg")
                    {
                        DeleteUninstallKey(val);
                    }
                }
            }
            catch (Exception ex) { Log.Error(ex); }
            try { File.WriteAllText(listFile + ".result", freed + "|" + failed); } catch { }
            return 0;
        }

        // The game being uninstalled is still in the library while the admin step runs; it must not block its own folder.
        static string SafetyProblemIgnoringSelf(string dir, LibraryData lib, List<string> prot)
        {
            var self = lib.Games.FirstOrDefault(g => !string.IsNullOrEmpty(g.InstallDir) && (IsInside(dir, g.InstallDir) || IsInside(g.InstallDir, dir)));
            return SafetyProblem(dir, lib, self, prot);
        }
    }
}
