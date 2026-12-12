using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace GameShelf
{
    // Extra information about a game: store details (description, genres, score, screenshots) and local facts.
    public static class GameInfo
    {
        // Steam store features worth showing, with friendlier names.
        static readonly Dictionary<string, string> FeatureNames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            { "Single-player", "Single-player" }, { "Multi-player", "Multiplayer" }, { "PvP", "PvP" },
            { "Online PvP", "Online PvP" }, { "Co-op", "Co-op" }, { "Online Co-op", "Online co-op" },
            { "Shared/Split Screen", "Split screen" }, { "Cross-Platform Multiplayer", "Cross-play" },
            { "HDR available", "HDR" }, { "Steam Achievements", "Achievements" }, { "Steam Cloud", "Cloud saves" },
            { "In-App Purchases", "In-game purchases" }, { "MMO", "MMO" }
        };

        public static void FetchOnline(GameEntry g)
        {
            try { ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12; } catch { }
            using (var wc = Artwork.NewClient())
            {
                var appId = !string.IsNullOrEmpty(g.SteamAppId) ? g.SteamAppId : g.StoreAppId;
                if (string.IsNullOrEmpty(appId)) appId = Artwork.Search(wc, g.Name);
                if (string.IsNullOrEmpty(appId)) return;
                if (string.IsNullOrEmpty(g.SteamAppId)) g.StoreAppId = appId;

                string json = wc.DownloadString("https://store.steampowered.com/api/appdetails?appids=" + appId + "&l=english&cc=US");
                var js = new JavaScriptSerializer();
                js.MaxJsonLength = int.MaxValue;
                var root = js.Deserialize<Dictionary<string, object>>(json);
                object entryObj;
                if (root == null || !root.TryGetValue(appId, out entryObj)) return;
                var entry = entryObj as Dictionary<string, object>;
                if (entry == null || !(Get(entry, "success") is bool) || !(bool)Get(entry, "success")) return;
                var d = Get(entry, "data") as Dictionary<string, object>;
                if (d == null) return;

                g.Description = CleanText(Get(d, "short_description") as string);
                g.Developers = string.Join(", ", Strings(Get(d, "developers")).Take(2));
                g.Publishers = string.Join(", ", Strings(Get(d, "publishers")).Take(2));
                var rd = Get(d, "release_date") as Dictionary<string, object>;
                if (rd != null) g.ReleaseDate = Get(rd, "date") as string;
                g.Genres = Descriptions(Get(d, "genres")).Distinct().Take(4).ToList();
                var feats = new List<string>();
                foreach (var c in Descriptions(Get(d, "categories")))
                {
                    string nice;
                    if (FeatureNames.TryGetValue(c, out nice) && !feats.Contains(nice)) feats.Add(nice);
                }
                g.Features = feats.Take(6).ToList();
                var mc = Get(d, "metacritic") as Dictionary<string, object>;
                if (mc != null && Get(mc, "score") != null) { int sc; if (int.TryParse(Convert.ToString(Get(mc, "score")), out sc)) g.Metacritic = sc; }
                g.ControllerSupport = Get(d, "controller_support") as string;

                // up to four screenshots
                var shots = Get(d, "screenshots") as IEnumerable;
                if (shots != null && (g.Screenshots == null || g.Screenshots.Count(Util.Exists) == 0))
                {
                    var list = new List<string>();
                    Directory.CreateDirectory(Store.ArtDir);
                    int i = 0;
                    foreach (var s in shots)
                    {
                        var sd = s as Dictionary<string, object>;
                        if (sd == null) continue;
                        var url = Get(sd, "path_full") as string;
                        if (string.IsNullOrEmpty(url)) continue;
                        try
                        {
                            var data = wc.DownloadData(url);
                            if (data == null || data.Length < 4096) continue;
                            var dest = Path.Combine(Store.ArtDir, Util.Safe(g.Id) + "_shot" + i + "_" + DateTime.Now.Ticks + ".jpg");
                            File.WriteAllBytes(dest, data);
                            list.Add(dest);
                            if (++i >= 4) break;
                        }
                        catch { }
                    }
                    g.Screenshots = list;
                }
            }
        }

        static object Get(Dictionary<string, object> d, string key)
        {
            object v;
            return d != null && d.TryGetValue(key, out v) ? v : null;
        }

        static IEnumerable<string> Strings(object o)
        {
            var e = o as IEnumerable;
            if (e == null || o is string) yield break;
            foreach (var x in e) if (x != null) yield return Convert.ToString(x).Trim();
        }

        static IEnumerable<string> Descriptions(object o)
        {
            var e = o as IEnumerable;
            if (e == null) yield break;
            foreach (var x in e)
            {
                var d = x as Dictionary<string, object>;
                var s = d == null ? null : Get(d, "description") as string;
                if (!string.IsNullOrEmpty(s)) yield return s.Trim();
            }
        }

        static string CleanText(string html)
        {
            if (string.IsNullOrEmpty(html)) return null;
            var s = Regex.Replace(html, "<[^>]+>", " ");
            s = WebUtility.HtmlDecode(s);
            return Regex.Replace(s, "\\s+", " ").Trim();
        }

        // Total size of a folder, skipping anything we can't read. Runs in the background.
        public static long FolderSize(string dir)
        {
            long total = 0;
            var stack = new Stack<string>();
            stack.Push(dir);
            while (stack.Count > 0)
            {
                var d = stack.Pop();
                try
                {
                    var di = new DirectoryInfo(d);
                    foreach (var f in di.EnumerateFiles()) { try { total += f.Length; } catch { } }
                    foreach (var s in di.EnumerateDirectories())
                        if ((s.Attributes & FileAttributes.ReparsePoint) == 0) stack.Push(s.FullName);
                }
                catch { }
            }
            return total;
        }

        public static string Size(long bytes)
        {
            if (bytes <= 0) return "—";
            double gb = bytes / 1073741824.0;
            if (gb >= 100) return gb.ToString("0") + " GB";
            if (gb >= 1) return gb.ToString("0.0") + " GB";
            return (bytes / 1048576.0).ToString("0") + " MB";
        }

        public static string Duration(long minutes)
        {
            if (minutes <= 0) return "0m";
            if (minutes < 60) return minutes + "m";
            long h = minutes / 60, m = minutes % 60;
            return m == 0 ? h + "h" : h + "h " + m + "m";
        }

        public static string Version(GameEntry g)
        {
            try
            {
                var t = g.LaunchTarget ?? "";
                if (!t.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || !File.Exists(t)) return null;
                var vi = System.Diagnostics.FileVersionInfo.GetVersionInfo(t);
                var v = (vi.ProductVersion ?? vi.FileVersion ?? "").Trim();
                v = Regex.Replace(v, "[, ]+", ".").Trim('.');
                if (v.Length == 0 || v == "1.0.0.0" || v == "0.0.0.0" || v == "1.0") return null;
                return v.Length > 22 ? v.Substring(0, 22) : v;
            }
            catch { return null; }
        }

        public static DateTime? InstalledOn(GameEntry g)
        {
            try
            {
                if (!string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir)) return Directory.GetCreationTime(g.InstallDir);
            }
            catch { }
            return null;
        }
    }
}
