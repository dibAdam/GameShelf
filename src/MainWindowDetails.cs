using System;
using System.Collections.Generic;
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
using System.Windows.Threading;
using Rectangle = System.Windows.Shapes.Rectangle;

namespace GameShelf
{
    // The game page you scroll down into (like a PS5 game hub): stats, play activity, store info and screenshots.
    public partial class MainWindow
    {
        const double DetailsTop = 1000, DetailsShift = 852;

        Grid page, detailsPanel;
        TranslateTransform pageShift, heroShift;
        Rectangle dimScrim, topScrim;
        bool detailsView;
        StackPanel hintsMain, hintsDetails;
        TextBlock keyHint;
        int detailsToken;

        class LocalFacts
        {
            public bool Exists;
            public string Version, Drive;
            public DateTime? Installed;
            public long Free, Total;
        }

        readonly Dictionary<string, LocalFacts> localFacts = new Dictionary<string, LocalFacts>();
        readonly HashSet<string> factsPending = new HashSet<string>();
        DispatcherTimer detailsTimer;

        static LocalFacts ReadFacts(GameEntry g)
        {
            var f = new LocalFacts();
            try
            {
                f.Exists = !string.IsNullOrEmpty(g.InstallDir) && Directory.Exists(g.InstallDir);
                if (!f.Exists) return f;
                f.Version = GameInfo.Version(g);
                f.Installed = GameInfo.InstalledOn(g);
                var di = new DriveInfo(Path.GetPathRoot(g.InstallDir));
                f.Drive = di.Name.TrimEnd('\\');
                f.Free = di.AvailableFreeSpace;
                f.Total = di.TotalSize;
            }
            catch { }
            return f;
        }

        // Folder facts (version, install date, free space) for a game, or null while they're being read.
        LocalFacts Facts(GameEntry g)
        {
            LocalFacts f;
            if (localFacts.TryGetValue(g.Id, out f)) return f;
            if (factsPending.Add(g.Id))
            {
                var gg = g;
                var ui = TaskScheduler.FromCurrentSynchronizationContext();
                Task.Run(() => ReadFacts(gg)).ContinueWith(t =>
                {
                    factsPending.Remove(gg.Id);
                    localFacts[gg.Id] = t.Result;
                    if (detailsView && Current == gg) UpdateDetails(false);
                }, ui);
            }
            return null;
        }

        // Flicking through games on the info page rebuilds it once you settle, not on every step.
        void ScheduleDetails()
        {
            if (detailsTimer == null)
            {
                detailsTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(130) };
                detailsTimer.Tick += (s, e) => { detailsTimer.Stop(); if (detailsView) UpdateDetails(false); };
            }
            detailsPanel.BeginAnimation(OpacityProperty, new DoubleAnimation(0.35, TimeSpan.FromMilliseconds(120)));
            detailsTimer.Stop();
            detailsTimer.Start();
        }

        void PreloadFacts()
        {
            var games = lib.Games.Where(g => !localFacts.ContainsKey(g.Id)).ToList();
            var ui = TaskScheduler.FromCurrentSynchronizationContext();
            Task.Run(() => games.Select(g => new KeyValuePair<string, LocalFacts>(g.Id, ReadFacts(g))).ToList()).ContinueWith(t =>
            {
                foreach (var kv in t.Result) localFacts[kv.Key] = kv.Value;
            }, ui);
        }

        void BuildDetails()
        {
            detailsPanel = new Grid { Margin = new Thickness(RowX, DetailsTop, RowX, 0), VerticalAlignment = VerticalAlignment.Top, Height = 840 };
            page.Children.Add(detailsPanel);
        }

        void ShowDetails(bool on)
        {
            if (on && Current == null) return;
            if (on == detailsView) return;
            detailsView = on;
            if (on) StopTrailer(); else Dispatcher.BeginInvoke(new Action(ScheduleTrailer), DispatcherPriority.Background);
            if (on)
            {
                UpdateDetails(true);
                // lay the page out now so the scroll starts smoothly instead of hitching on its first frame
                detailsPanel.UpdateLayout();
            }
            Sfx.Play(on ? Snd.Open : Snd.Close);
            Animate(pageShift, TranslateTransform.YProperty, on ? -DetailsShift : 0, 620);
            Animate(dimScrim, OpacityProperty, on ? 0.78 : 0, 520);
            Animate(topScrim, OpacityProperty, on ? 1 : 0, 420);
            Animate(infoPanel, OpacityProperty, on ? 0 : 1, on ? 260 : 520);
            Animate(rowCanvas, OpacityProperty, on ? 0 : 1, on ? 300 : 520);
            Animate(heroShift, TranslateTransform.YProperty, on ? -Math.Max(80, root.ActualHeight * 0.1) : 0, 760);
            hintsMain.Visibility = on ? Visibility.Collapsed : Visibility.Visible;
            hintsDetails.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
            keyHint.Text = on ? "Keyboard:  ↑ or Esc back  ·  ← → other games  ·  Enter play"
                              : "Keyboard:  Enter play  ·  ↓ details  ·  Y mode  ·  O options  ·  Esc menu";
            Fade(on ? (UIElement)hintsDetails : hintsMain, 1, 300, null);
        }

        // ------------------------------------------------------------------ building the page
        Border Glass()
        {
            return new Border
            {
                CornerRadius = new CornerRadius(26),
                Background = new LinearGradientBrush(Color.FromArgb(200, 30, 34, 44), Color.FromArgb(185, 18, 20, 27), 90),
                BorderBrush = Dim(0.10), BorderThickness = new Thickness(1),
                Padding = new Thickness(28, 24, 28, 24)
            };
        }

        TextBlock Label(string text, double size, double alpha, FontWeight weight)
        {
            return new TextBlock { Text = text, FontSize = size, Foreground = alpha >= 1 ? (Brush)Brushes.White : Dim(alpha), FontWeight = weight, TextTrimming = TextTrimming.CharacterEllipsis };
        }

        FrameworkElement StatCard(string icon, string title, string value, string sub, UIElement extra)
        {
            var card = Glass();
            var g = new Grid();
            var sp = new StackPanel();
            sp.Children.Add(Label(title, 18, 0.55, FontWeights.Medium));
            sp.Children.Add(new TextBlock { Text = value, FontSize = 40, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 6, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis });
            if (!string.IsNullOrEmpty(sub)) sp.Children.Add(new TextBlock { Text = sub, FontSize = 17, Foreground = Dim(0.55), Margin = new Thickness(0, 4, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis });
            if (extra != null) sp.Children.Add(extra);
            g.Children.Add(sp);
            g.Children.Add(new TextBlock { Text = icon, FontFamily = IconFont, FontSize = 22, Foreground = new SolidColorBrush(Accent), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top });
            card.Child = g;
            card.Height = 172;
            return card;
        }

        static string Capital(string s) { return string.IsNullOrEmpty(s) ? s : char.ToUpper(s[0]) + s.Substring(1); }

        void UpdateDetails(bool animateIn)
        {
            detailsPanel.Children.Clear();
            var g = Current;
            if (g == null) return;
            int token = ++detailsToken;
            var facts = Facts(g);   // disk lookups happen in the background, never on the UI thread
            var sessions = g.Sessions ?? new List<PlaySession>();
            var col = new StackPanel();

            // ---------- row 1: stat cards
            var stats = new Grid();
            for (int i = 0; i < 9; i++) stats.ColumnDefinitions.Add(new ColumnDefinition { Width = i % 2 == 1 ? new GridLength(24) : new GridLength(1, GridUnitType.Star) });
            var cards = new List<FrameworkElement>();

            cards.Add(StatCard("", "Time played", g.PlayMinutes > 0 ? GameInfo.Duration(g.PlayMinutes) : "Not yet",
                sessions.Count > 0 ? sessions.Count + (sessions.Count == 1 ? " session" : " sessions") : (g.PlayMinutes > 0 ? "Tracked by GameShelf" : "Play from GameShelf to track it"), null));

            cards.Add(StatCard("", "Last played", g.LastPlayed.HasValue ? Capital(Ago(g.LastPlayed.Value)) : "Never",
                g.LastPlayed.HasValue ? g.LastPlayed.Value.ToLocalTime().ToString("ddd, MMM d  ·  h:mm tt") : "Ready when you are", null));

            if (sessions.Count > 0)
            {
                double avg = sessions.Average(s => s.Minutes);
                int longest = sessions.Max(s => s.Minutes);
                cards.Add(StatCard("", "Average session", GameInfo.Duration((long)Math.Round(avg)), "Longest  " + GameInfo.Duration(longest), null));
            }
            else
            {
                var added = g.Added != default(DateTime) ? g.Added.ToLocalTime() : ((facts != null ? facts.Installed : null) ?? DateTime.Now);
                cards.Add(StatCard("", "In your library", added.ToString("MMM d, yyyy"), "Added to GameShelf", null));
            }

            var ranked = lib.Games.Where(x => x.PlayMinutes > 0).OrderByDescending(x => x.PlayMinutes).ToList();
            long totalAll = ranked.Sum(x => x.PlayMinutes);
            int rank = ranked.IndexOf(g) + 1;
            cards.Add(StatCard("", "Library rank", rank > 0 ? "#" + rank : "—",
                rank > 0 ? Math.Round(100.0 * g.PlayMinutes / Math.Max(1, totalAll)) + "% of all your play time"
                         : "of " + lib.Games.Count + " games", null));

            string sizeText = g.SizeBytes > 0 ? GameInfo.Size(g.SizeBytes) : (facts == null || facts.Exists ? "Measuring…" : "—");
            string driveText = null;
            UIElement bar = null;
            try
            {
                if (facts != null && facts.Total > 0)
                {
                    driveText = facts.Drive + "  ·  " + GameInfo.Size(facts.Free) + " free";
                    double used = 1 - (double)facts.Free / Math.Max(1, facts.Total);
                    var track = new Grid { Height = 5, Margin = new Thickness(0, 8, 0, 0) };
                    track.Children.Add(new Border { CornerRadius = new CornerRadius(3), Background = Dim(0.14) });
                    var fillGrid = new Grid();
                    fillGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.02, used), GridUnitType.Star) });
                    fillGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.02, 1 - used), GridUnitType.Star) });
                    fillGrid.Children.Add(new Border { CornerRadius = new CornerRadius(3), Background = new LinearGradientBrush(Accent, Accent2, 0) });
                    track.Children.Add(fillGrid);
                    bar = track;
                }
            }
            catch { }
            var sizeCard = StatCard("", "Size on disk", sizeText, driveText, bar);
            cards.Add(sizeCard);

            for (int i = 0; i < cards.Count; i++) { Grid.SetColumn(cards[i], i * 2); stats.Children.Add(cards[i]); }
            col.Children.Add(stats);

            // ---------- row 2: about + play activity
            var mid = new Grid { Margin = new Thickness(0, 22, 0, 0), Height = 380 };
            mid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1040) });
            mid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
            mid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            var about = AboutCard(g);
            mid.Children.Add(about);
            var act = ActivityCard(g, sessions);
            Grid.SetColumn(act, 2);
            mid.Children.Add(act);
            col.Children.Add(mid);

            // ---------- row 3: screenshots (or game files when there are none)
            var shots = (g.Screenshots ?? new List<string>()).Where(Util.Exists).Take(4).ToList();
            var bottom = new StackPanel { Margin = new Thickness(0, 22, 0, 0) };
            if (shots.Count > 0)
            {
                bottom.Children.Add(Label("Screenshots", 24, 1, FontWeights.SemiBold));
                var strip = new Grid { Margin = new Thickness(0, 14, 0, 0), Height = 190 };
                for (int i = 0; i < 7; i++) strip.ColumnDefinitions.Add(new ColumnDefinition { Width = i % 2 == 1 ? new GridLength(24) : new GridLength(1, GridUnitType.Star) });
                for (int i = 0; i < shots.Count; i++)
                {
                    var b = new Border { CornerRadius = new CornerRadius(20), Background = Dim(0.06), BorderBrush = Dim(0.10), BorderThickness = new Thickness(1) };
                    Grid.SetColumn(b, i * 2);
                    strip.Children.Add(b);
                    var path = shots[i];
                    var target = b;
                    var ui = TaskScheduler.FromCurrentSynchronizationContext();
                    Task.Run(() => Img.Load(path, 640)).ContinueWith(t =>
                    {
                        if (token != detailsToken || t.Result == null) return;
                        target.Background = new ImageBrush(t.Result) { Stretch = Stretch.UniformToFill };
                        target.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(300)));
                    }, ui);
                }
                bottom.Children.Add(strip);
            }
            else bottom.Children.Add(FilesCard(g));
            col.Children.Add(bottom);

            detailsPanel.Children.Add(col);
            if (animateIn)
            {
                int k = 0;
                foreach (FrameworkElement el in cards.Concat(new FrameworkElement[] { about, act, bottom }))
                {
                    var tt = new TranslateTransform(0, 30);
                    el.RenderTransform = tt;
                    el.Opacity = 0;
                    var delay = TimeSpan.FromMilliseconds(160 + k * 45);
                    el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(380)) { BeginTime = delay });
                    tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(30, 0, TimeSpan.FromMilliseconds(520)) { BeginTime = delay, EasingFunction = smooth });
                    k++;
                }
            }
            else
            {
                detailsPanel.BeginAnimation(OpacityProperty, new DoubleAnimation(0.3, 1, TimeSpan.FromMilliseconds(260)));
            }
        }

        FrameworkElement AboutCard(GameEntry g)
        {
            var card = Glass();
            var dock = new DockPanel { LastChildFill = true };

            var head = new Grid();
            head.Children.Add(Label("About", 24, 1, FontWeights.SemiBold));
            if (g.Metacritic > 0)
            {
                var mc = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
                mc.Children.Add(new TextBlock { Text = "Metacritic", FontSize = 17, Foreground = Dim(0.55), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 12, 0) });
                var c = g.Metacritic >= 75 ? Color.FromRgb(102, 204, 51) : g.Metacritic >= 50 ? Color.FromRgb(255, 204, 51) : Color.FromRgb(255, 80, 80);
                var box = new Border { Width = 50, Height = 40, CornerRadius = new CornerRadius(10), Background = new SolidColorBrush(c) };
                box.Child = new TextBlock { Text = g.Metacritic.ToString(), FontSize = 21, FontWeight = FontWeights.Bold, Foreground = darkText, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                mc.Children.Add(box);
                head.Children.Add(mc);
            }
            DockPanel.SetDock(head, Dock.Top);
            dock.Children.Add(head);

            var desc = new TextBlock
            {
                Text = !string.IsNullOrEmpty(g.Description) ? g.Description
                     : (lib.FetchArtwork ? "No store description for this game." : "Turn on “Download artwork & game info” in Settings to see a description, genres and screenshots."),
                FontSize = 20, LineHeight = 30, Foreground = Dim(string.IsNullOrEmpty(g.Description) ? 0.5 : 0.82),
                TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.WordEllipsis, MaxHeight = 90, Margin = new Thickness(0, 12, 0, 0)
            };
            DockPanel.SetDock(desc, Dock.Top);
            dock.Children.Add(desc);

            var facts = new Grid { Margin = new Thickness(0, 18, 0, 0) };
            facts.ColumnDefinitions.Add(new ColumnDefinition());
            facts.ColumnDefinitions.Add(new ColumnDefinition());
            facts.ColumnDefinitions.Add(new ColumnDefinition());
            var list = new List<KeyValuePair<string, string>>();
            list.Add(new KeyValuePair<string, string>("Developer", NonEmpty(g.Developers)));
            list.Add(new KeyValuePair<string, string>("Publisher", NonEmpty(g.Publishers)));
            list.Add(new KeyValuePair<string, string>("Released", NonEmpty(g.ReleaseDate)));
            list.Add(new KeyValuePair<string, string>("Genre", g.Genres != null && g.Genres.Count > 0 ? string.Join(", ", g.Genres.Take(3)) : "—"));
            var lf = Facts(g);
            var inst = lf != null ? lf.Installed : null;
            list.Add(new KeyValuePair<string, string>("Installed", inst.HasValue ? inst.Value.ToString("MMM d, yyyy") : "—"));
            list.Add(new KeyValuePair<string, string>("Version", NonEmpty(lf != null ? lf.Version : null)));
            for (int i = 0; i < list.Count; i++)
            {
                var f = new StackPanel { Margin = new Thickness(0, 0, 24, 12) };
                f.Children.Add(Label(list[i].Key, 16, 0.48, FontWeights.Medium));
                f.Children.Add(Label(list[i].Value, 20, 0.92, FontWeights.Medium));
                Grid.SetColumn(f, i % 3);
                if (facts.RowDefinitions.Count <= i / 3) facts.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                Grid.SetRow(f, i / 3);
                facts.Children.Add(f);
            }
            DockPanel.SetDock(facts, Dock.Top);
            dock.Children.Add(facts);

            var chips = new WrapPanel { VerticalAlignment = VerticalAlignment.Bottom, MaxHeight = 40, ClipToBounds = true };
            string cs = g.ControllerSupport == "full" ? "Full controller support" : g.ControllerSupport == "partial" ? "Partial controller support" : null;
            if (cs != null) chips.Children.Add(Chip("", cs, true));
            chips.Children.Add(Chip("", g.IsPs4 ? "Starts in PS4 mode" : "Starts in Xbox mode", false));
            foreach (var f in (g.Features ?? new List<string>()).Take(4)) chips.Children.Add(Chip(null, f, false));
            dock.Children.Add(chips);

            card.Child = dock;
            return card;
        }

        static string NonEmpty(string s) { return string.IsNullOrWhiteSpace(s) ? "—" : s; }

        Border Chip(string icon, string text, bool accent)
        {
            var b = new Border
            {
                CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 6, 15, 7), Margin = new Thickness(0, 0, 10, 0),
                Background = accent ? new SolidColorBrush(Color.FromArgb(60, Accent.R, Accent.G, Accent.B)) : Dim(0.10),
                BorderBrush = accent ? new SolidColorBrush(Color.FromArgb(120, Accent.R, Accent.G, Accent.B)) : null,
                BorderThickness = new Thickness(accent ? 1 : 0)
            };
            var sp = new StackPanel { Orientation = Orientation.Horizontal };
            if (icon != null) sp.Children.Add(new TextBlock { Text = icon, FontFamily = IconFont, FontSize = 15, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 8, 0) });
            sp.Children.Add(new TextBlock { Text = text, FontSize = 17, FontWeight = FontWeights.Medium, VerticalAlignment = VerticalAlignment.Center });
            b.Child = sp;
            return b;
        }

        FrameworkElement ActivityCard(GameEntry g, List<PlaySession> sessions)
        {
            var card = Glass();
            var dock = new DockPanel { LastChildFill = true };
            var head = new Grid();
            head.Children.Add(Label("Play activity", 24, 1, FontWeights.SemiBold));
            var today = DateTime.Now.Date;
            var perDay = new long[14];
            foreach (var s in sessions)
            {
                var d = s.Start.ToLocalTime().Date;
                int idx = 13 - (int)(today - d).TotalDays;
                if (idx >= 0 && idx < 14) perDay[idx] += s.Minutes;
            }
            long twoWeeks = perDay.Sum();
            head.Children.Add(new TextBlock { Text = "Last 14 days  ·  " + GameInfo.Duration(twoWeeks), FontSize = 17, Foreground = Dim(0.55), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center });
            DockPanel.SetDock(head, Dock.Top);
            dock.Children.Add(head);

            if (sessions.Count == 0)
            {
                var empty = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
                empty.Children.Add(new TextBlock { Text = "", FontFamily = IconFont, FontSize = 44, Foreground = Dim(0.3), HorizontalAlignment = HorizontalAlignment.Center });
                empty.Children.Add(new TextBlock { Text = "Your play history shows up here", FontSize = 20, FontWeight = FontWeights.Medium, Margin = new Thickness(0, 14, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
                empty.Children.Add(new TextBlock { Text = "after you play this game from GameShelf.", FontSize = 18, Foreground = Dim(0.5), Margin = new Thickness(0, 4, 0, 0), HorizontalAlignment = HorizontalAlignment.Center });
                dock.Children.Add(empty);
                card.Child = dock;
                return card;
            }

            long max = Math.Max(30, perDay.Max());
            var chart = new Grid { Margin = new Thickness(0, 20, 0, 0) };
            chart.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            chart.RowDefinitions.Add(new RowDefinition { Height = new GridLength(30) });
            for (int i = 0; i < 14; i++) chart.ColumnDefinitions.Add(new ColumnDefinition());
            // faint guide lines
            for (int l = 1; l <= 3; l++)
            {
                var line = new Border { Height = 1, Background = Dim(0.06), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 230.0 * l / 3) };
                Grid.SetColumnSpan(line, 14);
                chart.Children.Add(line);
            }
            for (int i = 0; i < 14; i++)
            {
                var day = today.AddDays(i - 13);
                bool isToday = i == 13;
                double h = perDay[i] <= 0 ? 4 : Math.Max(10, 230.0 * perDay[i] / max);
                var barCol = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center };
                if (perDay[i] > 0)
                    barCol.Children.Add(new TextBlock { Text = GameInfo.Duration(perDay[i]), FontSize = 12, Foreground = Dim(0.6), HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 4) });
                var bar = new Border
                {
                    Width = 22, Height = h, CornerRadius = new CornerRadius(7, 7, 3, 3),
                    Background = perDay[i] <= 0 ? Dim(0.12) : isToday ? (Brush)Brushes.White : new LinearGradientBrush(Accent2, Accent, 90),
                    RenderTransformOrigin = new Point(0.5, 1), RenderTransform = new ScaleTransform(1, 0)
                };
                ((ScaleTransform)bar.RenderTransform).BeginAnimation(ScaleTransform.ScaleYProperty,
                    new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(600)) { BeginTime = TimeSpan.FromMilliseconds(300 + i * 25), EasingFunction = smooth });
                barCol.Children.Add(bar);
                Grid.SetColumn(barCol, i);
                chart.Children.Add(barCol);
                var lbl = new TextBlock { Text = day.ToString("ddd").Substring(0, 1), FontSize = 15, Foreground = isToday ? Brushes.White : Dim(0.45), FontWeight = isToday ? FontWeights.SemiBold : FontWeights.Normal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom };
                Grid.SetColumn(lbl, i);
                Grid.SetRow(lbl, 1);
                chart.Children.Add(lbl);
            }
            dock.Children.Add(chart);
            card.Child = dock;
            return card;
        }

        FrameworkElement FilesCard(GameEntry g)
        {
            var card = Glass();
            card.Height = 232;
            var sp = new StackPanel();
            sp.Children.Add(Label("Game files", 24, 1, FontWeights.SemiBold));
            var grid = new Grid { Margin = new Thickness(0, 16, 0, 0) };
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            var rows = new List<KeyValuePair<string, string>>();
            bool uri = (g.LaunchTarget ?? "").Contains("://");
            rows.Add(new KeyValuePair<string, string>("Starts with", uri ? SourceLabel(g) + " launcher" : Path.GetFileName(g.LaunchTarget ?? "")));
            rows.Add(new KeyValuePair<string, string>("Folder", NonEmpty(g.InstallDir)));
            rows.Add(new KeyValuePair<string, string>("Store", SourceLabel(g) + (!string.IsNullOrEmpty(g.SteamAppId) ? "  ·  App " + g.SteamAppId : "")));
            rows.Add(new KeyValuePair<string, string>("Controller", g.IsPs4 ? "PS4 mode (virtual DualShock 4)" : "Xbox mode (virtual Xbox controller)"));
            for (int i = 0; i < rows.Count; i++)
            {
                var f = new StackPanel { Margin = new Thickness(0, 0, 30, 14) };
                f.Children.Add(Label(rows[i].Key, 16, 0.48, FontWeights.Medium));
                f.Children.Add(Label(rows[i].Value, 20, 0.92, FontWeights.Medium));
                Grid.SetColumn(f, i % 2);
                if (grid.RowDefinitions.Count <= i / 2) grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                Grid.SetRow(f, i / 2);
                grid.Children.Add(f);
            }
            sp.Children.Add(grid);
            card.Child = sp;
            return card;
        }

        // ------------------------------------------------------------------ background jobs
        async void MeasureSizes()
        {
            if (snapshotPath != null) return;
            bool changed = false;
            foreach (var g in lib.Games.ToList())
            {
                if (string.IsNullOrEmpty(g.InstallDir)) continue;
                if (g.SizeBytes > 0 && g.SizeChecked.HasValue && (DateTime.UtcNow - g.SizeChecked.Value).TotalDays < 3) continue;
                var gg = g;
                long size = 0;
                try { size = await Task.Run(() => Directory.Exists(gg.InstallDir) ? GameInfo.FolderSize(gg.InstallDir) : 0); }
                catch (Exception ex) { Log.Error(ex); }
                if (size <= 0) continue;
                gg.SizeBytes = size;
                gg.SizeChecked = DateTime.UtcNow;
                changed = true;
                if (gg == Current) { UpdateChips(gg); if (detailsView) UpdateDetails(false); }
            }
            if (changed) Store.Save(lib);
        }
    }
}
