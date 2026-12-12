using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace GameShelf
{
    public static class AppVersion
    {
        public const int Current = 2;

        public static string InstallDir { get { try { return Path.GetDirectoryName(Program.ExePath); } catch { return null; } } }

        // Versions saved next to the installed copy (versions\1\GameShelf.exe, versions\2\...)
        public static List<int> Saved()
        {
            var list = new List<int>();
            try
            {
                var d = Path.Combine(InstallDir, "versions");
                if (Directory.Exists(d))
                    foreach (var v in Directory.GetDirectories(d))
                    {
                        int n;
                        if (int.TryParse(Path.GetFileName(v), out n) && File.Exists(Path.Combine(v, "GameShelf.exe"))) list.Add(n);
                    }
            }
            catch { }
            return list.OrderByDescending(x => x).ToList();
        }
    }

    // A vivid colour picked from a cover image: used for the background glow and the controller light bar.
    static class AccentPicker
    {
        public static Color? FromImage(string path)
        {
            try
            {
                var src = Img.Load(path, 96);
                if (src == null) return null;
                var bmp = new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
                int w = bmp.PixelWidth, h = bmp.PixelHeight;
                var px = new byte[w * h * 4];
                bmp.CopyPixels(px, w * 4, 0);
                // 36 hue groups (10 degrees each); every pixel counts by how vivid it is (chroma squared), so
                // a big area of strong colour wins over small highlights and over grey or near-black areas
                const int N = 36;
                var weight = new double[N]; var rs = new double[N]; var gs = new double[N]; var bs = new double[N];
                for (int i = 0; i < px.Length; i += 4)
                {
                    double b = px[i] / 255.0, g = px[i + 1] / 255.0, r = px[i + 2] / 255.0;
                    double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b));
                    double chroma = max - min;
                    if (chroma < 0.12 || max < 0.15) continue;
                    int k = (int)(Hue(r, g, b, max, min) / 10) % N;
                    double wgt = chroma * chroma;
                    weight[k] += wgt; rs[k] += r * wgt; gs[k] += g * wgt; bs[k] += b * wgt;
                }
                // a colour usually spreads over neighbouring groups: score each group with its neighbours
                int best = -1; double bw = 0;
                for (int k = 0; k < N; k++)
                {
                    double s = weight[k] + 0.6 * (weight[(k + N - 1) % N] + weight[(k + 1) % N]);
                    if (s > bw) { bw = s; best = k; }
                }
                double total = weight.Sum();
                if (best < 0 || total < w * h * 0.004) return null;          // a grey / black-and-white cover
                double W = 0, R = 0, G = 0, B = 0;
                for (int d = -1; d <= 1; d++) { int k = (best + d + N) % N; W += weight[k]; R += rs[k]; G += gs[k]; B += bs[k]; }
                return Color.FromRgb((byte)(R / W * 255), (byte)(G / W * 255), (byte)(B / W * 255));
            }
            catch { return null; }
        }

        static double Hue(double r, double g, double b, double max, double min)
        {
            if (max == min) return 0;
            if (max == r) return 60 * (((g - b) / (max - min) + 6) % 6);
            if (max == g) return 60 * ((b - r) / (max - min) + 2);
            return 60 * ((r - g) / (max - min) + 4);
        }

        // What to send to the controller's light bar for a colour. LEDs don't show colours the way a screen
        // does: screen values are gamma-encoded (mid values look washed out on an LED) and the green LED is far
        // brighter than the red and blue ones. Dark colours become their bright version; greys become white.
        public static Color Led(Color c)
        {
            var vivid = LedTarget(c);
            double lr = Linear(vivid.R), lg = Linear(vivid.G) * 0.85, lb = Linear(vivid.B);
            double m = Math.Max(lr, Math.Max(lg, lb));
            if (m <= 0) return Color.FromRgb(255, 255, 255);
            return Color.FromRgb((byte)Math.Round(lr / m * 255), (byte)Math.Round(lg / m * 255), (byte)Math.Round(lb / m * 255));
        }

        // The colour the light bar should look like: full brightness, a bit more saturated than the cover (an LED
        // looks paler than a screen), but a muted cover stays soft rather than turning into a loud colour.
        public static Color LedTarget(Color c)
        {
            double r = c.R / 255.0, g = c.G / 255.0, b = c.B / 255.0;
            double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b));
            double sat = max <= 0 ? 0 : (max - min) / max;
            double s = Math.Min(1.0, sat * 1.6);
            if (s < 0.3) return Color.FromRgb(255, 255, 255);
            return SetSat(Shade(c, 1.0, 0, 255), s);
        }

        static Color SetSat(Color full, double s)
        {
            // full is at value 1; mix toward white to reach saturation s
            double r = full.R / 255.0, g = full.G / 255.0, b = full.B / 255.0;
            double min = Math.Min(r, Math.Min(g, b));
            double cur = 1 - min;
            if (cur <= 0) return full;
            double k = s / cur;
            return Color.FromRgb((byte)Math.Round((1 - (1 - r) * k) * 255), (byte)Math.Round((1 - (1 - g) * k) * 255), (byte)Math.Round((1 - (1 - b) * k) * 255));
        }

        static double Linear(byte v)
        {
            double c = v / 255.0;
            return c <= 0.04045 ? c / 12.92 : Math.Pow((c + 0.055) / 1.055, 2.4);
        }

        // "2#rrggbb": the 2 marks colours picked by the current method, so older picks are worked out again
        public static string Hex(Color c) { return "2#" + c.R.ToString("x2") + c.G.ToString("x2") + c.B.ToString("x2"); }

        public static Color? Parse(string hex)
        {
            try { if (hex != null && hex.StartsWith("2#")) return (Color)ColorConverter.ConvertFromString(hex.Substring(1)); } catch { }
            return null;
        }

        // Same hue, adjusted brightness and saturation
        public static Color Shade(Color c, double value, double minSat, byte alpha)
        {
            double r = c.R / 255.0, g = c.G / 255.0, b = c.B / 255.0;
            double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b));
            double sat = max <= 0 ? 0 : (max - min) / max;
            double hue;
            if (max == min) hue = 0;
            else if (max == r) hue = 60 * (((g - b) / (max - min) + 6) % 6);
            else if (max == g) hue = 60 * ((b - r) / (max - min) + 2);
            else hue = 60 * ((r - g) / (max - min) + 4);
            sat = Math.Max(sat, minSat);
            double C = value * sat, X = C * (1 - Math.Abs(hue / 60 % 2 - 1)), m = value - C;
            double rr, gg, bb;
            if (hue < 60) { rr = C; gg = X; bb = 0; } else if (hue < 120) { rr = X; gg = C; bb = 0; } else if (hue < 180) { rr = 0; gg = C; bb = X; }
            else if (hue < 240) { rr = 0; gg = X; bb = C; } else if (hue < 300) { rr = X; gg = 0; bb = C; } else { rr = C; gg = 0; bb = X; }
            return Color.FromArgb(alpha, (byte)((rr + m) * 255), (byte)((gg + m) * 255), (byte)((bb + m) * 255));
        }
    }

    public partial class MainWindow
    {
        // ================================================================ accent colour, light bar, rumble, battery

        void ApplyAccent(GameEntry g)
        {
            var known = AccentPicker.Parse(g.AccentColor);
            if (known.HasValue) { UseAccent(g, known.Value); return; }
            TintTo(GameColor(g, 0.5, 150));
            if (!Util.Exists(g.CoverPath)) { LightbarFor(GameColor(g, 1, 255)); return; }
            var path = g.CoverPath;
            Task.Run(() => AccentPicker.FromImage(path)).ContinueWith(t =>
            {
                var c = t.Result ?? GameColor(g, 0.9, 255);
                g.AccentColor = AccentPicker.Hex(c);
                if (Current == g) UseAccent(g, c);
            }, TaskScheduler.FromCurrentSynchronizationContext());
        }

        void UseAccent(GameEntry g, Color c)
        {
            TintTo(AccentPicker.Shade(c, 0.52, 0.45, 150));
            LightbarFor(c);
        }

        void LightbarFor(Color c)
        {
            if (!lib.LightbarMatch || snapshotPath != null) return;
            var full = AccentPicker.Led(c);
            Controller.Instance.SetLightbar(full.R, full.G, full.B);
        }

        void Rumble(double strength, int ms)
        {
            if (lib.Rumble && padIndex >= 0 && snapshotPath == null) Controller.Instance.Pulse(strength, ms);
        }

        DateTime nextBattery;
        bool lowBatteryWarned;

        // adds the controller's battery to the status pill (checked every 30 s, off the UI thread)
        string lastStatusBase;
        DateTime lastReassert;

        // DS4Windows puts its own light bar colour back when it starts, connects the controller or loads a
        // profile. Send the game's colour again shortly after any of those, and every 20 s while GameShelf is in front.
        void KeepLightbar(params int[] delays)
        {
            if (!lib.LightbarMatch || snapshotPath != null) return;
            foreach (var ms in delays)
            {
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
                t.Tick += (s, e) => { t.Stop(); if (IsActive) { lastReassert = DateTime.UtcNow; Controller.Instance.Reassert(); } };
                t.Start();
            }
        }

        string lastStatusKey;

        void UpdateBatteryStatus(string baseText)
        {
            if (lastStatusBase != null && baseText != lastStatusBase) KeepLightbar(1500, 4000);
            lastStatusBase = baseText;
            if (IsActive && lib.LightbarMatch && (DateTime.UtcNow - lastReassert).TotalSeconds > 20) { lastReassert = DateTime.UtcNow; Controller.Instance.Reassert(); }
            if (DateTime.UtcNow >= nextBattery && snapshotPath == null)
            {
                nextBattery = DateTime.UtcNow.AddSeconds(30);
                Task.Run(() => Controller.Instance.RefreshBattery());
            }
            // only touch the text when something changed (rebuilding it would redraw the top bar for nothing)
            var key = baseText + "|" + Controller.Instance.Battery + "|" + Controller.Instance.Charging;
            if (key == lastStatusKey) return;
            lastStatusKey = key;
            ctrlText.Inlines.Clear();
            ctrlText.Inlines.Add(new Run(baseText));
            var c = Controller.Instance;
            if (c.Battery >= 0)
            {
                int glyph = 0xE850 + Math.Min(10, c.Battery / 10);            // Battery0..Battery10
                string icon = c.Charging ? "" : ((char)glyph).ToString();
                ctrlText.Inlines.Add(new Run("  ·  "));
                ctrlText.Inlines.Add(new Run(icon) { FontFamily = IconFont, BaselineAlignment = BaselineAlignment.Center });
                ctrlText.Inlines.Add(new Run(" " + c.Battery + "%") { Foreground = c.Battery <= 20 && !c.Charging ? new SolidColorBrush(Color.FromRgb(255, 120, 110)) : null });
                if (c.Battery <= 20 && !c.Charging && !lowBatteryWarned) { lowBatteryWarned = true; Toast("Controller battery is low (" + c.Battery + "%)  ·  plug it in soon"); }
                if (c.Battery > 30 || c.Charging) lowBatteryWarned = false;
            }
        }

        // ================================================================ trailers

        MediaElement trailerVideo, trailerAudio;
        DispatcherTimer trailerTimer;
        int trailerToken;
        bool trailerPlaying;

        void BuildTrailerLayer()
        {
            trailerTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(2600) };
            trailerTimer.Tick += (s, e) => { trailerTimer.Stop(); StartTrailer(); };
        }

        // the video players only exist while a trailer is showing, so an idle home screen costs nothing
        void EnsureTrailerPlayers()
        {
            if (trailerVideo != null) return;
            trailerVideo = new MediaElement
            {
                LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Manual, Stretch = Stretch.UniformToFill,
                IsMuted = true, Volume = 0, Opacity = 0, IsHitTestVisible = false, ScrubbingEnabled = false
            };
            RenderOptions.SetBitmapScalingMode(trailerVideo, BitmapScalingMode.Linear);
            Panel.SetZIndex(trailerVideo, 1);
            trailerVideo.MediaOpened += (s, e) =>
            {
                if (!trailerPlaying) return;
                trailerVideo.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(1100)) { EasingFunction = smooth });
                if (trailerAudio.Source != null) { trailerAudio.Position = trailerVideo.Position; trailerAudio.Play(); }
            };
            trailerVideo.MediaEnded += (s, e) =>
            {
                // loop the preview
                trailerVideo.Position = TimeSpan.Zero; trailerVideo.Play();
                if (trailerAudio.Source != null) { trailerAudio.Position = TimeSpan.Zero; trailerAudio.Play(); }
            };
            trailerVideo.MediaFailed += (s, e) => { Log.Error(e.ErrorException); StopTrailer(); };
            heroHost.Children.Add(trailerVideo);
            trailerAudio = new MediaElement { LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Manual, Width = 0, Height = 0, IsHitTestVisible = false };
            heroHost.Children.Add(trailerAudio);
        }

        bool TrailerAllowed
        {
            get
            {
                return lib.Trailers && lib.FetchArtwork && trailerTimer != null && (IsActive || snapshotPath != null) && WindowState != WindowState.Minimized
                    && state == UiState.Main && !overlayOpen && !detailsView && !running && (snapshotPath == null || snapMenu == "trailer");
            }
        }

        void ScheduleTrailer()
        {
            if (trailerTimer == null) return;
            trailerTimer.Stop();
            if (TrailerAllowed) trailerTimer.Start();
        }

        void StartTrailer()
        {
            var g = Current;
            if (g == null || !TrailerAllowed) return;
            int token = ++trailerToken;
            bool sound = lib.TrailerSound;
            Task.Run(() => Trailers.Get(g)).ContinueWith(t =>
            {
                var tr = t.Result;
                if (token != trailerToken || tr == null || Current != g || !TrailerAllowed) return;
                trailerPlaying = true;
                EnsureTrailerPlayers();
                trailerVideo.BeginAnimation(OpacityProperty, null);
                trailerVideo.Opacity = 0;
                trailerVideo.Source = new Uri(tr.Video);
                trailerAudio.Source = sound && tr.Audio != null ? new Uri(tr.Audio) : null;
                ApplyTrailerVolume();
                trailerVideo.Play();
            }, TaskScheduler.FromCurrentSynchronizationContext());
        }

        void ApplyTrailerVolume()
        {
            if (trailerAudio == null) return;
            trailerAudio.Volume = 0.55 * lib.SoundVolume / 100.0;
            bool audible = trailerPlaying && lib.TrailerSound && trailerAudio.Source != null;
            Sfx.Duck(audible || overlayOpen);
            if (!lib.TrailerSound && trailerAudio.Source != null) { trailerAudio.Stop(); trailerAudio.Source = null; }
        }

        void StopTrailer()
        {
            if (trailerTimer != null) trailerTimer.Stop();
            trailerToken++;
            if (trailerVideo == null || !trailerPlaying) return;
            trailerPlaying = false;
            var v = trailerVideo; var a = trailerAudio;
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(260));
            fade.Completed += (s, e) =>
            {
                if (trailerPlaying || v != trailerVideo) return;
                v.Stop(); v.Source = null; v.Close();
                a.Stop(); a.Source = null; a.Close();
                heroHost.Children.Remove(v); heroHost.Children.Remove(a);
                trailerVideo = null; trailerAudio = null;
            };
            v.BeginAnimation(OpacityProperty, fade);
            if (!overlayOpen) Sfx.Duck(false);
        }

        // ================================================================ new games show up by themselves

        readonly List<FileSystemWatcher> watchers = new List<FileSystemWatcher>();
        DispatcherTimer autoScanTimer;
        DateTime lastQuietScan = DateTime.UtcNow;

        void SetupAutoDetect()
        {
            foreach (var w in watchers) { try { w.EnableRaisingEvents = false; w.Dispose(); } catch { } }
            watchers.Clear();
            if (!lib.AutoDetect || snapshotPath != null) return;
            if (autoScanTimer == null)
            {
                autoScanTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(12) };
                autoScanTimer.Tick += (s, e) => { autoScanTimer.Stop(); QuietScan(); };
            }
            var places = new List<KeyValuePair<string, string>>();
            foreach (var f in lib.ScanFolders) places.Add(new KeyValuePair<string, string>(f, null));
            foreach (var g in lib.Games.Where(x => x.Source == "Steam" && !string.IsNullOrEmpty(x.InstallDir)))
            {
                try { places.Add(new KeyValuePair<string, string>(Path.GetDirectoryName(Path.GetDirectoryName(g.InstallDir)), "appmanifest_*.acf")); } catch { }
            }
            var steam = Scanner.SteamPath();
            if (steam != null) places.Add(new KeyValuePair<string, string>(Path.Combine(steam, "steamapps"), "appmanifest_*.acf"));
            places.Add(new KeyValuePair<string, string>(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), @"Epic\EpicGamesLauncher\Data\Manifests"), "*.item"));
            foreach (var p in places.GroupBy(x => (x.Key ?? "").ToLowerInvariant() + "|" + x.Value).Select(x => x.First()))
            {
                if (string.IsNullOrEmpty(p.Key) || !Directory.Exists(p.Key)) continue;
                try
                {
                    var w = p.Value == null ? new FileSystemWatcher(p.Key) { NotifyFilter = NotifyFilters.DirectoryName } : new FileSystemWatcher(p.Key, p.Value) { NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite };
                    w.IncludeSubdirectories = false;
                    FileSystemEventHandler h = (s, e) => Dispatcher.BeginInvoke(new Action(() => { autoScanTimer.Stop(); autoScanTimer.Start(); }));
                    w.Created += h; w.Deleted += h; w.Changed += h;
                    w.Renamed += (s, e) => h(s, e);
                    w.EnableRaisingEvents = true;
                    watchers.Add(w);
                }
                catch (Exception ex) { Log.Error(ex); }
            }
        }

        async void QuietScan()
        {
            if (scanning || uninstalling || running) return;
            scanning = true;
            lastQuietScan = DateTime.UtcNow;
            var folders = lib.ScanFolders.ToList();
            ScanResult res = null;
            try { res = await Task.Run(() => Scanner.ScanAll(folders)); } catch (Exception ex) { Log.Error(ex); }
            scanning = false;
            if (res == null) return;
            var before = new HashSet<string>(lib.Games.Select(x => x.Id));
            int added, removed;
            var keep = Current == null ? null : Current.Id;
            Scanner.Merge(lib, res, out added, out removed);
            if (added == 0 && removed == 0) return;
            Store.Save(lib);
            RebuildTiles(keep);
            var fresh = lib.Games.Where(x => !before.Contains(x.Id)).ToList();
            if (fresh.Count == 1) Toast("New game found: " + fresh[0].Name);
            else if (fresh.Count > 1) Toast(fresh.Count + " new games found");
            foreach (var g in fresh)
            {
                var gg = g;
                Task.Run(() => SaveBackups.For(gg)).ContinueWith(t =>
                {
                    if (t.Result != null) Toast("Saves for " + gg.Name + " from " + t.Result.Created.ToString("MMM d") + " can be restored  ·  Options → Restore saves");
                }, TaskScheduler.FromCurrentSynchronizationContext());
            }
            if (lib.GpuBoost && fresh.Count > 0) { var list = fresh.ToList(); Task.Run(() => PcBoost.ApplyGpu(list)); }
            FetchArtworkAsync();
            SetupAutoDetect();
        }

        // ================================================================ filters and search

        string searchText = "";

        static readonly string[] FilterNames = { "All", "Recent", "Most", "Biggest", "Unplayed" };

        static string FilterLabel(string f)
        {
            if (f == null || f == "All") return "All games";
            if (f == "Recent") return "Recently played";
            if (f == "Most") return "Most played";
            if (f == "Biggest") return "Biggest first";
            if (f == "Unplayed") return "Not played yet";
            if (f.StartsWith("genre:")) return f.Substring(6);
            return f;
        }

        IEnumerable<GameEntry> FilterAndSort(IEnumerable<GameEntry> games)
        {
            var f = lib.Filter ?? "All";
            if (!string.IsNullOrEmpty(searchText))
            {
                var q = Uninstaller.Norm(searchText);
                games = games.Where(g => Uninstaller.Norm(g.Name).Contains(q) || (g.Developers != null && Uninstaller.Norm(g.Developers).Contains(q)));
            }
            if (f == "Unplayed") games = games.Where(g => g.PlayMinutes == 0 && !g.LastPlayed.HasValue);
            else if (f == "Recent") games = games.Where(g => g.LastPlayed.HasValue);
            else if (f.StartsWith("genre:")) { var gn = f.Substring(6); games = games.Where(g => g.Genres != null && g.Genres.Contains(gn)); }
            IOrderedEnumerable<GameEntry> o;
            if (f == "Most") o = games.OrderByDescending(g => g.PlayMinutes);
            else if (f == "Biggest") o = games.OrderByDescending(g => g.SizeBytes);
            else o = games.OrderByDescending(g => g.LastPlayed.HasValue ? g.LastPlayed.Value : DateTime.MinValue);
            return o.ThenBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase);
        }

        string CountLabel()
        {
            string n = visible.Count == 1 ? "1 game" : visible.Count + " games";
            if (!string.IsNullOrEmpty(searchText)) return n + "  ·  “" + searchText + "”";
            if (lib.Filter != null && lib.Filter != "All") return n + "  ·  " + FilterLabel(lib.Filter);
            return n;
        }

        void OpenFilters(int at)
        {
            var items = new List<MenuEntry>();
            Action<string, string, string> add = (key, detail, icon) =>
            {
                bool on = (lib.Filter ?? "All") == key;
                int idx = items.Count;
                items.Add(new MenuEntry(FilterLabel(key), detail, () =>
                {
                    lib.Filter = key;
                    Store.Save(lib);
                    RebuildTiles(Current == null ? null : Current.Id);
                    CloseOverlay();
                    if (visible.Count == 0) Toast("No games match " + FilterLabel(key));
                }).I(icon).V(on ? "✓" : null));
            };
            add("All", "Everything, most recently played first", "");
            add("Recent", "Only games you've played", "");
            add("Most", "Sorted by play time", "");
            add("Biggest", "Sorted by space used", "");
            add("Unplayed", "Games you haven't started yet", "");
            var genres = lib.Games.Where(g => g.Genres != null).SelectMany(g => g.Genres).GroupBy(x => x).Where(x => x.Count() >= 1)
                .OrderByDescending(x => x.Count()).ThenBy(x => x.Key).Take(8);
            foreach (var gr in genres) add("genre:" + gr.Key, gr.Count() + (gr.Count() == 1 ? " game" : " games"), "");
            int sel = Math.Max(0, items.FindIndex(x => x.Value == "✓"));
            ShowMenu("Sort & filter", "Choose what the home screen shows", items, at >= 0 ? at : sel, () => OpenMainMenu(1), null, "");
        }

        // ---- search with an on-screen keyboard (works with the controller and the keyboard)

        static readonly string[] KeyRows = { "1234567890", "QWERTYUIOP", "ASDFGHJKL'", "ZXCVBNM-:." };
        int keyRow, keyCol;
        TextBlock searchBox;
        Grid keyGrid;
        readonly List<Border> keyCells = new List<Border>();
        string searchBefore;

        void OpenSearch(string firstChar)
        {
            searchBefore = searchText;
            state = UiState.Input;
            searching = true;
            var panel = new Border
            {
                VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Width = 1240, Margin = new Thickness(0, 0, 0, 56),
                CornerRadius = new CornerRadius(36), Background = new LinearGradientBrush(Color.FromArgb(252, 31, 34, 45), Color.FromArgb(252, 15, 17, 23), 90),
                BorderBrush = Dim(0.10), BorderThickness = new Thickness(1), Padding = new Thickness(36, 30, 36, 26)
            };
            var sp = new StackPanel();
            var top = new Border { CornerRadius = new CornerRadius(20), Background = Dim(0.08), Padding = new Thickness(22, 12, 22, 12), Margin = new Thickness(0, 0, 0, 22) };
            var line = new StackPanel { Orientation = Orientation.Horizontal };
            line.Children.Add(new TextBlock { Text = "", FontFamily = IconFont, FontSize = 26, Foreground = Dim(0.6), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 16, 0) });
            searchBox = new TextBlock { FontSize = 30, VerticalAlignment = VerticalAlignment.Center };
            line.Children.Add(searchBox);
            top.Child = line;
            sp.Children.Add(top);
            keyGrid = new Grid();
            keyCells.Clear();
            for (int r = 0; r < KeyRows.Length + 1; r++) keyGrid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(74) });
            for (int c = 0; c < 10; c++) keyGrid.ColumnDefinitions.Add(new ColumnDefinition());
            for (int r = 0; r < KeyRows.Length; r++)
                for (int c = 0; c < 10; c++) AddKey(KeyRows[r][c].ToString(), r, c, 1);
            AddKey("Space", KeyRows.Length, 0, 4);
            AddKey("⌫  Delete", KeyRows.Length, 4, 3);
            AddKey("Done", KeyRows.Length, 7, 3);
            sp.Children.Add(keyGrid);
            var legend = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(4, 18, 0, 0) };
            legend.Children.Add(LegendItem("✕", "Type"));
            legend.Children.Add(LegendItem("○", "Delete"));
            legend.Children.Add(LegendItem("△", "Space"));
            legend.Children.Add(LegendItem("≡", "Done"));
            legend.Children.Add(new TextBlock { Text = "or just type on your keyboard", FontSize = 18, Foreground = Dim(0.4), VerticalAlignment = VerticalAlignment.Center });
            sp.Children.Add(legend);
            panel.Child = sp;
            keyRow = 1; keyCol = 0;
            ShowOverlay(panel, OverlayAnim.Up);
            if (!string.IsNullOrEmpty(firstChar)) searchText += firstChar;
            SearchChanged();
            PaintKeys();
        }

        bool searching;

        void AddKey(string label, int r, int c, int span)
        {
            var b = new Border { CornerRadius = new CornerRadius(16), Background = Dim(0.07), Margin = new Thickness(5), Cursor = Cursors.Hand };
            b.Child = new TextBlock { Text = label, FontSize = label.Length == 1 ? 26 : 21, FontWeight = FontWeights.Medium, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            b.Tag = new[] { r, c, span };
            Grid.SetRow(b, r); Grid.SetColumn(b, c); Grid.SetColumnSpan(b, span);
            b.MouseLeftButtonUp += (s, e) => { keyRow = r; keyCol = c; PaintKeys(); PressKey(); };
            keyGrid.Children.Add(b);
            keyCells.Add(b);
        }

        Border KeyAt(int r, int c)
        {
            foreach (var k in keyCells)
            {
                var t = (int[])k.Tag;
                if (t[0] == r && c >= t[1] && c < t[1] + t[2]) return k;
            }
            return null;
        }

        void PaintKeys()
        {
            var cur = KeyAt(keyRow, keyCol);
            foreach (var k in keyCells)
            {
                bool on = k == cur;
                k.Background = on ? (Brush)Brushes.White : Dim(0.07);
                ((TextBlock)k.Child).Foreground = on ? darkText : Brushes.White;
            }
        }

        void PressKey()
        {
            var k = KeyAt(keyRow, keyCol);
            if (k == null) return;
            var label = ((TextBlock)k.Child).Text;
            if (label == "Space") TypeSearch(" ");
            else if (label.EndsWith("Delete")) DeleteSearchChar();
            else if (label == "Done") FinishSearch(true);
            else TypeSearch(label.ToLowerInvariant());
        }

        void TypeSearch(string s)
        {
            if (searchText.Length >= 40) return;
            if (s == " " && (searchText.Length == 0 || searchText.EndsWith(" "))) return;
            searchText += s;
            Sfx.Play(Snd.Move, 0, 0.7f);
            SearchChanged();
        }

        void DeleteSearchChar()
        {
            if (searchText.Length == 0) { FinishSearch(false); return; }
            searchText = searchText.Substring(0, searchText.Length - 1);
            Sfx.Play(Snd.Back, 0, 0.6f);
            SearchChanged();
        }

        void SearchChanged()
        {
            if (searchBox != null)
            {
                searchBox.Inlines.Clear();
                if (searchText.Length == 0) searchBox.Inlines.Add(new Run("Search your games") { Foreground = Dim(0.35) });
                else searchBox.Inlines.Add(new Run(searchText));
                searchBox.Inlines.Add(new Run("|") { Foreground = Dim(0.5) });
            }
            var keep = Current == null ? null : Current.Id;
            RebuildTiles(keep);
            if (visible.Count > 0) MoveTo(0);
        }

        void FinishSearch(bool keepResults)
        {
            searching = false;
            if (!keepResults) searchText = searchBefore ?? "";
            if (keepResults && visible.Count == 0 && searchText.Length > 0) { Toast("No games match “" + searchText + "”"); searchText = ""; }
            searchText = searchText.Trim();
            CloseOverlay();
            RebuildTiles(Current == null ? null : Current.Id);
            if (searchText.Length > 0) Toast("Showing results for “" + searchText + "”  ·  press Back to see everything");
        }

        // handles controller/keyboard input while searching; returns true if it was used
        bool SearchCommand(Cmd c)
        {
            if (!searching) return false;
            switch (c)
            {
                case Cmd.Left: keyCol = (keyCol + 9) % 10; SnapKey(-1); Sfx.Play(Snd.Move, 0, 0.6f); break;
                case Cmd.Right: keyCol = (keyCol + 1) % 10; SnapKey(1); Sfx.Play(Snd.Move, 0, 0.6f); break;
                case Cmd.Up: keyRow = (keyRow + KeyRows.Length) % (KeyRows.Length + 1); Sfx.Play(Snd.Move, 0, 0.6f); break;
                case Cmd.Down: keyRow = (keyRow + 1) % (KeyRows.Length + 1); Sfx.Play(Snd.Move, 0, 0.6f); break;
                case Cmd.Accept: PressKey(); Rumble(0.25, 40); break;
                case Cmd.Back: DeleteSearchChar(); break;
                case Cmd.Mode: TypeSearch(" "); break;
                case Cmd.Menu: case Cmd.Options: FinishSearch(true); break;
            }
            PaintKeys();
            return true;
        }

        // wide keys (Space, Delete, Done) count as one stop when moving sideways
        void SnapKey(int dir)
        {
            var k = KeyAt(keyRow, keyCol);
            if (k == null) return;
            var t = (int[])k.Tag;
            if (t[2] > 1) keyCol = dir > 0 ? t[1] : t[1];
        }

        bool SearchKey(KeyEventArgs e)
        {
            if (!searching) return false;
            if (e.Key == Key.Enter) { FinishSearch(true); return true; }
            if (e.Key == Key.Escape) { FinishSearch(false); return true; }
            if (e.Key == Key.Back) { DeleteSearchChar(); return true; }
            if (e.Key == Key.Space) { TypeSearch(" "); return true; }
            var ch = KeyChar(e.Key);
            if (ch != null) { TypeSearch(ch); return true; }
            return false;
        }

        static string KeyChar(Key k)
        {
            if (k >= Key.A && k <= Key.Z) return ((char)('a' + (k - Key.A))).ToString();
            if (k >= Key.D0 && k <= Key.D9) return ((char)('0' + (k - Key.D0))).ToString();
            if (k >= Key.NumPad0 && k <= Key.NumPad9) return ((char)('0' + (k - Key.NumPad0))).ToString();
            if (k == Key.OemMinus || k == Key.Subtract) return "-";
            return null;
        }

        // ================================================================ main menu (version 2 layout)

        void OpenMainMenu(int at)
        {
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Search", "Find a game by name. On the home screen you can also just start typing.", () => OpenSearch(null)).I(""));
            items.Add(new MenuEntry("Sort & filter", "Showing: " + FilterLabel(lib.Filter), () => OpenFilters(-1)).I(""));
            items.Add(new MenuEntry("Storage", "See what's using space and free some up", () => OpenStorage(0)).I(""));
            items.Add(new MenuEntry("Library", "Scan for games, add a game, game folders, hidden games", () => OpenLibrary(0)).I(""));
            items.Add(new MenuEntry("Settings", "Performance, controller, trailers, sounds, shortcuts and more", () => OpenSettings(0)).I(""));
            if (Ds4.Installed)
                items.Add(new MenuEntry("DS4Windows", "Open the controller app", () =>
                {
                    CloseOverlay();
                    try { Process.Start(new ProcessStartInfo(Ds4.Exe) { UseShellExecute = true, WorkingDirectory = Path.GetDirectoryName(Ds4.Exe) }); }
                    catch (Exception ex) { Log.Error(ex); }
                }).I(""));
            items.Add(new MenuEntry(fullScreen ? "Window" : "Full screen", fullScreen ? "Show GameShelf in a window (F11)" : "Fill the screen (F11)", () => { CloseOverlay(); ApplyFullScreen(!fullScreen); }).I(fullScreen ? "" : ""));
            if (lib.RunInBackground)
            {
                items.Add(new MenuEntry("Close", "GameShelf keeps waiting in the background" + ShortcutHint(), Close).I(""));
                items.Add(new MenuEntry("Quit", "Close GameShelf and stop the background helper", () => { Agent.Stop(); Close(); }).I(""));
            }
            else
                items.Add(new MenuEntry("Exit", "Close GameShelf", Close).I(""));
            ShowDock(items, at);
        }

        void OpenLibrary(int at)
        {
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Scan for games", "Look for new games in Steam, Epic, Riot and your game folders", () => { CloseOverlay(); Scan(); }).I(""));
            items.Add(new MenuEntry("Add a game", "Pick any game's .exe file to add it", () => { CloseOverlay(); AddManual(); }).I(""));
            items.Add(new MenuEntry("Game folders", lib.ScanFolders.Count == 0 ? "No folders yet" : string.Join(",  ", lib.ScanFolders), () => OpenFolders(0)).I(""));
            int hidden = lib.Games.Count(g => g.Hidden);
            items.Add(new MenuEntry(showHidden ? "Hide hidden games" : "Show hidden games",
                showHidden ? "Hidden games are showing" : (hidden == 0 ? "No hidden games" : hidden + " hidden"), () =>
            {
                showHidden = !showHidden;
                RebuildTiles(Current == null ? null : Current.Id);
                OpenLibrary(3);
            }).I(showHidden ? "" : ""));
            ShowMenu("Library", lib.Games.Count + " games  ·  new games " + (lib.AutoDetect ? "show up by themselves" : "appear when you scan"), items, at, () => OpenMainMenu(3), null, "");
        }

        // ================================================================ storage

        FrameworkElement nextMenuExtra;   // shown under the next menu's title (see ShowMenu)

        FrameworkElement DriveCards()
        {
            var row = new WrapPanel { Margin = new Thickness(10, 22, 0, 0) };
            var games = lib.Games.ToList();
            foreach (var d in DriveInfo.GetDrives())
            {
                try
                {
                    if (d.DriveType != DriveType.Fixed || !d.IsReady) continue;
                    string root = d.RootDirectory.FullName;
                    long gamesBytes = games.Where(g => !string.IsNullOrEmpty(g.InstallDir) && g.InstallDir.StartsWith(root, StringComparison.OrdinalIgnoreCase)).Sum(g => g.SizeBytes);
                    if (gamesBytes == 0 && !root.StartsWith("C", StringComparison.OrdinalIgnoreCase)) continue;
                    double total = d.TotalSize, free = d.AvailableFreeSpace, used = total - free;
                    var card = new Border { Width = 330, CornerRadius = new CornerRadius(20), Background = Dim(0.06), Padding = new Thickness(20, 16, 20, 18), Margin = new Thickness(0, 0, 14, 0) };
                    var sp = new StackPanel();
                    var t = new DockPanel();
                    var name = new TextBlock { Text = root.TrimEnd('\\') + "  " + GameInfo.Size((long)total), FontSize = 21, FontWeight = FontWeights.SemiBold };
                    var freeText = new TextBlock { Text = GameInfo.Size((long)free) + " free", FontSize = 18, Foreground = free / total < 0.1 ? new SolidColorBrush(Color.FromRgb(255, 130, 120)) : Dim(0.6), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom };
                    DockPanel.SetDock(freeText, Dock.Right);
                    t.Children.Add(freeText); t.Children.Add(name);
                    sp.Children.Add(t);
                    // bar: games | other | free
                    var bar = new Grid { Height = 10, Margin = new Thickness(0, 12, 0, 10), ClipToBounds = true };
                    bar.Children.Add(new Border { CornerRadius = new CornerRadius(5), Background = Dim(0.1) });
                    var fill = new Grid();
                    fill.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.0001, gamesBytes / total), GridUnitType.Star) });
                    fill.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.0001, (used - gamesBytes) / total), GridUnitType.Star) });
                    fill.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.0001, free / total), GridUnitType.Star) });
                    var ga = new Border { Background = new LinearGradientBrush(Accent, Accent2, 0), CornerRadius = new CornerRadius(5, 0, 0, 5) };
                    var ot = new Border { Background = Dim(0.35) };
                    Grid.SetColumn(ot, 1);
                    fill.Children.Add(ga); fill.Children.Add(ot);
                    bar.Children.Add(fill);
                    sp.Children.Add(bar);
                    sp.Children.Add(new TextBlock { Text = "Games " + GameInfo.Size(gamesBytes) + "  ·  other " + GameInfo.Size((long)Math.Max(0, used - gamesBytes)), FontSize = 16, Foreground = Dim(0.5) });
                    card.Child = sp;
                    row.Children.Add(card);
                }
                catch { }
            }
            return row;
        }

        static string Ago(DateTime? utc)
        {
            if (!utc.HasValue) return "Not played yet";
            var d = DateTime.UtcNow - utc.Value;
            if (d.TotalDays < 1) return "Played today";
            if (d.TotalDays < 2) return "Played yesterday";
            if (d.TotalDays < 14) return "Played " + (int)d.TotalDays + " days ago";
            if (d.TotalDays < 60) return "Played " + (int)(d.TotalDays / 7) + " weeks ago";
            if (d.TotalDays < 365) return "Played " + (int)(d.TotalDays / 30) + " months ago";
            return "Played over a year ago";
        }

        void OpenStorage(int at)
        {
            var items = new List<MenuEntry>();
            var backups = SaveBackups.All();
            items.Add(new MenuEntry("Save backups", backups.Count == 0 ? "None yet. Saves are backed up when you uninstall a game." : backups.Count + " backups  ·  " + GameInfo.Size(backups.Sum(b => b.ZipBytes)), () => OpenBackups(0))
                .I("").V(backups.Count.ToString()));
            long trailerBytes = Trailers.CacheBytes();
            if (trailerBytes > 0)
                items.Add(new MenuEntry("Trailer previews", "Kept so they play instantly  ·  select to clear", () =>
                {
                    StopTrailer(); Trailers.Clear(); Toast("Trailer previews cleared"); OpenStorage(1);
                }).I("").V(GameInfo.Size(trailerBytes)));
            var games = lib.Games.Where(g => g.SizeBytes > 0).OrderByDescending(g => g.SizeBytes).ToList();
            foreach (var g in games)
            {
                var gg = g;
                bool stale = !g.LastPlayed.HasValue || (DateTime.UtcNow - g.LastPlayed.Value).TotalDays > 30;
                string drive = string.IsNullOrEmpty(g.InstallDir) ? "" : "  ·  " + Path.GetPathRoot(g.InstallDir).TrimEnd('\\').ToUpperInvariant();
                items.Add(new MenuEntry(g.Name, Ago(g.LastPlayed) + drive + (stale && g.SizeBytes > 10L * 1073741824 ? "  ·  could free up space" : ""), () => StartUninstall(gg))
                    .I(stale ? "" : "").V(GameInfo.Size(g.SizeBytes)));
            }
            long total = games.Sum(g => g.SizeBytes);
            nextMenuExtra = DriveCards();
            ShowMenu("Storage", "Your games use " + GameInfo.Size(total) + ". Select a game to uninstall it.", items, at, () => OpenMainMenu(2), null, "");
        }

        void OpenBackups(int at)
        {
            var items = new List<MenuEntry>();
            foreach (var b in SaveBackups.All())
            {
                var bb = b;
                items.Add(new MenuEntry(b.Game, b.Created.ToString("MMMM d, yyyy  h:mm tt") + "  ·  " + b.Folders.Count + (b.Folders.Count == 1 ? " folder" : " folders"), () => OpenBackup(bb))
                    .I("").V(GameInfo.Size(b.ZipBytes)));
            }
            if (items.Count == 0) items.Add(new MenuEntry("No backups yet", "Saves are backed up when you uninstall a game", () => OpenStorage(0)).I(""));
            ShowMenu("Save backups", "Kept in " + SaveBackups.Dir, items, at, () => OpenStorage(0), null, "");
        }

        void OpenBackup(SaveBackupInfo b)
        {
            var items = new List<MenuEntry>
            {
                new MenuEntry("Restore these saves", "Puts them back where they were. What's there now is backed up first.", () => RestoreBackup(b)).I(""),
                new MenuEntry("Show the file", b.ZipPath, () => { CloseOverlay(); try { Process.Start("explorer.exe", "/select,\"" + b.ZipPath + "\""); } catch { } }).I(""),
                new MenuEntry("Delete this backup", "Frees " + GameInfo.Size(b.ZipBytes) + ". This can't be undone.", () =>
                {
                    ShowMenu("Delete this backup?", b.Game + "  ·  " + b.Created.ToString("MMMM d") + ". This can't be undone.", new List<MenuEntry>
                    {
                        new MenuEntry("Keep it", null, () => OpenBackup(b)).I(""),
                        new MenuEntry("Delete backup", null, () => { SaveBackups.Delete(b); Toast("Backup deleted"); OpenBackups(0); }).I(""),
                    }, 0, () => OpenBackup(b), null, "");
                }).I(""),
            };
            ShowMenu(b.Game, "Backed up " + b.Created.ToString("MMMM d, yyyy  h:mm tt") + "  ·  " + string.Join(",  ", b.Folders.Select(Place)), items, 0, () => OpenBackups(0), null, "");
        }

        void RestoreBackup(SaveBackupInfo b)
        {
            CloseOverlay();
            Toast("Restoring saves for " + b.Game + "…");
            Task.Run(() => SaveBackups.Restore(b)).ContinueWith(t =>
            {
                if (t.Exception != null) { Log.Error(t.Exception); Toast("Couldn't restore the saves: " + t.Exception.InnerException.Message); return; }
                Toast("Saves restored for " + b.Game + "  ·  " + t.Result + " files");
            }, TaskScheduler.FromCurrentSynchronizationContext());
        }

        // ================================================================ versions

        void OpenVersions(int back)
        {
            var items = new List<MenuEntry>();
            var saved = AppVersion.Saved();
            if (!saved.Contains(AppVersion.Current)) saved.Insert(0, AppVersion.Current);
            foreach (var v in saved)
            {
                int vv = v;
                bool cur = v == AppVersion.Current;
                items.Add(new MenuEntry("Version " + v + (cur ? "  (this one)" : ""), cur ? "You're using this version" : VersionBlurb(v), () =>
                {
                    if (cur) { Sfx.Play(Snd.Bump); return; }
                    ConfirmSwitchVersion(vv, back);
                }).I(cur ? "" : ""));
            }
            ShowMenu("Versions", "Switch to another version of GameShelf any time. Your games, play time and save backups stay.", items, 0, () => OpenSettings(back), null, "");
        }

        static string VersionBlurb(int v)
        {
            if (v == 1) return "Before graphics card boost, trailers, search, storage, save backups and light bar";
            return "Switch to version " + v;
        }

        void ConfirmSwitchVersion(int v, int back)
        {
            var script = Path.Combine(AppVersion.InstallDir ?? "", "Switch-GameShelfVersion.ps1");
            if (!File.Exists(script)) { Toast("The version switcher isn't installed"); return; }
            ShowMenu("Go to version " + v + "?", v < AppVersion.Current
                ? "GameShelf closes and reopens as version " + v + ". The graphics card and power settings version 2 made are put back. Your library, play time and save backups stay."
                : "GameShelf closes and reopens as version " + v + ".",
                new List<MenuEntry>
                {
                    new MenuEntry("Stay on version " + AppVersion.Current, null, () => OpenVersions(back)).I(""),
                    new MenuEntry("Switch to version " + v, null, () =>
                    {
                        try
                        {
                            Process.Start(new ProcessStartInfo("powershell.exe", "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"" + script + "\" -Version " + v + " -Open")
                            { UseShellExecute = false, CreateNoWindow = true });
                            Store.Save(lib);
                            Close();   // the switcher closes the background helper itself and starts it again on the chosen version
                        }
                        catch (Exception ex) { Log.Error(ex); Toast("Couldn't switch: " + ex.Message); }
                    }).I(""),
                }, 0, () => OpenVersions(back), null, "");
        }

        // ================================================================ start-up work for version 2

        void StartV2()
        {
            BuildTrailerLayer();
            if (snapshotPath != null) return;
            SetupAutoDetect();
            KeepLightbar(2500, 6000, 10000);
            if (lib.AutoDetect)
            {
                // a quiet look for new or removed games a few seconds after opening, once everything has settled
                var first = new DispatcherTimer { Interval = TimeSpan.FromSeconds(6) };
                first.Tick += (s, e) => { first.Stop(); QuietScan(); };
                first.Start();
            }
            var games = lib.Games.ToList();
            bool gpu = lib.GpuBoost;
            Task.Run(() =>
            {
                try
                {
                    if (gpu) PcBoost.ApplyGpu(games);
                    // a game that crashed (or a PC that restarted mid-game) could leave "Best performance" on
                    var ch = SystemChanges.Load();
                    if (ch.PowerBoostActive && !PcBoost.WatcherRunning()) PcBoost.EndGame();
                }
                catch (Exception ex) { Log.Error(ex); }
            });
            Activated += (s, e) =>
            {
                ScheduleTrailer();
                KeepLightbar(400, 3000);
                if (lib.AutoDetect && (DateTime.UtcNow - lastQuietScan).TotalMinutes > 15) QuietScan();
            };
            Deactivated += (s, e) => StopTrailer();
        }
    }
}
