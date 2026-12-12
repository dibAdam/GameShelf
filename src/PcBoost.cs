using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Management;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;
using Microsoft.Win32;

namespace GameShelf
{
    // Every change GameShelf makes to Windows is written down here, so it can be undone exactly
    // (by turning the setting off, or by going back to an older GameShelf version).
    public class SystemChanges
    {
        public List<string> GpuPrefsAdded { get; set; }      // exe paths we set to "High performance"
        public string PowerModeBefore { get; set; }         // the power mode to go back to after playing
        public bool PowerBoostActive { get; set; }

        public SystemChanges() { GpuPrefsAdded = new List<string>(); }

        static string FilePath { get { return Path.Combine(Store.Dir, "system-changes.json"); } }
        static readonly object gate = new object();

        public static SystemChanges Load()
        {
            lock (gate)
            {
                try { if (File.Exists(FilePath)) return new JavaScriptSerializer().Deserialize<SystemChanges>(File.ReadAllText(FilePath)) ?? new SystemChanges(); }
                catch { }
                return new SystemChanges();
            }
        }

        public void Save()
        {
            lock (gate)
            {
                try { File.WriteAllText(FilePath, new JavaScriptSerializer().Serialize(this)); } catch (Exception ex) { Log.Error(ex); }
            }
        }
    }

    public static class PcBoost
    {
        const string GpuKey = @"Software\Microsoft\DirectX\UserGpuPreferences";

        // ------------------------------------------------------------ graphics card

        static string gpuName;
        // The strongest graphics card's name, e.g. "NVIDIA GeForce RTX 4060 Laptop GPU" (null if there's only one card).
        public static string DedicatedGpu
        {
            get
            {
                if (gpuName != null) return gpuName.Length == 0 ? null : gpuName;
                gpuName = "";
                try
                {
                    var names = new List<string>();
                    using (var s = new ManagementObjectSearcher("SELECT Name FROM Win32_VideoController"))
                        foreach (ManagementObject o in s.Get()) { var n = o["Name"] as string; if (!string.IsNullOrEmpty(n)) names.Add(n.Trim()); o.Dispose(); }
                    if (names.Count >= 2)
                        gpuName = names.FirstOrDefault(n => Regex.IsMatch(n, "NVIDIA|GeForce|RTX|GTX|Radeon RX|Arc A", RegexOptions.IgnoreCase)) ?? "";
                }
                catch { }
                return gpuName.Length == 0 ? null : gpuName;
            }
        }

        public static string ShortGpu
        {
            get
            {
                var n = DedicatedGpu;
                if (n == null) return "your graphics card";
                var m = Regex.Match(n, @"(RTX|GTX|RX|Arc)\s*A?\d{3,4}\s*(Ti|Super|XT)?", RegexOptions.IgnoreCase);
                return m.Success ? m.Value.Trim() : n;
            }
        }

        static readonly Regex NotAGame = new Regex(@"^(unins\d*|uninstall.*|setup.*|vc_?redist.*|dxsetup|dxwebsetup|ue4prereq.*|ueprereq.*|crash.*|.*crashreport.*|.*crashhandler.*|.*reporter|easyanticheat_(eos_)?setup|unitycrashhandler(32|64)|dotnet.*|vcredist.*|oalinst|physx.*|7z.*|quicksfv|notepad.*|.*_install(er)?|crs-.*|.*uploader|.*artbook.*|.*soundtrack.*|.*adventure guide.*|ndp\d.*|language ?selector|.*launcher_with_cracktro)$", RegexOptions.IgnoreCase);

        // The game's programs (its .exe files), a few folders deep, without installers and crash reporters.
        public static List<string> GameExes(GameEntry g)
        {
            var list = new List<string>();
            if (!string.IsNullOrEmpty(g.LaunchTarget) && g.LaunchTarget.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && g.Source != "Riot" && File.Exists(g.LaunchTarget))
                list.Add(Path.GetFullPath(g.LaunchTarget));
            var dir = g.InstallDir;
            if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir)) return list;
            var stack = new Stack<KeyValuePair<string, int>>();
            stack.Push(new KeyValuePair<string, int>(dir, 0));
            int seen = 0;
            while (stack.Count > 0 && seen < 3000 && list.Count < 24)
            {
                var cur = stack.Pop();
                try
                {
                    foreach (var f in Directory.GetFiles(cur.Key, "*.exe"))
                    {
                        seen++;
                        if (!NotAGame.IsMatch(Path.GetFileNameWithoutExtension(f)) && !list.Contains(f, StringComparer.OrdinalIgnoreCase)) list.Add(f);
                    }
                    if (cur.Value < 5)
                        foreach (var d in Directory.GetDirectories(cur.Key))
                        {
                            var n = Path.GetFileName(d);
                            if (Regex.IsMatch(n, @"^(redist|_commonredist|commonredist|directx|vcredist|support|__installer|installers?|_redist|prereq.*|easyanticheat|battleye|docs?|manual|movies?|videos?|music|soundtrack|shadercache|logs?)$", RegexOptions.IgnoreCase)) continue;
                            stack.Push(new KeyValuePair<string, int>(d, cur.Value + 1));
                        }
                }
                catch { }
            }
            return list;
        }

        // Sets every game to run on the dedicated graphics card. Leaves alone anything the user already chose
        // in Windows' Graphics settings. Returns how many programs were newly set.
        public static int ApplyGpu(IEnumerable<GameEntry> games)
        {
            if (DedicatedGpu == null) return 0;
            int added = 0;
            var ch = SystemChanges.Load();
            try
            {
                using (var k = Registry.CurrentUser.CreateSubKey(GpuKey))
                {
                    foreach (var g in games)
                        foreach (var exe in GameExes(g))
                        {
                            if (k.GetValue(exe) != null) continue;   // already set (by the user or by us)
                            k.SetValue(exe, "GpuPreference=2;", RegistryValueKind.String);
                            if (!ch.GpuPrefsAdded.Contains(exe, StringComparer.OrdinalIgnoreCase)) ch.GpuPrefsAdded.Add(exe);
                            added++;
                        }
                }
            }
            catch (Exception ex) { Log.Error(ex); }
            if (added > 0) ch.Save();
            return added;
        }

        // Puts back exactly what ApplyGpu changed (only entries that still say what we wrote).
        public static int UndoGpu()
        {
            var ch = SystemChanges.Load();
            int removed = 0;
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(GpuKey, true))
                {
                    if (k != null)
                        foreach (var exe in ch.GpuPrefsAdded)
                        {
                            var v = k.GetValue(exe) as string;
                            if (v == "GpuPreference=2;") { k.DeleteValue(exe, false); removed++; }
                        }
                }
            }
            catch (Exception ex) { Log.Error(ex); }
            ch.GpuPrefsAdded.Clear();
            ch.Save();
            return removed;
        }

        public static bool IsOnGpu(GameEntry g)
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(GpuKey))
                {
                    if (k == null) return false;
                    return GameExes(g).Any(e => (k.GetValue(e) as string ?? "").Contains("GpuPreference=2"));
                }
            }
            catch { return false; }
        }

        // ------------------------------------------------------------ power mode (Windows 11 "Power mode")

        [DllImport("powrprof.dll")] static extern uint PowerGetEffectiveOverlayScheme(out Guid scheme);
        [DllImport("powrprof.dll")] static extern uint PowerSetActiveOverlayScheme(Guid scheme);

        static readonly Guid BestPerformance = new Guid("ded574b5-45a0-4f42-8737-46345c09c238");

        public static bool PluggedIn
        {
            get { return System.Windows.Forms.SystemInformation.PowerStatus.PowerLineStatus != System.Windows.Forms.PowerLineStatus.Offline; }
        }

        public static bool HasBattery
        {
            get { return System.Windows.Forms.SystemInformation.PowerStatus.BatteryChargeStatus != System.Windows.Forms.BatteryChargeStatus.NoSystemBattery; }
        }

        // Switches to "Best performance" for the game (only when plugged in). Returns true if it changed anything.
        public static bool BeginGame()
        {
            try
            {
                if (!PluggedIn) return false;
                Guid cur;
                if (PowerGetEffectiveOverlayScheme(out cur) != 0) return false;
                if (cur == BestPerformance) return false;
                var ch = SystemChanges.Load();
                if (!ch.PowerBoostActive) ch.PowerModeBefore = cur.ToString();
                if (PowerSetActiveOverlayScheme(BestPerformance) != 0) return false;
                ch.PowerBoostActive = true;
                ch.Save();
                return true;
            }
            catch (Exception ex) { Log.Error(ex); return false; }
        }

        // Puts the power mode back the way it was before the game.
        public static void EndGame()
        {
            try
            {
                var ch = SystemChanges.Load();
                if (!ch.PowerBoostActive) return;
                Guid before;
                if (!Guid.TryParse(ch.PowerModeBefore ?? "", out before)) before = Guid.Empty;   // Empty = Balanced
                Guid cur;
                // only put it back if it's still the mode we set (the user may have changed it while playing)
                if (PowerGetEffectiveOverlayScheme(out cur) == 0 && cur == BestPerformance) PowerSetActiveOverlayScheme(before);
                ch.PowerBoostActive = false;
                ch.PowerModeBefore = null;
                ch.Save();
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        public static string PowerModeName
        {
            get
            {
                try
                {
                    Guid cur;
                    if (PowerGetEffectiveOverlayScheme(out cur) != 0) return null;
                    if (cur == BestPerformance) return "Best performance";
                    if (cur == new Guid("961cc777-2547-4f9d-8174-7d86181b8a7a")) return "Best power efficiency";
                    return "Balanced";
                }
                catch { return null; }
            }
        }

        // Is a GameShelf watcher (the small process that waits for a game to close) running?
        public static bool WatcherRunning()
        {
            try
            {
                using (var s = new ManagementObjectSearcher("SELECT CommandLine FROM Win32_Process WHERE Name LIKE 'GameShelf%'"))
                    foreach (ManagementObject o in s.Get())
                    {
                        var cl = o["CommandLine"] as string;
                        o.Dispose();
                        if (cl != null && cl.Contains("--watch")) return true;
                    }
            }
            catch { }
            return false;
        }

        // Everything at once: used by --undo-system-changes and when going back to an older version.
        public static string UndoAll()
        {
            EndGame();
            int n = UndoGpu();
            return "power mode restored, " + n + " graphics settings removed";
        }
    }
}
