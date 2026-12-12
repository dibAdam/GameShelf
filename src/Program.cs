using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Windows;

namespace GameShelf
{
    public static class Program
    {
        static Mutex mutex;

        [STAThread]
        public static int Main(string[] args)
        {
            try { Directory.CreateDirectory(Store.Dir); Directory.CreateDirectory(Store.ArtDir); } catch { }
            AppDomain.CurrentDomain.UnhandledException += (s, e) => { var ex = e.ExceptionObject as Exception; if (ex != null) Log.Error(ex); };

            if (args.Contains("--scan-only")) return ScanOnly();
            if (args.Contains("--fetch-info")) return FetchInfoCli();
            if (args.Contains("--ds4-test")) return Ds4Test(args);
            if (args.Contains("--boost-test"))
            {
                var lib = Store.Load(); var sb = new StringBuilder();
                sb.AppendLine("gpu=" + PcBoost.DedicatedGpu + " power=" + PcBoost.PowerModeName + " plugged=" + PcBoost.PluggedIn + " battery=" + PcBoost.HasBattery);
                foreach (var g in lib.Games) sb.AppendLine("  " + g.Name + ": " + string.Join(" | ", PcBoost.GameExes(g).Select(Path.GetFileName)));
                sb.AppendLine("applied=" + PcBoost.ApplyGpu(lib.Games) + " onGpu=" + lib.Games.Count(PcBoost.IsOnGpu) + "/" + lib.Games.Count);
                sb.AppendLine("applied again=" + PcBoost.ApplyGpu(lib.Games));
                sb.AppendLine("undone=" + PcBoost.UndoGpu() + " onGpu after=" + lib.Games.Count(PcBoost.IsOnGpu));
                File.WriteAllText(args[Array.IndexOf(args, "--boost-test") + 1], sb.ToString());
                return 0;
            }
            if (args.Contains("--undo-system-changes")) { var r = PcBoost.UndoAll(); try { File.WriteAllText(Path.Combine(Store.Dir, "undo-result.txt"), r); } catch { } return 0; }
            int edi = Array.IndexOf(args, "--elevated-delete");
            if (edi >= 0 && edi + 1 < args.Length) return Uninstaller.ElevatedDelete(args[edi + 1]);
            int upi = Array.IndexOf(args, "--uninstall-plan");
            if (upi >= 0 && upi + 1 < args.Length) return UninstallerTest.DryRun(args[upi + 1]);
            int uti = Array.IndexOf(args, "--uninstall-selftest");
            if (uti >= 0 && uti + 2 < args.Length) return UninstallerTest.Run(args[uti + 1], args[uti + 2]);
            int sti = Array.IndexOf(args, "--sound-selftest");
            if (sti >= 0 && sti + 1 < args.Length) return SoundSelfTest(args[sti + 1]);

            int mi = Array.IndexOf(args, "--set-mode");
            if (mi >= 0 && mi + 2 < args.Length) return SetModeCli(args[mi + 1], args[mi + 2]);

            int wi = Array.IndexOf(args, "--watch");
            if (wi >= 0 && wi + 1 < args.Length) return Watch(args[wi + 1]);

            if (args.Contains("--background")) return Agent.Run();
            if (args.Contains("--startup")) return OnWindowsStartup();

            int ti = Array.IndexOf(args, "--set-setting");
            if (ti >= 0 && ti + 2 < args.Length) return SetSettingCli(args[ti + 1], args[ti + 2]);

            string snapshot = null;
            int si = Array.IndexOf(args, "--snapshot");
            if (si >= 0 && si + 1 < args.Length) snapshot = args[si + 1];
            string snapMenu = null;
            int mni = Array.IndexOf(args, "--menu");
            if (mni >= 0) snapMenu = mni + 1 < args.Length && !args[mni + 1].StartsWith("--") ? args[mni + 1] : "options";
            string returned = null;
            int ri = Array.IndexOf(args, "--returned");
            if (ri >= 0 && ri + 1 < args.Length) returned = args[ri + 1];

            if (snapshot == null)
            {
                bool created;
                mutex = new Mutex(true, "GameShelf.SingleInstance.v1", out created);
                if (!created) { ActivateExisting(); return 0; }
            }

            System.Windows.Media.Animation.Timeline.DesiredFrameRateProperty.OverrideMetadata(
                typeof(System.Windows.Media.Animation.Timeline),
                new FrameworkPropertyMetadata { DefaultValue = FrameRate = MaxRefreshRate() });
            var app = new Application();
            app.ShutdownMode = ShutdownMode.OnMainWindowClose;
            app.DispatcherUnhandledException += (s, e) => { Log.Error(e.Exception); e.Handled = true; };
            var w = new MainWindow(snapshot, snapMenu, returned);
            app.Run(w);
            return 0;
        }

        public static int FrameRate = 60;

        public static string ExePath { get { return Process.GetCurrentProcess().MainModule.FileName; } }

        // Runs while a game is being played, with no window (about 25 MB instead of the full launcher).
        // When the game closes it records play time, puts the controller back in Xbox mode and reopens GameShelf.
        static int Watch(string id)
        {
            try
            {
                var lib = Store.Load();
                var g = lib.Games.FirstOrDefault(x => x.Id == id);
                if (g == null) return 1;
                bool ps4 = g.IsPs4;
                var names = Runner.WatchNames(g);
                var began = DateTime.Now;
                int misses = 0;
                while (misses < 2)
                {
                    Thread.Sleep(3000);
                    if (Runner.AnyRunning(names)) misses = 0; else misses++;
                }
                var lib2 = Store.Load();
                var g2 = lib2.Games.FirstOrDefault(x => x.Id == id);
                if (g2 != null)
                {
                    RecordSession(g2, began);
                    Store.Save(lib2);
                }
                if (ps4 && Ds4.Installed) Ds4.SetMode(false);
                PcBoost.EndGame();
                var psi = new ProcessStartInfo(ExePath, "--returned \"" + id + "\"");
                psi.UseShellExecute = false;
                Process.Start(psi);
            }
            catch (Exception ex) { Log.Error(ex); }
            return 0;
        }

        public static void RecordSession(GameEntry g, DateTime beganLocal)
        {
            int mins = (int)Math.Round((DateTime.Now - beganLocal).TotalMinutes);
            g.PlayMinutes += mins;
            g.LastPlayed = DateTime.UtcNow;
            if (mins < 1) return;
            if (g.Sessions == null) g.Sessions = new System.Collections.Generic.List<PlaySession>();
            g.Sessions.Add(new PlaySession { Start = beganLocal.ToUniversalTime(), Minutes = mins });
            if (g.Sessions.Count > 1000) g.Sessions.RemoveRange(0, g.Sessions.Count - 1000);
        }

        // Highest refresh rate of any connected screen, so animations run at 120/144 Hz where available.
        static int MaxRefreshRate()
        {
            int best = 60;
            try
            {
                foreach (var s in System.Windows.Forms.Screen.AllScreens)
                {
                    var dc = CreateDC("DISPLAY", s.DeviceName, null, IntPtr.Zero);
                    if (dc == IntPtr.Zero) continue;
                    int hz = GetDeviceCaps(dc, 116);
                    DeleteDC(dc);
                    if (hz > best && hz <= 360) best = hz;
                }
            }
            catch { }
            return best;
        }

        [System.Runtime.InteropServices.DllImport("gdi32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
        static extern IntPtr CreateDC(string driver, string device, string output, IntPtr initData);
        [System.Runtime.InteropServices.DllImport("gdi32.dll")]
        static extern int GetDeviceCaps(IntPtr hdc, int index);
        [System.Runtime.InteropServices.DllImport("gdi32.dll")]
        static extern bool DeleteDC(IntPtr hdc);

        static void ActivateExisting()
        {
            for (int i = 0; i < 20; i++)
            {
                var h = Agent.FindUiWindow();
                if (h != IntPtr.Zero) { Win32.ForceForeground(h); return; }
                Thread.Sleep(150); // the other copy may still be starting
            }
        }

        // Runs from the Windows "Run" key when the user signs in.
        static int OnWindowsStartup()
        {
            var lib = Store.Load();
            if (lib.StartupMode == "Off") return 0;
            if (lib.StartupMode == "Open")
            {
                try
                {
                    var psi = new ProcessStartInfo(ExePath);
                    psi.UseShellExecute = false;
                    using (Process.Start(psi)) { }
                }
                catch (Exception ex) { Log.Error(ex); }
            }
            if (lib.RunInBackground || lib.StartupMode == "Hidden") return Agent.Run();
            return 0;
        }

        static int SetSettingCli(string name, string value)
        {
            var lib = Store.Load();
            int n;
            int.TryParse(value, out n);
            switch (name)
            {
                case "StartupMode": lib.StartupMode = value; break;
                case "RunInBackground": lib.RunInBackground = value == "1" || value.Equals("true", StringComparison.OrdinalIgnoreCase); break;
                case "PadShortcut": lib.PadShortcut = n; break;
                case "KeyShortcut": lib.KeyShortcut = n; break;
                case "KeyMods": lib.KeyMods = n; break;
                default: return 1;
            }
            Store.Save(lib);
            Startup.Apply(lib);
            return 0;
        }

        // Builds every sound silently and reports its length and levels (for checking the synth without speakers).
        static int SoundSelfTest(string outFile)
        {
            var sb = new StringBuilder();
            try
            {
                var sw = Stopwatch.StartNew();
                var bank = Synth.BuildBank(44100);
                sb.AppendLine("bank built in " + sw.ElapsedMilliseconds + " ms");
                foreach (Snd s in Enum.GetValues(typeof(Snd))) sb.AppendLine(Stats(s.ToString(), bank[(int)s]));
                sw.Restart();
                var amb = Synth.Ambient(44100);
                sb.AppendLine("ambient built in " + sw.ElapsedMilliseconds + " ms");
                sb.AppendLine(Stats("Ambient", amb));
                // loop seam: the jump from the last frame back to the first should be tiny
                sb.AppendLine("ambient seam jump L=" + Math.Abs(amb[amb.Length - 2] - amb[0]).ToString("0.0000") + " R=" + Math.Abs(amb[amb.Length - 1] - amb[1]).ToString("0.0000"));
                var m = new Mixer(44100);
                bool opened = m.Open();
                sb.AppendLine("audio device opened: " + opened);
                if (opened) m.Close();
            }
            catch (Exception ex) { sb.AppendLine("ERROR " + ex); }
            File.WriteAllText(outFile, sb.ToString());
            return 0;
        }

        static string Stats(string name, float[] d)
        {
            if (d == null) return name + ": null";
            double peak = 0, sum = 0;
            int bad = 0;
            foreach (var v in d)
            {
                if (float.IsNaN(v) || float.IsInfinity(v)) { bad++; continue; }
                peak = Math.Max(peak, Math.Abs(v));
                sum += v * v;
            }
            return string.Format("{0,-8} {1,6:0.000}s  peak {2:0.000}  rms {3:0.0000}  bad {4}", name, d.Length / 2.0 / 44100, peak, Math.Sqrt(sum / Math.Max(1, d.Length)), bad);
        }

        // Fills in store info, screenshots and sizes for every game, without opening the window.
        static int FetchInfoCli()
        {
            var lib = Store.Load();
            int n = 0;
            foreach (var g in lib.Games)
            {
                try
                {
                    if (lib.FetchArtwork && !g.InfoTried) { GameInfo.FetchOnline(g); g.InfoTried = true; n++; }
                    if (g.SizeBytes <= 0 && !string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir))
                    {
                        g.SizeBytes = GameInfo.FolderSize(g.InstallDir);
                        g.SizeChecked = DateTime.UtcNow;
                    }
                }
                catch (Exception ex) { Log.Error(ex); }
            }
            Store.Save(lib);
            Console.WriteLine("info fetched for " + n + " games");
            return 0;
        }

        static int ScanOnly()
        {
            var lib = Store.Load();
            if (!lib.FoldersInitialized) { lib.ScanFolders.AddRange(Scanner.DefaultFolders()); lib.FoldersInitialized = true; }
            var res = Scanner.ScanAll(lib.ScanFolders);
            int added, removed;
            Scanner.Merge(lib, res, out added, out removed);
            var steam = Scanner.SteamPath();
            foreach (var g in lib.Games)
            {
                try
                {
                    Artwork.FromSteamCache(g, steam);
                    if (lib.FetchArtwork && !g.ArtworkTried && Artwork.NeedsArt(g)) { Artwork.FetchOnline(g); g.ArtworkTried = true; }
                }
                catch (Exception ex) { Log.Error(ex); }
            }
            Store.Save(lib);
            var sb = new StringBuilder();
            sb.AppendLine("added=" + added + " removed=" + removed + " folders=" + string.Join(";", lib.ScanFolders));
            foreach (var g in lib.Games)
                sb.AppendLine(string.Join(" | ", g.Name, g.Source, g.ControllerMode, g.LaunchTarget, g.LaunchArgs ?? "",
                    "cover=" + (Util.Exists(g.CoverPath) ? "yes" : "no"),
                    "hero=" + (Util.Exists(g.HeroPath) ? "yes" : "no"),
                    "logo=" + (Util.Exists(g.LogoPath) ? "yes" : "no")));
            File.WriteAllText(Path.Combine(Store.Dir, "scan-report.txt"), sb.ToString());
            return 0;
        }

        static int SetModeCli(string nameContains, string mode)
        {
            var lib = Store.Load();
            int n = 0;
            foreach (var g in lib.Games)
                if (g.Name.IndexOf(nameContains, StringComparison.OrdinalIgnoreCase) >= 0) { g.ControllerMode = mode == "PS4" ? "PS4" : "Xbox"; n++; }
            Store.Save(lib);
            return n;
        }

        // --ds4-test <report> [r g b]: reads the battery and sets the light bar (default: red, green, then back to blue)
        static int Ds4Test(string[] args)
        {
            int i = Array.IndexOf(args, "--ds4-test");
            string report = i + 1 < args.Length ? args[i + 1] : Path.Combine(Store.Dir, "ds4-test.txt");
            var c = Controller.Instance;
            var sb = new System.Text.StringBuilder();
            c.RefreshBattery();
            sb.AppendLine("found=" + c.Found + " bluetooth=" + c.Bluetooth + " battery=" + c.Battery + " charging=" + c.Charging);
            byte[][] seq = { new byte[] { 255, 0, 0 }, new byte[] { 0, 255, 0 }, new byte[] { 0, 0, 255 } };
            foreach (var s in seq)
            {
                c.SetLightbar(s[0], s[1], s[2]);
                Thread.Sleep(2500);
                sb.AppendLine("light bar " + s[0] + "," + s[1] + "," + s[2] + " sent");
            }
            sb.AppendLine("errors: " + (File.Exists(Path.Combine(Store.Dir, "error.log")) ? File.ReadAllLines(Path.Combine(Store.Dir, "error.log")).Reverse().Take(3).Count(l => l.Contains("Controller")) : 0));
            File.WriteAllText(report, sb.ToString());
            return 0;
        }
    }
}
