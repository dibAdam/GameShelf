using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows;
using System.Windows.Media;
using System.Windows.Threading;

namespace GameShelf
{
    // A scripted run through the UI (run with --snapshot <report.txt> --menu perf) that records frame timing
    // and CPU use, so smoothness can be measured instead of guessed.
    public partial class MainWindow
    {
        readonly List<double> frameTimes = new List<double>();
        readonly List<double> actionTimes = new List<double>();
        readonly List<string> slowOps = new List<string>();

        static string OpName(DispatcherOperation op)
        {
            try
            {
                var f = typeof(DispatcherOperation).GetField("_method", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance);
                var d = f == null ? null : f.GetValue(op) as Delegate;
                if (d == null) return "?";
                var target = d.Target;
                string t = d.Method.DeclaringType == null ? "" : d.Method.DeclaringType.Name;
                if (target != null && target.GetType().Name.Contains("Timer")) return "timer";
                return t + "." + d.Method.Name;
            }
            catch { return "?"; }
        }
        readonly Stopwatch perfClock = new Stopwatch();
        readonly StringBuilder perfReport = new StringBuilder();

        void RunPerfTest()
        {
            if (snapMenu == "perf-idle") { RunIdleTest(); return; }
            // run the sound mixer too, at zero volume, so its cost is included
            Sfx.Volume = 0;
            Sfx.Start(true, true, false);
            perfReport.AppendLine("render tier " + (RenderCapability.Tier >> 16) + "  frame rate cap " + Program.FrameRate + " fps");
            // time every piece of work the UI thread does, to name whatever causes a hitch
            var opClock = new Dictionary<DispatcherOperation, Stopwatch>();
            Dispatcher.Hooks.OperationStarted += (s, e) => { opClock[e.Operation] = Stopwatch.StartNew(); };
            Dispatcher.Hooks.OperationCompleted += (s, e) =>
            {
                Stopwatch sw;
                if (!opClock.TryGetValue(e.Operation, out sw)) return;
                opClock.Remove(e.Operation);
                if (!perfClock.IsRunning || sw.Elapsed.TotalMilliseconds < 8) return;
                slowOps.Add(string.Format("{0,6:0.0} ms  {1}  ({2})", sw.Elapsed.TotalMilliseconds, OpName(e.Operation), e.Operation.Priority));
            };
            CompositionTarget.Rendering += (s, e) => { if (perfClock.IsRunning) frameTimes.Add(perfClock.Elapsed.TotalMilliseconds); };
            var steps = new List<KeyValuePair<string, List<KeyValuePair<int, Action>>>>();

            Func<int, int, Cmd, List<KeyValuePair<int, Action>>> repeat = (count, gap, cmd) =>
            {
                var l = new List<KeyValuePair<int, Action>>();
                for (int i = 0; i < count; i++) l.Add(new KeyValuePair<int, Action>(gap, () => Do(cmd)));
                return l;
            };
            var browse = repeat(4, 220, Cmd.Right);
            browse.AddRange(repeat(4, 220, Cmd.Left));
            browse.AddRange(repeat(4, 220, Cmd.Right));
            browse.AddRange(repeat(4, 220, Cmd.Left));
            browse.Add(new KeyValuePair<int, Action>(700, null));
            steps.Add(Step("browse (1 press / 220 ms)", browse));
            var hold = repeat(8, 110, Cmd.Right);
            hold.AddRange(repeat(8, 110, Cmd.Left));
            hold.Add(new KeyValuePair<int, Action>(700, null));
            steps.Add(Step("hold stick (1 move / 110 ms)", hold));
            var det = new List<KeyValuePair<int, Action>>();
            det.Add(new KeyValuePair<int, Action>(0, () => Do(Cmd.Down)));
            det.Add(new KeyValuePair<int, Action>(1200, () => Do(Cmd.Right)));
            det.Add(new KeyValuePair<int, Action>(450, () => Do(Cmd.Right)));
            det.Add(new KeyValuePair<int, Action>(450, () => Do(Cmd.Left)));
            det.Add(new KeyValuePair<int, Action>(450, () => Do(Cmd.Left)));
            det.Add(new KeyValuePair<int, Action>(600, () => Do(Cmd.Up)));
            det.Add(new KeyValuePair<int, Action>(900, null));
            steps.Add(Step("game info page", det));
            var menu = new List<KeyValuePair<int, Action>>();
            menu.Add(new KeyValuePair<int, Action>(0, () => Do(Cmd.Menu)));
            menu.AddRange(repeat(3, 250, Cmd.Right));
            menu.Add(new KeyValuePair<int, Action>(400, () => Do(Cmd.Back)));
            menu.Add(new KeyValuePair<int, Action>(600, () => OpenSettings(0)));
            menu.AddRange(repeat(5, 220, Cmd.Down));
            menu.Add(new KeyValuePair<int, Action>(400, () => Do(Cmd.Back)));
            menu.Add(new KeyValuePair<int, Action>(400, () => Do(Cmd.Back)));
            menu.Add(new KeyValuePair<int, Action>(800, null));
            steps.Add(Step("menus (first time)", menu));
            steps.Add(Step("menus (again)", new List<KeyValuePair<int, Action>>(menu)));
            var idle = new List<KeyValuePair<int, Action>>();
            idle.Add(new KeyValuePair<int, Action>(5000, null));
            steps.Add(Step("idle 5 s (should draw nothing)", idle));

            var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(4500) };
            t.Tick += (s, e) => { t.Stop(); RunSteps(steps, 0); };
            t.Start();
        }

        // CPU use while GameShelf just sits there, with nothing hooked into rendering
        void RunIdleTest()
        {
            Sfx.Volume = 0;
            Sfx.Start(true, true, false);
            var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(6) };
            double cpu0 = 0;
            int phase = 0;
            t.Tick += (s, e) =>
            {
                var p = Process.GetCurrentProcess();
                if (phase++ == 0) { cpu0 = p.TotalProcessorTime.TotalMilliseconds; t.Interval = TimeSpan.FromSeconds(10); return; }
                t.Stop();
                double cpu = p.TotalProcessorTime.TotalMilliseconds - cpu0;
                File.WriteAllText(snapshotPath, string.Format("idle for 10 s: CPU {0:0} ms ({1:0.00}% of one core, {2:0.000}% of the whole CPU)  memory {3} MB", cpu, cpu / 100, cpu / 100 / Environment.ProcessorCount, p.WorkingSet64 / 1048576)
                    + string.Format("\r\nprivate {0} MB  managed heap {1} MB  image cache {2} MB in {3} pictures  sound {4} MB", p.PrivateMemorySize64 / 1048576, GC.GetTotalMemory(true) / 1048576, Img.CacheBytes() / 1048576, Img.CacheCount(), Sfx.BankBytes() / 1048576));
                Close();
            };
            t.Start();
        }

        static KeyValuePair<string, List<KeyValuePair<int, Action>>> Step(string name, List<KeyValuePair<int, Action>> actions)
        {
            return new KeyValuePair<string, List<KeyValuePair<int, Action>>>(name, actions);
        }

        void RunSteps(List<KeyValuePair<string, List<KeyValuePair<int, Action>>>> steps, int index)
        {
            if (index >= steps.Count)
            {
                File.WriteAllText(snapshotPath, perfReport.ToString());
                Close();
                return;
            }
            var step = steps[index];
            frameTimes.Clear();
            actionTimes.Clear();
            var proc = Process.GetCurrentProcess();
            double cpu0 = proc.TotalProcessorTime.TotalMilliseconds;
            perfClock.Restart();
            int i = 0;
            var timer = new DispatcherTimer(DispatcherPriority.Input);
            Action next = null;
            next = () =>
            {
                if (i >= step.Value.Count)
                {
                    double total = perfClock.Elapsed.TotalMilliseconds;
                    perfClock.Stop();
                    proc.Refresh();
                    double cpu = proc.TotalProcessorTime.TotalMilliseconds - cpu0;
                    Summarize(step.Key, total, cpu);
                    RunSteps(steps, index + 1);
                    return;
                }
                var a = step.Value[i++];
                timer.Interval = TimeSpan.FromMilliseconds(Math.Max(1, a.Key));
                timer.Tag = a.Value;
                timer.Start();
            };
            timer.Tick += (s, e) =>
            {
                timer.Stop();
                var act = timer.Tag as Action;
                if (act != null) { actionTimes.Add(perfClock.Elapsed.TotalMilliseconds); act(); }
                next();
            };
            next();
        }

        void Summarize(string name, double totalMs, double cpuMs)
        {
            var gaps = new List<double>();
            // only frames in the 400 ms after an action count: that's when things are moving. (WPF ticks at a
            // relaxed pace while a frame listener is attached even if nothing moves; those ticks aren't frames.)
            for (int k = 1; k < frameTimes.Count; k++)
            {
                double tk = frameTimes[k];
                if (actionTimes.Any(a => tk >= a && tk <= a + 400)) gaps.Add(tk - frameTimes[k - 1]);
            }
            // only gaps while something was animating count as frames (long idle gaps between steps are not hitches)
            var active = gaps.Where(g => g < 250).OrderBy(g => g).ToList();
            double target = 1000.0 / Program.FrameRate;
            string s = string.Format("{0,-32} frames {1,4}  avg {2,5:0.0} ms  p95 {3,5:0.0} ms  worst {4,6:0.0} ms  hitches>{5:0}ms {6,3}  CPU {7,5:0} ms over {8:0} ms ({9:0.0}% of one core)",
                name, frameTimes.Count,
                active.Count == 0 ? 0 : active.Average(),
                active.Count == 0 ? 0 : active[(int)(active.Count * 0.95)],
                gaps.Count == 0 ? 0 : gaps.Where(g => g < 250).DefaultIfEmpty(0).Max(),
                target * 2, active.Count(g => g > target * 2),
                cpuMs, totalMs, 100 * cpuMs / totalMs);
            perfReport.AppendLine(s);
            foreach (var op in slowOps.Take(8)) perfReport.AppendLine("      slow UI work: " + op);
            slowOps.Clear();
        }
    }
}
