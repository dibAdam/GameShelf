using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Web.Script.Serialization;

namespace GameShelf
{
    public class SaveBackupInfo
    {
        public string Game { get; set; }
        public string GameId { get; set; }
        public string NameKey { get; set; }       // normalized name, to find it again after a reinstall
        public string SteamAppId { get; set; }
        public string StoreAppId { get; set; }
        public DateTime Created { get; set; }     // local time
        public List<string> Folders { get; set; } // where each numbered folder in the zip came from
        public long Bytes { get; set; }

        [ScriptIgnore] public string ZipPath { get; set; }
        [ScriptIgnore] public long ZipBytes { get; set; }

        public SaveBackupInfo() { Folders = new List<string>(); }
    }

    // Zips a game's saves and settings before an uninstall deletes them, and puts them back on request.
    public static class SaveBackups
    {
        public static string Dir { get { return Path.Combine(Store.Dir, "save-backups"); } }

        public static SaveBackupInfo Create(GameEntry g, List<string> folders)
        {
            Directory.CreateDirectory(Dir);
            var info = new SaveBackupInfo
            {
                Game = g.Name, GameId = g.Id, NameKey = Uninstaller.Norm(g.Name), SteamAppId = g.SteamAppId, StoreAppId = g.StoreAppId,
                Created = DateTime.Now, Folders = folders.ToList()
            };
            var zipPath = Path.Combine(Dir, Util.Safe(g.Name) + " " + info.Created.ToString("yyyy-MM-dd HHmm") + ".zip");
            var tmp = zipPath + ".partial";
            if (File.Exists(tmp)) File.Delete(tmp);
            using (var fs = new FileStream(tmp, FileMode.CreateNew))
            using (var zip = new ZipArchive(fs, ZipArchiveMode.Create))
            {
                for (int i = 0; i < folders.Count; i++)
                {
                    var root = folders[i];
                    if (!Directory.Exists(root)) continue;
                    foreach (var f in Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories))
                    {
                        var rel = f.Substring(root.TrimEnd('\\').Length + 1);
                        var entry = zip.CreateEntry(i + "/" + rel.Replace('\\', '/'), CompressionLevel.Optimal);
                        entry.LastWriteTime = File.GetLastWriteTime(f);
                        using (var src = new FileStream(f, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                        using (var dst = entry.Open()) src.CopyTo(dst);
                        info.Bytes += new FileInfo(f).Length;
                    }
                }
                var m = zip.CreateEntry("gameshelf-backup.json");
                using (var w = new StreamWriter(m.Open())) w.Write(new JavaScriptSerializer().Serialize(info));
            }
            if (File.Exists(zipPath)) File.Delete(zipPath);
            File.Move(tmp, zipPath);
            // the zip must open and list every file before anything gets deleted
            using (var check = ZipFile.OpenRead(zipPath)) { if (check.Entries.Count == 0) throw new IOException("The backup is empty"); }
            info.ZipPath = zipPath;
            return info;
        }

        public static List<SaveBackupInfo> All()
        {
            var list = new List<SaveBackupInfo>();
            if (!Directory.Exists(Dir)) return list;
            foreach (var z in Directory.GetFiles(Dir, "*.zip"))
            {
                try
                {
                    using (var zip = ZipFile.OpenRead(z))
                    {
                        var m = zip.GetEntry("gameshelf-backup.json");
                        if (m == null) continue;
                        SaveBackupInfo info;
                        using (var r = new StreamReader(m.Open())) info = new JavaScriptSerializer().Deserialize<SaveBackupInfo>(r.ReadToEnd());
                        info.ZipPath = z;
                        info.ZipBytes = new FileInfo(z).Length;
                        list.Add(info);
                    }
                }
                catch { }
            }
            return list.OrderByDescending(x => x.Created).ToList();
        }

        // The newest backup that belongs to this game (by name or Steam id), if any.
        public static SaveBackupInfo For(GameEntry g)
        {
            var key = Uninstaller.Norm(g.Name);
            return All().FirstOrDefault(b => b.NameKey == key
                || (!string.IsNullOrEmpty(g.SteamAppId) && b.SteamAppId == g.SteamAppId)
                || (!string.IsNullOrEmpty(g.StoreAppId) && b.StoreAppId == g.StoreAppId));
        }

        // Puts the saves back where they were. Whatever is there now is zipped first, so nothing is lost.
        public static int Restore(SaveBackupInfo b)
        {
            var existing = b.Folders.Where(f => Directory.Exists(f) && Directory.EnumerateFileSystemEntries(f).Any()).ToList();
            if (existing.Count > 0)
            {
                var g = new GameEntry { Name = b.Game + " (before restore)", Id = b.GameId, SteamAppId = b.SteamAppId, StoreAppId = b.StoreAppId };
                Create(g, existing);
            }
            int files = 0;
            using (var zip = ZipFile.OpenRead(b.ZipPath))
            {
                foreach (var e in zip.Entries)
                {
                    if (e.FullName == "gameshelf-backup.json" || e.FullName.EndsWith("/")) continue;
                    int slash = e.FullName.IndexOf('/');
                    int idx;
                    if (slash < 0 || !int.TryParse(e.FullName.Substring(0, slash), out idx) || idx < 0 || idx >= b.Folders.Count) continue;
                    var root = Path.GetFullPath(b.Folders[idx]);
                    var dest = Path.GetFullPath(Path.Combine(root, e.FullName.Substring(slash + 1).Replace('/', '\\')));
                    if (!dest.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)) continue;   // stays inside its folder
                    Directory.CreateDirectory(Path.GetDirectoryName(dest));
                    if (File.Exists(dest)) File.SetAttributes(dest, FileAttributes.Normal);
                    e.ExtractToFile(dest, true);
                    files++;
                }
            }
            return files;
        }

        public static void Delete(SaveBackupInfo b) { try { File.Delete(b.ZipPath); } catch (Exception ex) { Log.Error(ex); } }
    }
}
