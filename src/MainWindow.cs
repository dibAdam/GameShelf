using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Rectangle = System.Windows.Shapes.Rectangle;
using Ellipse = System.Windows.Shapes.Ellipse;
using WinForms = System.Windows.Forms;

namespace GameShelf
{
    static class Img
    {
        static readonly Dictionary<string, BitmapSource> cache = new Dictionary<string, BitmapSource>(StringComparer.OrdinalIgnoreCase);
        static readonly object gate = new object();

        public static BitmapSource Load(string path, int width)
        {
            if (!Util.Exists(path)) return null;
            string key = path + "|" + width;
            bool cacheable = width <= 700;
            if (cacheable)
            {
                lock (gate)
                {
                    BitmapSource c;
                    if (cache.TryGetValue(key, out c)) return c;
                }
            }
            try
            {
                var bi = new BitmapImage();
                using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                {
                    bi.BeginInit();
                    bi.CacheOption = BitmapCacheOption.OnLoad;
                    bi.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
                    if (width > 0) bi.DecodePixelWidth = width;
                    bi.StreamSource = fs;
                    bi.EndInit();
                }
                bi.Freeze();
                if (cacheable) lock (gate) cache[key] = bi;
                else lock (gate)
                {
                    // big background images: keep the last few so flicking back and forth doesn't
                    // decode them again (and doesn't churn memory, which causes stutters)
                    cache[key] = bi;
                    recentBig.Remove(key);
                    recentBig.Add(key);
                    while (recentBig.Count > 5) { cache.Remove(recentBig[0]); recentBig.RemoveAt(0); }
                }
                return bi;
            }
            catch { return null; }
        }

        static readonly List<string> recentBig = new List<string>();

        public static long CacheBytes() { lock (gate) return cache.Values.Sum(b => (long)b.PixelWidth * b.PixelHeight * 4); }
        public static int CacheCount() { lock (gate) return cache.Count; }

        public static BitmapSource Cached(string path, int width)
        {
            if (path == null) return null;
            lock (gate)
            {
                BitmapSource c;
                return cache.TryGetValue(path + "|" + width, out c) ? c : null;
            }
        }

        // A tiny, pre-blurred copy of an image. Stretched over the screen it looks like a heavy blur,
        // without a blur effect that would have to be recomputed on every frame.
        public static BitmapSource Blurred(string path)
        {
            string key = path + "|blur";
            lock (gate)
            {
                BitmapSource c;
                if (cache.TryGetValue(key, out c)) return c;
            }
            var src = Load(path, 64);
            if (src == null) return null;
            try
            {
                var conv = new FormatConvertedBitmap(src, PixelFormats.Pbgra32, null, 0);
                int w = conv.PixelWidth, h = conv.PixelHeight, stride = w * 4;
                var px = new byte[stride * h];
                conv.CopyPixels(px, stride, 0);
                var tmp = new byte[px.Length];
                for (int pass = 0; pass < 3; pass++)
                {
                    BoxBlur(px, tmp, w, h, 3, true);
                    BoxBlur(tmp, px, w, h, 3, false);
                }
                var outp = BitmapSource.Create(w, h, 96, 96, PixelFormats.Pbgra32, null, px, stride);
                outp.Freeze();
                lock (gate) cache[key] = outp;
                return outp;
            }
            catch { return src; }
        }

        static void BoxBlur(byte[] s, byte[] d, int w, int h, int r, bool horizontal)
        {
            int n = horizontal ? w : h, lines = horizontal ? h : w;
            for (int line = 0; line < lines; line++)
            {
                for (int i = 0; i < n; i++)
                {
                    int sb = 0, sg = 0, sr = 0, sa = 0, cnt = 0;
                    for (int k = -r; k <= r; k++)
                    {
                        int j = Math.Max(0, Math.Min(n - 1, i + k));
                        int idx = horizontal ? (line * w + j) * 4 : (j * w + line) * 4;
                        sb += s[idx]; sg += s[idx + 1]; sr += s[idx + 2]; sa += s[idx + 3]; cnt++;
                    }
                    int o = horizontal ? (line * w + i) * 4 : (i * w + line) * 4;
                    d[o] = (byte)(sb / cnt); d[o + 1] = (byte)(sg / cnt); d[o + 2] = (byte)(sr / cnt); d[o + 3] = (byte)(sa / cnt);
                }
            }
        }
    }

    class Tile
    {
        public GameEntry Game;
        public Grid Box;
        public Border Card;
        public Grid Fallback;
        public Border Badge;
        public ScaleTransform Scale;
        public TranslateTransform Shift;
    }

    class MenuEntry
    {
        public string Label, Detail, Icon, Value;
        public int Toggle = -1;   // -1 = not a switch, 0 = off, 1 = on
        public Action Act;
        public MenuEntry(string label, string detail, Action act) { Label = label; Detail = detail; Act = act; }
        public MenuEntry I(string icon) { Icon = icon; return this; }
        public MenuEntry V(string value) { Value = value; return this; }
        public MenuEntry T(bool on) { Toggle = on ? 1 : 0; return this; }
    }

    enum UiState { Main, Menu, Busy, Input, Capture }
    enum Cmd { Left, Right, Up, Down, Accept, Back, Mode, Options, Menu, PageLeft, PageRight }
    enum OverlayAnim { Zoom, Right, Up }

    public partial class MainWindow : Window
    {
        // Layout is designed on a 1920x1080 canvas and scaled to any screen.
        const double RowX = 110, RowY = 150, TileW = 196, TileH = 294, SelW = 252, SelH = 378, Gap = 26;

        static readonly FontFamily UiFont = new FontFamily("Segoe UI Variable Display, Segoe UI");
        static readonly FontFamily IconFont = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
        static readonly Color BaseColor = Color.FromRgb(9, 11, 16);
        static readonly Color DefaultTint = Color.FromArgb(150, 46, 64, 128);

        IEasingFunction ease, smooth, glide;
        bool rapidMove;
        DateTime lastMoveAt;
        Brush darkText, goodBrush;
        ScaleTransform designScale;
        TranslateTransform infoShift, toastShift;
        Border focusRing;
        ScaleTransform focusScale;
        WrapPanel chipsPanel;
        bool overlayOpen;
        SolidColorBrush overlayBg;

        LibraryData lib;
        List<GameEntry> visible = new List<GameEntry>();
        readonly List<Tile> tiles = new List<Tile>();
        int sel;
        bool showHidden, fullScreen = true, running, scanning, artBusy, cancelWait;
        GameEntry runningGame;
        UiState state = UiState.Main;
        readonly string snapshotPath;
        readonly string snapMenu;
        readonly string returnedId;

        Grid root, design, overlay, overlayDesign, heroHost;
        Canvas rowCanvas;
        Image heroA, heroB, logoImg;
        bool heroAFront = true;
        GradientStop tintStop;
        TextBlock titleText, metaText, modeHint, clockText, ctrlText, countText, playText, segXboxText, segPs4Text, toastText;
        TextBlock busyTitle, busySub, busyButtonText;
        Ellipse ctrlDot;
        StackPanel infoPanel, emptyPanel, menuList;
        Border playBtn, segXbox, segPs4, toast;
        TextBox inputBox;
        Action<string> inputDone;
        List<MenuEntry> menuItems;
        int menuSel, heroToken, logoToken;
        DispatcherTimer heroTimer, clockTimer, statusTimer, padTimer, toastTimer;

        // gamepad state
        int padIndex = -1;
        DateTime nextPadScan = DateTime.MinValue, repeatAt;
        ushort prevButtons;
        int heldDir;
        bool cursorHidden;
        Point lastMouse;

        public MainWindow(string snapshot, string snapMenu, string returnedId)
        {
            snapshotPath = snapshot;
            this.snapMenu = snapMenu;
            this.returnedId = returnedId;
            var e = new CubicEase();
            e.EasingMode = EasingMode.EaseOut;
            e.Freeze();
            ease = e;
            // cubic ease-out: responds right away and lands softly, without the snap-then-crawl of steeper curves
            var x = new CubicEase { EasingMode = EasingMode.EaseOut };
            x.Freeze();
            smooth = x;
            // gentler curve for continuous scrolling so back-to-back moves blend into one even glide
            var gl = new QuadraticEase { EasingMode = EasingMode.EaseOut };
            gl.Freeze();
            glide = gl;
            darkText = new SolidColorBrush(Color.FromRgb(12, 13, 16));
            goodBrush = new SolidColorBrush(Color.FromRgb(61, 220, 132));

            Title = "GameShelf";
            Background = new SolidColorBrush(BaseColor);
            FontFamily = UiFont;
            Foreground = Brushes.White;
            TextOptions.SetTextFormattingMode(this, TextFormattingMode.Ideal);
            RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.Linear);
            var icoPath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "app.ico");
            if (File.Exists(icoPath)) { try { Icon = BitmapFrame.Create(new Uri(icoPath)); } catch { } }

            Program.T("ctor");
            lib = Store.Load();
            Program.T("library");
            if (!lib.FoldersInitialized)
            {
                lib.ScanFolders.AddRange(Scanner.DefaultFolders());
                lib.FoldersInitialized = true;
            }

            BuildUI();
            Program.T("ui");

            if (snapshot != null)
            {
                WindowStyle = WindowStyle.None;
                ResizeMode = ResizeMode.NoResize;
                Width = 1920; Height = 1080; Left = -4000; Top = 0;
                ShowInTaskbar = false;
                ShowActivated = false;
            }
            else
            {
                ApplyFullScreen(true);
            }
            Loaded += OnLoaded;
            Activated += (s, a) => { RefreshStatus(); Sfx.SetActive(true); if (padTimer != null) padTimer.Interval = TimeSpan.FromMilliseconds(16); };
            // in the background GameShelf only checks the controller now and then, so it stays out of the way
            Deactivated += (s, a) => { Sfx.SetActive(false); if (padTimer != null) padTimer.Interval = TimeSpan.FromMilliseconds(250); };
            StateChanged += (s, a) => Sfx.SetActive(WindowState != WindowState.Minimized && IsActive);
            Closing += (s, a) => { Store.Save(lib); Sfx.Shutdown(); };
        }

        GameEntry Current { get { return sel >= 0 && sel < visible.Count ? visible[sel] : null; } }

        // ====================================================== startup
        void OnLoaded(object sender, RoutedEventArgs e)
        {
            Program.T("onloaded");
            RebuildTiles(returnedId);
            Program.T("tiles");
            StartTimers();
            PreloadFacts();
            WarmUp();
            Program.T("warm");
            StartV2();
            Program.T("v2");
            Dispatcher.BeginInvoke(new Action(PrewarmUi), DispatcherPriority.ApplicationIdle);
            if (snapshotPath == null)
            {
                Sfx.Volume = Math.Max(0, Math.Min(100, lib.SoundVolume)) / 100f;
                Sfx.Start(!lib.SoundsOff, !lib.MusicOff, true);
                Intro();
            }
            if (returnedId != null)
            {
                var rg = lib.Games.FirstOrDefault(g => g.Id == returnedId);
                if (rg != null) Toast(rg.IsPs4 ? "Welcome back  ·  controller is back in Xbox mode" : "Welcome back");
                Activate();
            }
            if (snapshotPath != null)
            {
                if (snapMenu != null && snapMenu.StartsWith("perf")) { RunPerfTest(); return; }
                if (snapMenu == "options") OpenOptions();
                else if (snapMenu == "settings") OpenSettings(0);
                else if (snapMenu == "capture") StartPadCapture();
                else if (snapMenu == "main") OpenMainMenu();
                else if (snapMenu == "main-bg") { lib.RunInBackground = true; OpenMainMenu(8); }
                else if (snapMenu == "details") ShowDetails(true);
                else if (snapMenu == "uninstall") StartUninstall(Current);
                else if (snapMenu == "storage") OpenStorage(0);
                else if (snapMenu == "search") OpenSearch("el");
                else if (snapMenu == "filters") OpenFilters(-1);
                else if (snapMenu == "versions") OpenVersions(0);
                else if (snapMenu == "library") OpenLibrary(0);
                else if (snapMenu == "settings2") OpenSettings(12);
                else if (snapMenu == "trailer") { var tt = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) }; tt.Tick += (a2, b2) => { tt.Stop(); Activate(); StartTrailer(); }; tt.Start(); }
                else if (snapMenu == "uninstall-confirm") ConfirmUninstall(Uninstaller.Plan(Current, lib), true, 0);
                var t = new DispatcherTimer();
                t.Interval = TimeSpan.FromSeconds(snapMenu == "trailer" ? 30 : 3);
                t.Tick += (a, b) => { t.Stop(); SaveSnapshot(); Close(); };
                t.Start();
                return;
            }
            var ps4Games = lib.Games.Where(g => g.IsPs4).ToList();
            var settings = lib;
            Task.Run(() =>
            {
                try
                {
                    Startup.Apply(settings);  // keeps the startup entry pointing at this copy
                    if (settings.RunInBackground) Agent.Launch();
                    if (!Ds4.Installed) return;
                    Ds4.EnsureProfile();
                    Ds4.EnsureRunning();
                    var st = Ds4.ReadStatus();
                    bool ps4GameRunning = ps4Games.Any(g => Runner.AnyRunning(Runner.WatchNames(g)));
                    if (!ps4GameRunning && st.Profile != null && st.Profile != "Default") Ds4.SetMode(false);
                }
                catch (Exception ex) { Log.Error(ex); }
            });
            if (lib.Games.Count == 0) Scan(); else FetchArtworkAsync();
            MeasureSizes();
        }

        // WPF also does one-time setup the first time it meets a control type, font size or icon (loading
        // templates, laying out glyphs). Build an invisible sample of what menus use so the first menu opens instantly.
        void PrewarmUi()
        {
            try
            {
                var probe = new Grid { Opacity = 0, IsHitTestVisible = false, Width = 1, Height = 1, ClipToBounds = true };
                var sp = new StackPanel();
                sp.Children.Add(new ScrollViewer { Content = new StackPanel(), VerticalScrollBarVisibility = ScrollBarVisibility.Hidden });
                sp.Children.Add(new TextBox());
                foreach (var size in new double[] { 13, 15, 17, 18, 19, 20, 21, 22, 24, 26, 30, 32, 36, 40, 44, 62 })
                {
                    sp.Children.Add(new TextBlock { Text = "0123456789 AaBbCcDdEeFfGgHhIiJjKkLlMmNnOoPpQqRrSsTtUuVvWwXxYyZz:.,\u00B7%#\u2014", FontSize = size });
                    sp.Children.Add(new TextBlock { Text = "AaBbCcDdEeGgHhIiLlMmNnOoPpRrSsTtUuWwYy", FontSize = size, FontWeight = FontWeights.SemiBold });
                    sp.Children.Add(new TextBlock { Text = "\uE72C\uE710\uE8B7\uE713\uE7B3\uED1A\uE7FC\uE740\uE73F\uE8BB\uE7E8\uE768\uE946\uE8AC\uEB9F\uE91B\uE7AC\uE838\uE74D\uE76C\uE994\uE767\uEC4F\uE896\uE9F5\uE765\uE70F\uE916\uE823\uE9D2\uE734\uEDA2\uE787\uE8F1", FontFamily = IconFont, FontSize = size });
                }
                probe.Children.Add(sp);
                Grid.SetColumnSpan(probe, 1);
                root.Children.Add(probe);
                probe.UpdateLayout();
                Dispatcher.BeginInvoke(new Action(() => root.Children.Remove(probe)), DispatcherPriority.ApplicationIdle);
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        // .NET compiles each piece of code the first time it runs, which makes the first menu, first info page
        // etc. hitch. Compile everything up front on a background thread instead.
        static void WarmUp()
        {
            var t = new System.Threading.Thread(() =>
            {
                try
                {
                    foreach (var type in typeof(MainWindow).Assembly.GetTypes())
                    {
                        if (type.IsGenericTypeDefinition) continue;
                        foreach (var m in type.GetMethods(System.Reflection.BindingFlags.DeclaredOnly | System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic))
                        {
                            if (m.IsAbstract || m.ContainsGenericParameters || m.GetMethodBody() == null) continue;
                            try { System.Runtime.CompilerServices.RuntimeHelpers.PrepareMethod(m.MethodHandle); } catch { }
                        }
                        foreach (var c in type.GetConstructors(System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic))
                            try { System.Runtime.CompilerServices.RuntimeHelpers.PrepareMethod(c.MethodHandle); } catch { }
                    }
                }
                catch { }
            });
            t.IsBackground = true;
            t.Priority = System.Threading.ThreadPriority.Lowest;
            t.Start();
        }

        // Tiles glide in from the right and the info fades up, once, when GameShelf opens.
        void Intro()
        {
            for (int i = 0; i < tiles.Count; i++)
            {
                if (i < sel || i > sel + 8) continue;
                var t = tiles[i];
                var delay = TimeSpan.FromMilliseconds(80 + (i - sel) * 45);
                double x = t.Shift.X;
                t.Shift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(x + 260, x, TimeSpan.FromMilliseconds(900)) { BeginTime = delay, EasingFunction = smooth });
                t.Box.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(500)) { BeginTime = delay });
            }
            focusRing.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(500)) { BeginTime = TimeSpan.FromMilliseconds(250) });
            infoPanel.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(500)) { BeginTime = TimeSpan.FromMilliseconds(200) });
            infoShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(30, 0, TimeSpan.FromMilliseconds(800)) { BeginTime = TimeSpan.FromMilliseconds(200), EasingFunction = smooth });
            design.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(400)));
        }

        void SaveSnapshot()
        {
            try
            {
                var el = (FrameworkElement)Content;
                var rtb = new RenderTargetBitmap((int)el.ActualWidth, (int)el.ActualHeight, 96, 96, PixelFormats.Pbgra32);
                rtb.Render(el);
                var enc = new PngBitmapEncoder();
                enc.Frames.Add(BitmapFrame.Create(rtb));
                using (var fs = File.Create(snapshotPath)) enc.Save(fs);
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        void StartTimers()
        {
            clockTimer = new DispatcherTimer();
            clockTimer.Interval = TimeSpan.FromSeconds(10);
            clockTimer.Tick += (s, e) => UpdateClock();
            clockTimer.Start();
            UpdateClock();

            statusTimer = new DispatcherTimer();
            statusTimer.Interval = TimeSpan.FromSeconds(3);
            statusTimer.Tick += (s, e) => RefreshStatus();
            statusTimer.Start();
            RefreshStatus();

            heroTimer = new DispatcherTimer();
            heroTimer.Interval = TimeSpan.FromMilliseconds(140);
            heroTimer.Tick += (s, e) => { heroTimer.Stop(); UpdateHero(); };

            padTimer = new DispatcherTimer(DispatcherPriority.Input);
            padTimer.Interval = TimeSpan.FromMilliseconds(16);
            padTimer.Tick += (s, e) => PadTick();
            padTimer.Start();
        }

        void UpdateClock() { clockText.Text = DateTime.Now.ToString("h:mm tt"); }

        // ====================================================== UI construction
        static Brush Dim(double a) { return new SolidColorBrush(Color.FromArgb((byte)(a * 255), 255, 255, 255)); }

        static LinearGradientBrush Lin(double x1, double y1, double x2, double y2, params object[] stops)
        {
            var b = new LinearGradientBrush();
            b.StartPoint = new Point(x1, y1);
            b.EndPoint = new Point(x2, y2);
            for (int i = 0; i + 1 < stops.Length; i += 2) b.GradientStops.Add(new GradientStop((Color)stops[i], (double)stops[i + 1]));
            return b;
        }

        static Color Shade(byte a) { return Color.FromArgb(a, BaseColor.R, BaseColor.G, BaseColor.B); }

        void BuildUI()
        {
            root = new Grid();
            root.Background = new SolidColorBrush(BaseColor);
            root.ClipToBounds = true;

            var tint = new RadialGradientBrush();
            tint.Center = new Point(0.78, 0.25);
            tint.GradientOrigin = new Point(0.78, 0.25);
            tint.RadiusX = 0.85; tint.RadiusY = 1.0;
            tintStop = new GradientStop(DefaultTint, 0);
            tint.GradientStops.Add(tintStop);
            tint.GradientStops.Add(new GradientStop(Color.FromArgb(0, 0, 0, 0), 1));
            root.Children.Add(new Rectangle { Fill = tint });

            heroHost = new Grid();
            heroHost.VerticalAlignment = VerticalAlignment.Top;
            heroShift = new TranslateTransform();
            heroHost.RenderTransform = heroShift;
            heroA = MakeHero(); heroB = MakeHero();
            heroHost.Children.Add(heroA); heroHost.Children.Add(heroB);
            // fade the artwork into the background with a gradient on top (an opacity mask would need an
            // extra full-screen pass on every frame)
            var heroFade = new Rectangle { IsHitTestVisible = false, Fill = Lin(0, 0, 0, 1, Shade(0), 0.0, Shade(0), 0.45, Shade(255), 1.0) };
            Panel.SetZIndex(heroFade, 2);
            heroHost.Children.Add(heroFade);
            root.Children.Add(heroHost);
            root.SizeChanged += (s, e) => { heroHost.Height = e.NewSize.Height * 0.82; };

            // scrims keep text readable on top of any artwork
            root.Children.Add(new Rectangle { Fill = Lin(0, 0.5, 1, 0.5, Shade(240), 0.0, Shade(170), 0.38, Shade(40), 0.75, Shade(10), 1.0) });
            root.Children.Add(new Rectangle { Fill = Lin(0.5, 0, 0.5, 1, Shade(170), 0.0, Shade(0), 0.22, Shade(0), 0.45, Shade(235), 0.78, Shade(255), 1.0) });
            dimScrim = new Rectangle { Fill = new SolidColorBrush(Shade(255)), Opacity = 0, IsHitTestVisible = false };
            root.Children.Add(dimScrim);

            design = new Grid { Width = 1920, Height = 1080, RenderTransformOrigin = new Point(0.5, 0.5) };
            designScale = new ScaleTransform(1, 1);
            design.RenderTransform = designScale;
            root.Children.Add(new Viewbox { Stretch = Stretch.Uniform, Child = design });

            // everything that scrolls (the shelf and the game page below it) lives on one tall page
            var pageHost = new Canvas { Width = 1920, Height = 1080 };
            page = new Grid { Width = 1920, Height = 2000 };
            pageShift = new TranslateTransform();
            page.RenderTransform = pageShift;
            pageHost.Children.Add(page);
            design.Children.Add(pageHost);

            BuildRow();
            BuildInfo();
            BuildEmpty();
            BuildDetails();
            topScrim = new Rectangle { Height = 190, VerticalAlignment = VerticalAlignment.Top, Opacity = 0, IsHitTestVisible = false, Fill = Lin(0.5, 0, 0.5, 1, Shade(250), 0.0, Shade(220), 0.55, Shade(0), 1.0) };
            design.Children.Add(topScrim);
            var bottomScrim = new Rectangle { Height = 150, VerticalAlignment = VerticalAlignment.Bottom, IsHitTestVisible = false, Fill = Lin(0.5, 0, 0.5, 1, Shade(0), 0.0, Shade(200), 0.6, Shade(235), 1.0) };
            design.Children.Add(bottomScrim);
            BuildTopBar();
            BuildHints();

            // only the dark backdrop fades (fading the whole overlay as one layer costs an extra full-screen pass per frame)
            overlayBg = new SolidColorBrush(Color.FromArgb(185, 4, 5, 8)) { Opacity = 0 };
            overlay = new Grid { Background = overlayBg, Visibility = Visibility.Collapsed };
            overlayDesign = new Grid { Width = 1920, Height = 1080 };
            overlay.Children.Add(new Viewbox { Stretch = Stretch.Uniform, Child = overlayDesign });
            root.Children.Add(overlay);

            var toastDesign = new Grid { Width = 1920, Height = 1080, IsHitTestVisible = false };
            toast = new Border
            {
                CornerRadius = new CornerRadius(18),
                Background = new SolidColorBrush(Color.FromArgb(240, 30, 33, 41)),
                BorderBrush = Dim(0.1), BorderThickness = new Thickness(1),
                Padding = new Thickness(28, 18, 28, 18),
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(0, 0, 110, 120), Opacity = 0, MaxWidth = 760
            };
            toastText = new TextBlock { FontSize = 22, TextWrapping = TextWrapping.Wrap };
            toast.Child = toastText;
            toastShift = new TranslateTransform();
            toast.RenderTransform = toastShift;
            toastDesign.Children.Add(toast);
            root.Children.Add(new Viewbox { Stretch = Stretch.Uniform, Child = toastDesign, IsHitTestVisible = false });
            toastTimer = new DispatcherTimer();
            toastTimer.Interval = TimeSpan.FromSeconds(3.4);
            toastTimer.Tick += (s, e) => { toastTimer.Stop(); Fade(toast, 0, 300, null); };

            Content = root;
        }

        Image MakeHero()
        {
            return new Image
            {
                Stretch = Stretch.UniformToFill,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Top,
                Opacity = 0
            };
        }

        void BuildTopBar()
        {
            var left = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(RowX, 52, 0, 0), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top };
            left.Children.Add(new TextBlock { Text = "GameShelf", FontSize = 30, FontWeight = FontWeights.SemiBold });
            countText = new TextBlock { FontSize = 22, Foreground = Dim(0.55), Margin = new Thickness(18, 0, 0, 3), VerticalAlignment = VerticalAlignment.Bottom };
            left.Children.Add(countText);
            design.Children.Add(left);

            var right = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 44, RowX, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top };
            var chip = new Border { CornerRadius = new CornerRadius(26), Background = Dim(0.11), Padding = new Thickness(20, 12, 22, 12), VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Hand };
            var cs = new StackPanel { Orientation = Orientation.Horizontal };
            ctrlDot = new Ellipse { Width = 10, Height = 10, Fill = Dim(0.35), Margin = new Thickness(0, 0, 12, 0), VerticalAlignment = VerticalAlignment.Center };
            cs.Children.Add(ctrlDot);
            cs.Children.Add(new TextBlock { Text = "\uE7FC", FontFamily = IconFont, FontSize = 22, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0) });
            ctrlText = new TextBlock { FontSize = 20, VerticalAlignment = VerticalAlignment.Center, Text = "Checking controller\u2026" };
            cs.Children.Add(ctrlText);
            chip.Child = cs;
            chip.MouseLeftButtonUp += (s, e) =>
            {
                if (Ds4.Installed && !Ds4.Running) { Toast("Starting DS4Windows\u2026"); Task.Run(() => Ds4.EnsureRunning()); }
            };
            right.Children.Add(chip);
            clockText = new TextBlock { FontSize = 30, FontWeight = FontWeights.Medium, Margin = new Thickness(34, 0, 28, 0), VerticalAlignment = VerticalAlignment.Center };
            right.Children.Add(clockText);
            right.Children.Add(RoundButton("\uE700", 56, OpenMainMenu));
            design.Children.Add(right);
        }

        void BuildRow()
        {
            rowCanvas = new Canvas { HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Width = 1920, Height = SelH + 20, Margin = new Thickness(0, RowY, 0, 0) };
            page.Children.Add(rowCanvas);

            // one focus ring that stays put; the tiles slide underneath it
            focusScale = new ScaleTransform(1, 1);
            // the glow is two soft outlines instead of a blur effect: it looks the same and costs nothing to draw
            var inner = new Border { CornerRadius = new CornerRadius(25), BorderBrush = Brushes.White, BorderThickness = new Thickness(3.5) };
            var mid = new Border { CornerRadius = new CornerRadius(28), BorderBrush = new SolidColorBrush(Color.FromArgb(70, 255, 255, 255)), BorderThickness = new Thickness(3), Child = inner };
            focusRing = new Border
            {
                Width = SelW + 30, Height = SelH + 30, CornerRadius = new CornerRadius(31),
                BorderBrush = new SolidColorBrush(Color.FromArgb(28, 255, 255, 255)), BorderThickness = new Thickness(3), IsHitTestVisible = false,
                RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = focusScale, Child = mid
            };
            Canvas.SetLeft(focusRing, RowX - 15);
            Canvas.SetTop(focusRing, -15);
            Panel.SetZIndex(focusRing, 5);
            rowCanvas.Children.Add(focusRing);
        }

        void PopFocus()
        {
            var a = new DoubleAnimation(1.035, 1, TimeSpan.FromMilliseconds(420)) { EasingFunction = smooth };
            focusScale.BeginAnimation(ScaleTransform.ScaleXProperty, a);
            focusScale.BeginAnimation(ScaleTransform.ScaleYProperty, a);
        }

        void BuildInfo()
        {
            infoShift = new TranslateTransform();
            infoPanel = new StackPanel { Margin = new Thickness(RowX, RowY + SelH + 34, 0, 0), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, RenderTransform = infoShift };

            var titleBox = new Grid { Height = 130, Width = 1300, HorizontalAlignment = HorizontalAlignment.Left };
            logoImg = new Image { MaxHeight = 122, MaxWidth = 560, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom, Stretch = Stretch.Uniform, Visibility = Visibility.Collapsed };
            titleText = new TextBlock { FontSize = 58, FontWeight = FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Bottom };
            titleBox.Children.Add(logoImg);
            titleBox.Children.Add(titleText);
            infoPanel.Children.Add(titleBox);

            metaText = new TextBlock { FontSize = 22, Foreground = Dim(0.68), Margin = new Thickness(2, 14, 0, 0) };
            infoPanel.Children.Add(metaText);
            chipsPanel = new WrapPanel { Margin = new Thickness(0, 16, 0, 0), MaxWidth = 1300, MaxHeight = 40, HorizontalAlignment = HorizontalAlignment.Left, ClipToBounds = true };
            infoPanel.Children.Add(chipsPanel);

            var buttons = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 26, 0, 0) };
            playBtn = new Border { Height = 76, MinWidth = 250, CornerRadius = new CornerRadius(38), Background = Brushes.White, Cursor = Cursors.Hand, Padding = new Thickness(40, 0, 46, 0) };
            var pp = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            pp.Children.Add(new TextBlock { Text = "\uE768", FontFamily = IconFont, FontSize = 24, Foreground = darkText, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 16, 0) });
            playText = new TextBlock { Text = "Play", FontSize = 28, FontWeight = FontWeights.SemiBold, Foreground = darkText, VerticalAlignment = VerticalAlignment.Center };
            pp.Children.Add(playText);
            playBtn.Child = pp;
            playBtn.MouseLeftButtonUp += (s, e) => Play();
            HoverFade(playBtn);
            buttons.Children.Add(playBtn);

            var seg = new Border { Height = 76, CornerRadius = new CornerRadius(38), Background = Dim(0.13), Margin = new Thickness(22, 0, 0, 0), Padding = new Thickness(6) };
            var segPanel = new StackPanel { Orientation = Orientation.Horizontal };
            segXbox = Segment("Xbox mode", out segXboxText, () => SetMode("Xbox"));
            segPs4 = Segment("PS4 mode", out segPs4Text, () => SetMode("PS4"));
            segPanel.Children.Add(segXbox);
            segPanel.Children.Add(segPs4);
            seg.Child = segPanel;
            buttons.Children.Add(seg);

            var more = RoundButton("\uE712", 76, OpenOptions);
            more.Margin = new Thickness(22, 0, 0, 0);
            buttons.Children.Add(more);
            infoPanel.Children.Add(buttons);

            modeHint = new TextBlock { FontSize = 20, Foreground = Dim(0.55), Margin = new Thickness(4, 20, 0, 0), TextWrapping = TextWrapping.Wrap, MaxWidth = 980, HorizontalAlignment = HorizontalAlignment.Left };
            infoPanel.Children.Add(modeHint);
            page.Children.Add(infoPanel);
        }

        // genre / year / score / size pills under the title
        void UpdateChips(GameEntry g)
        {
            chipsPanel.Children.Clear();
            if (g == null) return;
            if (g.Metacritic > 0)
            {
                var c = g.Metacritic >= 75 ? Color.FromRgb(102, 204, 51) : g.Metacritic >= 50 ? Color.FromRgb(255, 204, 51) : Color.FromRgb(255, 80, 80);
                var b = new Border { CornerRadius = new CornerRadius(15), Padding = new Thickness(12, 5, 13, 6), Margin = new Thickness(0, 0, 10, 0), Background = new SolidColorBrush(c) };
                b.Child = new TextBlock { Text = g.Metacritic + "  Metacritic", FontSize = 17, FontWeight = FontWeights.SemiBold, Foreground = darkText };
                chipsPanel.Children.Add(b);
            }
            var year = Regex.Match(g.ReleaseDate ?? "", @"(19|20)\d\d");
            if (year.Success) chipsPanel.Children.Add(Chip("", year.Value, false));
            if (g.Genres != null) foreach (var x in g.Genres.Take(3)) chipsPanel.Children.Add(Chip(null, x, false));
            if (g.SizeBytes > 0) chipsPanel.Children.Add(Chip("", GameInfo.Size(g.SizeBytes), false));
            if (g.ControllerSupport == "full") chipsPanel.Children.Add(Chip("", "Controller ready", true));
            chipsPanel.Visibility = chipsPanel.Children.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        void BuildEmpty()
        {
            emptyPanel = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
            emptyPanel.Children.Add(new TextBlock { Text = "\uE7FC", FontFamily = IconFont, FontSize = 72, Opacity = 0.5, HorizontalAlignment = HorizontalAlignment.Center });
            emptyPanel.Children.Add(new TextBlock { Text = "No games yet", FontSize = 46, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 24, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
            emptyPanel.Children.Add(new TextBlock { Text = "Scan your PC, or add a game folder from the menu.", FontSize = 24, Foreground = Dim(0.6), Margin = new Thickness(0, 12, 0, 34), HorizontalAlignment = HorizontalAlignment.Center });
            var b = PillButton("Scan for games", Scan, true);
            b.HorizontalAlignment = HorizontalAlignment.Center;
            emptyPanel.Children.Add(b);
            var host = new Grid { Height = 1080, VerticalAlignment = VerticalAlignment.Top };
            host.Children.Add(emptyPanel);
            page.Children.Add(host);
        }

        void BuildHints()
        {
            hintsMain = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(RowX, 0, 0, 46), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom };
            hintsMain.Children.Add(Hint("\u2715", "Play"));
            hintsMain.Children.Add(Hint("\u25B3", "Controller mode"));
            hintsMain.Children.Add(Hint("\u25A1", "Options"));
            hintsMain.Children.Add(Hint("\u2193", "Game info"));
            hintsMain.Children.Add(Hint("\u2630", "Menu"));
            design.Children.Add(hintsMain);
            hintsDetails = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(RowX, 0, 0, 46), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom, Visibility = Visibility.Collapsed };
            hintsDetails.Children.Add(Hint("\u2715", "Play"));
            hintsDetails.Children.Add(Hint("\u25CB", "Back"));
            hintsDetails.Children.Add(Hint("\u2194", "Other games"));
            hintsDetails.Children.Add(Hint("\u25A1", "Options"));
            design.Children.Add(hintsDetails);
            keyHint = new TextBlock
            {
                Text = "Keyboard:  Enter play  \u00B7  \u2193 details  \u00B7  Y mode  \u00B7  O options  \u00B7  Esc menu",
                FontSize = 18, Foreground = Dim(0.38),
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(0, 0, RowX, 52)
            };
            design.Children.Add(keyHint);
        }

        FrameworkElement Hint(string symbol, string label)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 38, 0) };
            var c = new Border { Width = 38, Height = 38, CornerRadius = new CornerRadius(19), BorderBrush = Dim(0.55), BorderThickness = new Thickness(2), VerticalAlignment = VerticalAlignment.Center };
            c.Child = new TextBlock { Text = symbol, FontSize = 17, FontFamily = new FontFamily("Segoe UI Symbol"), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            sp.Children.Add(c);
            sp.Children.Add(new TextBlock { Text = label, FontSize = 20, Foreground = Dim(0.75), Margin = new Thickness(12, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center });
            return sp;
        }

        Border RoundButton(string glyph, double size, Action click)
        {
            var b = new Border { Width = size, Height = size, CornerRadius = new CornerRadius(size / 2), Background = Dim(0.13), Cursor = Cursors.Hand };
            b.Child = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = size * 0.36, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            b.MouseEnter += (s, e) => b.Background = Dim(0.24);
            b.MouseLeave += (s, e) => b.Background = Dim(0.13);
            b.MouseLeftButtonUp += (s, e) => { if (state == UiState.Main) click(); };
            return b;
        }

        Border PillButton(string text, Action click, bool primary)
        {
            var b = new Border { Height = 66, CornerRadius = new CornerRadius(33), Padding = new Thickness(38, 0, 38, 0), Cursor = Cursors.Hand, Background = primary ? (Brush)Brushes.White : Dim(0.15) };
            var tb = new TextBlock { Text = text, FontSize = 23, FontWeight = FontWeights.SemiBold, Foreground = primary ? darkText : Brushes.White, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
            b.Child = tb;
            b.MouseLeftButtonUp += (s, e) => click();
            HoverFade(b);
            return b;
        }

        Border Segment(string label, out TextBlock text, Action click)
        {
            var b = new Border { CornerRadius = new CornerRadius(32), Padding = new Thickness(30, 0, 30, 0), Cursor = Cursors.Hand, Background = Brushes.Transparent };
            var tb = new TextBlock { Text = label, FontSize = 22, FontWeight = FontWeights.Medium, VerticalAlignment = VerticalAlignment.Center };
            b.Child = tb;
            b.MouseLeftButtonUp += (s, e) => { if (state == UiState.Main) click(); };
            text = tb;
            return b;
        }

        void PaintSegment(Border b, TextBlock t, bool on)
        {
            b.Background = on ? (Brush)Brushes.White : Brushes.Transparent;
            t.Foreground = on ? darkText : Brushes.White;
        }

        static void HoverFade(Border b)
        {
            b.MouseEnter += (s, e) => b.Opacity = 0.86;
            b.MouseLeave += (s, e) => b.Opacity = 1;
        }

        // ====================================================== tiles
        static Color Hsv(double h, double s, double v, byte a)
        {
            double c = v * s, x = c * (1 - Math.Abs(h / 60 % 2 - 1)), m = v - c, r = 0, g = 0, b = 0;
            if (h < 60) { r = c; g = x; } else if (h < 120) { r = x; g = c; } else if (h < 180) { g = c; b = x; }
            else if (h < 240) { g = x; b = c; } else if (h < 300) { r = x; b = c; } else { r = c; b = x; }
            return Color.FromArgb(a, (byte)((r + m) * 255), (byte)((g + m) * 255), (byte)((b + m) * 255));
        }

        static Color GameColor(GameEntry g, double v, byte a) { return Hsv(Util.Hash(g.Name) % 360, 0.55, v, a); }

        Brush FallbackBrush(GameEntry g)
        {
            return Lin(0, 0, 1, 1, GameColor(g, 0.62, 255), 0.0, GameColor(g, 0.22, 255), 1.0);
        }

        Tile MakeTile(GameEntry g)
        {
            var t = new Tile();
            t.Game = g;
            t.Box = new Grid { Width = TileW, Height = TileH, Cursor = Cursors.Hand };
            t.Card = new Border { CornerRadius = new CornerRadius(16), Background = FallbackBrush(g) };
            var fb = new Grid();
            fb.Children.Add(new Rectangle { Fill = Lin(0.5, 0.35, 0.5, 1, Color.FromArgb(0, 0, 0, 0), 0.0, Color.FromArgb(170, 0, 0, 0), 1.0), RadiusX = 16, RadiusY = 16 });
            fb.Children.Add(new TextBlock { Text = g.Name, FontSize = 24, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(18) });
            fb.Children.Add(new TextBlock { Text = "\uE7FC", FontFamily = IconFont, FontSize = 40, Opacity = 0.35, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(18) });
            t.Card.Child = fb;
            t.Fallback = fb;
            if (g.Hidden) t.Card.Opacity = 0.45;

            t.Badge = new Border { CornerRadius = new CornerRadius(9), Background = new SolidColorBrush(Color.FromArgb(235, 255, 255, 255)), Padding = new Thickness(10, 3, 10, 4), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 12, 12, 0) };
            t.Badge.Child = new TextBlock { Text = "PS4", FontSize = 15, FontWeight = FontWeights.Bold, Foreground = darkText };
            t.Badge.Visibility = g.IsPs4 ? Visibility.Visible : Visibility.Collapsed;

            t.Box.Children.Add(t.Card);
            t.Box.Children.Add(t.Badge);
            // tiles never resize: they scale and slide on the GPU, which keeps movement smooth
            t.Scale = new ScaleTransform(1, 1);
            t.Shift = new TranslateTransform();
            var tg = new TransformGroup();
            tg.Children.Add(t.Scale);
            tg.Children.Add(t.Shift);
            t.Box.RenderTransform = tg;
            // each tile is drawn once into a cached picture (sharp enough for its enlarged size); moving and
            // scaling it after that is just the GPU sliding a texture around
            RenderOptions.SetBitmapScalingMode(t.Card, BitmapScalingMode.HighQuality);
            t.Box.CacheMode = new BitmapCache { RenderAtScale = 1.35, SnapsToDevicePixels = false };
            t.Box.MouseLeftButtonUp += (s, e) =>
            {
                if (state != UiState.Main) return;
                int i = tiles.IndexOf(t);
                if (i == sel) Play(); else MoveTo(i);
            };
            LoadCover(t);
            return t;
        }

        void LoadCover(Tile t)
        {
            var g = t.Game;
            string p = Util.Exists(g.CoverPath) ? g.CoverPath : (Util.Exists(g.HeaderPath) ? g.HeaderPath : null);
            if (p == null) return;
            var ui = TaskScheduler.FromCurrentSynchronizationContext();
            Task.Run(() => Img.Load(p, 520)).ContinueWith(r =>
            {
                if (r.Result == null) return;
                var brush = new ImageBrush(r.Result) { Stretch = Stretch.UniformToFill, AlignmentY = AlignmentY.Top };
                t.Card.Background = brush;
                t.Fallback.Visibility = Visibility.Collapsed;
            }, ui);
        }

        void RefreshTile(GameEntry g)
        {
            var t = tiles.FirstOrDefault(x => x.Game == g);
            if (t == null) return;
            LoadCover(t);
            t.Badge.Visibility = g.IsPs4 ? Visibility.Visible : Visibility.Collapsed;
        }

        void RebuildTiles(string keepId)
        {
            visible = FilterAndSort(lib.Games.Where(g => showHidden || !g.Hidden)).ToList();
            foreach (var old in tiles) rowCanvas.Children.Remove(old.Box);
            tiles.Clear();
            foreach (var g in visible)
            {
                var t = MakeTile(g);
                tiles.Add(t);
                rowCanvas.Children.Add(t.Box);
            }
            int idx = keepId == null ? -1 : visible.FindIndex(g => g.Id == keepId);
            sel = idx >= 0 ? idx : Math.Max(0, Math.Min(sel, visible.Count - 1));
            focusRing.Visibility = tiles.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            LayoutRow(false);
            UpdateInfo();
            ScheduleHero();
            if (detailsView) { if (Current == null) ShowDetails(false); else UpdateDetails(false); }
        }

        void LayoutRow(bool animate)
        {
            const double big = SelW / TileW;
            for (int i = 0; i < tiles.Count; i++)
            {
                var t = tiles[i];
                double x, s, op;
                if (i == sel) { x = RowX; s = big; op = 1; }
                else if (i < sel) { s = 1; x = RowX - (sel - i) * (TileW + Gap); op = 0; }
                else { s = 1; x = RowX + SelW + Gap + (i - sel - 1) * (TileW + Gap); op = 1; }
                bool near = animate && i >= sel - 3 && i <= sel + 10;
                // a single press glides; holding the stick keeps a steady, even pace instead of lurching
                int ms = near ? (rapidMove ? 190 : 320) : 0;
                var ez = rapidMove ? glide : smooth;
                Animate(t.Shift, TranslateTransform.XProperty, x, ms, ez);
                Animate(t.Scale, ScaleTransform.ScaleXProperty, s, ms, ez);
                Animate(t.Scale, ScaleTransform.ScaleYProperty, s, ms, ez);
                Animate(t.Box, UIElement.OpacityProperty, op, near ? (rapidMove ? 150 : 240) : 0, ez);
                Panel.SetZIndex(t.Box, i == sel ? 2 : 0);
                // off-screen tiles don't need to be drawn at all
                t.Box.Visibility = i >= sel - 2 && i <= sel + 12 ? Visibility.Visible : Visibility.Hidden;
            }
        }

        void Move(int delta)
        {
            int to = Math.Max(0, Math.Min(tiles.Count - 1, sel + delta));
            if (to == sel) { Sfx.Play(Snd.Bump); Rumble(0.2, 45); Nudge(delta); return; }
            MoveTo(to);
        }

        // at the end of the row the shelf gives a little bounce instead of moving
        void Nudge(int dir)
        {
            var t = Current == null ? null : tiles[sel];
            if (t == null) return;
            var a = new DoubleAnimationUsingKeyFrames();
            a.KeyFrames.Add(new EasingDoubleKeyFrame(RowX + dir * 14, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(90)), new SineEase { EasingMode = EasingMode.EaseOut }));
            a.KeyFrames.Add(new EasingDoubleKeyFrame(RowX, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(320)), smooth));
            t.Shift.BeginAnimation(TranslateTransform.XProperty, a);
        }

        void MoveTo(int i)
        {
            if (tiles.Count == 0 || i == sel || i < 0 || i >= tiles.Count) return;
            StopTrailer();
            int dir = i > sel ? 1 : -1;
            var now = DateTime.UtcNow;
            rapidMove = (now - lastMoveAt).TotalMilliseconds < 200;
            lastMoveAt = now;
            sel = i;
            // held-down scrolling ticks softer so it doesn't turn into a machine gun
            Sfx.Play(Snd.Move, dir > 0 ? 0.25f : -0.25f, rapidMove ? 0.6f : 1f);
            LayoutRow(true);
            if (!rapidMove) PopFocus();
            UpdateInfo();
            if (detailsView) ScheduleDetails();
            else
            {
                infoPanel.BeginAnimation(OpacityProperty, new DoubleAnimation(rapidMove ? 0.6 : 0.2, 1, TimeSpan.FromMilliseconds(rapidMove ? 200 : 340)) { EasingFunction = ease });
                if (!rapidMove) infoShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(12, 0, TimeSpan.FromMilliseconds(420)) { EasingFunction = smooth });
            }
            ScheduleHero();
        }

        // ====================================================== info + background
        static string SourceLabel(GameEntry g)
        {
            switch (g.Source)
            {
                case "Steam": return "Steam";
                case "Epic": return "Epic Games";
                case "Riot": return "Riot Games";
                case "Manual": return "Added by you";
                default: return "PC";
            }
        }

        static string Ago(DateTime utc)
        {
            var t = utc.ToLocalTime();
            var days = (DateTime.Now.Date - t.Date).TotalDays;
            if (days < 1) return "today";
            if (days < 2) return "yesterday";
            if (days < 14) return (int)days + " days ago";
            return t.ToString("MMM d");
        }

        static string Duration(long minutes)
        {
            if (minutes < 60) return minutes + "m";
            return (minutes / 60) + "h " + (minutes % 60) + "m";
        }

        void UpdateInfo()
        {
            countText.Text = CountLabel();
            var g = Current;
            if (g == null)
            {
                infoPanel.Visibility = Visibility.Collapsed;
                emptyPanel.Visibility = Visibility.Visible;
                return;
            }
            infoPanel.Visibility = Visibility.Visible;
            emptyPanel.Visibility = Visibility.Collapsed;
            titleText.Text = g.Name;
            var parts = new List<string>();
            parts.Add(SourceLabel(g));
            parts.Add(g.LastPlayed.HasValue ? "Last played " + Ago(g.LastPlayed.Value) : "Not played yet");
            if (g.PlayMinutes > 0) parts.Add(Duration(g.PlayMinutes) + " played");
            int sc = g.Sessions == null ? 0 : g.Sessions.Count;
            if (sc > 0) parts.Add(sc + (sc == 1 ? " session" : " sessions"));
            if (!string.IsNullOrEmpty(g.Developers)) parts.Add(g.Developers);
            if (g.Hidden) parts.Add("Hidden");
            metaText.Text = string.Join("   \u00B7   ", parts);
            UpdateChips(g);
            bool ps4 = g.IsPs4;
            PaintSegment(segXbox, segXboxText, !ps4);
            PaintSegment(segPs4, segPs4Text, ps4);
            modeHint.Text = ps4
                ? "PS4 mode: your controller shows up as a wired PS4 controller while this game runs. It switches back by itself when you quit."
                : "Xbox mode works with most PC games. If this game ignores your controller, switch to PS4 mode.";
            playText.Text = running ? (runningGame == g ? "Playing" : "Busy") : "Play";

            int token = ++logoToken;
            logoImg.Visibility = Visibility.Collapsed;
            titleText.Visibility = Visibility.Visible;
            if (Util.Exists(g.LogoPath))
            {
                var lp = g.LogoPath;
                var ui = TaskScheduler.FromCurrentSynchronizationContext();
                Task.Run(() => Img.Load(lp, 640)).ContinueWith(t =>
                {
                    if (token != logoToken || t.Result == null) return;
                    logoImg.Source = t.Result;
                    logoImg.Visibility = Visibility.Visible;
                    titleText.Visibility = Visibility.Collapsed;
                }, ui);
            }
        }

        void ScheduleHero()
        {
            if (heroTimer == null) { UpdateHero(); return; }
            heroTimer.Stop();
            heroTimer.Start();
        }

        void UpdateHero()
        {
            if (snapMenu == "perf-nohero") return;
            var g = Current;
            int token = ++heroToken;
            if (g == null) { ShowHero(null, false); TintTo(DefaultTint); return; }
            ApplyAccent(g);
            ScheduleTrailer();
            string hero = Util.Exists(g.HeroPath) ? g.HeroPath : null;
            string blur = hero == null ? (Util.Exists(g.CoverPath) ? g.CoverPath : (Util.Exists(g.HeaderPath) ? g.HeaderPath : null)) : null;
            if (hero == null && blur == null) { ShowHero(null, false); return; }
            var ui = TaskScheduler.FromCurrentSynchronizationContext();
            Task.Run(() => hero != null ? Img.Load(hero, 1920) : Img.Blurred(blur)).ContinueWith(t =>
            {
                if (token == heroToken) ShowHero(t.Result, hero == null);
            }, ui);
        }

        void ShowHero(BitmapSource bmp, bool blurred)
        {
            var front = heroAFront ? heroA : heroB;
            var back = heroAFront ? heroB : heroA;
            if (bmp == null)
            {
                Fade(front, 0, 300, null);
                Fade(back, 0, 300, null);
                return;
            }
            back.Source = bmp;
            // the blurred fallback is a tiny picture; smooth (bilinear) stretching turns it into a soft glow
            RenderOptions.SetBitmapScalingMode(back, BitmapScalingMode.Linear);
            Panel.SetZIndex(back, 1);
            Panel.SetZIndex(front, 0);
            var fadeIn = new DoubleAnimation(blurred ? 0.55 : 1, TimeSpan.FromMilliseconds(450)) { EasingFunction = ease };
            back.BeginAnimation(UIElement.OpacityProperty, fadeIn);
            var fadeOut = new DoubleAnimation(0, TimeSpan.FromMilliseconds(450)) { EasingFunction = ease };
            var gone = front;
            var oldBmp = front.Source;
            fadeOut.Completed += (s, e) => { if (gone.Source == oldBmp && gone.Opacity < 0.01) gone.Source = null; };   // frees the old picture
            front.BeginAnimation(UIElement.OpacityProperty, fadeOut);
            heroAFront = !heroAFront;
        }

        void TintTo(Color c)
        {
            var a = new ColorAnimation(c, TimeSpan.FromMilliseconds(500));
            tintStop.BeginAnimation(GradientStop.ColorProperty, a);
        }

        void Fade(UIElement el, double to, int ms, Action done)
        {
            var a = new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms));
            if (done != null) a.Completed += (s, e) => done();
            el.BeginAnimation(UIElement.OpacityProperty, a);
        }

        void Toast(string msg)
        {
            bool wasShown = toast.Opacity > 0.5;
            toastText.Text = msg;
            Fade(toast, 1, 200, null);
            if (!wasShown)
            {
                toastShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(40, 0, TimeSpan.FromMilliseconds(480)) { EasingFunction = smooth });
                if (snapshotPath == null) Sfx.Play(Snd.Toast);
            }
            toastTimer.Stop();
            toastTimer.Start();
        }

        // ====================================================== controller status
        void RefreshStatus()
        {
            if (ctrlText == null) return;
            var ui = TaskScheduler.FromCurrentSynchronizationContext();
            Task.Run(() => Ds4.ReadStatus()).ContinueWith(t =>
            {
                var s = t.Result;
                string text;
                bool good;
                if (!s.Installed) { good = padIndex >= 0; text = good ? "Controller connected" : "No controller"; }
                else if (!s.Running) { good = false; text = "DS4Windows is off  \u00B7  click to start"; }
                else if (!s.Connected) { good = false; text = "Controller off  \u00B7  press the PS button"; }
                else
                {
                    good = true;
                    bool xbox = s.Profile == null || s.Profile == "Default";
                    text = (s.Wireless ? "Wireless" : "Wired") + (xbox ? "  \u00B7  Xbox mode" : "  \u00B7  PS4 mode");
                }
                UpdateBatteryStatus(text);
                ctrlDot.Fill = good ? goodBrush : Dim(0.35);
            }, ui);
        }

        // ====================================================== input
        protected override void OnPreviewKeyDown(KeyEventArgs e)
        {
            base.OnPreviewKeyDown(e);
            ShowCursor();
            if (state == UiState.Capture)
            {
                CaptureKey(e);
                e.Handled = true;
                return;
            }
            if (state == UiState.Input)
            {
                if (SearchKey(e)) { e.Handled = true; return; }
                if (e.Key == Key.Enter)
                {
                    var v = inputBox.Text;
                    var done = inputDone;
                    CloseOverlay();
                    if (done != null) done(v);
                    e.Handled = true;
                }
                else if (e.Key == Key.Escape) { CloseOverlay(); e.Handled = true; }
                return;
            }
            // on the home screen, typing a letter starts a search (Y, M and O keep their shortcuts)
            if (state == UiState.Main && !detailsView && Keyboard.Modifiers == ModifierKeys.None && e.Key != Key.Y && e.Key != Key.M && e.Key != Key.O && KeyChar(e.Key) != null)
            { OpenSearch(KeyChar(e.Key)); e.Handled = true; return; }
            if (state == UiState.Main && (e.Key == Key.F3 || (e.Key == Key.F && Keyboard.Modifiers == ModifierKeys.Control))) { OpenSearch(null); e.Handled = true; return; }
            Cmd? c = null;
            switch (e.Key)
            {
                case Key.Left: c = Cmd.Left; break;
                case Key.Right: c = Cmd.Right; break;
                case Key.Up: c = Cmd.Up; break;
                case Key.Down: c = Cmd.Down; break;
                case Key.Enter:
                case Key.Space: c = Cmd.Accept; break;
                case Key.Escape:
                case Key.Back: c = state == UiState.Main ? Cmd.Menu : Cmd.Back; break;
                case Key.Y:
                case Key.M:
                case Key.Tab: c = Cmd.Mode; break;
                case Key.O:
                case Key.Apps: c = Cmd.Options; break;
                case Key.PageUp: c = Cmd.PageLeft; break;
                case Key.PageDown: c = Cmd.PageRight; break;
                case Key.Home: if (state == UiState.Main) MoveTo(0); e.Handled = true; return;
                case Key.End: if (state == UiState.Main) MoveTo(tiles.Count - 1); e.Handled = true; return;
                case Key.F11: ApplyFullScreen(!fullScreen); e.Handled = true; return;
                case Key.F5: if (state == UiState.Main) Scan(); e.Handled = true; return;
            }
            if (c.HasValue) { Do(c.Value); e.Handled = true; }
        }

        protected override void OnPreviewMouseWheel(MouseWheelEventArgs e)
        {
            base.OnPreviewMouseWheel(e);
            if (state == UiState.Main) { Move(e.Delta < 0 ? 1 : -1); e.Handled = true; }
        }

        protected override void OnPreviewMouseMove(MouseEventArgs e)
        {
            base.OnPreviewMouseMove(e);
            var p = e.GetPosition(this);
            if (cursorHidden && (Math.Abs(p.X - lastMouse.X) > 2 || Math.Abs(p.Y - lastMouse.Y) > 2)) ShowCursor();
            lastMouse = p;
        }

        void ShowCursor()
        {
            if (!cursorHidden) return;
            cursorHidden = false;
            Mouse.OverrideCursor = null;
        }

        void PadTick()
        {
            if (!IsActive || WindowState == WindowState.Minimized) { prevButtons = 0; heldDir = 0; return; }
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
                for (uint i = 0; i < 4; i++)
                {
                    if (XInput.TryGet(i, out st)) { padIndex = (int)i; ok = true; break; }
                }
                if (!ok) return;
                prevButtons = st.Gamepad.wButtons; // ignore buttons already held when the pad appears
                return;
            }
            Controller.Instance.PadIndex = padIndex;
            var b = st.Gamepad.wButtons;
            var gp = st.Gamepad;
            if (state == UiState.Capture)
            {
                prevButtons = b;
                heldDir = 0;
                CapturePad(b);
                return;
            }
            int dir = 0;
            if ((b & XInput.Left) != 0 || gp.sThumbLX < -20000) dir = 1;
            else if ((b & XInput.Right) != 0 || gp.sThumbLX > 20000) dir = 2;
            else if ((b & XInput.Up) != 0 || gp.sThumbLY > 20000) dir = 3;
            else if ((b & XInput.Down) != 0 || gp.sThumbLY < -20000) dir = 4;

            var now = DateTime.Now;
            if (dir != heldDir)
            {
                heldDir = dir;
                if (dir != 0) { PadDir(dir); repeatAt = now.AddMilliseconds(380); }
            }
            else if (dir != 0 && now >= repeatAt)
            {
                PadDir(dir);
                repeatAt = now.AddMilliseconds(110);
            }

            var pressed = (ushort)(b & ~prevButtons);
            prevButtons = b;
            if (pressed == 0) return;
            HideCursor();
            if ((pressed & XInput.A) != 0) { Rumble(0.35, 60); Do(Cmd.Accept); }
            else if ((pressed & XInput.B) != 0) Do(Cmd.Back);
            else if ((pressed & XInput.Y) != 0) Do(Cmd.Mode);
            else if ((pressed & XInput.X) != 0) Do(Cmd.Options);
            else if ((pressed & (XInput.Start | XInput.Back)) != 0) Do(state == UiState.Main ? Cmd.Menu : Cmd.Back);
            else if ((pressed & XInput.LB) != 0) Do(Cmd.PageLeft);
            else if ((pressed & XInput.RB) != 0) Do(Cmd.PageRight);
        }

        void PadDir(int dir)
        {
            HideCursor();
            Do(dir == 1 ? Cmd.Left : dir == 2 ? Cmd.Right : dir == 3 ? Cmd.Up : Cmd.Down);
        }

        void HideCursor()
        {
            if (cursorHidden) return;
            cursorHidden = true;
            Mouse.OverrideCursor = Cursors.None;
        }

        void Do(Cmd c)
        {
            switch (state)
            {
                case UiState.Capture:
                    return;
                case UiState.Input:
                    if (SearchCommand(c)) return;
                    if (c == Cmd.Back) { Sfx.Play(Snd.Back); CloseOverlay(); }
                    return;
                case UiState.Busy:
                    if (c == Cmd.Back) { Sfx.Play(Snd.Back); cancelWait = true; }
                    return;
                case UiState.Menu:
                    MenuCommand(c);
                    return;
            }
            if (detailsView)
            {
                switch (c)
                {
                    case Cmd.Up:
                    case Cmd.Back:
                    case Cmd.Menu: ShowDetails(false); return;
                    case Cmd.Down: Sfx.Play(Snd.Bump); return;
                }
            }
            switch (c)
            {
                case Cmd.Left: Move(-1); break;
                case Cmd.Right: Move(1); break;
                case Cmd.PageLeft: Move(-5); break;
                case Cmd.PageRight: Move(5); break;
                case Cmd.Down: if (Current != null) ShowDetails(true); else Sfx.Play(Snd.Bump); break;
                case Cmd.Up: Sfx.Play(Snd.Bump); break;
                case Cmd.Accept: Play(); break;
                case Cmd.Mode: ToggleMode(); break;
                case Cmd.Options: OpenOptions(); break;
                case Cmd.Back:
                    if (searchText.Length > 0 || (lib.Filter ?? "All") != "All")
                    {
                        searchText = ""; lib.Filter = "All"; Store.Save(lib);
                        RebuildTiles(Current == null ? null : Current.Id);
                        Sfx.Play(Snd.Back);
                        Toast("Showing all games");
                    }
                    break;
                case Cmd.Menu: OpenMainMenu(); break;
            }
        }

        // ====================================================== overlays
        void ShowOverlay(UIElement content) { ShowOverlay(content, OverlayAnim.Zoom); }

        void ShowOverlay(UIElement content, OverlayAnim anim)
        {
            bool wasOpen = overlayOpen;
            overlayOpen = true;
            StopTrailer();
            overlayDesign.Children.Clear();
            overlayDesign.Children.Add(content);
            overlay.Visibility = Visibility.Visible;
            overlayBg.BeginAnimation(Brush.OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(260)));
            if (!wasOpen && snapshotPath == null && state != UiState.Busy) Sfx.Play(Snd.Open);
            Sfx.Duck(true);
            // do the layout work now, before the animation clocks start, so the first frames don't jump
            overlay.UpdateLayout();
            // while something sits on top, the home screen is frozen into one picture so shrinking it is cheap
            design.CacheMode = new BitmapCache();
            // the home screen sinks back a little while something sits on top of it
            Animate(designScale, ScaleTransform.ScaleXProperty, 0.965, 520);
            Animate(designScale, ScaleTransform.ScaleYProperty, 0.965, 520);
            var fe = content as FrameworkElement;
            if (fe == null) return;
            // the panel slides in as one cached picture, then goes back to normal drawing once it has landed
            fe.CacheMode = new BitmapCache();
            var landed = new EventHandler((s, e) => { fe.CacheMode = null; });
            if (anim == OverlayAnim.Zoom)
            {
                var st = new ScaleTransform(0.94, 0.94);
                fe.RenderTransformOrigin = new Point(0.5, 0.5);
                fe.RenderTransform = st;
                var a = new DoubleAnimation(0.94, 1, TimeSpan.FromMilliseconds(420)) { EasingFunction = smooth };
                a.Completed += landed;
                st.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                st.BeginAnimation(ScaleTransform.ScaleYProperty, a);
            }
            else
            {
                var tt = new TranslateTransform();
                fe.RenderTransform = tt;
                var a = new DoubleAnimation(anim == OverlayAnim.Right ? 140 : 120, 0, TimeSpan.FromMilliseconds(520)) { EasingFunction = smooth };
                a.Completed += landed;
                tt.BeginAnimation(anim == OverlayAnim.Right ? TranslateTransform.XProperty : TranslateTransform.YProperty, a);
            }
            fe.Opacity = 0;
            fe.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(260)));
        }

        // replace what's in the overlay without animating it in again (used when a menu redraws itself)
        void SwapOverlay(UIElement content)
        {
            overlayDesign.Children.Clear();
            overlayDesign.Children.Add(content);
        }

        void CloseOverlay()
        {
            state = UiState.Main;
            searching = false;
            Dispatcher.BeginInvoke(new Action(ScheduleTrailer), DispatcherPriority.Background);
            menuItems = null;
            menuRows.Clear();
            overlayOpen = false;
            Sfx.Duck(false);
            var back = new DoubleAnimation(1, TimeSpan.FromMilliseconds(460)) { EasingFunction = smooth };
            back.Completed += (s, e) => { if (!overlayOpen) design.CacheMode = null; };
            designScale.BeginAnimation(ScaleTransform.ScaleXProperty, back, HandoffBehavior.SnapshotAndReplace);
            designScale.BeginAnimation(ScaleTransform.ScaleYProperty, back, HandoffBehavior.SnapshotAndReplace);
            if (overlayDesign.Children.Count > 0)
            {
                var fe = overlayDesign.Children[0] as FrameworkElement;
                if (fe != null)
                {
                    var tt = fe.RenderTransform as TranslateTransform;
                    if (tt != null)
                    {
                        bool side = menuDock == false && fe.HorizontalAlignment == HorizontalAlignment.Right;
                        tt.BeginAnimation(side ? TranslateTransform.XProperty : TranslateTransform.YProperty, new DoubleAnimation(side ? 90 : 70, TimeSpan.FromMilliseconds(240)) { EasingFunction = ease });
                    }
                }
            }
            if (overlayDesign.Children.Count > 0) Fade(overlayDesign.Children[0], 0, 200, null);
            var bgOut = new DoubleAnimation(0, TimeSpan.FromMilliseconds(230));
            bgOut.Completed += (s, e) =>
            {
                if (state == UiState.Main && !overlayOpen) { overlay.Visibility = Visibility.Collapsed; overlayDesign.Children.Clear(); }
            };
            overlayBg.BeginAnimation(Brush.OpacityProperty, bgOut);
            Focus();
        }

        Border Card(double width)
        {
            return new Border
            {
                Width = width,
                CornerRadius = new CornerRadius(28),
                Background = new SolidColorBrush(Color.FromArgb(250, 24, 26, 33)),
                BorderBrush = Dim(0.09), BorderThickness = new Thickness(1),
                Padding = new Thickness(26, 30, 26, 26),
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center
            };
        }

        void ShowInput(string title, string initial, Action<string> done)
        {
            state = UiState.Input;
            inputDone = done;
            var card = Card(880);
            var sp = new StackPanel { Margin = new Thickness(20, 0, 20, 0) };
            sp.Children.Add(new TextBlock { Text = title, FontSize = 34, FontWeight = FontWeights.SemiBold });
            inputBox = new TextBox
            {
                Text = initial ?? "", FontSize = 28, Padding = new Thickness(16, 12, 16, 12),
                Background = Dim(0.08), Foreground = Brushes.White, BorderBrush = Dim(0.28), BorderThickness = new Thickness(1.5),
                CaretBrush = Brushes.White, SelectionBrush = new SolidColorBrush(Color.FromRgb(90, 130, 255)),
                Margin = new Thickness(0, 24, 0, 0)
            };
            sp.Children.Add(inputBox);
            sp.Children.Add(new TextBlock { Text = "Enter to save  \u00B7  Esc to cancel", FontSize = 18, Foreground = Dim(0.45), Margin = new Thickness(2, 16, 0, 0) });
            card.Child = sp;
            ShowOverlay(card);
            Dispatcher.BeginInvoke(new Action(() => { inputBox.Focus(); inputBox.SelectAll(); }), DispatcherPriority.Input);
        }

        void ShowBusy(GameEntry g, string title, string sub)
        {
            state = UiState.Busy;
            var sp = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var cover = new Border { Width = 200, Height = 300, CornerRadius = new CornerRadius(18), Background = FallbackBrush(g), HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 40) };
            var tile = tiles.FirstOrDefault(t => t.Game == g);
            if (tile != null && tile.Card.Background is ImageBrush) cover.Background = tile.Card.Background;
            sp.Children.Add(cover);
            sp.Children.Add(Spinner());
            busyTitle = new TextBlock { Text = title, FontSize = 40, FontWeight = FontWeights.SemiBold, HorizontalAlignment = HorizontalAlignment.Center, TextAlignment = TextAlignment.Center, MaxWidth = 1200, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 30, 0, 0) };
            busySub = new TextBlock { Text = sub, FontSize = 22, Foreground = Dim(0.7), Margin = new Thickness(0, 14, 0, 0), HorizontalAlignment = HorizontalAlignment.Center, TextAlignment = TextAlignment.Center, MaxWidth = 900, TextWrapping = TextWrapping.Wrap };
            sp.Children.Add(busyTitle);
            sp.Children.Add(busySub);
            var btn = PillButton("Stop waiting", () => { cancelWait = true; }, false);
            busyButtonText = (TextBlock)btn.Child;
            btn.HorizontalAlignment = HorizontalAlignment.Center;
            btn.Margin = new Thickness(0, 40, 0, 0);
            sp.Children.Add(btn);
            ShowOverlay(sp);
        }

        void SetBusy(string title, string sub, string button)
        {
            if (busyTitle != null) busyTitle.Text = title;
            if (busySub != null) busySub.Text = sub;
            if (busyButtonText != null && button != null) busyButtonText.Text = button;
        }

        FrameworkElement Spinner()
        {
            var el = new Ellipse
            {
                Width = 52, Height = 52, Stroke = Brushes.White, StrokeThickness = 4,
                StrokeDashArray = new DoubleCollection { 9, 100 }, StrokeDashCap = PenLineCap.Round,
                RenderTransformOrigin = new Point(0.5, 0.5), HorizontalAlignment = HorizontalAlignment.Center
            };
            var rt = new RotateTransform();
            el.RenderTransform = rt;
            var a = new DoubleAnimation(0, 360, TimeSpan.FromSeconds(0.9));
            a.RepeatBehavior = RepeatBehavior.Forever;
            rt.BeginAnimation(RotateTransform.AngleProperty, a);
            return el;
        }

        string ShortcutHint()
        {
            var parts = new List<string>();
            if (lib.PadShortcut != 0) parts.Add(Shortcuts.PadText(lib.PadShortcut));
            if (lib.KeyShortcut != 0) parts.Add(Shortcuts.KeyText(lib.KeyShortcut, lib.KeyMods));
            return parts.Count == 0 ? "" : "  ·  open it with " + string.Join(" or ", parts);
        }

        // ====================================================== settings
        static string StartupText(string mode)
        {
            return mode == "Open" ? "Open GameShelf" : mode == "Hidden" ? "Hidden in the background" : "Off";
        }

        void SaveSettings(bool restartHelper)
        {
            Store.Save(lib);
            var copy = lib;
            Task.Run(() =>
            {
                Startup.Apply(copy);
                if (!restartHelper) return;
                if (copy.RunInBackground) Agent.Restart(); else Agent.Stop();
            });
        }

        void OpenSettings(int at)
        {
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Start with Windows",
                lib.StartupMode == "Open" ? "GameShelf opens full screen when you sign in"
                : lib.StartupMode == "Hidden" ? "Waits in the background, ready for your shortcut"
                : "Select to change", () =>
            {
                lib.StartupMode = lib.StartupMode == "Off" ? "Open" : lib.StartupMode == "Open" ? "Hidden" : "Off";
                bool helperChanged = false;
                if (lib.StartupMode == "Hidden" && !lib.RunInBackground) { lib.RunInBackground = true; helperChanged = true; }
                SaveSettings(helperChanged);
                OpenSettings(0);
            }).I("").V(StartupText(lib.StartupMode)));
            items.Add(new MenuEntry("Stay in the background",
                lib.RunInBackground ? "A small helper (about 40 MB) listens for your shortcut"
                                    : "Lets your shortcut open GameShelf any time", () =>
            {
                lib.RunInBackground = !lib.RunInBackground;
                if (!lib.RunInBackground && lib.StartupMode == "Hidden") lib.StartupMode = "Off";
                SaveSettings(true);
                Toast(lib.RunInBackground ? "GameShelf will stay in the background" : "Background helper turned off");
                OpenSettings(1);
            }).I("").T(lib.RunInBackground));
            items.Add(new MenuEntry("Controller shortcut", "Opens GameShelf from anywhere, even mid-game in Xbox mode", () => OpenShortcutMenu(true))
                .I("").V(Shortcuts.PadText(lib.PadShortcut)));
            items.Add(new MenuEntry("Keyboard shortcut", "Opens GameShelf from anywhere", () => OpenShortcutMenu(false))
                .I("").V(Shortcuts.KeyText(lib.KeyShortcut, lib.KeyMods)));
            items.Add(new MenuEntry("Sound effects", "Clicks and chimes as you move around", () =>
            {
                lib.SoundsOff = !lib.SoundsOff;
                Sfx.SoundsOn = !lib.SoundsOff;
                Store.Save(lib);
                Sfx.Play(Snd.Toggle);
                OpenSettings(4);
            }).I("").T(!lib.SoundsOff));
            items.Add(new MenuEntry("Volume", "For sounds and music. Select to change.", () =>
            {
                int v = lib.SoundVolume >= 100 ? 20 : (lib.SoundVolume / 20 + 1) * 20;
                lib.SoundVolume = v;
                Sfx.Volume = v / 100f;
                Sfx.Play(Snd.Select);   // a sample at the new level
                Store.Save(lib);
                OpenSettings(5);
            }).I("\uE994").V(lib.SoundVolume + "%"));
            items.Add(new MenuEntry("Background music", "Soft ambient music on the home screen. It stops while you play.", () =>
            {
                lib.MusicOff = !lib.MusicOff;
                Sfx.MusicOn = !lib.MusicOff;
                Store.Save(lib);
                OpenSettings(6);
            }).I("").T(!lib.MusicOff));
            items.Add(new MenuEntry("Download artwork & game info", "From the Steam store  \u00B7  sends game names to Steam", () =>
            {
                lib.FetchArtwork = !lib.FetchArtwork;
                Store.Save(lib);
                if (lib.FetchArtwork) FetchArtworkAsync();
                OpenSettings(7);
            }).I("").T(lib.FetchArtwork));
            // ---- version 2
            Action<string, string, string, bool, Action<bool>> toggle = null;
            toggle = (label, detail, icon, on, apply) =>
            {
                int idx = items.Count;
                items.Add(new MenuEntry(label, detail, () => { apply(!on); Store.Save(lib); OpenSettings(idx); }).I(icon).T(on));
            };
            if (PcBoost.DedicatedGpu != null)
                toggle("Games use the " + PcBoost.ShortGpu, "Every game runs on your strongest graphics card for more FPS", "\uE7F4", lib.GpuBoost, v =>
                {
                    lib.GpuBoost = v;
                    var games = lib.Games.ToList();
                    Task.Run(() => v ? PcBoost.ApplyGpu(games) : PcBoost.UndoGpu()).ContinueWith(t =>
                        Toast(v ? "Your games now use the " + PcBoost.ShortGpu : "Graphics settings put back the way they were"), TaskScheduler.FromCurrentSynchronizationContext());
                });
            toggle("Best performance while playing", "Switches Windows to Best performance during games (when plugged in), then back", "\uEC4A", lib.PowerBoost, v => { lib.PowerBoost = v; });
            toggle("Controller light bar", "The light bar takes the colour of the game you're on", "\uE781", lib.LightbarMatch, v => { lib.LightbarMatch = v; Controller.Instance.SetLightbarEnabled(v); });
            toggle("Controller rumble", "A small rumble when you select something", "\uE7FC", lib.Rumble, v => { lib.Rumble = v; if (v) Controller.Instance.Pulse(0.45, 90); });
            toggle("Trailers", "Game trailers play behind the home screen when you rest on a game", "\uE714", lib.Trailers, v => { lib.Trailers = v; if (!v) StopTrailer(); });
            toggle("Trailer sound", "Plays trailer audio (the music turns down)", "\uE767", lib.TrailerSound, v => { lib.TrailerSound = v; ApplyTrailerVolume(); });
            toggle("Find new games automatically", "Watches your game folders and stores for new installs", "\uE721", lib.AutoDetect, v => { lib.AutoDetect = v; SetupAutoDetect(); });
            toggle("Back up saves before uninstalling", "Keeps a copy you can restore if you reinstall the game", "\uE78C", lib.BackupSaves, v => { lib.BackupSaves = v; });
            int verIdx = items.Count;
            items.Add(new MenuEntry("Version", "Go back to an older version of GameShelf", () => OpenVersions(verIdx)).I("\uE946").V("Version " + AppVersion.Current));
            ShowMenu("Settings", "Changes are saved right away", items, at, () => OpenMainMenu(4), null, "");
        }

        void OpenShortcutMenu(bool pad)
        {
            bool set = pad ? lib.PadShortcut != 0 : lib.KeyShortcut != 0;
            int back = pad ? 2 : 3;
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry(set ? "Choose a new shortcut" : "Choose a shortcut", pad ? "Hold the buttons for one second" : "Press the keys together", () => { if (pad) StartPadCapture(); else StartKeyCapture(); }).I(""));
            if (set)
                items.Add(new MenuEntry("Remove shortcut", null, () =>
                {
                    if (pad) lib.PadShortcut = 0; else { lib.KeyShortcut = 0; lib.KeyMods = 0; }
                    SaveSettings(true);
                    Toast("Shortcut removed");
                    OpenSettings(back);
                }).I(""));
            ShowMenu(pad ? "Controller shortcut" : "Keyboard shortcut",
                "Now: " + (pad ? Shortcuts.PadText(lib.PadShortcut) : Shortcuts.KeyText(lib.KeyShortcut, lib.KeyMods)), items, 0, () => OpenSettings(back), null, pad ? "" : "");
        }

        // ---- shortcut capture
        bool capturePad;
        int captureMask;
        DateTime captureSince, captureStarted;
        TextBlock captureText;
        Border captureBar;
        DispatcherTimer captureTimer;

        void ShowCapture(string title, string help)
        {
            state = UiState.Capture;
            menuItems = null;
            captureMask = 0;
            captureStarted = DateTime.Now;
            var card = Card(900);
            var sp = new StackPanel { Margin = new Thickness(20, 0, 20, 0) };
            sp.Children.Add(new TextBlock { Text = title, FontSize = 34, FontWeight = FontWeights.SemiBold });
            sp.Children.Add(new TextBlock { Text = help, FontSize = 20, Foreground = Dim(0.6), Margin = new Thickness(0, 10, 0, 0), TextWrapping = TextWrapping.Wrap });
            var box = new Border { CornerRadius = new CornerRadius(18), Background = Dim(0.07), BorderBrush = Dim(0.14), BorderThickness = new Thickness(1), Margin = new Thickness(0, 28, 0, 0), Height = 120, ClipToBounds = true };
            var g = new Grid();
            captureBar = new Border { Background = Dim(0.13), HorizontalAlignment = HorizontalAlignment.Left, Width = 0 };
            g.Children.Add(captureBar);
            captureText = new TextBlock { Text = "Waiting…", FontSize = 38, FontWeight = FontWeights.SemiBold, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Foreground = Dim(0.5) };
            g.Children.Add(captureText);
            box.Child = g;
            sp.Children.Add(box);
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 26, 0, 0) };
            var cancel = PillButton("Cancel", EndCapture, false);
            row.Children.Add(cancel);
            sp.Children.Add(row);
            sp.Children.Add(new TextBlock { Text = capturePad ? "Esc, or wait 15 seconds, to cancel" : "Esc to cancel", FontSize = 17, Foreground = Dim(0.4), Margin = new Thickness(2, 18, 0, 0) });
            card.Child = sp;
            ShowOverlay(card);
            Agent.Stop(); // so the old shortcut doesn't fire while choosing a new one
            if (captureTimer == null)
            {
                captureTimer = new DispatcherTimer();
                captureTimer.Interval = TimeSpan.FromSeconds(1);
                captureTimer.Tick += (s, e) => { if (state == UiState.Capture && (DateTime.Now - captureStarted).TotalSeconds > (capturePad ? 15 : 30) && captureMask == 0) EndCapture(); };
            }
            captureTimer.Start();
        }

        void StartPadCapture()
        {
            capturePad = true;
            ShowCapture("Press your controller shortcut",
                "Hold a button, or a few buttons together, for one second. Pick buttons you don't press in games, like Share + Options or the PS button.");
        }

        void StartKeyCapture()
        {
            capturePad = false;
            ShowCapture("Press your keyboard shortcut",
                "Press a key, or hold Ctrl, Alt or Shift and press a key. For example Ctrl + Alt + G, or F12.");
        }

        void EndCapture()
        {
            if (captureTimer != null) captureTimer.Stop();
            if (lib.RunInBackground) Task.Run(() => Agent.Launch());
            OpenSettings(capturePad ? 2 : 3);
        }

        void CapturePad(int buttons)
        {
            if (!capturePad) return;
            int m = Shortcuts.PadMask(buttons);
            var now = DateTime.Now;
            if (m != captureMask)
            {
                captureMask = m;
                captureSince = now;
                captureText.Text = m == 0 ? "Waiting…" : Shortcuts.PadText(m);
                captureText.Foreground = m == 0 ? Dim(0.5) : Brushes.White;
                captureBar.Width = 0;
                if (m == 0) captureStarted = now;
                return;
            }
            if (m == 0) return;
            double held = (now - captureSince).TotalMilliseconds;
            captureBar.Width = Math.Min(1, held / 1000.0) * Math.Max(0, ((FrameworkElement)captureBar.Parent).ActualWidth);
            if (held >= 1000) SaveShortcut(true, m, 0);
        }

        void CaptureKey(KeyEventArgs e)
        {
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            if (key == Key.Escape) { EndCapture(); return; }
            if (capturePad) return;
            if (key == Key.LeftCtrl || key == Key.RightCtrl || key == Key.LeftAlt || key == Key.RightAlt ||
                key == Key.LeftShift || key == Key.RightShift || key == Key.LWin || key == Key.RWin)
            {
                captureText.Text = ModsText() + " + \u2026";
                captureText.Foreground = Brushes.White;
                return;
            }
            int vk = KeyInterop.VirtualKeyFromKey(key);
            if (vk == 0) return;
            int mods = 0;
            var km = Keyboard.Modifiers;
            if ((km & ModifierKeys.Alt) != 0) mods |= Shortcuts.ModAlt;
            if ((km & ModifierKeys.Control) != 0) mods |= Shortcuts.ModCtrl;
            if ((km & ModifierKeys.Shift) != 0) mods |= Shortcuts.ModShift;
            if ((km & ModifierKeys.Windows) != 0) mods |= Shortcuts.ModWin;
            captureText.Text = Shortcuts.KeyText(vk, mods);
            captureText.Foreground = Brushes.White;
            SaveShortcut(false, vk, mods);
        }

        static string ModsText()
        {
            var parts = new List<string>();
            var km = Keyboard.Modifiers;
            if ((km & ModifierKeys.Control) != 0) parts.Add("Ctrl");
            if ((km & ModifierKeys.Alt) != 0) parts.Add("Alt");
            if ((km & ModifierKeys.Shift) != 0) parts.Add("Shift");
            if ((km & ModifierKeys.Windows) != 0) parts.Add("Win");
            return string.Join(" + ", parts);
        }

        void SaveShortcut(bool pad, int value, int mods)
        {
            if (captureTimer != null) captureTimer.Stop();
            if (pad) lib.PadShortcut = value; else { lib.KeyShortcut = value; lib.KeyMods = mods; }
            bool turnedOn = !lib.RunInBackground;
            lib.RunInBackground = true;
            Store.Save(lib);
            var copy = lib;
            string text = pad ? Shortcuts.PadText(value) : Shortcuts.KeyText(value, mods);
            Toast("Shortcut saved: " + text + (turnedOn ? "  ·  GameShelf will stay in the background" : ""));
            OpenSettings(pad ? 2 : 3);
            Task.Run(() =>
            {
                Startup.Apply(copy);
                Agent.Restart();
                System.Threading.Thread.Sleep(1200);
                string status = "";
                try { status = File.ReadAllText(Agent.StatusFile).Trim(); } catch { }
                if (!pad && status == "taken")
                    Dispatcher.BeginInvoke(new Action(() => Toast("Another app already uses " + text + ". Pick a different key.")));
            });
        }

        void OpenFolders() { OpenFolders(0); }

        void OpenFolders(int at)
        {
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Add a folder", "A folder that holds game folders, like D:\\Games", () =>
            {
                var f = PickFolder();
                if (f != null && !lib.ScanFolders.Contains(f, StringComparer.OrdinalIgnoreCase))
                {
                    lib.ScanFolders.Add(f);
                    Store.Save(lib);
                    CloseOverlay();
                    Scan();
                }
                else OpenFolders(0);
            }).I("\uE8F4"));
            foreach (var folder in lib.ScanFolders.ToList())
            {
                var ff = folder;
                int n = lib.Games.Count(x => !string.IsNullOrEmpty(x.InstallDir) && x.InstallDir.StartsWith(ff, StringComparison.OrdinalIgnoreCase));
                items.Add(new MenuEntry(ff, (n == 1 ? "1 game" : n + " games") + "  \u00B7  select to remove", () =>
                {
                    lib.ScanFolders.Remove(ff);
                    Store.Save(lib);
                    Toast("Folder removed. Games only found there go away after the next scan.");
                    OpenFolders(0);
                }).I("\uE8B7").V("Remove"));
            }
            ShowMenu("Game folders", "Steam, Epic and Riot games are found by themselves. Add folders for everything else.", items, at, () => OpenLibrary(2), null, "\uE8B7");
        }

        void OpenOptions()
        {
            var g = Current;
            if (g == null) return;
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Play", g.PlayMinutes > 0 ? GameInfo.Duration(g.PlayMinutes) + " played so far" : "Start the game", () => { CloseOverlay(); Play(); }).I("\uE768"));
            items.Add(new MenuEntry("Controller mode", g.IsPs4 ? "Shows up as a PS4 controller in this game" : "Shows up as an Xbox controller in this game", () => { ToggleMode(); OpenOptions(1); })
                .I("\uE7FC").V(g.IsPs4 ? "PS4" : "Xbox"));
            items.Add(new MenuEntry("Game info", "Stats, play activity, details and screenshots", () => { CloseOverlay(); ShowDetails(true); }).I("\uE946"));
            items.Add(new MenuEntry("Rename", null, () => ShowInput("Rename game", g.Name, v =>
            {
                v = (v ?? "").Trim();
                if (v.Length == 0) return;
                g.Name = v;
                g.CustomName = true;
                Store.Save(lib);
                RebuildTiles(g.Id);
            })).I("\uE8AC"));
            items.Add(new MenuEntry("Change cover image", "Tall images look best (600 \u00D7 900)", () =>
            {
                var f = PickImage();
                if (f != null) { try { g.CoverPath = Artwork.CopyCustom(f, g, "cover"); g.CustomCover = true; Store.Save(lib); RefreshTile(g); } catch (Exception ex) { Log.Error(ex); } }
                CloseOverlay();
            }).I("\uEB9F"));
            items.Add(new MenuEntry("Change background image", "Wide images look best (1920 \u00D7 620)", () =>
            {
                var f = PickImage();
                if (f != null) { try { g.HeroPath = Artwork.CopyCustom(f, g, "hero"); g.CustomHero = true; Store.Save(lib); ScheduleHero(); } catch (Exception ex) { Log.Error(ex); } }
                CloseOverlay();
            }).I("\uE91B"));
            if (g.Source == "PC" || g.Source == "Manual")
                items.Add(new MenuEntry("Change game file", g.LaunchTarget, () =>
                {
                    var f = PickExe(g.InstallDir);
                    if (f != null) { g.LaunchTarget = f; g.CustomExe = true; Store.Save(lib); Toast("Game file updated"); }
                    CloseOverlay();
                }).I("\uE7AC"));
            items.Add(new MenuEntry("Refresh artwork & info", "Download covers, details and screenshots again", () =>
            {
                Artwork.Reset(g);
                g.InfoTried = false;
                CloseOverlay();
                Toast("Looking for artwork and game info\u2026");
                FetchArtworkAsync();
            }).I("\uE72C"));
            if (!string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir))
                items.Add(new MenuEntry("Open game folder", g.InstallDir, () =>
                {
                    CloseOverlay();
                    try { Process.Start("explorer.exe", "\"" + g.InstallDir + "\""); } catch (Exception ex) { Log.Error(ex); }
                }).I("\uE838"));
            var backup = SaveBackups.For(g);
            if (backup != null)
                items.Add(new MenuEntry("Restore saves", "Backed up " + backup.Created.ToString("MMMM d, yyyy") + "  \u00B7  " + GameInfo.Size(backup.ZipBytes), () => RestoreBackup(backup)).I("\uE777"));
            if (g.Source != "Manual" || (!string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir)))
                items.Add(new MenuEntry("Uninstall", "Delete the game and the files it leaves behind" + (g.SizeBytes > 0 ? "  \u00B7  frees about " + GameInfo.Size(g.SizeBytes) : ""), () => StartUninstall(g)).I("\uE74D"));
            items.Add(new MenuEntry(g.Hidden ? "Unhide game" : "Hide game", g.Hidden ? null : "Find it again in Menu \u2192 Hidden games", () =>
            {
                g.Hidden = !g.Hidden;
                Store.Save(lib);
                CloseOverlay();
                RebuildTiles(g.Hidden && !showHidden ? null : g.Id);
            }).I(g.Hidden ? "\uE7B3" : "\uED1A"));
            if (g.Source == "Manual")
                items.Add(new MenuEntry("Remove from GameShelf", "Doesn't delete the game", () =>
                {
                    lib.Games.Remove(g);
                    Store.Save(lib);
                    CloseOverlay();
                    RebuildTiles(null);
                }).I("\uE74D"));
            string sub = SourceLabel(g) + (g.PlayMinutes > 0 ? "  \u00B7  " + GameInfo.Duration(g.PlayMinutes) + " played" : "");
            var tile = tiles.FirstOrDefault(t => t.Game == g);
            ImageSource img = null;
            if (tile != null && tile.Card.Background is ImageBrush) img = ((ImageBrush)tile.Card.Background).ImageSource;
            else if (Util.Exists(g.CoverPath)) img = Img.Load(g.CoverPath, 260);
            ShowMenu(g.Name, sub, items, startSelOptions, null, img, img == null ? "\uE7FC" : null);
            startSelOptions = 0;
        }

        int startSelOptions;
        void OpenOptions(int at) { startSelOptions = at; OpenOptions(); }

        string PickImage()
        {
            var d = new Microsoft.Win32.OpenFileDialog();
            d.Title = "Choose an image";
            d.Filter = "Images|*.jpg;*.jpeg;*.png;*.bmp;*.webp|All files|*.*";
            return d.ShowDialog(this) == true ? d.FileName : null;
        }

        string PickExe(string startDir)
        {
            var d = new Microsoft.Win32.OpenFileDialog();
            d.Title = "Choose the game's .exe file";
            d.Filter = "Programs (*.exe)|*.exe";
            if (!string.IsNullOrEmpty(startDir) && Directory.Exists(startDir)) d.InitialDirectory = startDir;
            return d.ShowDialog(this) == true ? d.FileName : null;
        }

        string PickFolder()
        {
            using (var d = new WinForms.FolderBrowserDialog())
            {
                d.Description = "Choose a folder that contains your games";
                d.ShowNewFolderButton = false;
                return d.ShowDialog() == WinForms.DialogResult.OK ? d.SelectedPath : null;
            }
        }

        // ====================================================== actions
        void SetMode(string mode)
        {
            var g = Current;
            if (g == null || g.ControllerMode == mode) return;
            g.ControllerMode = mode;
            Store.Save(lib);
            UpdateInfo();
            RefreshTile(g);
            LayoutRow(true);
            Toast(mode == "PS4" ? g.Name + " will start in PS4 mode" : g.Name + " will start in Xbox mode");
        }

        void ToggleMode()
        {
            var g = Current;
            if (g == null) return;
            SetMode(g.IsPs4 ? "Xbox" : "PS4");
        }

        void ApplyFullScreen(bool fs)
        {
            fullScreen = fs;
            if (fs)
            {
                WindowStyle = WindowStyle.None;
                ResizeMode = ResizeMode.NoResize;
                WindowState = WindowState.Normal;
                WindowState = WindowState.Maximized;
            }
            else
            {
                WindowStyle = WindowStyle.SingleBorderWindow;
                ResizeMode = ResizeMode.CanResize;
                WindowState = WindowState.Normal;
                Width = Math.Min(1600, SystemParameters.WorkArea.Width - 80);
                Height = Width * 9 / 16;
                Left = SystemParameters.WorkArea.Left + (SystemParameters.WorkArea.Width - Width) / 2;
                Top = SystemParameters.WorkArea.Top + (SystemParameters.WorkArea.Height - Height) / 2;
            }
        }

        void RestoreWindow()
        {
            if (WindowState == WindowState.Minimized) WindowState = fullScreen ? WindowState.Maximized : WindowState.Normal;
            Show();
            Activate();
            Topmost = true;
            Topmost = false;
            Focus();
        }

        async void Scan()
        {
            if (scanning) return;
            scanning = true;
            Toast("Scanning your PC for games\u2026");
            var folders = lib.ScanFolders.ToList();
            ScanResult res = null;
            try { res = await Task.Run(() => Scanner.ScanAll(folders)); }
            catch (Exception ex) { Log.Error(ex); }
            scanning = false;
            if (res == null) { Toast("The scan didn't finish. Try again."); return; }
            int added, removed;
            var keep = Current == null ? null : Current.Id;
            Scanner.Merge(lib, res, out added, out removed);
            Store.Save(lib);
            RebuildTiles(keep);
            if (added > 0) Toast(string.Format("Found {0} new game{1}", added, added == 1 ? "" : "s"));
            else if (removed > 0) Toast(string.Format("Removed {0} uninstalled game{1}", removed, removed == 1 ? "" : "s"));
            else Toast("Your library is up to date");
            FetchArtworkAsync();
        }

        async void FetchArtworkAsync()
        {
            if (artBusy || snapshotPath != null) return;
            artBusy = true;
            try
            {
                var steam = Scanner.SteamPath();
                bool online = lib.FetchArtwork;
                // the game you're looking at goes first
                var order = lib.Games.OrderBy(x => x == Current ? 0 : 1).ToList();
                foreach (var g in order)
                {
                    bool needArt = Artwork.NeedsArt(g);
                    bool needInfo = online && !g.InfoTried;
                    if (!needArt && !needInfo) continue;
                    bool tryOnline = online && !g.ArtworkTried;
                    if (needArt && string.IsNullOrEmpty(g.SteamAppId) && !tryOnline && !needInfo) continue;
                    var gg = g;
                    await Task.Run(() =>
                    {
                        if (needArt)
                        {
                            Artwork.FromSteamCache(gg, steam);
                            if (tryOnline && Artwork.NeedsArt(gg)) Artwork.FetchOnline(gg);
                            if (tryOnline) gg.ArtworkTried = true;
                        }
                        if (needInfo)
                        {
                            try { GameInfo.FetchOnline(gg); } catch (Exception ex) { Log.Error(ex); }
                            gg.InfoTried = true;
                        }
                    });
                    RefreshTile(gg);
                    if (gg == Current) { UpdateInfo(); ScheduleHero(); if (detailsView) UpdateDetails(false); }
                    Store.Save(lib);
                }
            }
            catch (Exception ex) { Log.Error(ex); }
            artBusy = false;
        }

        void AddManual()
        {
            var path = PickExe(null);
            if (path == null) return;
            var id = "manual:" + path.ToLowerInvariant();
            var existing = lib.Games.FirstOrDefault(x => x.Id == id || string.Equals(x.LaunchTarget, path, StringComparison.OrdinalIgnoreCase));
            if (existing != null)
            {
                if (existing.Hidden) { existing.Hidden = false; Store.Save(lib); }
                RebuildTiles(existing.Id);
                Toast(existing.Name + " is already in your library");
                return;
            }
            var g = new GameEntry();
            g.Id = id;
            g.Name = FriendlyName(path);
            g.Source = "Manual";
            g.LaunchTarget = path;
            g.InstallDir = Path.GetDirectoryName(path);
            g.ControllerMode = "Xbox";
            g.Added = DateTime.UtcNow;
            lib.Games.Add(g);
            Store.Save(lib);
            RebuildTiles(g.Id);
            Toast("Added " + g.Name);
            FetchArtworkAsync();
        }

        static string FriendlyName(string exe)
        {
            try
            {
                var vi = FileVersionInfo.GetVersionInfo(exe);
                var pn = (vi.ProductName ?? "").Trim();
                if (pn.Length > 1 && !Regex.IsMatch(pn, "^(unreal engine|unity|microsoft|launcher|bootstrap)", RegexOptions.IgnoreCase))
                    return Scanner.CleanName(pn);
            }
            catch { }
            var dir = Path.GetDirectoryName(exe);
            var dn = Path.GetFileName(dir);
            while (dir != null && Regex.IsMatch(dn ?? "", "^(bin|binaries|win64|win32|x64|x86|game|retail|shipping)$", RegexOptions.IgnoreCase))
            {
                dir = Path.GetDirectoryName(dir);
                dn = dir == null ? null : Path.GetFileName(dir);
            }
            return Scanner.CleanName(string.IsNullOrEmpty(dn) ? Path.GetFileNameWithoutExtension(exe) : dn);
        }

        async void Play()
        {
            var g = Current;
            if (g == null || running || state != UiState.Main) return;
            running = true;
            runningGame = g;
            cancelWait = false;
            bool ps4 = g.IsPs4;
            UpdateInfo();
            ShowBusy(g, "Starting " + g.Name, ps4 ? "Switching your controller to PS4 mode\u2026" : "Getting your controller ready\u2026");
            Sfx.Play(Snd.Launch);

            bool appeared = false;
            try
            {
                var names = await Task.Run(() => Runner.WatchNames(g));
                await Task.Run(() =>
                {
                    if (!Ds4.Installed) return;
                    var st = Ds4.ReadStatus();
                    if (ps4 || (st.Profile != null && st.Profile != "Default")) Ds4.SetMode(ps4);
                    else Ds4.EnsureRunning();
                });
                // the strongest graphics card and "Best performance" while the game runs
                bool gpu = lib.GpuBoost, power = lib.PowerBoost;
                await Task.Run(() =>
                {
                    if (gpu) PcBoost.ApplyGpu(new[] { g });
                    if (power) PcBoost.BeginGame();
                });
                if (PcBoost.HasBattery && !PcBoost.PluggedIn) Toast("You're on battery \u00B7 plug in your laptop for full performance");

                string startError = null;
                try { Runner.Start(g); }
                catch (Win32Exception wex) { startError = wex.NativeErrorCode == 1223 ? "Launch cancelled" : "Couldn't start the game: " + wex.Message; }
                catch (Exception ex) { startError = "Couldn't start the game: " + ex.Message; }
                if (startError != null)
                {
                    await RevertIfNeeded(ps4);
                    FinishRun(startError);
                    return;
                }

                SetBusy("Starting " + g.Name, ps4 ? "Controller is in PS4 mode. Waiting for the game to open\u2026" : "Waiting for the game to open\u2026", "Stop waiting");
                var started = DateTime.Now;
                while ((DateTime.Now - started).TotalSeconds < 180 && !cancelWait)
                {
                    if (names.Count > 0 && await Task.Run(() => Runner.AnyRunning(names))) { appeared = true; break; }
                    await Task.Delay(1500);
                }

                if (appeared)
                {
                    var began = DateTime.Now;
                    Sfx.Suspend(true);
                    g.LastPlayed = DateTime.UtcNow;
                    Store.Save(lib);
                    // Hand the game over to a tiny background watcher and close the launcher,
                    // so it doesn't hold memory while you play.
                    bool handedOff = false;
                    try
                    {
                        var psi = new ProcessStartInfo(Program.ExePath, "--watch \"" + g.Id + "\"");
                        psi.UseShellExecute = false;
                        using (Process.Start(psi)) { }
                        handedOff = true;
                    }
                    catch (Exception ex) { Log.Error(ex); }
                    if (handedOff)
                    {
                        running = false;
                        Close();
                        return;
                    }
                    SetBusy("Playing " + g.Name,
                        ps4 ? "Your controller is in PS4 mode. GameShelf switches it back when you quit the game." : "GameShelf comes back when you quit the game.",
                        "I'm done playing");
                    WindowState = WindowState.Minimized;
                    int misses = 0;
                    while (misses < 2 && !cancelWait)
                    {
                        await Task.Delay(3000);
                        if (await Task.Run(() => Runner.AnyRunning(names))) misses = 0; else misses++;
                    }
                    Program.RecordSession(g, began);
                    Store.Save(lib);
                    Sfx.Suspend(false);
                }
                await RevertIfNeeded(ps4);
            }
            catch (Exception ex) { Log.Error(ex); }

            RestoreWindow();
            if (appeared) FinishRun(ps4 ? "Welcome back  \u00B7  controller is back in Xbox mode" : "Welcome back");
            else if (cancelWait) FinishRun(ps4 ? "Stopped waiting  \u00B7  controller is back in Xbox mode" : "Stopped waiting");
            else FinishRun("The game didn't open. If Windows asked for permission, try again and click Yes.");
        }

        async Task RevertIfNeeded(bool ps4)
        {
            await Task.Run(() => { if (ps4 && Ds4.Installed) Ds4.SetMode(false); PcBoost.EndGame(); });
        }

        void FinishRun(string message)
        {
            running = false;
            runningGame = null;
            CloseOverlay();
            UpdateInfo();
            RefreshStatus();
            Toast(message);
        }
    }
}
