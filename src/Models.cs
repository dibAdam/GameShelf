using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;

namespace GameShelf
{
    public class GameEntry
    {
        public string Id { get; set; }
        public string Name { get; set; }
        public string Source { get; set; }          // Steam, Epic, Riot, PC, Manual
        public string LaunchTarget { get; set; }    // exe path or URI
        public string LaunchArgs { get; set; }
        public string InstallDir { get; set; }
        public string SteamAppId { get; set; }
        public string ControllerMode { get; set; }  // "Xbox" or "PS4"
        public string CoverPath { get; set; }
        public string HeroPath { get; set; }
        public string LogoPath { get; set; }
        public string HeaderPath { get; set; }
        public bool CustomCover { get; set; }
        public bool CustomHero { get; set; }
        public bool CustomExe { get; set; }
        public bool CustomName { get; set; }
        public bool Hidden { get; set; }
        public bool ArtworkTried { get; set; }
        public DateTime? LastPlayed { get; set; }
        public long PlayMinutes { get; set; }
        public DateTime Added { get; set; }

        // Store info (from the Steam store page when the game is found there)
        public string StoreAppId { get; set; }
        public string Description { get; set; }
        public string Developers { get; set; }
        public string Publishers { get; set; }
        public string ReleaseDate { get; set; }
        public List<string> Genres { get; set; }
        public List<string> Features { get; set; }
        public int Metacritic { get; set; }
        public string ControllerSupport { get; set; }
        public List<string> Screenshots { get; set; }
        public bool InfoTried { get; set; }

        // Local info
        public long SizeBytes { get; set; }
        public DateTime? SizeChecked { get; set; }
        public List<PlaySession> Sessions { get; set; }
        public string TrailerUrl { get; set; }
        public bool TrailerTried { get; set; }
        public string AccentColor { get; set; }     // "#rrggbb" picked from the cover, for the controller light bar

        public GameEntry()
        {
            Genres = new List<string>();
            Features = new List<string>();
            Screenshots = new List<string>();
            Sessions = new List<PlaySession>();
        }

        [ScriptIgnore]
        public bool IsPs4 { get { return ControllerMode == "PS4"; } }
    }

    public class PlaySession
    {
        public DateTime Start { get; set; }   // UTC
        public int Minutes { get; set; }
    }

    public class LibraryData
    {
        public List<GameEntry> Games { get; set; }
        public List<string> ScanFolders { get; set; }
        public bool FetchArtwork { get; set; }
        public bool FoldersInitialized { get; set; }

        // Settings
        public string StartupMode { get; set; }     // "Off", "Open" (open GameShelf), "Hidden" (background only)
        public bool RunInBackground { get; set; }   // keep the small helper running so shortcuts work
        public int PadShortcut { get; set; }        // XInput button mask, 0 = not set
        public int KeyShortcut { get; set; }        // virtual-key code, 0 = not set
        public int KeyMods { get; set; }            // 1 Alt, 2 Ctrl, 4 Shift, 8 Win
        public bool SoundsOff { get; set; }
        public bool MusicOff { get; set; }
        public int SoundVolume { get; set; }        // 20, 40, 60, 80 or 100 (%)

        // Version 2
        public bool GpuBoost { get; set; }          // games run on the dedicated graphics card
        public bool PowerBoost { get; set; }        // "Best performance" power mode while a game runs (plugged in)
        public bool LightbarMatch { get; set; }     // controller light bar takes the selected game's colour
        public bool Rumble { get; set; }            // small controller rumble on select
        public bool Trailers { get; set; }          // trailers play behind the home screen
        public bool TrailerSound { get; set; }
        public bool AutoDetect { get; set; }        // new games show up by themselves
        public bool BackupSaves { get; set; }       // saves are zipped before an uninstall deletes them
        public string Filter { get; set; }          // home screen filter: All, Recent, Most, Biggest, Unplayed, genre:<name>

        public LibraryData()
        {
            Games = new List<GameEntry>();
            ScanFolders = new List<string>();
            FetchArtwork = true;
            StartupMode = "Off";
            SoundVolume = 60;
            GpuBoost = true; PowerBoost = true; LightbarMatch = true; Rumble = true;
            Trailers = true; AutoDetect = true; BackupSaves = true; Filter = "All";
        }
    }

    public static class Store
    {
        public static readonly string Dir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameShelf");

        public static string ArtDir { get { return Path.Combine(Dir, "art"); } }
        static string FilePath { get { return Path.Combine(Dir, "library.json"); } }

        static JavaScriptSerializer Serializer()
        {
            var js = new JavaScriptSerializer();
            js.MaxJsonLength = int.MaxValue;
            return js;
        }

        public static LibraryData Load()
        {
            try
            {
                if (File.Exists(FilePath))
                {
                    var d = Serializer().Deserialize<LibraryData>(File.ReadAllText(FilePath, Encoding.UTF8));
                    if (d != null)
                    {
                        if (d.Games == null) d.Games = new List<GameEntry>();
                        if (d.ScanFolders == null) d.ScanFolders = new List<string>();
                        d.Games.RemoveAll(g => g == null || string.IsNullOrEmpty(g.Id));
                        foreach (var g in d.Games)
                        {
                            if (g.ControllerMode != "PS4") g.ControllerMode = "Xbox";
                            if (g.Genres == null) g.Genres = new List<string>();
                            if (g.Features == null) g.Features = new List<string>();
                            if (g.Screenshots == null) g.Screenshots = new List<string>();
                            if (g.Sessions == null) g.Sessions = new List<PlaySession>();
                        }
                        if (d.StartupMode != "Open" && d.StartupMode != "Hidden") d.StartupMode = "Off";
                        return d;
                    }
                }
            }
            catch (Exception ex)
            {
                Log.Error(ex);
                try { File.Copy(FilePath, FilePath + ".broken", true); } catch { }
            }
            return new LibraryData();
        }

        public static void Save(LibraryData d)
        {
            try
            {
                Directory.CreateDirectory(Dir);
                var tmp = FilePath + ".tmp";
                File.WriteAllText(tmp, Serializer().Serialize(d), Encoding.UTF8);
                try
                {
                    if (File.Exists(FilePath)) File.Replace(tmp, FilePath, null);
                    else File.Move(tmp, FilePath);
                }
                catch
                {
                    File.Copy(tmp, FilePath, true);
                    File.Delete(tmp);
                }
            }
            catch (Exception ex) { Log.Error(ex); }
        }
    }

    public static class Log
    {
        public static void Error(Exception ex)
        {
            try
            {
                Directory.CreateDirectory(Store.Dir);
                File.AppendAllText(Path.Combine(Store.Dir, "error.log"),
                    DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + "  " + ex + Environment.NewLine + Environment.NewLine);
            }
            catch { }
        }
    }

    public static class Util
    {
        public static bool Exists(string p)
        {
            try { return !string.IsNullOrEmpty(p) && File.Exists(p); } catch { return false; }
        }

        public static string Safe(string s)
        {
            return Regex.Replace(s ?? "x", "[^A-Za-z0-9]+", "_");
        }

        public static uint Hash(string s)
        {
            uint h = 2166136261;
            foreach (var ch in s ?? "") { h ^= ch; h *= 16777619; }
            return h;
        }
    }
}
