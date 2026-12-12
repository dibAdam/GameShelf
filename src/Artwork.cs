using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace GameShelf
{
    // Finds cover, background and logo art: first from Steam's local cache, then (optionally) from the Steam store.
    public static class Artwork
    {
        class Client : WebClient
        {
            protected override WebRequest GetWebRequest(Uri address)
            {
                var r = base.GetWebRequest(address);
                r.Timeout = 10000;
                var h = r as HttpWebRequest;
                if (h != null)
                {
                    h.ReadWriteTimeout = 10000;
                    h.UserAgent = "GameShelf/1.0";
                    h.AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate;
                }
                return r;
            }
        }

        static readonly string[] Hosts =
        {
            "https://shared.steamstatic.com/store_item_assets/steam/apps/{0}/{1}",
            "https://cdn.cloudflare.steamstatic.com/steam/apps/{0}/{1}",
            "https://cdn.akamai.steamstatic.com/steam/apps/{0}/{1}"
        };

        public static bool NeedsArt(GameEntry g)
        {
            return !Util.Exists(g.CoverPath) || !Util.Exists(g.HeroPath) || !Util.Exists(g.LogoPath);
        }

        public static void Reset(GameEntry g)
        {
            if (!g.CustomCover) g.CoverPath = null;
            if (!g.CustomHero) g.HeroPath = null;
            g.LogoPath = null;
            g.HeaderPath = null;
            g.ArtworkTried = false;
        }

        public static string CopyCustom(string src, GameEntry g, string kind)
        {
            Directory.CreateDirectory(Store.ArtDir);
            var dest = Path.Combine(Store.ArtDir, Util.Safe(g.Id) + "_" + kind + "_" + DateTime.Now.Ticks + Path.GetExtension(src));
            File.Copy(src, dest, true);
            return dest;
        }

        public static void FromSteamCache(GameEntry g, string steamPath)
        {
            if (string.IsNullOrEmpty(g.SteamAppId) || steamPath == null) return;
            var cache = Path.Combine(steamPath, @"appcache\librarycache");
            if (!Directory.Exists(cache)) return;
            var files = new List<string>();
            try
            {
                var sub = Path.Combine(cache, g.SteamAppId);
                if (Directory.Exists(sub)) files.AddRange(Directory.GetFiles(sub, "*", SearchOption.AllDirectories));
                files.AddRange(Directory.GetFiles(cache, g.SteamAppId + "_*"));
            }
            catch { }
            files = files.Where(f => { try { return new FileInfo(f).Length > 2048; } catch { return false; } }).ToList();
            if (files.Count == 0) return;
            Directory.CreateDirectory(Store.ArtDir);
            var b = Util.Safe(g.Id) + "_" + DateTime.Now.Ticks;
            if (!g.CustomCover && !Util.Exists(g.CoverPath))
                g.CoverPath = CopyPick(files, g.SteamAppId, new[] { "library_600x900_2x.jpg", "library_600x900.jpg", "library_capsule_2x.jpg", "library_capsule.jpg" }, b + "_cover");
            if (!g.CustomHero && !Util.Exists(g.HeroPath))
                g.HeroPath = CopyPick(files, g.SteamAppId, new[] { "library_hero_2x.jpg", "library_hero.jpg" }, b + "_hero");
            if (!Util.Exists(g.LogoPath))
                g.LogoPath = CopyPick(files, g.SteamAppId, new[] { "logo_2x.png", "logo.png" }, b + "_logo");
            if (!Util.Exists(g.HeaderPath))
                g.HeaderPath = CopyPick(files, g.SteamAppId, new[] { "header.jpg", "library_header.jpg" }, b + "_header");
        }

        static string CopyPick(List<string> files, string appId, string[] names, string destBase)
        {
            foreach (var n in names)
            {
                var f = files.FirstOrDefault(x =>
                {
                    var fn = Path.GetFileName(x).ToLowerInvariant();
                    return fn == n || fn == appId + "_" + n;
                });
                if (f == null) continue;
                try
                {
                    var dest = Path.Combine(Store.ArtDir, destBase + Path.GetExtension(f));
                    File.Copy(f, dest, true);
                    return dest;
                }
                catch { return f; }
            }
            return null;
        }

        public static void FetchOnline(GameEntry g)
        {
            try { ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12; } catch { }
            using (var wc = new Client())
            {
                wc.Encoding = Encoding.UTF8;
                var appId = g.SteamAppId;
                if (string.IsNullOrEmpty(appId)) appId = g.StoreAppId;
                if (string.IsNullOrEmpty(appId)) appId = Search(wc, g.Name);
                if (!string.IsNullOrEmpty(appId) && string.IsNullOrEmpty(g.SteamAppId)) g.StoreAppId = appId;
                if (string.IsNullOrEmpty(appId)) return;
                Directory.CreateDirectory(Store.ArtDir);
                var b = Util.Safe(g.Id) + "_" + DateTime.Now.Ticks;
                if (!g.CustomCover && !Util.Exists(g.CoverPath))
                    g.CoverPath = Download(wc, appId, new[] { "library_600x900_2x.jpg", "library_600x900.jpg" }, b + "_cover.jpg");
                if (!g.CustomHero && !Util.Exists(g.HeroPath))
                    g.HeroPath = Download(wc, appId, new[] { "library_hero.jpg" }, b + "_hero.jpg");
                if (!Util.Exists(g.LogoPath))
                    g.LogoPath = Download(wc, appId, new[] { "logo.png" }, b + "_logo.png");
                if (!Util.Exists(g.HeaderPath))
                    g.HeaderPath = Download(wc, appId, new[] { "header.jpg" }, b + "_header.jpg");
            }
        }

        static string Download(WebClient wc, string appId, string[] names, string fileName)
        {
            var dest = Path.Combine(Store.ArtDir, fileName);
            foreach (var n in names)
            {
                foreach (var h in Hosts)
                {
                    try
                    {
                        var data = wc.DownloadData(string.Format(h, appId, n));
                        if (data != null && data.Length > 2048)
                        {
                            File.WriteAllBytes(dest, data);
                            return dest;
                        }
                    }
                    catch { }
                }
            }
            return null;
        }

        public static WebClient NewClient() { var c = new Client(); c.Encoding = Encoding.UTF8; return c; }

        public static string Search(WebClient wc, string name)
        {
            var q = Regex.Replace((name ?? "").Replace('’', '\''), "[:™®©]", " ").Trim();
            if (q.Length < 2) return null;
            string json;
            try
            {
                json = wc.DownloadString("https://store.steampowered.com/api/storesearch/?term=" +
                                         Uri.EscapeDataString(q) + "&l=english&cc=US");
            }
            catch { return null; }
            Dictionary<string, object> o;
            try { o = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json); } catch { return null; }
            object itemsObj;
            if (o == null || !o.TryGetValue("items", out itemsObj)) return null;
            var items = itemsObj as IEnumerable;
            if (items == null) return null;
            var target = Scanner.Norm(q);
            string partial = null;
            foreach (var it in items)
            {
                var d = it as Dictionary<string, object>;
                if (d == null) continue;
                object idObj, nameObj;
                if (!d.TryGetValue("id", out idObj) || !d.TryGetValue("name", out nameObj)) continue;
                var n = Scanner.Norm(Convert.ToString(nameObj));
                var id = Convert.ToString(idObj);
                if (n == target) return id;
                if (partial == null && n.Length > 2 && target.Length > 2 && (n.StartsWith(target) || target.StartsWith(n))) partial = id;
            }
            return partial;
        }
    }
}
