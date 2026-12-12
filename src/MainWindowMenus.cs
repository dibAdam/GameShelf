using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Threading;

namespace GameShelf
{
    class MenuRow
    {
        public Border Row;
        public TextBlock Icon, Label, Detail, Value, Chevron;
        public Border Track, Knob;
        public ScaleTransform Scale;
    }

    public partial class MainWindow
    {
        static readonly Color Accent = Color.FromRgb(76, 141, 255);
        static readonly Color Accent2 = Color.FromRgb(146, 96, 255);

        bool menuDock;
        Action menuBack;
        string menuKey;
        readonly List<MenuRow> menuRows = new List<MenuRow>();
        Grid menuListGrid;
        Border menuHighlight;
        TranslateTransform menuHighlightShift;
        TextBlock dockDetail;

        // ================================================================ side panel menus
        void ShowMenu(string title, string subtitle, List<MenuEntry> items, int startSel = 0, Action back = null,
                      ImageSource image = null, string icon = null)
        {
            // re-showing the same menu (after a toggle) swaps it in place, without the entrance animation
            bool same = overlayOpen && state == UiState.Menu && !menuDock && menuKey == title;
            state = UiState.Menu;
            menuDock = false;
            menuKey = title;
            menuItems = items;
            menuBack = back;
            menuSel = Math.Max(0, Math.Min(items.Count - 1, startSel));
            menuRows.Clear();

            var panel = new Border
            {
                Width = 780, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 44, 44, 44),
                CornerRadius = new CornerRadius(36),
                Background = new LinearGradientBrush(Color.FromArgb(252, 30, 33, 43), Color.FromArgb(252, 15, 17, 23), 90),
                BorderBrush = Dim(0.10), BorderThickness = new Thickness(1),
                Padding = new Thickness(30, 36, 30, 28)
            };
            var dock = new DockPanel { LastChildFill = true };

            var header = new Grid { Margin = new Thickness(10, 0, 10, 0) };
            header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            FrameworkElement badge = null;
            if (image != null)
            {
                badge = new Border
                {
                    Width = 86, Height = 129, CornerRadius = new CornerRadius(14), Margin = new Thickness(0, 0, 24, 0),
                    Background = new ImageBrush(image) { Stretch = Stretch.UniformToFill }
                };
            }
            else if (icon != null)
            {
                var ib = new Border
                {
                    Width = 72, Height = 72, CornerRadius = new CornerRadius(22), Margin = new Thickness(0, 0, 22, 0),
                    VerticalAlignment = VerticalAlignment.Center,
                    Background = new LinearGradientBrush(Accent, Accent2, 45)
                };
                ib.Child = new TextBlock { Text = icon, FontFamily = IconFont, FontSize = 32, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                badge = ib;
            }
            if (badge != null) header.Children.Add(badge);
            var ht = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            Grid.SetColumn(ht, 1);
            ht.Children.Add(new TextBlock { Text = title, FontSize = 36, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap, MaxHeight = 98, TextTrimming = TextTrimming.CharacterEllipsis });
            if (!string.IsNullOrEmpty(subtitle))
                ht.Children.Add(new TextBlock { Text = subtitle, FontSize = 19, Foreground = Dim(0.55), Margin = new Thickness(0, 6, 0, 0), TextWrapping = TextWrapping.Wrap, MaxHeight = 80, TextTrimming = TextTrimming.CharacterEllipsis });
            header.Children.Add(ht);
            DockPanel.SetDock(header, Dock.Top);
            dock.Children.Add(header);

            var legend = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(14, 18, 0, 0) };
            legend.Children.Add(LegendItem("✕", "Select"));
            legend.Children.Add(LegendItem("○", "Back"));
            DockPanel.SetDock(legend, Dock.Bottom);
            dock.Children.Add(legend);

            menuListGrid = new Grid();
            menuHighlightShift = new TranslateTransform();
            menuHighlight = new Border
            {
                CornerRadius = new CornerRadius(20), Background = Brushes.White, VerticalAlignment = VerticalAlignment.Top,
                Height = 0, RenderTransform = menuHighlightShift, IsHitTestVisible = false
            };
            menuListGrid.Children.Add(menuHighlight);
            var rows = new StackPanel();
            for (int i = 0; i < items.Count; i++) rows.Children.Add(MakeMenuRow(items[i], i, !same));
            menuListGrid.Children.Add(rows);
            var scroller = new ScrollViewer { Content = menuListGrid, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, Focusable = false };
            // long lists fade out at the bottom: a gradient drawn on top is far cheaper than an opacity mask
            var listHost = new Grid { Margin = new Thickness(0, 26, 0, 0) };
            listHost.Children.Add(scroller);
            listHost.Children.Add(new Border
            {
                Height = 60, VerticalAlignment = VerticalAlignment.Bottom, IsHitTestVisible = false,
                Background = new LinearGradientBrush(Color.FromArgb(0, 17, 19, 25), Color.FromArgb(252, 16, 18, 24), 90)
            });
            dock.Children.Add(listHost);

            panel.Child = dock;
            if (same) SwapOverlay(panel); else ShowOverlay(panel, OverlayAnim.Right);
            PaintMenu(true);
        }

        FrameworkElement LegendItem(string symbol, string label)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 30, 0) };
            var c = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(15), BorderBrush = Dim(0.45), BorderThickness = new Thickness(1.5), VerticalAlignment = VerticalAlignment.Center };
            c.Child = new TextBlock { Text = symbol, FontSize = 13, FontFamily = new FontFamily("Segoe UI Symbol"), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Foreground = Dim(0.75) };
            sp.Children.Add(c);
            sp.Children.Add(new TextBlock { Text = label, FontSize = 18, Foreground = Dim(0.55), Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center });
            return sp;
        }

        Border MakeMenuRow(MenuEntry e, int idx, bool animateIn)
        {
            var p = new MenuRow();
            var row = new Border { CornerRadius = new CornerRadius(20), Padding = new Thickness(20, 16, 22, 16), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(52) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            p.Icon = new TextBlock { Text = e.Icon ?? "", FontFamily = IconFont, FontSize = 24, VerticalAlignment = VerticalAlignment.Center };
            g.Children.Add(p.Icon);
            var tx = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            Grid.SetColumn(tx, 1);
            p.Label = new TextBlock { Text = e.Label, FontSize = 24, FontWeight = FontWeights.Medium, TextTrimming = TextTrimming.CharacterEllipsis };
            tx.Children.Add(p.Label);
            if (!string.IsNullOrEmpty(e.Detail))
            {
                p.Detail = new TextBlock { Text = e.Detail, FontSize = 17, Margin = new Thickness(0, 3, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis };
                tx.Children.Add(p.Detail);
            }
            g.Children.Add(tx);
            var right = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(16, 0, 0, 0) };
            Grid.SetColumn(right, 2);
            if (e.Toggle >= 0)
            {
                p.Track = new Border { Width = 60, Height = 34, CornerRadius = new CornerRadius(17), Padding = new Thickness(4) };
                p.Knob = new Border
                {
                    Width = 26, Height = 26, CornerRadius = new CornerRadius(13), Background = Brushes.White,
                    HorizontalAlignment = e.Toggle == 1 ? HorizontalAlignment.Right : HorizontalAlignment.Left
                };
                p.Track.Child = p.Knob;
                right.Children.Add(p.Track);
            }
            else if (e.Value != null)
            {
                p.Value = new TextBlock { Text = e.Value, FontSize = 20, FontWeight = FontWeights.Medium, VerticalAlignment = VerticalAlignment.Center, MaxWidth = 270, TextTrimming = TextTrimming.CharacterEllipsis };
                right.Children.Add(p.Value);
                p.Chevron = new TextBlock { Text = "", FontFamily = IconFont, FontSize = 15, Margin = new Thickness(12, 2, 0, 0), VerticalAlignment = VerticalAlignment.Center };
                right.Children.Add(p.Chevron);
            }
            g.Children.Add(right);
            row.Child = g;
            row.MouseEnter += (s, a) => { if (!cursorHidden && state == UiState.Menu && menuSel != idx) { menuSel = idx; PaintMenu(); } };
            row.MouseLeftButtonUp += (s, a) => { if (state != UiState.Menu) return; menuSel = idx; PaintMenu(); ActivateMenu(); };
            p.Row = row;
            menuRows.Add(p);
            return row;
        }

        void PaintMenu() { PaintMenu(false); }

        void PaintMenu(bool instant)
        {
            if (menuDock) { PaintDock(instant); return; }
            for (int i = 0; i < menuRows.Count; i++)
            {
                var p = menuRows[i];
                bool on = i == menuSel;
                p.Label.Foreground = on ? darkText : Brushes.White;
                p.Icon.Foreground = on ? darkText : Dim(0.78);
                if (p.Detail != null) p.Detail.Foreground = on ? new SolidColorBrush(Color.FromArgb(165, 12, 13, 16)) : Dim(0.5);
                if (p.Value != null) p.Value.Foreground = on ? darkText : Dim(0.72);
                if (p.Chevron != null) p.Chevron.Foreground = on ? darkText : Dim(0.4);
                if (p.Track != null)
                {
                    bool val = menuItems[i].Toggle == 1;
                    p.Track.Background = val ? new SolidColorBrush(Accent) : on ? new SolidColorBrush(Color.FromRgb(196, 199, 207)) : Dim(0.2);
                }
            }
            if (menuSel < 0 || menuSel >= menuRows.Count) return;
            var target = menuRows[menuSel].Row;
            if (target.ActualHeight <= 0)
            {
                Dispatcher.BeginInvoke(new Action(() => { if (!menuDock && menuRows.Count > 0 && menuRows[Math.Min(menuSel, menuRows.Count - 1)].Row.ActualHeight > 0) PaintMenu(true); }), DispatcherPriority.Loaded);
                return;
            }
            double y = target.TranslatePoint(new Point(0, 0), menuListGrid).Y;
            Animate(menuHighlightShift, TranslateTransform.YProperty, y, instant ? 0 : 230);
            // height snaps (animating it would re-layout the whole list every frame); only the position glides
            menuHighlight.Height = target.ActualHeight;
            target.BringIntoView();
        }

        void ActivateMenu()
        {
            if (menuItems == null || menuSel < 0 || menuSel >= menuItems.Count) return;
            var e = menuItems[menuSel];
            Sfx.Play(e.Toggle >= 0 || e.Value != null ? Snd.Toggle : Snd.Select);
            if (menuSel < menuRows.Count)
            {
                // a little press
                var el = menuRows[menuSel].Row;
                var st = new ScaleTransform(1, 1);
                el.RenderTransformOrigin = new Point(0.5, 0.5);
                if (!menuDock) el.RenderTransform = st; else st = menuRows[menuSel].Scale;
                if (st != null)
                {
                    double baseScale = menuDock ? 1.07 : 1;
                    var a = new DoubleAnimation(baseScale * 0.95, baseScale, TimeSpan.FromMilliseconds(260)) { EasingFunction = smooth };
                    st.BeginAnimation(ScaleTransform.ScaleXProperty, a);
                    st.BeginAnimation(ScaleTransform.ScaleYProperty, a);
                }
            }
            if (e.Act != null) e.Act();
        }

        void MenuCommand(Cmd c)
        {
            int n = menuItems == null ? 0 : menuItems.Count;
            if (n == 0) { CloseOverlay(); return; }
            int prev = menuSel;
            bool dir = false;
            if (menuDock)
            {
                if (c == Cmd.Left) { menuSel = Math.Max(0, menuSel - 1); dir = true; }
                else if (c == Cmd.Right) { menuSel = Math.Min(n - 1, menuSel + 1); dir = true; }
                else if (c == Cmd.Up || c == Cmd.Down) return;
            }
            else
            {
                if (c == Cmd.Up) { menuSel = Math.Max(0, menuSel - 1); dir = true; }
                else if (c == Cmd.Down) { menuSel = Math.Min(n - 1, menuSel + 1); dir = true; }
                else if (c == Cmd.PageLeft) { menuSel = 0; dir = true; }
                else if (c == Cmd.PageRight) { menuSel = n - 1; dir = true; }
                else if (c == Cmd.Left) { c = Cmd.Back; }
            }
            if (dir)
            {
                if (menuSel == prev) Sfx.Play(Snd.Bump);
                else { Sfx.Play(Snd.Move, menuDock ? (menuSel > prev ? 0.35f : -0.35f) : 0f); PaintMenu(); }
                return;
            }
            if (c == Cmd.Accept) ActivateMenu();
            else if (c == Cmd.Back || c == Cmd.Menu)
            {
                Sfx.Play(Snd.Back);
                var b = menuBack;
                if (b != null) b(); else CloseOverlay();
            }
        }

        // ================================================================ main menu: a control-center dock
        void OpenMainMenu() { OpenMainMenu(0); }

        void OpenMainMenu(int at)
        {
            var items = new List<MenuEntry>();
            items.Add(new MenuEntry("Scan for games", "Look for new games in Steam, Epic, Riot and your game folders", () => { CloseOverlay(); Scan(); }).I(""));
            items.Add(new MenuEntry("Add a game", "Pick any game's .exe file to add it", () => { CloseOverlay(); AddManual(); }).I(""));
            items.Add(new MenuEntry("Game folders", lib.ScanFolders.Count == 0 ? "No folders yet" : "Watching " + string.Join(",  ", lib.ScanFolders), () => OpenFolders(0)).I(""));
            items.Add(new MenuEntry("Settings", "Start with Windows, shortcuts, sounds and music", () => OpenSettings(0)).I(""));
            int hidden = lib.Games.Count(g => g.Hidden);
            items.Add(new MenuEntry(showHidden ? "Hide hidden" : "Hidden games",
                showHidden ? "Hidden games are showing. Select to tuck them away again." : (hidden == 0 ? "No hidden games" : hidden + " hidden · select to show them"), () =>
            {
                showHidden = !showHidden;
                var keep = Current == null ? null : Current.Id;
                RebuildTiles(keep);
                OpenMainMenu(4);
            }).I(showHidden ? "" : ""));
            if (Ds4.Installed)
                items.Add(new MenuEntry("DS4Windows", "Open the controller app", () =>
                {
                    CloseOverlay();
                    try
                    {
                        var psi = new System.Diagnostics.ProcessStartInfo(Ds4.Exe);
                        psi.UseShellExecute = true;
                        psi.WorkingDirectory = System.IO.Path.GetDirectoryName(Ds4.Exe);
                        System.Diagnostics.Process.Start(psi);
                    }
                    catch (Exception ex) { Log.Error(ex); }
                }).I(""));
            items.Add(new MenuEntry(fullScreen ? "Window" : "Full screen", fullScreen ? "Show GameShelf in a window (F11)" : "Fill the screen (F11)", () => { CloseOverlay(); ApplyFullScreen(!fullScreen); }).I(fullScreen ? "" : ""));
            if (lib.RunInBackground)
            {
                items.Add(new MenuEntry("Close", "GameShelf keeps waiting in the background" + ShortcutHint(), Close).I(""));
                items.Add(new MenuEntry("Quit", "Close GameShelf and stop the background helper", () => { Agent.Stop(); Close(); }).I(""));
            }
            else
                items.Add(new MenuEntry("Exit", "Close GameShelf", Close).I(""));
            ShowDock(items, at);
        }

        void ShowDock(List<MenuEntry> items, int startSel)
        {
            bool same = overlayOpen && state == UiState.Menu && menuDock;
            state = UiState.Menu;
            menuDock = true;
            menuKey = "dock";
            menuItems = items;
            menuBack = null;
            menuSel = Math.Max(0, Math.Min(items.Count - 1, startSel));
            menuRows.Clear();

            var panel = new Border
            {
                VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(110, 0, 110, 66),
                CornerRadius = new CornerRadius(42),
                Background = new LinearGradientBrush(Color.FromArgb(250, 31, 34, 45), Color.FromArgb(250, 15, 17, 23), 90),
                BorderBrush = Dim(0.10), BorderThickness = new Thickness(1),
                Padding = new Thickness(50, 40, 50, 34)
            };
            var sp = new StackPanel();

            var top = new Grid();
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            var clock = new StackPanel();
            var tline = new StackPanel { Orientation = Orientation.Horizontal };
            tline.Children.Add(new TextBlock { Text = DateTime.Now.ToString("h:mm"), FontSize = 62, FontWeight = FontWeights.SemiBold });
            tline.Children.Add(new TextBlock { Text = DateTime.Now.ToString("tt"), FontSize = 26, FontWeight = FontWeights.Medium, Foreground = Dim(0.6), VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(10, 0, 0, 12) });
            clock.Children.Add(tline);
            clock.Children.Add(new TextBlock { Text = DateTime.Now.ToString("dddd, MMMM d"), FontSize = 22, Foreground = Dim(0.6), Margin = new Thickness(2, -4, 0, 0) });
            top.Children.Add(clock);
            var stats = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
            Grid.SetColumn(stats, 1);
            long total = lib.Games.Sum(x => x.PlayMinutes);
            var most = lib.Games.Where(x => x.PlayMinutes > 0).OrderByDescending(x => x.PlayMinutes).FirstOrDefault();
            int sessions = lib.Games.Sum(x => x.Sessions == null ? 0 : x.Sessions.Count);
            stats.Children.Add(DockStat("", lib.Games.Count(x => !x.Hidden).ToString(), "Games"));
            stats.Children.Add(DockStat("", GameInfo.Duration(total), "Total play time"));
            if (sessions > 0) stats.Children.Add(DockStat("", sessions.ToString(), sessions == 1 ? "Session" : "Sessions"));
            else stats.Children.Add(DockStat("\uEDA2", GameInfo.Size(lib.Games.Where(x => !x.Hidden).Sum(x => x.SizeBytes)), "Space used"));
            stats.Children.Add(DockStat("", most == null ? "—" : most.Name, "Most played"));
            top.Children.Add(stats);
            sp.Children.Add(top);
            sp.Children.Add(new Border { Height = 1, Background = Dim(0.09), Margin = new Thickness(0, 30, 0, 32) });

            // tiles share the width evenly, so any number of them fits (a fixed width ran off the edge with 9)
            var row = new System.Windows.Controls.Primitives.UniformGrid { Rows = 1, Columns = items.Count, Margin = new Thickness(-9, 0, -9, 0) };
            for (int i = 0; i < items.Count; i++) row.Children.Add(MakeDockTile(items[i], i, !same));
            sp.Children.Add(row);
            dockDetail = new TextBlock { FontSize = 21, Foreground = Dim(0.62), Margin = new Thickness(4, 28, 0, 0), Height = 30, TextTrimming = TextTrimming.CharacterEllipsis };
            sp.Children.Add(dockDetail);
            var legend = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(2, 14, 0, 0) };
            legend.Children.Add(LegendItem("✕", "Select"));
            legend.Children.Add(LegendItem("○", "Close"));
            legend.Children.Add(LegendItem("↔", "Move"));
            sp.Children.Add(legend);

            panel.Child = sp;
            if (same) SwapOverlay(panel); else ShowOverlay(panel, OverlayAnim.Up);
            PaintDock(true);
        }

        FrameworkElement DockStat(string icon, string value, string label)
        {
            var b = new StackPanel { Margin = new Thickness(56, 0, 0, 0) };
            var v = new StackPanel { Orientation = Orientation.Horizontal };
            v.Children.Add(new TextBlock { Text = icon, FontFamily = IconFont, FontSize = 22, Foreground = new SolidColorBrush(Accent), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 3, 12, 0) });
            v.Children.Add(new TextBlock { Text = value, FontSize = 30, FontWeight = FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 340 });
            b.Children.Add(v);
            b.Children.Add(new TextBlock { Text = label, FontSize = 18, Foreground = Dim(0.5), Margin = new Thickness(34, 2, 0, 0) });
            return b;
        }

        FrameworkElement MakeDockTile(MenuEntry e, int idx, bool animateIn)
        {
            var p = new MenuRow();
            p.Scale = new ScaleTransform(1, 1);
            var tile = new Border
            {
                Height = 166, CornerRadius = new CornerRadius(34), Margin = new Thickness(9, 0, 9, 0),
                Background = Dim(0.08), Cursor = Cursors.Hand, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = p.Scale,
                CacheMode = new BitmapCache { RenderAtScale = 1.15 }
            };
            var g = new Grid();
            p.Icon = new TextBlock { Text = e.Icon ?? "", FontFamily = IconFont, FontSize = 44, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 0, 34) };
            p.Label = new TextBlock { Text = e.Label, FontSize = 18, FontWeight = FontWeights.Medium, TextAlignment = TextAlignment.Center, TextWrapping = TextWrapping.Wrap, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(10, 0, 10, 22), MaxHeight = 50 };
            g.Children.Add(p.Icon);
            g.Children.Add(p.Label);
            tile.Child = g;
            tile.MouseEnter += (s, a) => { if (!cursorHidden && state == UiState.Menu && menuSel != idx) { menuSel = idx; PaintMenu(); } };
            tile.MouseLeftButtonUp += (s, a) => { if (state != UiState.Menu) return; menuSel = idx; PaintMenu(); ActivateMenu(); };
            p.Row = tile;
            menuRows.Add(p);
            return tile;
        }

        void PaintDock(bool instant)
        {
            for (int i = 0; i < menuRows.Count; i++)
            {
                var p = menuRows[i];
                bool on = i == menuSel;
                p.Row.Background = on ? (Brush)Brushes.White : Dim(0.08);
                p.Icon.Foreground = on ? darkText : Brushes.White;
                p.Label.Foreground = on ? darkText : Dim(0.85);
                Animate(p.Scale, ScaleTransform.ScaleXProperty, on ? 1.07 : 1, instant ? 0 : 240);
                Animate(p.Scale, ScaleTransform.ScaleYProperty, on ? 1.07 : 1, instant ? 0 : 240);
                Panel.SetZIndex(p.Row, on ? 1 : 0);
            }
            if (dockDetail != null && menuSel >= 0 && menuSel < menuItems.Count)
            {
                dockDetail.Text = menuItems[menuSel].Detail ?? "";
                if (!instant) dockDetail.BeginAnimation(OpacityProperty, new DoubleAnimation(0.2, 1, TimeSpan.FromMilliseconds(220)));
            }
        }

        // ================================================================ animation helper
        void Animate(IAnimatable target, DependencyProperty dp, double to, int ms) { Animate(target, dp, to, ms, smooth); }

        void Animate(IAnimatable target, DependencyProperty dp, double to, int ms, IEasingFunction ez)
        {
            if (ms <= 0)
            {
                target.BeginAnimation(dp, null);
                ((DependencyObject)target).SetValue(dp, to);
                return;
            }
            // nothing to do if it's already there (avoids starting animations that would only cost frames)
            var cur = (double)((DependencyObject)target).GetValue(dp);
            if (Math.Abs(cur - to) < 0.0005 && !target.HasAnimatedProperties) return;
            var a = new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = ez };
            a.Freeze();
            target.BeginAnimation(dp, a, HandoffBehavior.SnapshotAndReplace);
        }
    }
}
