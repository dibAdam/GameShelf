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
    public class TrailerFiles { public string Video, Audio; }

    // Short trailer previews from the Steam store. Steam streams trailers in small pieces (HLS); the first
    // ~40 seconds of the 720p version are downloaded once, joined into one file and kept for next time.
    public static class Trailers
    {
        const int Chunks = 14;                       // ~3 s each
        const long CacheLimit = 600L * 1024 * 1024;  // oldest previews are removed past this

        public static string Dir { get { return Path.Combine(Store.Dir, "trailers"); } }

        static readonly object gate = new object();

        public static TrailerFiles Get(GameEntry g)
        {
            var id = !string.IsNullOrEmpty(g.StoreAppId) ? g.StoreAppId : g.SteamAppId;
            if (string.IsNullOrEmpty(id) || !Regex.IsMatch(id, @"^\d+$")) return null;
            var video = Path.Combine(Dir, id + ".mp4");
            var audio = Path.Combine(Dir, id + ".m4a");
            var none = Path.Combine(Dir, id + ".none");
            try { ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12; } catch { }
            lock (gate)
            {
                if (File.Exists(video))
                {
                    try { File.SetLastAccessTimeUtc(video, DateTime.UtcNow); } catch { }
                    return new TrailerFiles { Video = video, Audio = File.Exists(audio) ? audio : null };
                }
                if (File.Exists(none) && (DateTime.UtcNow - File.GetLastWriteTimeUtc(none)).TotalDays < 14) return null;
                try
                {
                    Directory.CreateDirectory(Dir);
                    var master = FindMaster(id);
                    if (master == null) { File.WriteAllText(none, ""); return null; }
                    using (var wc = new WebClient())
                    {
                        wc.Headers[HttpRequestHeader.UserAgent] = "GameShelf";
                        var baseUrl = master.Substring(0, master.LastIndexOf('/') + 1);
                        var m = wc.DownloadString(master);
                        string vPlaylist = PickVideo(m), aPlaylist = PickAudio(m);
                        if (vPlaylist == null) { File.WriteAllText(none, ""); return null; }
                        Join(wc, baseUrl, vPlaylist, video);
                        if (aPlaylist != null) { try { Join(wc, baseUrl, aPlaylist, audio); } catch (Exception ex) { Log.Error(ex); } }
                    }
                    Trim();
                    return new TrailerFiles { Video = video, Audio = File.Exists(audio) ? audio : null };
                }
                catch (Exception ex)
                {
                    Log.Error(ex);
                    try { File.Delete(video); } catch { }
                    return null;
                }
            }
        }

        // The trailer's streaming playlist from the store page (the highlighted trailer first).
        static string FindMaster(string id)
        {
            using (var wc = new WebClient())
            {
                wc.Headers[HttpRequestHeader.UserAgent] = "GameShelf";
                var json = wc.DownloadString("https://store.steampowered.com/api/appdetails?appids=" + id + "&filters=movies");
                var root = new JavaScriptSerializer { MaxJsonLength = 8 * 1024 * 1024 }.DeserializeObject(json) as Dictionary<string, object>;
                object entry;
                if (root == null || !root.TryGetValue(id, out entry)) return null;
                var e = entry as Dictionary<string, object>;
                object data, movies;
                if (e == null || !e.TryGetValue("data", out data)) return null;
                var d = data as Dictionary<string, object>;
                if (d == null || !d.TryGetValue("movies", out movies)) return null;
                var list = (movies as IEnumerable ?? new object[0]).OfType<Dictionary<string, object>>().ToList();
                var pick = list.FirstOrDefault(x => x.ContainsKey("highlight") && Equals(x["highlight"], true)) ?? list.FirstOrDefault();
                object hls;
                if (pick == null || !pick.TryGetValue("hls_h264", out hls) || !(hls is string)) return null;
                return (string)hls;
            }
        }

        // The 720p video playlist (or the closest one below it)
        static string PickVideo(string master)
        {
            var lines = master.Split('\n').Select(l => l.Trim()).ToList();
            string best = null; int bestH = 0;
            for (int i = 0; i < lines.Count - 1; i++)
            {
                var m = Regex.Match(lines[i], @"#EXT-X-STREAM-INF:.*RESOLUTION=(\d+)x(\d+)");
                if (!m.Success) continue;
                int h = int.Parse(m.Groups[2].Value);
                if (h <= 720 && h > bestH) { bestH = h; best = lines[i + 1]; }
            }
            return best;
        }

        static string PickAudio(string master)
        {
            var m = Regex.Match(master, "#EXT-X-MEDIA:TYPE=AUDIO[^\\n]*URI=\"([^\"]+)\"");
            return m.Success ? m.Groups[1].Value : null;
        }

        // init segment + the first chunks -> one fragmented MP4 file
        static void Join(WebClient wc, string baseUrl, string playlist, string dest)
        {
            var pl = wc.DownloadString(baseUrl + playlist);
            var init = Regex.Match(pl, "#EXT-X-MAP:URI=\"([^\"]+)\"");
            if (!init.Success) throw new IOException("No init segment");
            var chunks = pl.Split('\n').Select(l => l.Trim()).Where(l => l.Length > 0 && !l.StartsWith("#")).Take(Chunks).ToList();
            if (chunks.Count == 0) throw new IOException("No chunks");
            var tmp = dest + ".partial";
            using (var fs = new FileStream(tmp, FileMode.Create))
            {
                var b = wc.DownloadData(baseUrl + init.Groups[1].Value);
                fs.Write(b, 0, b.Length);
                foreach (var c in chunks)
                {
                    b = wc.DownloadData(baseUrl + c);
                    fs.Write(b, 0, b.Length);
                }
            }
            if (File.Exists(dest)) File.Delete(dest);
            File.Move(tmp, dest);
        }

        static void Trim()
        {
            var files = new DirectoryInfo(Dir).GetFiles().Where(f => f.Extension == ".mp4" || f.Extension == ".m4a").OrderBy(f => f.LastAccessTimeUtc).ToList();
            long total = files.Sum(f => f.Length);
            foreach (var f in files)
            {
                if (total <= CacheLimit) break;
                total -= f.Length;
                try { f.Delete(); } catch { }
            }
        }

        public static long CacheBytes()
        {
            try { return Directory.Exists(Dir) ? new DirectoryInfo(Dir).GetFiles().Sum(f => f.Length) : 0; } catch { return 0; }
        }

        public static void Clear()
        {
            lock (gate)
            {
                try { if (Directory.Exists(Dir)) foreach (var f in Directory.GetFiles(Dir)) try { File.Delete(f); } catch { } } catch { }
            }
        }
    }
}
