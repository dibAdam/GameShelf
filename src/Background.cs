using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Win32;

namespace GameShelf
{
    // Turns shortcut settings into readable text.
    public static class Shortcuts
    {
        public const int ModAlt = 1, ModCtrl = 2, ModShift = 4, ModWin = 8, ModNoRepeat = 0x4000;

        static readonly int[] PadBits =
        {
            XInput.Guide, XInput.Back, XInput.Start, XInput.LB, XInput.RB, XInput.LThumb, XInput.RThumb,
            XInput.A, XInput.B, XInput.X, XInput.Y, XInput.Up, XInput.Down, XInput.Left, XInput.Right
        };
        static readonly string[] PadNames =
        {
            "PS button", "Share", "Options", "L1", "R1", "L3", "R3",
            "Cross", "Circle", "Square", "Triangle", "D-pad Up", "D-pad Down", "D-pad Left", "D-pad Right"
        };

        public static int PadMask(int buttons)
        {
            int m = 0;
            foreach (var b in PadBits) m |= buttons & b;
            return m;
        }

        public static string PadText(int mask)
        {
            if (mask == 0) return "Not set";
            var parts = new List<string>();
            for (int i = 0; i < PadBits.Length; i++) if ((mask & PadBits[i]) != 0) parts.Add(PadNames[i]);
            return string.Join(" + ", parts);
        }

        public static string KeyText(int vk, int mods)
        {
            if (vk == 0) return "Not set";
            var parts = new List<string>();
            if ((mods & ModCtrl) != 0) parts.Add("Ctrl");
            if ((mods & ModAlt) != 0) parts.Add("Alt");
            if ((mods & ModShift) != 0) parts.Add("Shift");
            if ((mods & ModWin) != 0) parts.Add("Win");
            parts.Add(KeyName(vk));
            return string.Join(" + ", parts);
        }

        static string KeyName(int vk)
        {
            if (vk >= 0x30 && vk <= 0x39) return ((char)vk).ToString();
            if (vk >= 0x41 && vk <= 0x5A) return ((char)vk).ToString();
            switch (vk)
            {
                case 0x08: return "Backspace";
                case 0x09: return "Tab";
                case 0x0D: return "Enter";
                case 0x13: return "Pause";
                case 0x14: return "Caps Lock";
                case 0x20: return "Space";
                case 0x21: return "Page Up";
                case 0x22: return "Page Down";
                case 0x23: return "End";
                case 0x24: return "Home";
                case 0x25: return "Left";
                case 0x26: return "Up";
                case 0x27: return "Right";
                case 0x28: return "Down";
                case 0x2C: return "Print Screen";
                case 0x2D: return "Insert";
                case 0x2E: return "Delete";
                case 0x91: return "Scroll Lock";
                case 0xC0: return "`";
                case 0xBD: return "-";
                case 0xBB: return "=";
                case 0xDB: return "[";
                case 0xDD: return "]";
                case 0xDC: return "\\";
                case 0xBA: return ";";
                case 0xDE: return "'";
                case 0xBC: return ",";
                case 0xBE: return ".";
                case 0xBF: return "/";
            }
            if (vk >= 0x70 && vk <= 0x87) return "F" + (vk - 0x6F);
            if (vk >= 0x60 && vk <= 0x69) return "Num " + (vk - 0x60);
            return ((Keys)vk).ToString();
        }
    }

    // "Start with Windows" lives in the per-user Run key.
    public static class Startup
    {
        const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
        const string Name = "GameShelf";

        public static void Apply(LibraryData lib)
        {
            try
            {
                using (var k = Registry.CurrentUser.CreateSubKey(RunKey))
                {
                    if (lib.StartupMode == "Open" || lib.StartupMode == "Hidden")
                        k.SetValue(Name, "\"" + Program.ExePath + "\" --startup");
                    else if (k.GetValue(Name) != null)
                        k.DeleteValue(Name, false);
                }
            }
            catch (Exception ex) { Log.Error(ex); }
        }
    }

    // The background helper: a tray icon plus the shortcut listeners. No WPF, so it stays under 40 MB.
    public static class Agent
    {
        const string MutexName = "GameShelf.Agent.v1";
        const string QuitName = "GameShelf.Agent.Quit.v1";

        public static string StatusFile { get { return Path.Combine(Store.Dir, "shortcut-status.txt"); } }

        public static bool IsRunning
        {
            get
            {
                Mutex m;
                if (Mutex.TryOpenExisting(MutexName, out m)) { m.Dispose(); return true; }
                return false;
            }
        }

        public static void Launch()
        {
            if (IsRunning) return;
            try
            {
                var psi = new ProcessStartInfo(Program.ExePath, "--background");
                psi.UseShellExecute = false;
                using (Process.Start(psi)) { }
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        public static void Stop()
        {
            try
            {
                EventWaitHandle ev;
                if (EventWaitHandle.TryOpenExisting(QuitName, out ev)) { ev.Set(); ev.Dispose(); }
            }
            catch (Exception ex) { Log.Error(ex); }
            for (int i = 0; i < 40 && IsRunning; i++) Thread.Sleep(50);
        }

        public static void Restart() { Stop(); Launch(); }

        public static int Run()
        {
            bool created;
            using (var mutex = new Mutex(true, MutexName, out created))
            {
                if (!created) return 0;
                using (var quit = new EventWaitHandle(false, EventResetMode.AutoReset, QuitName))
                {
                    Application.EnableVisualStyles();
                    using (var host = new AgentHost(quit)) Application.Run(host);
                }
            }
            return 0;
        }

        // Finds GameShelf's main window (not this helper and not the game watcher).
        public static IntPtr FindUiWindow()
        {
            int me = Process.GetCurrentProcess().Id;
            foreach (var p in Process.GetProcessesByName("GameShelf"))
            {
                try
                {
                    if (p.Id != me && p.MainWindowHandle != IntPtr.Zero && p.MainWindowTitle == "GameShelf")
                        return p.MainWindowHandle;
                }
                catch { }
                finally { p.Dispose(); }
            }
            return IntPtr.Zero;
        }
    }

    class HotkeyWindow : NativeWindow
    {
        public event Action Pressed;

        public HotkeyWindow()
        {
            var cp = new CreateParams();
            cp.Parent = new IntPtr(-3); // message-only window
            CreateHandle(cp);
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == 0x0312 && Pressed != null) Pressed();
            base.WndProc(ref m);
        }
    }

    class AgentHost : ApplicationContext
    {
        readonly EventWaitHandle quit;
        readonly NotifyIcon tray;
        readonly HotkeyWindow hotkeys;
        readonly System.Windows.Forms.Timer timer;
        readonly int padMask;
        int padIndex = -1;
        DateTime nextPadScan = DateTime.MinValue, lastTrigger = DateTime.MinValue, waitForUiUntil = DateTime.MinValue;
        bool wasHeld = true; // ignore buttons already held when the helper starts

        // DS4Windows watchdog: if it shuts itself down after an error, start it again.
        DateTime nextDs4Check = DateTime.Now.AddSeconds(20), lastLogSeen = DateTime.MinValue, lastDs4Restart = DateTime.MinValue;
        int ds4Restarts;
        volatile bool ds4Checking, ds4GaveUp;
        bool ds4WarningShown;

        public AgentHost(EventWaitHandle quit)
        {
            this.quit = quit;
            var lib = Store.Load();
            padMask = lib.PadShortcut;

            tray = new NotifyIcon();
            try { tray.Icon = Icon.ExtractAssociatedIcon(Program.ExePath); } catch { tray.Icon = SystemIcons.Application; }
            var hint = new List<string>();
            if (lib.PadShortcut != 0) hint.Add(Shortcuts.PadText(lib.PadShortcut));
            if (lib.KeyShortcut != 0) hint.Add(Shortcuts.KeyText(lib.KeyShortcut, lib.KeyMods));
            var text = "GameShelf" + (hint.Count > 0 ? " — " + string.Join(" or ", hint) : "");
            tray.Text = text.Length > 63 ? text.Substring(0, 63) : text;
            var menu = new ContextMenuStrip();
            var open = menu.Items.Add("Open GameShelf", null, (s, e) => ShowUi());
            open.Font = new Font(open.Font, FontStyle.Bold);
            menu.Items.Add("Quit GameShelf", null, (s, e) => ExitThread());
            tray.ContextMenuStrip = menu;
            tray.MouseClick += (s, e) => { if (e.Button == MouseButtons.Left) ShowUi(); };
            tray.Visible = true;

            hotkeys = new HotkeyWindow();
            hotkeys.Pressed += ShowUi;
            string status = "none";
            if (lib.KeyShortcut != 0)
            {
                bool ok = Win32.RegisterHotKey(hotkeys.Handle, 1, (uint)(lib.KeyMods | Shortcuts.ModNoRepeat), (uint)lib.KeyShortcut);
                status = ok ? "ok" : "taken";
            }
            try { File.WriteAllText(Agent.StatusFile, status); } catch { }

            timer = new System.Windows.Forms.Timer();
            timer.Interval = 40;
            timer.Tick += (s, e) => Tick();
            timer.Start();

            // Make sure DS4Windows is up (this is what runs at Windows startup).
            Task.Run(() => { try { if (Ds4.Installed) Ds4.EnsureRunning(); } catch (Exception ex) { Log.Error(ex); } });
        }

        void Tick()
        {
            if (quit.WaitOne(0)) { ExitThread(); return; }

            if (waitForUiUntil > DateTime.Now)
            {
                var h = Agent.FindUiWindow();
                if (h != IntPtr.Zero) { waitForUiUntil = DateTime.MinValue; Win32.ForceForeground(h); }
            }

            CheckDs4();

            if (padMask == 0) return;
            var st = new XInput.STATE();
            bool ok = false;
            if (padIndex >= 0)
            {
                ok = XInput.TryGet((uint)padIndex, out st);
                if (!ok) padIndex = -1;
            }
            if (padIndex < 0)
            {
                if (DateTime.Now < nextPadScan) return;
                nextPadScan = DateTime.Now.AddSeconds(2);
                for (uint i = 0; i < 4 && !ok; i++)
                    if (XInput.TryGet(i, out st)) { padIndex = (int)i; ok = true; }
                if (!ok) return;
                wasHeld = true;
            }
            bool held = (st.Gamepad.wButtons & padMask) == padMask;
            if (held && !wasHeld) ShowUi();
            wasHeld = held;
        }

        // Every 5 s, only when DS4Windows' log changed: if it stopped itself after an error
        // (for example "ViGEm Device Plugin Failed" after a Bluetooth reconnect), press Start for it.
        // Up to 3 tries, 30 s apart; the count resets once a controller plugs in fine again.
        void CheckDs4()
        {
            if (ds4GaveUp && !ds4WarningShown)
            {
                ds4WarningShown = true;
                tray.ShowBalloonTip(10000, "Controller not working",
                    "DS4Windows keeps failing to set up the controller. Restart the PC (use Update and restart if offered).", ToolTipIcon.Warning);
            }
            if (ds4Checking || DateTime.Now < nextDs4Check) return;
            nextDs4Check = DateTime.Now.AddSeconds(5);
            var stamp = Ds4.LogWriteTime;
            if (stamp == lastLogSeen) return; // nothing new in DS4Windows' log: no work
            lastLogSeen = stamp;
            ds4Checking = true;
            Task.Run(() =>
            {
                try
                {
                    if (!Ds4.Running) return;
                    bool stopped; DateTime goodPlug;
                    Ds4.ReadHealth(out stopped, out goodPlug);
                    if (goodPlug > lastDs4Restart || (!stopped && (DateTime.Now - lastDs4Restart).TotalMinutes > 2))
                    {
                        ds4Restarts = 0;
                        if (goodPlug > lastDs4Restart) { ds4GaveUp = false; ds4WarningShown = false; }
                    }
                    if (!stopped || ds4GaveUp) return;
                    if ((DateTime.Now - lastDs4Restart).TotalSeconds < 30) { lastLogSeen = DateTime.MinValue; return; } // look again in 5 s
                    if (ds4Restarts >= 3) { ds4GaveUp = true; return; }
                    ds4Restarts++;
                    lastDs4Restart = DateTime.Now;
                    Ds4.StartService();
                }
                catch (Exception ex) { Log.Error(ex); }
                finally { ds4Checking = false; }
            });
        }

        void ShowUi()
        {
            if ((DateTime.Now - lastTrigger).TotalMilliseconds < 700) return;
            lastTrigger = DateTime.Now;
            var h = Agent.FindUiWindow();
            if (h != IntPtr.Zero) { Win32.ForceForeground(h); return; }
            try
            {
                var psi = new ProcessStartInfo(Program.ExePath);
                psi.UseShellExecute = false;
                using (Process.Start(psi)) { }
                waitForUiUntil = DateTime.Now.AddSeconds(15);
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        protected override void ExitThreadCore()
        {
            timer.Stop();
            try { Win32.UnregisterHotKey(hotkeys.Handle, 1); } catch { }
            tray.Visible = false;
            base.ExitThreadCore();
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                timer.Dispose();
                tray.Dispose();
                hotkeys.DestroyHandle();
            }
            base.Dispose(disposing);
        }
    }
}
