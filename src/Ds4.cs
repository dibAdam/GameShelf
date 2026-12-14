using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;

namespace GameShelf
{
    public class Ds4Status
    {
        public bool Installed, Running, Connected, Wireless;
        public string Profile;
    }

    // Talks to DS4Windows: keeps it running and switches between Xbox mode (Default profile)
    // and PS4 mode (PS4Mode profile, which outputs a virtual wired DualShock 4).
    public static class Ds4
    {
        public static string Exe
        {
            get
            {
                var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
                var p = Path.Combine(local, @"Programs\DS4Windows\DS4Windows.exe");
                if (File.Exists(p)) return p;
                var alt = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), @"Downloads\win-x64\DS4Windows.exe");
                return File.Exists(alt) ? alt : null;
            }
        }

        public static bool Installed { get { return Exe != null; } }

        static string Dir { get { return Path.GetDirectoryName(Exe); } }

        public static bool Running
        {
            get
            {
                var ps = Process.GetProcessesByName("DS4Windows");
                bool r = ps.Length > 0;
                foreach (var p in ps) p.Dispose();
                return r;
            }
        }

        public static void EnsureProfile()
        {
            if (!Installed) return;
            var prof = Path.Combine(Dir, @"Profiles\PS4Mode.xml");
            if (File.Exists(prof)) return;
            var src = Path.Combine(Dir, @"Profiles\Default.xml");
            if (!File.Exists(src)) return;
            var text = File.ReadAllText(src);
            text = Regex.Replace(text, "<OutputContDevice>[^<]*</OutputContDevice>", "<OutputContDevice>DS4</OutputContDevice>");
            File.WriteAllText(prof, text);
        }

        public static bool EnsureRunning()
        {
            if (!Installed) return false;
            if (Running) return true;
            try
            {
                var psi = new ProcessStartInfo(Exe);
                psi.WorkingDirectory = Dir;
                psi.UseShellExecute = true;
                Process.Start(psi);
            }
            catch { return false; }
            for (int i = 0; i < 40 && !Running; i++) Thread.Sleep(250);
            Thread.Sleep(5000); // give it time to find the controller
            return Running;
        }

        public static void SetMode(bool ps4)
        {
            if (!Installed || !EnsureRunning()) return;
            try
            {
                var psi = new ProcessStartInfo(Exe, "-command LoadTempProfile.1." + (ps4 ? "PS4Mode" : "Default"));
                psi.WorkingDirectory = Dir;
                psi.UseShellExecute = false;
                psi.CreateNoWindow = true;
                using (var p = Process.Start(psi)) { if (p != null) p.WaitForExit(8000); }
            }
            catch (Exception ex) { Log.Error(ex); }
            Thread.Sleep(1200); // let Windows register the new virtual controller
        }

        // Starts DS4Windows' controller service again (same as pressing Start in its window).
        public static void StartService()
        {
            if (!Installed || !Running) return;
            try
            {
                var psi = new ProcessStartInfo(Exe, "-command Start");
                psi.WorkingDirectory = Dir;
                psi.UseShellExecute = false;
                psi.CreateNoWindow = true;
                using (var p = Process.Start(psi)) { if (p != null) p.WaitForExit(8000); }
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        static string LogPath { get { return Path.Combine(Dir, @"Logs\ds4windows_log.txt"); } }

        public static DateTime LogWriteTime
        {
            get { try { return Installed ? File.GetLastWriteTime(LogPath) : DateTime.MinValue; } catch { return DateTime.MinValue; } }
        }

        // Reads DS4Windows' log: did it stop itself right after an error (a failed virtual controller,
        // not the user pressing Stop), and when did a virtual controller last plug in fine.
        public static void ReadHealth(out bool stoppedAfterError, out DateTime lastGoodPlug)
        {
            stoppedAfterError = false;
            lastGoodPlug = DateTime.MinValue;
            if (!Installed) return;
            string text;
            try
            {
                using (var fs = new FileStream(LogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                {
                    fs.Seek(Math.Max(0, fs.Length - 32768), SeekOrigin.Begin);
                    using (var sr = new StreamReader(fs)) text = sr.ReadToEnd();
                }
            }
            catch { return; }
            DateTime lastFailure = DateTime.MinValue;
            foreach (var line in text.Split('\n'))
            {
                DateTime t;
                if (line.Length < 19 || !DateTime.TryParse(line.Substring(0, 19), out t)) continue;
                if (line.Contains("|Starting...")) stoppedAfterError = false;
                else if (line.Contains("Plugin Failed") || line.Contains("|ERROR|")) lastFailure = t;
                else if (line.Contains("Stopped DS4Windows")) stoppedAfterError = (t - lastFailure).TotalSeconds < 15;
                else if (line.Contains("Associated input controller")) lastGoodPlug = t;
            }
        }

        static readonly Regex ProfileRx = new Regex("using Profile \"([^\"]*)\"");

        public static Ds4Status ReadStatus()
        {
            var s = new Ds4Status();
            try
            {
                s.Installed = Installed;
                if (!s.Installed) return s;
                s.Running = Running;
                var log = Path.Combine(Dir, @"Logs\ds4windows_log.txt");
                if (!File.Exists(log)) return s;
                string text;
                using (var fs = new FileStream(log, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                {
                    fs.Seek(Math.Max(0, fs.Length - 65536), SeekOrigin.Begin);
                    using (var sr = new StreamReader(fs)) text = sr.ReadToEnd();
                }
                foreach (var line in text.Split('\n'))
                {
                    if (line.Contains("Found Controller:")) { s.Connected = true; s.Wireless = line.Contains("(BT)"); }
                    else if (line.Contains("removed or lost connection") || line.Contains("Stopped DS4Windows") || line.Contains("|Starting...")) { s.Connected = false; if (line.Contains("Starting")) s.Profile = null; }
                    var m = ProfileRx.Match(line);
                    if (m.Success) s.Profile = m.Groups[1].Value;
                }
                if (!s.Running) s.Connected = false;
            }
            catch { }
            return s;
        }
    }

    public static class Runner
    {
        // Process names that belong to a game, so we can tell when it is running and when it closes.
        public static List<string> WatchNames(GameEntry g)
        {
            var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var t = g.LaunchTarget ?? "";
            if (t.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && g.Source != "Riot")
                names.Add(Path.GetFileNameWithoutExtension(t));
            if (!string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir))
                foreach (var n in Scanner.ExeNames(g.InstallDir)) names.Add(n);
            names.Remove("DS4Windows");
            names.Remove("GameShelf");
            names.Remove("explorer");
            return names.ToList();
        }

        public static bool AnyRunning(List<string> names)
        {
            foreach (var n in names)
            {
                var ps = Process.GetProcessesByName(n);
                bool any = ps.Length > 0;
                foreach (var p in ps) p.Dispose();
                if (any) return true;
            }
            return false;
        }

        public static void Start(GameEntry g)
        {
            var psi = new ProcessStartInfo(g.LaunchTarget);
            psi.UseShellExecute = true;
            if (!string.IsNullOrEmpty(g.LaunchArgs)) psi.Arguments = g.LaunchArgs;
            if (g.LaunchTarget.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                psi.WorkingDirectory = Path.GetDirectoryName(g.LaunchTarget);
            Process.Start(psi);
        }
    }

    static class XInput
    {
        [StructLayout(LayoutKind.Sequential)]
        public struct GAMEPAD
        {
            public ushort wButtons;
            public byte bLeftTrigger;
            public byte bRightTrigger;
            public short sThumbLX;
            public short sThumbLY;
            public short sThumbRX;
            public short sThumbRY;
        }

        [StructLayout(LayoutKind.Sequential)]
        public struct STATE
        {
            public uint dwPacketNumber;
            public GAMEPAD Gamepad;
        }

        public const ushort Up = 0x1, Down = 0x2, Left = 0x4, Right = 0x8, Start = 0x10, Back = 0x20,
                            LThumb = 0x40, RThumb = 0x80, LB = 0x100, RB = 0x200, Guide = 0x400,
                            A = 0x1000, B = 0x2000, X = 0x4000, Y = 0x8000;

        // Undocumented XInputGetStateEx (ordinal 100) also reports the Guide / PS button.
        [DllImport("xinput1_4.dll", EntryPoint = "#100")]
        static extern uint GetStateEx(uint index, out STATE state);
        static bool noEx;

        [DllImport("xinput1_4.dll", EntryPoint = "XInputGetState")]
        static extern uint GetState14(uint index, out STATE state);

        [DllImport("xinput9_1_0.dll", EntryPoint = "XInputGetState")]
        static extern uint GetState91(uint index, out STATE state);

        static bool use91;

        public static bool TryGet(uint index, out STATE state)
        {
            state = new STATE();
            if (!noEx)
            {
                try { return GetStateEx(index, out state) == 0; }
                catch (DllNotFoundException) { noEx = true; }
                catch (EntryPointNotFoundException) { noEx = true; }
            }
            if (!use91)
            {
                try { return GetState14(index, out state) == 0; }
                catch (DllNotFoundException) { use91 = true; }
                catch (EntryPointNotFoundException) { use91 = true; }
            }
            try { return GetState91(index, out state) == 0; }
            catch { return false; }
        }
    }

    static class Win32
    {
        [DllImport("user32.dll")]
        public static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        public static extern bool ShowWindow(IntPtr hWnd, int cmd);

        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
        [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
        [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
        [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint mods, uint vk);
        [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        // Brings a window to the front even when another app (like a game) has focus.
        public static void ForceForeground(IntPtr h)
        {
            if (h == IntPtr.Zero) return;
            ShowWindow(h, IsIconic(h) ? 9 : 5);
            var fg = GetForegroundWindow();
            if (fg == h) return;
            uint pid;
            uint fgThread = fg == IntPtr.Zero ? 0 : GetWindowThreadProcessId(fg, out pid);
            uint me = GetCurrentThreadId();
            bool attached = fgThread != 0 && fgThread != me && AttachThreadInput(me, fgThread, true);
            BringWindowToTop(h);
            SetForegroundWindow(h);
            if (attached) AttachThreadInput(me, fgThread, false);
            if (GetForegroundWindow() != h)
            {
                keybd_event(0x12, 0, 0, UIntPtr.Zero);  // a tap of Alt lets this process take the foreground
                keybd_event(0x12, 0, 2, UIntPtr.Zero);
                SetForegroundWindow(h);
            }
        }
    }
}
