//! Animated values (the WPF DoubleAnimation / ColorAnimation equivalents).
//!
//! A `Tween` holds where a value comes from, where it goes, when it started and how long it takes.
//! Reading it at any time gives the eased value; `active()` says whether frames are still needed, so the
//! window only redraws while something is moving (an idle GameShelf draws nothing).

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    /// cubic ease-out ("smooth" and "ease" in version 2)
    Smooth,
    /// quadratic ease-out ("glide": held-down scrolling)
    Glide,
    /// sine ease-out
    Sine,
}

impl Ease {
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::Smooth => 1.0 - (1.0 - t).powi(3),
            Ease::Glide => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::Sine => (t * std::f32::consts::FRAC_PI_2).sin(),
        }
    }
}

thread_local! {
    static NOW: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static MOVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Something drawn this frame is still animating: another frame is needed.
pub fn mark_moving() {
    MOVING.with(|m| m.set(true));
}

/// Whether anything drawn since the last call was animating (and resets the flag).
pub fn take_moving() -> bool {
    MOVING.with(|m| m.replace(false))
}

/// The time of the frame being drawn (all tweens in one frame agree on "now").
pub fn now() -> Instant {
    NOW.with(|n| n.get()).unwrap_or_else(Instant::now)
}

pub fn set_frame_time(t: Instant) {
    NOW.with(|n| n.set(Some(t)));
}

#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    dur: Duration,
    delay: Duration,
    ease: Ease,
}

impl Tween {
    pub fn new(v: f32) -> Self {
        Tween { from: v, to: v, start: now(), dur: Duration::ZERO, delay: Duration::ZERO, ease: Ease::Linear }
    }

    pub fn get(&self) -> f32 {
        let n = now();
        let begin = self.start + self.delay;
        if n < begin + self.dur {
            mark_moving();
        }
        if n < begin {
            return self.from;
        }
        if self.dur.is_zero() {
            return self.to;
        }
        let t = (n - begin).as_secs_f32() / self.dur.as_secs_f32();
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * self.ease.apply(t)
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn active(&self) -> bool {
        now() < self.start + self.delay + self.dur
    }

    /// Animate from the current value to `to` (like BeginAnimation with SnapshotAndReplace).
    pub fn to(&mut self, to: f32, ms: u64, ease: Ease) {
        if ms == 0 {
            self.set(to);
            return;
        }
        let cur = self.get();
        if (cur - to).abs() < 0.0005 && !self.active() {
            self.set(to);
            return;
        }
        *self = Tween { from: cur, to, start: now(), dur: Duration::from_millis(ms), delay: Duration::ZERO, ease };
    }

    /// Animate from `from` to `to`, optionally after a delay (DoubleAnimation(from, to) { BeginTime }).
    #[allow(clippy::wrong_self_convention)] // "animate from .. to ..", not a conversion
    pub fn from_to(&mut self, from: f32, to: f32, ms: u64, delay_ms: u64, ease: Ease) {
        *self = Tween {
            from,
            to,
            start: now(),
            dur: Duration::from_millis(ms),
            delay: Duration::from_millis(delay_ms),
            ease,
        };
    }

    /// Jump straight to a value.
    pub fn set(&mut self, v: f32) {
        *self = Tween::new(v);
    }
}

/// A key-framed bounce (the shelf's nudge at the end of the row): out to `peak` then back to `rest`.
#[derive(Clone, Copy, Debug)]
pub struct Bounce {
    start: Option<Instant>,
    rest: f32,
    peak: f32,
}

impl Bounce {
    pub fn new() -> Self {
        Bounce { start: None, rest: 0.0, peak: 0.0 }
    }
    pub fn start(&mut self, rest: f32, peak: f32) {
        *self = Bounce { start: Some(now()), rest, peak };
    }
    pub fn cancel(&mut self) {
        self.start = None;
    }
    /// Offset from the resting value, if bouncing.
    pub fn offset(&self) -> Option<f32> {
        let s = self.start?;
        let ms = (now() - s).as_secs_f32() * 1000.0;
        if ms >= 320.0 {
            return None;
        }
        mark_moving();
        let v = if ms < 90.0 {
            self.rest + (self.peak - self.rest) * Ease::Sine.apply(ms / 90.0)
        } else {
            self.peak + (self.rest - self.peak) * Ease::Smooth.apply((ms - 90.0) / 230.0)
        };
        Some(v - self.rest)
    }
}

impl Default for Bounce {
    fn default() -> Self {
        Self::new()
    }
}

/// An animated colour (each channel eased, like WPF's ColorAnimation; values are straight, not premultiplied).
#[derive(Clone, Copy, Debug)]
pub struct ColorTween {
    pub r: Tween,
    pub g: Tween,
    pub b: Tween,
    pub a: Tween,
}

impl ColorTween {
    pub fn new(c: [u8; 4]) -> Self {
        ColorTween {
            r: Tween::new(c[0] as f32),
            g: Tween::new(c[1] as f32),
            b: Tween::new(c[2] as f32),
            a: Tween::new(c[3] as f32),
        }
    }
    pub fn to(&mut self, c: [u8; 4], ms: u64) {
        self.r.to(c[0] as f32, ms, Ease::Linear);
        self.g.to(c[1] as f32, ms, Ease::Linear);
        self.b.to(c[2] as f32, ms, Ease::Linear);
        self.a.to(c[3] as f32, ms, Ease::Linear);
    }
    pub fn get(&self) -> [u8; 4] {
        [
            self.r.get().round().clamp(0.0, 255.0) as u8,
            self.g.get().round().clamp(0.0, 255.0) as u8,
            self.b.get().round().clamp(0.0, 255.0) as u8,
            self.a.get().round().clamp(0.0, 255.0) as u8,
        ]
    }
}

/// Ask for another frame after `ms` (for slow things like a blinking caret, without animating every frame).
pub fn mark_moving_soon(ctx: &egui::Context, ms: u64) {
    ctx.request_repaint_after(Duration::from_millis(ms));
}
