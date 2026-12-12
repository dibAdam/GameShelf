using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;

namespace GameShelf
{
    // --uninstall-selftest <report> <work folder>: runs the uninstall engine on a fake game built inside
    // <work folder>. Nothing outside that folder is deleted.
    public static class UninstallerTest
    {
        // --uninstall-plan <report>: what Uninstall would do for every game in the library. Deletes nothing.
        public static int DryRun(string report)
        {
            var sb = new StringBuilder();
            var lib = Store.Load();
            foreach (var g in lib.Games)
            {
                var sw = Stopwatch.StartNew();
                var p = Uninstaller.Plan(g, lib);
                sb.AppendLine(g.Name + "  [" + g.Source + "]  planned in " + sw.ElapsedMilliseconds + " ms");
                if (p.Blocker != null) { sb.AppendLine("   BLOCKED: " + p.Blocker); continue; }
                sb.AppendLine("   method: " + p.Method + (p.RunExe != null ? "  (" + p.RunExe + " " + p.RunArgs + ")" : ""));
                sb.AppendLine("   game folder: " + (p.GameDir ?? "-") + "  " + GameInfo.Size(p.GameBytes) + " in " + p.GameFiles + " files");
                foreach (var l in p.Leftovers) sb.AppendLine("   leftover: " + l + "  " + GameInfo.Size(Uninstaller.SizeOf(l)));
                foreach (var s in p.Shortcuts) sb.AppendLine("   shortcut: " + s);
                foreach (var k in p.RegistryKeys) sb.AppendLine("   installed-apps entry: " + k);
                if (p.EpicManifest != null) sb.AppendLine("   epic manifest: " + p.EpicManifest);
            }
            File.WriteAllText(report, sb.ToString());
            return 0;
        }

        public static int Run(string report, string work)
        {
            var log = new StringBuilder();
            int bad = 0;
            Action<bool, string> check = (ok, what) => { log.AppendLine((ok ? "PASS  " : "FAIL  ") + what); if (!ok) bad++; };
            try
            {
                work = Path.GetFullPath(work);
                if (Directory.Exists(work)) Directory.Delete(work, true);
                var games = Path.Combine(work, "Games");
                var fake = Path.Combine(games, "Fake Game");
                var other = Path.Combine(games, "Other Game");
                var outside = Path.Combine(work, "Outside");
                var roaming = Path.Combine(work, @"AppData\Roaming");
                var local = Path.Combine(work, @"AppData\Local");
                var docs = Path.Combine(work, "Docs");
                Func<string, int, string> file = (p, kb) => { Directory.CreateDirectory(Path.GetDirectoryName(p)); File.WriteAllBytes(p, new byte[kb * 1024]); return p; };

                file(Path.Combine(fake, "FakeGame.exe"), 64);
                file(Path.Combine(fake, @"data\pak0.bin"), 2048);
                file(Path.Combine(fake, @"data\deep\a\b\c\pak1.bin"), 512);
                var ro = file(Path.Combine(fake, @"data\readonly.cfg"), 1);
                File.SetAttributes(ro, FileAttributes.ReadOnly | FileAttributes.Hidden);
                file(Path.Combine(other, "Other.exe"), 64);
                var keepOutside = file(Path.Combine(outside, "must-survive.txt"), 1);
                var save1 = file(Path.Combine(roaming, @"Fake Game\save.dat"), 16);
                var save2 = file(Path.Combine(docs, @"Fake Studio\FakeGame\config.ini"), 1);
                var keepOther = file(Path.Combine(local, @"Other Game\keep.dat"), 1);
                var keepSimilar = file(Path.Combine(local, @"Fake Game Tools\keep.dat"), 1);
                // a link inside the game folder pointing outside it: the link goes, the target must stay
                var mk = Process.Start(new ProcessStartInfo("cmd.exe", "/c mklink /J \"" + Path.Combine(fake, "linked") + "\" \"" + outside + "\"") { UseShellExecute = false, CreateNoWindow = true });
                mk.WaitForExit();
                check(Directory.Exists(Path.Combine(fake, @"linked")), "test setup: junction created");

                var lib = new LibraryData();
                lib.ScanFolders = new List<string> { games };
                var g = new GameEntry { Id = "folder:fake", Name = "Fake Game", Source = "PC", InstallDir = fake, LaunchTarget = Path.Combine(fake, "FakeGame.exe") };
                var o = new GameEntry { Id = "folder:other", Name = "Other Game", Source = "PC", InstallDir = other, LaunchTarget = Path.Combine(other, "Other.exe") };
                lib.Games.Add(g); lib.Games.Add(o);
                var prot = Uninstaller.ProtectedDirs();

                // ---- safety: things that must never be deleted
                var never = new List<string> { @"C:\", Environment.GetFolderPath(Environment.SpecialFolder.Windows), Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                    Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                    Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    Store.Dir, @"D:\", @"D:\Games", @"C:\Program Files (x86)\Steam\steamapps\common", @"C:\Program Files (x86)\Steam",
                    Path.GetDirectoryName(Program.ExePath), games, other, work, Path.Combine(work, "AppData") };
                foreach (var n in never)
                {
                    var why = Uninstaller.SafetyProblem(n, lib, g, prot);
                    check(why != null, "refuses to delete " + n + (why != null ? "   (" + why + ")" : ""));
                }
                check(Uninstaller.SafetyProblem(fake, lib, g, prot) == null, "allows deleting the game's own folder");

                // ---- finding the game folder for a game added by its .exe
                var manual = new GameEntry { Name = "Manual", Source = "Manual", LaunchTarget = Path.Combine(games, @"Manual Game\bin\x64\m.exe"), InstallDir = Path.Combine(games, @"Manual Game\bin\x64") };
                check(string.Equals(Uninstaller.GameRoot(manual), Path.Combine(games, "Manual Game"), StringComparison.OrdinalIgnoreCase), "game added by .exe in bin\\x64 -> whole game folder (" + Uninstaller.GameRoot(manual) + ")");

                // ---- leftovers: exactly the two that belong to Fake Game
                var left = Uninstaller.FindLeftovers(g, fake, lib, new List<string> { roaming, local, docs }, prot);
                foreach (var l in left) log.AppendLine("      leftover found: " + l);
                check(left.Count == 2 && left.Any(x => x.EndsWith(@"Roaming\Fake Game")) && left.Any(x => x.EndsWith(@"Fake Studio\FakeGame")), "finds the game's saves/settings and nothing else");

                // ---- blocked while the game is running
                var pingCopy = Path.Combine(fake, "FakeRunning.exe");
                File.Copy(Path.Combine(Environment.SystemDirectory, "ping.exe"), pingCopy);
                var running = Process.Start(new ProcessStartInfo(pingCopy, "-n 30 127.0.0.1") { UseShellExecute = false, CreateNoWindow = true });
                Thread.Sleep(500);
                var blocked = Uninstaller.Plan(g, lib);
                check(blocked.Blocker != null && blocked.Blocker.StartsWith("Close"), "won't uninstall while the game is running (" + blocked.Blocker + ")");
                try { running.Kill(); running.WaitForExit(); } catch { }
                Thread.Sleep(300);

                // ---- the real plan for the fake game (reads the real PC for shortcuts/leftovers, deletes nothing yet)
                var plan = Uninstaller.Plan(g, lib);
                check(plan.Blocker == null, "plan ready: " + (plan.Blocker ?? plan.Method + ", " + GameInfo.Size(plan.GameBytes) + " in " + plan.GameFiles + " files"));
                check(plan.Method == "delete", "no store or uninstaller -> files are deleted directly");
                // use the test leftovers, not anything real
                plan.Leftovers = left;
                plan.LeftoverBytes = left.Sum(x => Uninstaller.SizeOf(x));
                plan.Shortcuts.Clear();
                plan.RegistryKeys.Clear();
                long expected = plan.TotalBytes(true);

                var stages = new List<string>();
                long lastDone = -1; bool monotonic = true;
                var res = Uninstaller.Run(plan, true, lib, pr => { if (!stages.Contains(pr.Stage)) stages.Add(pr.Stage); if (pr.Done < lastDone) monotonic = false; lastDone = pr.Done; }, () => false);
                log.AppendLine("      stages: " + string.Join(" > ", stages));
                check(!Directory.Exists(fake), "game folder deleted (including a read-only hidden file and deep folders)");
                check(!File.Exists(save1) && !File.Exists(save2), "saves/settings deleted");
                check(!Directory.Exists(Path.Combine(roaming, "Fake Game")) && !Directory.Exists(Path.Combine(docs, @"Fake Studio\FakeGame")), "their folders removed too");
                check(File.Exists(keepOutside), "the folder a link pointed to is untouched");
                check(File.Exists(keepOther) && Directory.Exists(other), "the other game and its files are untouched");
                check(File.Exists(keepSimilar), "a similarly named folder (Fake Game Tools) is untouched");
                check(Directory.Exists(Path.Combine(docs, "Fake Studio")), "the publisher folder above the save folder is kept");
                check(res.Failed == 0 && res.GameGone, "result: nothing failed, game gone");
                check(res.Freed == expected, "freed " + GameInfo.Size(res.Freed) + " = expected " + GameInfo.Size(expected));
                check(monotonic, "progress only goes forward");

                // ---- in-use file: reported, not hidden
                var fake2 = Path.Combine(games, "Fake Game 2");
                file(Path.Combine(fake2, "Game2.exe"), 8);
                var locked = file(Path.Combine(fake2, "locked.bin"), 8);
                var g2 = new GameEntry { Id = "folder:fake2", Name = "Fake Game 2", Source = "PC", InstallDir = fake2, LaunchTarget = Path.Combine(fake2, "Game2.exe") };
                lib.Games.Add(g2);
                using (var hold = new FileStream(locked, FileMode.Open, FileAccess.Read, FileShare.None))
                {
                    var p2 = Uninstaller.Plan(g2, lib);
                    p2.Leftovers.Clear(); p2.LeftoverBytes = 0; p2.Shortcuts.Clear(); p2.RegistryKeys.Clear();
                    var r2 = Uninstaller.Run(p2, false, lib, pr => { }, () => false);
                    check(r2.Failed == 1 && File.Exists(locked), "a file in use is counted as not removed (failed=" + r2.Failed + ")");
                }

                // ---- saves are backed up before they're deleted, and can be put back exactly
                var fake3 = Path.Combine(games, "Fake Game 3");
                file(Path.Combine(fake3, "Game3.exe"), 8);
                var saveDir3 = Path.Combine(roaming, "Fake Game 3");
                var s3a = file(Path.Combine(saveDir3, "slot1.sav"), 33);
                var s3b = file(Path.Combine(saveDir3, @"profiles\deep\settings.ini"), 5);
                var before3 = File.ReadAllBytes(s3b);
                var g3 = new GameEntry { Id = "folder:fake3", Name = "Fake Game 3", Source = "PC", InstallDir = fake3, LaunchTarget = Path.Combine(fake3, "Game3.exe") };
                lib.Games.Add(g3);
                var p3 = Uninstaller.Plan(g3, lib);
                p3.Leftovers = new List<string> { saveDir3 }; p3.LeftoverBytes = Uninstaller.SizeOf(saveDir3);
                p3.Shortcuts.Clear(); p3.RegistryKeys.Clear();
                var r3 = Uninstaller.Run(p3, true, lib, pr => { }, () => false, true);
                check(r3.BackupPath != null && File.Exists(r3.BackupPath) && !r3.BackupFailed, "saves zipped before uninstalling: " + r3.BackupPath);
                check(!Directory.Exists(fake3) && !Directory.Exists(saveDir3), "game and save folder removed after the backup");
                var b3 = SaveBackups.For(g3);
                check(b3 != null && b3.Folders.Count == 1, "the backup is found again for the same game");
                if (b3 != null)
                {
                    int n3 = SaveBackups.Restore(b3);
                    check(n3 == 2 && File.Exists(s3a) && File.ReadAllBytes(s3b).SequenceEqual(before3), "restore puts both files back, byte for byte (" + n3 + " files)");
                    SaveBackups.Delete(b3);
                    check(!File.Exists(b3.ZipPath), "backup can be deleted");
                }
                foreach (var extra in SaveBackups.All().Where(x => x.GameId == "folder:fake3")) SaveBackups.Delete(extra);
            }
            catch (Exception ex) { check(false, "crashed: " + ex); }
            log.Insert(0, (bad == 0 ? "ALL PASSED" : bad + " FAILED") + "\r\n");
            File.WriteAllText(report, log.ToString());
            try { Directory.Delete(work, true); } catch { }
            return bad;
        }
    }
}
