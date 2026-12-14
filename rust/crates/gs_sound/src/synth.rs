//! Original sound design: soft clicks, glassy bells and an ambient pad, all generated from sine waves and noise
//! (Synth in version 2). Every formula, constant, evaluation order and float/double conversion is the same as
//! the C# code, so the samples come out the same.

use crate::random::DotNetRandom;
use crate::sfx::Snd;
use std::f64::consts::PI;

/// Builds every UI sound (interleaved stereo, -1..1), indexed by `Snd as usize`.
pub fn build_bank(rate: i32) -> Vec<Vec<f32>> {
    let s = Synth { r: rate };
    s.build_bank()
}

/// A 24-second ambient loop (interleaved stereo): four slow chords, a few distant bells and some air.
/// Seamless when repeated.
pub fn ambient(rate: i32) -> Vec<f32> {
    let s = Synth { r: rate };
    s.ambient()
}

struct Synth {
    r: i32,
}

impl Synth {
    fn rf(&self) -> f64 {
        self.r as f64
    }

    fn build_bank(&self) -> Vec<Vec<f32>> {
        let mut bank: Vec<Vec<f32>> = vec![Vec::new(); Snd::ALL.len()];

        // Move: a short, soft "tock"
        let mut m = self.buf(0.35);
        self.tone(&mut m, 0.0, 0.09, 1850.0, 1650.0, 1.0, 0.0008, 0.014, &[2.0, 0.22, 3.01, 0.08]);
        self.noise(&mut m, 0.0, 0.014, 0.35, 7000.0, 2500.0, 0.0004, 0.012, 11);
        bank[Snd::Move as usize] = self.finish(&m, 0.12, 0.55, 0.20);

        // Select: two glassy bell notes
        let mut s = self.buf(1.5);
        self.tone(&mut s, 0.0, 0.9, 1046.5, 0.0, 1.0, 0.0015, 0.20, &[2.0, 0.30, 3.0, 0.10, 4.2, 0.05]);
        self.tone(&mut s, 0.05, 0.9, 1568.0, 0.0, 0.75, 0.0015, 0.24, &[2.0, 0.22]);
        self.tone(&mut s, 0.0, 0.25, 523.25, 0.0, 0.30, 0.002, 0.07, &[]);
        bank[Snd::Select as usize] = self.finish(&s, 0.32, 0.80, 0.30);

        // Back: two notes stepping down
        let mut b = self.buf(0.9);
        self.tone(&mut b, 0.0, 0.16, 880.0, 840.0, 0.9, 0.001, 0.045, &[2.0, 0.2]);
        self.tone(&mut b, 0.065, 0.3, 659.3, 630.0, 0.9, 0.001, 0.07, &[2.0, 0.15]);
        bank[Snd::Back as usize] = self.finish(&b, 0.2, 0.7, 0.24);

        // Open: an airy swell rising up
        let mut o = self.buf(1.3);
        self.noise(&mut o, 0.0, 0.36, 0.55, 500.0, 5200.0, 0.2, 0.16, 21);
        self.tone(&mut o, 0.04, 0.45, 523.25, 784.0, 0.35, 0.09, 0.16, &[2.0, 0.15]);
        bank[Snd::Open as usize] = self.finish(&o, 0.3, 0.78, 0.22);

        // Close: the same, falling
        let mut c = self.buf(1.1);
        self.noise(&mut c, 0.0, 0.28, 0.45, 4500.0, 450.0, 0.025, 0.22, 31);
        self.tone(&mut c, 0.0, 0.32, 784.0, 523.25, 0.3, 0.02, 0.11, &[2.0, 0.12]);
        bank[Snd::Close as usize] = self.finish(&c, 0.25, 0.72, 0.18);

        // Toggle: a crisp double click
        let mut t = self.buf(0.4);
        self.tone(&mut t, 0.0, 0.05, 2350.0, 0.0, 0.9, 0.0006, 0.010, &[]);
        self.tone(&mut t, 0.055, 0.07, 3150.0, 0.0, 0.8, 0.0006, 0.012, &[]);
        bank[Snd::Toggle as usize] = self.finish(&t, 0.12, 0.5, 0.22);

        // Bump: a soft low thud at the end of a list
        let mut u = self.buf(0.45);
        self.tone(&mut u, 0.0, 0.2, 190.0, 140.0, 1.0, 0.002, 0.05, &[2.0, 0.3]);
        self.noise(&mut u, 0.0, 0.03, 0.2, 900.0, 300.0, 0.001, 0.025, 41);
        bank[Snd::Bump as usize] = self.finish(&u, 0.1, 0.5, 0.26);

        // Launch: a bright arpeggio over a rising shimmer
        let mut l = self.buf(4.0);
        let arp = [523.25, 659.26, 783.99, 1046.5, 1318.5, 1568.0];
        for (i, &f) in arp.iter().enumerate() {
            let i = i as i32;
            self.tone(&mut l, i as f64 * 0.075, 1.6, f, 0.0, 0.8 - i as f64 * 0.08, 0.002, 0.45, &[2.0, 0.25, 3.0, 0.06]);
        }
        for f in [130.81, 196.0, 261.63, 329.63, 392.0] {
            self.tone(&mut l, 0.0, 2.6, f, 0.0, 0.22, 0.7, 1.1, &[2.0, 0.12]);
        }
        self.noise(&mut l, 0.1, 2.2, 0.22, 900.0, 7500.0, 1.1, 0.9, 51);
        bank[Snd::Launch as usize] = self.finish(&l, 0.5, 0.86, 0.45);

        // Startup: a warm chord blooming open
        let mut w = self.buf(4.5);
        let chord = [174.61, 220.0, 261.63, 329.63, 392.0, 523.25];
        for (i, &f) in chord.iter().enumerate() {
            self.tone(&mut w, i as f64 * 0.05, 3.0, f, 0.0, 0.32, 0.55, 1.4, &[2.0, 0.10]);
        }
        self.tone(&mut w, 0.45, 2.0, 1046.5, 0.0, 0.35, 0.003, 0.6, &[2.0, 0.2]);
        self.tone(&mut w, 0.75, 2.0, 1568.0, 0.0, 0.25, 0.003, 0.7, &[2.0, 0.15]);
        self.noise(&mut w, 0.0, 1.8, 0.12, 700.0, 4000.0, 0.9, 0.8, 61);
        bank[Snd::Startup as usize] = self.finish(&w, 0.55, 0.88, 0.34);

        // Toast: a small rising blip
        let mut n = self.buf(1.0);
        self.tone(&mut n, 0.0, 0.3, 1318.5, 0.0, 0.8, 0.001, 0.08, &[2.0, 0.18]);
        self.tone(&mut n, 0.07, 0.35, 1760.0, 0.0, 0.6, 0.001, 0.1, &[2.0, 0.12]);
        bank[Snd::Toast as usize] = self.finish(&n, 0.3, 0.75, 0.16);

        bank
    }

    fn ambient(&self) -> Vec<f32> {
        const LOOP: f64 = 24.0;
        const STEP: f64 = 6.0;
        let len = (LOOP * self.rf()) as i32 as usize;
        let mut mono = vec![0f32; len];
        let chords: [[f64; 5]; 4] = [
            [146.83, 220.0, 369.99, 554.37, 659.26], // D maj9
            [123.47, 185.0, 293.66, 440.0, 554.37],  // B min9
            [98.0, 146.83, 369.99, 493.88, 554.37],  // G maj7#11
            [110.0, 164.81, 246.94, 329.63, 440.0],  // A sus2
        ];
        let mut rnd = DotNetRandom::new(7);
        for (c, chord) in chords.iter().enumerate() {
            for (k, &f) in chord.iter().enumerate() {
                let amp = 0.22 / (1.0 + k as f64 * 0.35);
                let lfo_rate = 0.07 + rnd.next_double() * 0.1;
                #[allow(clippy::approx_constant)] // 6.28 as in version 2, not 2π
                let lfo_phase = rnd.next_double() * 6.28;
                self.pad(&mut mono, c as f64 * STEP, 10.0, f, amp, lfo_rate, lfo_phase);
            }
        }
        let bells = [587.33, 659.26, 739.99, 880.0, 987.77, 1174.66];
        for i in 0..9 {
            let at = i as f64 * (LOOP / 9.0) + rnd.next_double() * 1.5;
            let mut bell_buf = vec![0f32; (3.5 * self.rf()) as i32 as usize];
            let f = bells[rnd.next_max(bells.len() as i32) as usize];
            self.tone(&mut bell_buf, 0.0, 3.4, f, 0.0, 0.10, 0.004, 1.1, &[2.0, 0.12, 3.0, 0.03]);
            add_wrapped(&mut mono, &bell_buf, (at * self.rf()) as i32 as usize);
        }
        let mut air = vec![0f32; len];
        self.noise(&mut air, 0.0, LOOP, 0.025, 380.0, 380.0, 0.01, 0.01, 99);
        for (m, a) in mono.iter_mut().zip(air.iter()) {
            *m += *a;
        }

        // two copies through the reverb, keep the second: its tail flows into the next loop seamlessly
        let mut twice = Vec::with_capacity(len * 2);
        twice.extend_from_slice(&mono);
        twice.extend_from_slice(&mono);
        let st = space(&twice, 0.55, 0.9);
        let mut outp = st[len * 2..len * 4].to_vec();
        normalize(&mut outp, 0.6);
        outp
    }

    #[allow(clippy::too_many_arguments)]
    fn pad(&self, buf: &mut [f32], start: f64, dur: f64, f: f64, amp: f64, lfo_rate: f64, lfo_phase: f64) {
        let r = self.rf();
        let s0 = (start * r) as i32 as usize;
        let n = (dur * r) as i32;
        let len = buf.len();
        if len == 0 {
            return;
        }
        let (mut p1, mut p2, mut p3) = (0.0f64, 0.0f64, 0.0f64);
        let w1 = 2.0 * PI * f * 1.0012 / r;
        let w2 = 2.0 * PI * f * 0.9988 / r;
        let w3 = 2.0 * PI * f * 2.0 / r;
        let attack = 3.0;
        let release = 4.0;
        for i in 0..n.max(0) as usize {
            let t = i as f64 / r;
            let env = if t < attack {
                0.5 - 0.5 * (PI * t / attack).cos()
            } else if t > dur - release {
                0.5 + 0.5 * (PI * (t - (dur - release)) / release).cos()
            } else {
                1.0
            };
            let lfo = 1.0 - 0.18 * (0.5 + 0.5 * (2.0 * PI * lfo_rate * t + lfo_phase).sin());
            p1 += w1;
            p2 += w2;
            p3 += w3;
            let v = p1.sin() + p2.sin() + 0.08 * p3.sin();
            buf[(s0 + i) % len] += (v * 0.5 * env * lfo * amp) as f32;
        }
    }

    fn buf(&self, seconds: f64) -> Vec<f32> {
        vec![0f32; (seconds * self.rf()) as i32 as usize]
    }

    /// A tone with an exponential pitch glide (f1 = 0 for none), attack/decay envelope and optional
    /// overtones given as (ratio, level) pairs.
    #[allow(clippy::too_many_arguments)]
    fn tone(&self, buf: &mut [f32], start: f64, dur: f64, f0: f64, f1: f64, amp: f64, attack: f64, tau: f64, partials: &[f64]) {
        let r = self.rf();
        let s0 = (start * r) as i32 as usize;
        let n = (dur * r) as i32;
        let mut phase = 0.0f64;
        let mut i = 0usize;
        while (i as i64) < n as i64 && s0 + i < buf.len() {
            let t = i as f64 / r;
            let f = if f1 <= 0.0 { f0 } else { f0 * (f1 / f0).powf(net_min(1.0, t / dur)) };
            phase += 2.0 * PI * f / r;
            let env = if t < attack { t / attack } else { (-(t - attack) / tau).exp() };
            let tail = net_min(1.0, (dur - t) / 0.006);
            let mut v = phase.sin();
            let mut k = 0;
            while k + 1 < partials.len() {
                v += partials[k + 1] * (phase * partials[k]).sin();
                k += 2;
            }
            buf[s0 + i] += (v * env * tail * amp) as f32;
            i += 1;
        }
    }

    /// Low-passed noise with a moving cutoff and a linear attack/release.
    #[allow(clippy::too_many_arguments)]
    fn noise(&self, buf: &mut [f32], start: f64, dur: f64, amp: f64, cut0: f64, cut1: f64, attack: f64, release: f64, seed: i32) {
        let r = self.rf();
        let mut rnd = DotNetRandom::new(seed);
        let s0 = (start * r) as i32 as usize;
        let n = (dur * r) as i32;
        let (mut y1, mut y2) = (0.0f64, 0.0f64);
        let mut i = 0usize;
        while (i as i64) < n as i64 && s0 + i < buf.len() {
            let t = i as f64 / r;
            let fc = cut0 * (cut1 / cut0).powf(t / dur);
            let a = 1.0 - (-2.0 * PI * fc / r).exp();
            let x = rnd.next_double() * 2.0 - 1.0;
            y1 += a * (x - y1);
            y2 += a * (y1 - y2);
            let env = if t < attack {
                t / attack
            } else if t > dur - release {
                net_max(0.0, (dur - t) / release)
            } else {
                1.0
            };
            buf[s0 + i] += (y2 * env * amp * 2.2) as f32;
            i += 1;
        }
    }

    fn finish(&self, mono: &[f32], wet: f64, room: f64, peak: f64) -> Vec<f32> {
        let st = space(mono, wet, room);
        // trim trailing silence
        let mut last = st.len() as i64 - 1;
        while last > 0 && st[last as usize].abs() < 0.0004f32 {
            last -= 1;
        }
        let len = (st.len() as i64).min((last + 2) & !1).max(0) as usize;
        let mut outp = st[..len].to_vec();
        normalize(&mut outp, peak as f32);
        // fade the last 20 ms so nothing clicks
        let fade = (len as i32 / 2).min((0.02 * self.rf()) as i32 * 2).max(0) as usize;
        for i in 0..fade {
            outp[len - 1 - i] *= i as f32 / fade as f32;
        }
        outp
    }
}

/// Math.Min(double, double) for numbers that are never NaN here.
fn net_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn net_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn add_wrapped(dst: &mut [f32], src: &[f32], at: usize) {
    let n = dst.len();
    if n == 0 {
        return;
    }
    for (i, &v) in src.iter().enumerate() {
        dst[(at + i) % n] += v;
    }
}

fn normalize(buf: &mut [f32], peak: f32) {
    let mut max = 0f32;
    for &v in buf.iter() {
        let a = v.abs();
        if a > max {
            max = a;
        }
    }
    if max <= 0.0 {
        return;
    }
    let k = peak / max;
    for v in buf.iter_mut() {
        *v *= k;
    }
}

/// A small stereo reverb (Freeverb style: four damped combs and two allpasses per channel).
fn space(mono: &[f32], wet: f64, room: f64) -> Vec<f32> {
    let n = mono.len();
    let mut outp = vec![0f32; n * 2];
    const COMB_LEN: [usize; 4] = [1116, 1188, 1277, 1356];
    const AP_LEN: [usize; 2] = [556, 441];
    const DAMP: f32 = 0.28;
    let fb = room as f32;
    let w = wet as f32;
    let dry = (1.0 - wet * 0.45) as f32;
    for ch in 0..2 {
        let spread = if ch == 0 { 0 } else { 23 };
        let mut combs: Vec<Vec<f32>> = COMB_LEN.iter().map(|l| vec![0f32; l + spread]).collect();
        let mut c_idx = [0usize; 4];
        let mut c_store = [0f32; 4];
        let mut aps: Vec<Vec<f32>> = AP_LEN.iter().map(|l| vec![0f32; l + spread]).collect();
        let mut a_idx = [0usize; 2];
        for i in 0..n {
            let input = mono[i] * 0.05f32;
            let mut acc = 0f32;
            for c in 0..4 {
                let bufc = &mut combs[c];
                let o = bufc[c_idx[c]];
                c_store[c] = o * (1.0 - DAMP) + c_store[c] * DAMP;
                bufc[c_idx[c]] = input + c_store[c] * fb;
                c_idx[c] += 1;
                if c_idx[c] >= bufc.len() {
                    c_idx[c] = 0;
                }
                acc += o;
            }
            for a in 0..2 {
                let bufa = &mut aps[a];
                let bo = bufa[a_idx[a]];
                let o = -acc + bo;
                bufa[a_idx[a]] = acc + bo * 0.5f32;
                a_idx[a] += 1;
                if a_idx[a] >= bufa.len() {
                    a_idx[a] = 0;
                }
                acc = o;
            }
            outp[2 * i + ch] = mono[i] * dry + acc * w * 2.5f32;
        }
    }
    outp
}
