using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;

namespace GameShelf
{
    public enum Snd { Move, Select, Back, Open, Close, Toggle, Bump, Launch, Startup, Toast }

    // UI sounds and ambient music. Everything is synthesized at startup (no audio files) and played through
    // a small low-latency mixer, so sounds can overlap and the music keeps playing underneath.
    public static class Sfx
    {
        const int Rate = 44100;
        const float MusicLevel = 0.2f;
        static volatile float volume = 0.5f;

        static Mixer mixer;
        static float[][] bank;
        public static long BankBytes() { var b = bank; long n = 0; if (b != null) foreach (var x in b) if (x != null) n += x.Length * 4L; return n; }
        static volatile bool soundsOn = true, musicOn = true, active = true, ducked, suspended, startupWanted;
        static readonly object gate = new object();

        public static void Start(bool sounds, bool music, bool playStartup)
        {
            soundsOn = sounds;
            musicOn = music;
            startupWanted = playStartup;
            var t = new Thread(() =>
            {
                try
                {
                    var m = new Mixer(Rate);
                    m.Master = MasterFor(volume);
                    if (!m.Open()) return;
                    bank = Synth.BuildBank(Rate);
                    lock (gate) mixer = m;
                    if (startupWanted) Play(Snd.Startup);
                    var amb = Synth.Ambient(Rate);
                    m.SetAmbient(amb);
                    UpdateMusic();
                }
                catch (Exception ex) { Log.Error(ex); }
            });
            t.IsBackground = true;
            t.Priority = ThreadPriority.BelowNormal;
            t.Start();
        }

        public static void Play(Snd s) { Play(s, 0f, 1f); }
        public static void Play(Snd s, float pan) { Play(s, pan, 1f); }

        // 0..1 from the Settings volume; 100% is still well below full scale so it never blasts
        public static float Volume
        {
            get { return volume; }
            set { volume = Math.Max(0f, Math.Min(1f, value)); var m = mixer; if (m != null) m.Master = MasterFor(volume); }
        }

        static float MasterFor(float v) { return 0.75f * v * v; }

        // pan: -1 = left, 0 = centre, 1 = right
        public static void Play(Snd s, float pan, float gain)
        {
            if (!soundsOn) return;
            var m = mixer;
            var b = bank;
            if (m == null || b == null) return;
            m.Play(b[(int)s], pan, gain);
        }

        public static bool SoundsOn { get { return soundsOn; } set { soundsOn = value; } }
        public static bool MusicOn { get { return musicOn; } set { musicOn = value; UpdateMusic(); } }

        // The window is in front (music plays) or not (music fades away).
        public static void SetActive(bool isActive) { active = isActive; UpdateMusic(); }

        // Music gets quieter while a menu is open.
        public static void Duck(bool d) { ducked = d; UpdateMusic(); }

        // Music stops while a game is starting / running.
        public static void Suspend(bool s) { suspended = s; UpdateMusic(); }

        static void UpdateMusic()
        {
            var m = mixer;
            if (m == null) return;
            float target = musicOn && active && !suspended ? MusicLevel * (ducked ? 0.55f : 1f) : 0f;
            m.AmbientTarget = target;
        }

        public static void Shutdown()
        {
            Mixer m;
            lock (gate) { m = mixer; mixer = null; }
            if (m == null) return;
            m.FadeOutQuick();
            Thread.Sleep(140);
            m.Close();
        }
    }

    class Mixer
    {
        const int Frames = 600, NumBuf = 4, MaxVoices = 14;
        readonly int rate;
        IntPtr hwo;
        readonly IntPtr[] hdrs = new IntPtr[NumBuf];
        readonly IntPtr[] datas = new IntPtr[NumBuf];
        int hdrSize, offFlags;
        readonly AutoResetEvent evt = new AutoResetEvent(false);
        readonly object gate = new object();
        readonly List<Voice> voices = new List<Voice>();
        readonly float[] mix = new float[Frames * 2];
        readonly short[] pcm = new short[Frames * 2];
        float[] amb;
        int ambPos;
        float ambGain;
        volatile float ambTarget;
        volatile bool quick;
        Thread thread;
        volatile bool running;

        class Voice { public float[] Data; public int Pos; public float L, R; }

        public Mixer(int rate) { this.rate = rate; }

        public float AmbientTarget { set { ambTarget = value; if (value > 0) wake.Set(); } }

        // overall loudness of everything (sounds and music)
        public volatile float Master = 0.4f;
        readonly AutoResetEvent wake = new AutoResetEvent(false);
        int idleBuffers;
        bool paused;

        public void SetAmbient(float[] data) { amb = data; }

        public void FadeOutQuick() { quick = true; ambTarget = 0; lock (gate) voices.Clear(); }

        public bool Open()
        {
            var fmt = new WAVEFORMATEX
            {
                wFormatTag = 1, nChannels = 2, nSamplesPerSec = (uint)rate, wBitsPerSample = 16,
                nBlockAlign = 4, nAvgBytesPerSec = (uint)rate * 4, cbSize = 0
            };
            int r = waveOutOpen(out hwo, -1, ref fmt, evt.SafeWaitHandle.DangerousGetHandle(), IntPtr.Zero, 0x00050000);
            if (r != 0) return false;
            int p = IntPtr.Size;
            hdrSize = p == 8 ? 48 : 32;
            offFlags = p == 8 ? 24 : 16;
            var zero = new byte[hdrSize];
            for (int i = 0; i < NumBuf; i++)
            {
                datas[i] = Marshal.AllocHGlobal(Frames * 4);
                hdrs[i] = Marshal.AllocHGlobal(hdrSize);
                Marshal.Copy(zero, 0, hdrs[i], hdrSize);
                Marshal.WriteIntPtr(hdrs[i], 0, datas[i]);
                Marshal.WriteInt32(hdrs[i], p, Frames * 4);
                waveOutPrepareHeader(hwo, hdrs[i], hdrSize);
            }
            running = true;
            thread = new Thread(Loop);
            thread.IsBackground = true;
            thread.Priority = ThreadPriority.Highest;
            thread.Start();
            return true;
        }

        public void Play(float[] data, float pan, float gain)
        {
            if (data == null) return;
            var v = new Voice { Data = data };
            v.L = (pan > 0 ? 1f - pan * 0.55f : 1f) * gain;
            v.R = (pan < 0 ? 1f + pan * 0.55f : 1f) * gain;
            lock (gate)
            {
                if (voices.Count >= MaxVoices) voices.RemoveAt(0);
                voices.Add(v);
            }
            wake.Set();
        }

        void Loop()
        {
            try
            {
                for (int i = 0; i < NumBuf; i++) Submit(i);
                while (running)
                {
                    evt.WaitOne(30);
                    if (!running) break;
                    // after a second of silence, stop feeding the sound card at all until something plays
                    if (!paused && idleBuffers > 75) { paused = true; waveOutReset(hwo); }
                    if (paused)
                    {
                        wake.WaitOne();
                        if (!running) break;
                        paused = false;
                        idleBuffers = 0;
                    }
                    for (int i = 0; i < NumBuf; i++)
                        if ((Marshal.ReadInt32(hdrs[i], offFlags) & 1) != 0) Submit(i);
                }
            }
            catch (Exception ex) { Log.Error(ex); }
        }

        void Submit(int i)
        {
            Fill();
            Marshal.Copy(pcm, 0, datas[i], pcm.Length);
            waveOutWrite(hwo, hdrs[i], hdrSize);
        }

        void Fill()
        {
            Array.Clear(mix, 0, mix.Length);
            lock (gate)
            {
                for (int v = voices.Count - 1; v >= 0; v--)
                {
                    var vo = voices[v];
                    var d = vo.Data;
                    int p = vo.Pos;
                    int n = Math.Min(Frames, (d.Length - p) / 2);
                    float l = vo.L, r = vo.R;
                    for (int f = 0; f < n; f++)
                    {
                        mix[2 * f] += d[p + 2 * f] * l;
                        mix[2 * f + 1] += d[p + 2 * f + 1] * r;
                    }
                    vo.Pos = p + n * 2;
                    if (vo.Pos >= d.Length - 1) voices.RemoveAt(v);
                }
            }
            var a = amb;
            if (a != null)
            {
                float target = ambTarget, g = ambGain;
                float step = 1f / (rate * (quick ? 0.1f : 1.6f));
                for (int f = 0; f < Frames; f++)
                {
                    if (g < target) { g += step * 0.6f; if (g > target) g = target; }
                    else if (g > target) { g -= step; if (g < target) g = target; }
                    if (g > 0)
                    {
                        mix[2 * f] += a[ambPos] * g;
                        mix[2 * f + 1] += a[ambPos + 1] * g;
                    }
                    ambPos += 2;
                    if (ambPos >= a.Length) ambPos = 0;
                }
                ambGain = g;
            }
            bool silent;
            lock (gate) silent = voices.Count == 0;
            if (silent && ambGain <= 0 && ambTarget <= 0) idleBuffers++; else idleBuffers = 0;
            float master = Master;
            for (int i = 0; i < mix.Length; i++)
            {
                float s = mix[i] * master;
                // gentle limiter so stacked sounds never crackle
                if (s > 0.8f) s = 0.8f + (s - 0.8f) / (1f + (s - 0.8f) * 5f);
                else if (s < -0.8f) s = -0.8f + (s + 0.8f) / (1f - (s + 0.8f) * 5f);
                if (s > 1f) s = 1f; else if (s < -1f) s = -1f;
                pcm[i] = (short)(s * 32000);
            }
        }

        public void Close()
        {
            running = false;
            evt.Set();
            wake.Set();
            if (thread != null) thread.Join(300);
            try
            {
                waveOutReset(hwo);
                for (int i = 0; i < NumBuf; i++)
                {
                    waveOutUnprepareHeader(hwo, hdrs[i], hdrSize);
                    Marshal.FreeHGlobal(hdrs[i]);
                    Marshal.FreeHGlobal(datas[i]);
                }
                waveOutClose(hwo);
            }
            catch { }
        }

        [StructLayout(LayoutKind.Sequential)]
        struct WAVEFORMATEX
        {
            public ushort wFormatTag, nChannels;
            public uint nSamplesPerSec, nAvgBytesPerSec;
            public ushort nBlockAlign, wBitsPerSample, cbSize;
        }

        [DllImport("winmm.dll")] static extern int waveOutOpen(out IntPtr h, int device, ref WAVEFORMATEX fmt, IntPtr callback, IntPtr instance, int flags);
        [DllImport("winmm.dll")] static extern int waveOutPrepareHeader(IntPtr h, IntPtr hdr, int size);
        [DllImport("winmm.dll")] static extern int waveOutUnprepareHeader(IntPtr h, IntPtr hdr, int size);
        [DllImport("winmm.dll")] static extern int waveOutWrite(IntPtr h, IntPtr hdr, int size);
        [DllImport("winmm.dll")] static extern int waveOutReset(IntPtr h);
        [DllImport("winmm.dll")] static extern int waveOutClose(IntPtr h);
    }

    // Original sound design: soft clicks, glassy bells and an ambient pad, all generated from sine waves and noise.
    static class Synth
    {
        static int R;

        public static float[][] BuildBank(int rate)
        {
            R = rate;
            var bank = new float[Enum.GetValues(typeof(Snd)).Length][];

            // Move: a short, soft "tock"
            var m = Buf(0.35);
            Tone(m, 0, 0.09, 1850, 1650, 1.0, 0.0008, 0.014, 2.0, 0.22, 3.01, 0.08);
            Noise(m, 0, 0.014, 0.35, 7000, 2500, 0.0004, 0.012, 11);
            bank[(int)Snd.Move] = Finish(m, 0.12, 0.55, 0.20);

            // Select: two glassy bell notes
            var s = Buf(1.5);
            Tone(s, 0, 0.9, 1046.5, 0, 1.0, 0.0015, 0.20, 2.0, 0.30, 3.0, 0.10, 4.2, 0.05);
            Tone(s, 0.05, 0.9, 1568, 0, 0.75, 0.0015, 0.24, 2.0, 0.22);
            Tone(s, 0, 0.25, 523.25, 0, 0.30, 0.002, 0.07);
            bank[(int)Snd.Select] = Finish(s, 0.32, 0.80, 0.30);

            // Back: two notes stepping down
            var b = Buf(0.9);
            Tone(b, 0, 0.16, 880, 840, 0.9, 0.001, 0.045, 2.0, 0.2);
            Tone(b, 0.065, 0.3, 659.3, 630, 0.9, 0.001, 0.07, 2.0, 0.15);
            bank[(int)Snd.Back] = Finish(b, 0.2, 0.7, 0.24);

            // Open: an airy swell rising up
            var o = Buf(1.3);
            Noise(o, 0, 0.36, 0.55, 500, 5200, 0.2, 0.16, 21);
            Tone(o, 0.04, 0.45, 523.25, 784, 0.35, 0.09, 0.16, 2.0, 0.15);
            bank[(int)Snd.Open] = Finish(o, 0.3, 0.78, 0.22);

            // Close: the same, falling
            var c = Buf(1.1);
            Noise(c, 0, 0.28, 0.45, 4500, 450, 0.025, 0.22, 31);
            Tone(c, 0, 0.32, 784, 523.25, 0.3, 0.02, 0.11, 2.0, 0.12);
            bank[(int)Snd.Close] = Finish(c, 0.25, 0.72, 0.18);

            // Toggle: a crisp double click
            var t = Buf(0.4);
            Tone(t, 0, 0.05, 2350, 0, 0.9, 0.0006, 0.010);
            Tone(t, 0.055, 0.07, 3150, 0, 0.8, 0.0006, 0.012);
            bank[(int)Snd.Toggle] = Finish(t, 0.12, 0.5, 0.22);

            // Bump: a soft low thud at the end of a list
            var u = Buf(0.45);
            Tone(u, 0, 0.2, 190, 140, 1.0, 0.002, 0.05, 2.0, 0.3);
            Noise(u, 0, 0.03, 0.2, 900, 300, 0.001, 0.025, 41);
            bank[(int)Snd.Bump] = Finish(u, 0.1, 0.5, 0.26);

            // Launch: a bright arpeggio over a rising shimmer
            var l = Buf(4.0);
            double[] arp = { 523.25, 659.26, 783.99, 1046.5, 1318.5, 1568 };
            for (int i = 0; i < arp.Length; i++)
                Tone(l, i * 0.075, 1.6, arp[i], 0, 0.8 - i * 0.08, 0.002, 0.45, 2.0, 0.25, 3.0, 0.06);
            foreach (var f in new[] { 130.81, 196.0, 261.63, 329.63, 392.0 })
                Tone(l, 0, 2.6, f, 0, 0.22, 0.7, 1.1, 2.0, 0.12);
            Noise(l, 0.1, 2.2, 0.22, 900, 7500, 1.1, 0.9, 51);
            bank[(int)Snd.Launch] = Finish(l, 0.5, 0.86, 0.45);

            // Startup: a warm chord blooming open
            var w = Buf(4.5);
            double[] chord = { 174.61, 220.0, 261.63, 329.63, 392.0, 523.25 };
            for (int i = 0; i < chord.Length; i++)
                Tone(w, i * 0.05, 3.0, chord[i], 0, 0.32, 0.55, 1.4, 2.0, 0.10);
            Tone(w, 0.45, 2.0, 1046.5, 0, 0.35, 0.003, 0.6, 2.0, 0.2);
            Tone(w, 0.75, 2.0, 1568, 0, 0.25, 0.003, 0.7, 2.0, 0.15);
            Noise(w, 0, 1.8, 0.12, 700, 4000, 0.9, 0.8, 61);
            bank[(int)Snd.Startup] = Finish(w, 0.55, 0.88, 0.34);

            // Toast: a small rising blip
            var n = Buf(1.0);
            Tone(n, 0, 0.3, 1318.5, 0, 0.8, 0.001, 0.08, 2.0, 0.18);
            Tone(n, 0.07, 0.35, 1760, 0, 0.6, 0.001, 0.1, 2.0, 0.12);
            bank[(int)Snd.Toast] = Finish(n, 0.3, 0.75, 0.16);

            return bank;
        }

        // A 24-second ambient loop: four slow chords, a few distant bells and some air. Seamless when repeated.
        public static float[] Ambient(int rate)
        {
            R = rate;
            const double Loop = 24.0, Step = 6.0;
            int len = (int)(Loop * R);
            var mono = new float[len];
            double[][] chords =
            {
                new[] { 146.83, 220.0, 369.99, 554.37, 659.26 },  // D maj9
                new[] { 123.47, 185.0, 293.66, 440.0, 554.37 },   // B min9
                new[] { 98.0, 146.83, 369.99, 493.88, 554.37 },   // G maj7#11
                new[] { 110.0, 164.81, 246.94, 329.63, 440.0 }    // A sus2
            };
            var rnd = new Random(7);
            for (int c = 0; c < chords.Length; c++)
            {
                for (int k = 0; k < chords[c].Length; k++)
                {
                    double f = chords[c][k];
                    double amp = 0.22 / (1 + k * 0.35);
                    double lfoRate = 0.07 + rnd.NextDouble() * 0.1, lfoPhase = rnd.NextDouble() * 6.28;
                    Pad(mono, c * Step, 10.0, f, amp, lfoRate, lfoPhase);
                }
            }
            double[] bells = { 587.33, 659.26, 739.99, 880.0, 987.77, 1174.66 };
            for (int i = 0; i < 9; i++)
            {
                double at = i * (Loop / 9) + rnd.NextDouble() * 1.5;
                var bellBuf = new float[(int)(3.5 * R)];
                Tone(bellBuf, 0, 3.4, bells[rnd.Next(bells.Length)], 0, 0.10, 0.004, 1.1, 2.0, 0.12, 3.0, 0.03);
                AddWrapped(mono, bellBuf, (int)(at * R));
            }
            var air = new float[len];
            Noise(air, 0, Loop, 0.025, 380, 380, 0.01, 0.01, 99);
            for (int i = 0; i < len; i++) mono[i] += air[i];

            // two copies through the reverb, keep the second: its tail flows into the next loop seamlessly
            var twice = new float[len * 2];
            Array.Copy(mono, 0, twice, 0, len);
            Array.Copy(mono, 0, twice, len, len);
            var st = Space(twice, 0.55, 0.9);
            var outp = new float[len * 2];
            Array.Copy(st, len * 2, outp, 0, len * 2);
            Normalize(outp, 0.6f);
            return outp;
        }

        static void Pad(float[] buf, double start, double dur, double f, double amp, double lfoRate, double lfoPhase)
        {
            int s0 = (int)(start * R), n = (int)(dur * R), len = buf.Length;
            double p1 = 0, p2 = 0, p3 = 0;
            double w1 = 2 * Math.PI * f * 1.0012 / R, w2 = 2 * Math.PI * f * 0.9988 / R, w3 = 2 * Math.PI * f * 2 / R;
            double attack = 3.0, release = 4.0;
            for (int i = 0; i < n; i++)
            {
                double t = (double)i / R;
                double env = t < attack ? 0.5 - 0.5 * Math.Cos(Math.PI * t / attack)
                           : t > dur - release ? 0.5 + 0.5 * Math.Cos(Math.PI * (t - (dur - release)) / release) : 1;
                double lfo = 1 - 0.18 * (0.5 + 0.5 * Math.Sin(2 * Math.PI * lfoRate * t + lfoPhase));
                p1 += w1; p2 += w2; p3 += w3;
                double v = Math.Sin(p1) + Math.Sin(p2) + 0.08 * Math.Sin(p3);
                buf[(s0 + i) % len] += (float)(v * 0.5 * env * lfo * amp);
            }
        }

        static void AddWrapped(float[] dst, float[] src, int at)
        {
            for (int i = 0; i < src.Length; i++) dst[(at + i) % dst.Length] += src[i];
        }

        static float[] Buf(double seconds) { return new float[(int)(seconds * R)]; }

        // A tone with an exponential pitch glide (f1 = 0 for none), attack/decay envelope and optional
        // overtones given as (ratio, level) pairs.
        static void Tone(float[] buf, double start, double dur, double f0, double f1, double amp, double attack, double tau, params double[] partials)
        {
            int s0 = (int)(start * R), n = (int)(dur * R);
            double phase = 0;
            for (int i = 0; i < n && s0 + i < buf.Length; i++)
            {
                double t = (double)i / R;
                double f = f1 <= 0 ? f0 : f0 * Math.Pow(f1 / f0, Math.Min(1, t / dur));
                phase += 2 * Math.PI * f / R;
                double env = t < attack ? t / attack : Math.Exp(-(t - attack) / tau);
                double tail = Math.Min(1, (dur - t) / 0.006);
                double v = Math.Sin(phase);
                for (int k = 0; k + 1 < partials.Length; k += 2) v += partials[k + 1] * Math.Sin(phase * partials[k]);
                buf[s0 + i] += (float)(v * env * tail * amp);
            }
        }

        // Low-passed noise with a moving cutoff and a linear attack/release.
        static void Noise(float[] buf, double start, double dur, double amp, double cut0, double cut1, double attack, double release, int seed)
        {
            var rnd = new Random(seed);
            int s0 = (int)(start * R), n = (int)(dur * R);
            double y1 = 0, y2 = 0;
            for (int i = 0; i < n && s0 + i < buf.Length; i++)
            {
                double t = (double)i / R;
                double fc = cut0 * Math.Pow(cut1 / cut0, t / dur);
                double a = 1 - Math.Exp(-2 * Math.PI * fc / R);
                double x = rnd.NextDouble() * 2 - 1;
                y1 += a * (x - y1);
                y2 += a * (y1 - y2);
                double env = t < attack ? t / attack : (t > dur - release ? Math.Max(0, (dur - t) / release) : 1);
                buf[s0 + i] += (float)(y2 * env * amp * 2.2);
            }
        }

        static float[] Finish(float[] mono, double wet, double room, double peak)
        {
            var st = Space(mono, wet, room);
            // trim trailing silence
            int last = st.Length - 1;
            while (last > 0 && Math.Abs(st[last]) < 0.0004f) last--;
            int len = Math.Min(st.Length, (last + 2) & ~1);
            var outp = new float[len];
            Array.Copy(st, outp, len);
            Normalize(outp, (float)peak);
            // fade the last 20 ms so nothing clicks
            int fade = Math.Min(len / 2, (int)(0.02 * R) * 2);
            for (int i = 0; i < fade; i++) outp[len - 1 - i] *= (float)i / fade;
            return outp;
        }

        static void Normalize(float[] buf, float peak)
        {
            float max = 0;
            foreach (var v in buf) { var a = Math.Abs(v); if (a > max) max = a; }
            if (max <= 0) return;
            float k = peak / max;
            for (int i = 0; i < buf.Length; i++) buf[i] *= k;
        }

        // A small stereo reverb (Freeverb style: four damped combs and two allpasses per channel).
        static float[] Space(float[] mono, double wet, double room)
        {
            int n = mono.Length;
            var outp = new float[n * 2];
            int[] combLen = { 1116, 1188, 1277, 1356 };
            int[] apLen = { 556, 441 };
            const float damp = 0.28f;
            float fb = (float)room, w = (float)wet, dry = (float)(1 - wet * 0.45);
            for (int ch = 0; ch < 2; ch++)
            {
                int spread = ch == 0 ? 0 : 23;
                var combs = new float[4][];
                var cIdx = new int[4];
                var cStore = new float[4];
                for (int c = 0; c < 4; c++) combs[c] = new float[combLen[c] + spread];
                var aps = new float[2][];
                var aIdx = new int[2];
                for (int a = 0; a < 2; a++) aps[a] = new float[apLen[a] + spread];
                for (int i = 0; i < n; i++)
                {
                    float input = mono[i] * 0.05f, acc = 0;
                    for (int c = 0; c < 4; c++)
                    {
                        var bufc = combs[c];
                        float o = bufc[cIdx[c]];
                        cStore[c] = o * (1 - damp) + cStore[c] * damp;
                        bufc[cIdx[c]] = input + cStore[c] * fb;
                        if (++cIdx[c] >= bufc.Length) cIdx[c] = 0;
                        acc += o;
                    }
                    for (int a = 0; a < 2; a++)
                    {
                        var bufa = aps[a];
                        float bo = bufa[aIdx[a]];
                        float o = -acc + bo;
                        bufa[aIdx[a]] = acc + bo * 0.5f;
                        if (++aIdx[a] >= bufa.Length) aIdx[a] = 0;
                        acc = o;
                    }
                    outp[2 * i + ch] = mono[i] * dry + acc * w * 2.5f;
                }
            }
            return outp;
        }
    }
}
