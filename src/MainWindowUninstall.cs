using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Threading;

namespace GameShelf
{
    // Uninstall: check what the game has on the PC -> show it -> confirm twice -> remove it with progress.
    public partial class MainWindow
    {
        bool uninstalling;

        ImageSource CoverOf(GameEntry g)
        {
            var tile = tiles.FirstOrDefault(t => t.Game == g);
            if (tile != null && tile.Card.Background is ImageBrush) return ((ImageBrush)tile.Card.Background).ImageSource;
            return Util.Exists(g.CoverPath) ? Img.Load(g.CoverPath, 260) : null;
        }

        void StartUninstall(GameEntry g)
        {
            if (g == null || uninstalling) return;
            cancelWait = false;
            ShowBusy(g, "Getting ready to uninstall", "Checking what " + g.Name + " has on your PC…");
            SetBusy(null, null, "Cancel");
            var snapshotLib = lib;
            Task.Run(() => Uninstaller.Plan(g, snapshotLib)).ContinueWith(t =>
            {
                if (cancelWait) { CloseOverlay(); return; }
                if (t.Exception != null) { Log.Error(t.Exception); CloseOverlay(); Toast("Couldn't check " + g.Name); return; }
                var plan = t.Result;
                if (plan.Blocker != null)
                {
                    ShowMenu("Can't uninstall right now", plan.Blocker, new List<MenuEntry>
                    {
                        new MenuEntry("OK", null, CloseOverlay).I("")
                    }, 0, null, CoverOf(g), null);
                    return;
                }
                ShowUninstallReview(plan, plan.Leftovers.Count > 0, -1);
            }, TaskScheduler.FromCurrentSynchronizationContext());
        }

        static string HowText(UninstallPlan p)
        {
            switch (p.Method)
            {
                case "steam": return "Steam removes the game (it asks you to confirm), then GameShelf cleans up what's left.";
                case "riot": return "The Riot Client removes the game (it asks you to confirm), then GameShelf cleans up what's left.";
                case "uninstaller": return "Runs the game's own uninstaller, then deletes anything it leaves behind.";
                default: return "The files are deleted from your PC for good.";
            }
        }

        // "Documents \u203A Rockstar Games \u203A Red Dead Redemption 2" instead of a long path
        static string Place(string path)
        {
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            var places = new List<KeyValuePair<string, string>>
            {
                new KeyValuePair<string, string>(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "Documents"),
                new KeyValuePair<string, string>(Environment.GetFolderPath(Environment.SpecialFolder.CommonDocuments), "Public Documents"),
                new KeyValuePair<string, string>(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "AppData"),
                new KeyValuePair<string, string>(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AppData"),
                new KeyValuePair<string, string>(Path.Combine(home ?? "", @"AppData\LocalLow"), "AppData"),
                new KeyValuePair<string, string>(Path.Combine(home ?? "", "Saved Games"), "Saved Games"),
            };
            foreach (var kv in places.Where(x => !string.IsNullOrEmpty(x.Key)).OrderByDescending(x => x.Key.Length))
                if (Uninstaller.IsInside(path, kv.Key) && path.Length > kv.Key.Length)
                    return kv.Value + " \u203A " + path.Substring(kv.Key.TrimEnd('\\').Length + 1).Replace("\\", " \u203A ");
            return Shorten(path, 50);
        }

        static string Shorten(string path, int max)
        {
            if (path == null || path.Length <= max) return path;
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (!string.IsNullOrEmpty(home) && path.StartsWith(home, StringComparison.OrdinalIgnoreCase)) path = "~" + path.Substring(home.Length);
            if (path.Length <= max) return path;
            return path.Substring(0, 12) + "…" + path.Substring(path.Length - (max - 13));
        }

        void ShowUninstallReview(UninstallPlan p, bool leftovers, int at)
        {
            var g = p.Game;
            var items = new List<MenuEntry>();
            if (p.GameDir != null)
                items.Add(new MenuEntry("Game files  (" + GameInfo.Size(p.GameBytes) + ")", Shorten(p.GameDir, 70) + "  ·  " + p.GameFiles.ToString("N0") + " files", () => { })
                    .I(""));
            if (p.Leftovers.Count > 0)
            {
                string where = string.Join("  ·  ", p.Leftovers.Take(2).Select(Place));
                if (p.Leftovers.Count > 2) where += "  +" + (p.Leftovers.Count - 2) + " more";
                int idx = items.Count;
                items.Add(new MenuEntry("Saves & settings  (" + GameInfo.Size(p.LeftoverBytes) + ")", where, () => ShowUninstallReview(p, !leftovers, idx))
                    .I("").T(leftovers));
            }
            if (p.Shortcuts.Count > 0)
                items.Add(new MenuEntry("Shortcuts  (" + p.Shortcuts.Count + ")", string.Join("  ·  ", p.Shortcuts.Take(3).Select(x => Path.GetFileNameWithoutExtension(x))) + (p.Shortcuts.Count > 3 ? "  +" + (p.Shortcuts.Count - 3) + " more" : ""), () => { })
                    .I(""));
            long total = p.TotalBytes(leftovers);
            int uIdx = items.Count;
            items.Add(new MenuEntry("Uninstall" + (total > 0 ? "  ·  frees " + GameInfo.Size(total) : ""), HowText(p), () => ConfirmUninstall(p, leftovers, uIdx))
                .I(""));
            items.Add(new MenuEntry("Cancel", null, CloseOverlay).I(""));
            ShowMenu("Uninstall " + g.Name, "Here's everything that will be removed", items, at < 0 ? uIdx : at, null, CoverOf(g), null);
        }

        void ConfirmUninstall(UninstallPlan p, bool leftovers, int backTo)
        {
            var g = p.Game;
            long total = p.TotalBytes(leftovers);
            string what = GameInfo.Size(total) + (leftovers && p.Leftovers.Count > 0 ? (lib.BackupSaves ? " (your saves are backed up first)" : " including your saves and settings") : "");
            var items = new List<MenuEntry>
            {
                new MenuEntry("Keep the game", null, () => ShowUninstallReview(p, leftovers, backTo)).I(""),
                new MenuEntry("Delete permanently", "Removes " + what, () => DoUninstall(p, leftovers)).I(""),
            };
            // the safe choice is selected by default
            ShowMenu("Delete " + g.Name + "?", "This can't be undone. " + what + " will be removed from your PC.", items, 0,
                     () => ShowUninstallReview(p, leftovers, backTo), CoverOf(g), null);
        }

        void DoUninstall(UninstallPlan p, bool leftovers)
        {
            var g = p.Game;
            uninstalling = true;
            cancelWait = false;
            ShowBusy(g, "Uninstalling " + g.Name, "Starting…");
            SetBusy(null, null, "Please wait");
            bool minimizedForStore = false;
            var snapshotLib = lib;
            string lastStage = null;
            Action<UninstallProgress> report = pr =>
            {
                string stage = pr.Stage; long done = pr.Done, total = pr.Total;
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    if (stage == "confirm-steam" || stage == "confirm-riot")
                    {
                        string store = stage == "confirm-steam" ? "Steam" : "the Riot Client";
                        SetBusy("Confirm in " + store, store.Substring(0, 1).ToUpper() + store.Substring(1) + " is asking you to confirm. GameShelf finishes the cleanup after.", "Stop waiting");
                        // get out of the way so the store's window can be seen
                        if (!minimizedForStore && fullScreen) { minimizedForStore = true; WindowState = WindowState.Minimized; }
                    }
                    else
                    {
                        if (minimizedForStore && stage != lastStage) { minimizedForStore = false; RestoreWindow(); }
                        string sub = stage;
                        if (stage == "Deleting files" && total > 0)
                            sub = "Deleted " + GameInfo.Size(done) + " of " + GameInfo.Size(total) + "  ·  " + (int)Math.Min(100, done * 100 / Math.Max(1, total)) + "%";
                        SetBusy(null, sub, "Please wait");
                    }
                    lastStage = stage;
                }), DispatcherPriority.Background);
            };
            bool backup = lib.BackupSaves;
            Task.Run(() => Uninstaller.Run(p, leftovers, snapshotLib, report, () => cancelWait, backup))
                .ContinueWith(t =>
                {
                    uninstalling = false;
                    if (minimizedForStore) RestoreWindow();
                    if (t.Exception != null) { Log.Error(t.Exception); CloseOverlay(); Toast("Uninstall failed: " + t.Exception.InnerException.Message); return; }
                    FinishUninstall(p, t.Result);
                }, TaskScheduler.FromCurrentSynchronizationContext());
        }

        void FinishUninstall(UninstallPlan p, UninstallResult r)
        {
            var g = p.Game;
            CloseOverlay();
            if (r.Cancelled)
            {
                Toast(r.Error == "Cancelled" ? "Uninstall cancelled" : "Stopped waiting · " + g.Name + " wasn't changed by GameShelf");
                return;
            }
            if (r.Error != null) { Toast("Couldn't uninstall " + g.Name + ": " + r.Error); return; }
            if (r.BackupFailed) Toast("Your saves couldn't be backed up, so they were kept");
            if (r.GameGone)
            {
                // neighbour to land on afterwards
                int idx = visible.IndexOf(g);
                string nextId = null;
                if (idx >= 0 && visible.Count > 1) nextId = visible[idx + 1 < visible.Count ? idx + 1 : idx - 1].Id;
                RemoveFromLibrary(g, p.GameDir);
                RebuildTiles(nextId);
                Sfx.Play(Snd.Toast);
                Toast("Uninstalled " + g.Name + "  ·  " + GameInfo.Size(r.Freed) + " freed" + (r.BackupPath != null ? "  \u00B7  saves backed up" : "") + (r.Failed > 0 ? "  ·  " + r.Failed + " files were in use and stay for now" : ""));
            }
            else
            {
                Toast(g.Name + " wasn't fully removed: " + r.Failed + " files are in use or protected. Restart your PC and try again.");
            }
        }

        void RemoveFromLibrary(GameEntry g, string gameDir)
        {
            lib.Games.Remove(g);
            if (gameDir != null && lib.ScanFolders != null)
                lib.ScanFolders.RemoveAll(f => Uninstaller.IsInside(f, gameDir));
            Store.Save(lib);
            // its artwork and screenshots
            try
            {
                var prefix = Util.Safe(g.Id) + "_";
                foreach (var f in Directory.GetFiles(Store.ArtDir, prefix + "*")) try { File.Delete(f); } catch { }
            }
            catch { }
            localFacts.Remove(g.Id);
        }
    }
}
