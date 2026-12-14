//! Pictures: decoded off the UI thread, uploaded to the GPU once, kept like version 2 kept them
//! (covers and small pictures stay; of the big backgrounds only the last five), plus the blurred
//! fallback background and the cover colour picker used for the glow and the controller light bar.

use egui::{Color32, ColorImage, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

pub struct Pic {
    pub tex: TextureHandle,
    pub size: Vec2,
}

enum Job {
    Load { key: String, path: String, width: u32 },
    Blur { key: String, path: String },
}

struct Done {
    key: String,
    img: Option<ColorImage>,
    linear_only: bool,
}

pub struct Images {
    ctx: egui::Context,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    cache: HashMap<String, Option<Pic>>,
    pending: HashSet<String>,
    recent_big: Vec<String>,
}

fn key(path: &str, width: u32) -> String {
    format!("{}|{}", path.to_lowercase(), width)
}

impl Images {
    pub fn new(ctx: &egui::Context) -> Images {
        let (jtx, jrx) = channel::<Job>();
        let (dtx, drx) = channel::<Done>();
        let jrx = Arc::new(Mutex::new(jrx));
        for _ in 0..3 {
            let jrx = jrx.clone();
            let dtx = dtx.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name("images".into())
                .spawn(move || loop {
                    let job = {
                        let Ok(rx) = jrx.lock() else { return };
                        match rx.recv() {
                            Ok(j) => j,
                            Err(_) => return,
                        }
                    };
                    let done = match job {
                        Job::Load { key, path, width } => Done { key, img: decode(&path, width).map(to_color_image), linear_only: false },
                        Job::Blur { key, path } => Done { key, img: blurred(&path), linear_only: true },
                    };
                    if dtx.send(done).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                })
                .ok();
        }
        Images { ctx: ctx.clone(), jobs: jtx, done: drx, cache: HashMap::new(), pending: HashSet::new(), recent_big: Vec::new() }
    }

    /// Uploads finished pictures. Returns true if any arrived.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok(d) = self.done.try_recv() {
            any = true;
            self.pending.remove(&d.key);
            let pic = d.img.map(|img| {
                let size = Vec2::new(img.width() as f32, img.height() as f32);
                let opts = if d.linear_only {
                    TextureOptions::LINEAR
                } else {
                    TextureOptions {
                        magnification: TextureFilter::Linear,
                        minification: TextureFilter::Linear,
                        wrap_mode: TextureWrapMode::ClampToEdge,
                        mipmap_mode: Some(TextureFilter::Linear),
                    }
                };
                Pic { tex: self.ctx.load_texture(d.key.clone(), img, opts), size }
            });
            let big = !d.key.ends_with("|blur") && d.key.rsplit('|').next().and_then(|w| w.parse::<u32>().ok()).is_some_and(|w| w > 700);
            if big {
                // big backgrounds: keep the last few so flicking back and forth doesn't decode them again
                self.recent_big.retain(|k| k != &d.key);
                self.recent_big.push(d.key.clone());
                while self.recent_big.len() > 5 {
                    let old = self.recent_big.remove(0);
                    self.cache.remove(&old);
                }
            }
            self.cache.insert(d.key, pic);
        }
        any
    }

    /// The picture at `width` pixels wide (0 = full size), or None while it loads / if it can't be read.
    pub fn get(&mut self, path: &str, width: u32) -> Option<&Pic> {
        if path.is_empty() {
            return None;
        }
        let k = key(path, width);
        if !self.cache.contains_key(&k) {
            if self.pending.insert(k.clone()) {
                let _ = self.jobs.send(Job::Load { key: k.clone(), path: path.to_string(), width });
            }
            return None;
        }
        self.cache.get(&k).and_then(|p| p.as_ref())
    }

    /// Whether the picture has finished loading (successfully or not).
    pub fn settled(&self, path: &str, width: u32) -> bool {
        self.cache.contains_key(&key(path, width))
    }

    /// A tiny, pre-blurred copy of an image: stretched over the screen it looks like a heavy blur.
    pub fn blurred(&mut self, path: &str) -> Option<&Pic> {
        let k = format!("{}|blur", path.to_lowercase());
        if !self.cache.contains_key(&k) {
            if self.pending.insert(k.clone()) {
                let _ = self.jobs.send(Job::Blur { key: k.clone(), path: path.to_string() });
            }
            return None;
        }
        self.cache.get(&k).and_then(|p| p.as_ref())
    }

    pub fn blurred_settled(&self, path: &str) -> bool {
        self.cache.contains_key(&format!("{}|blur", path.to_lowercase()))
    }

    /// Forget a picture (after its file changed, e.g. a new custom cover).
    pub fn forget(&mut self, path: &str) {
        let p = path.to_lowercase();
        self.cache.retain(|k, _| !k.starts_with(&format!("{p}|")));
    }

    pub fn is_loading(&self) -> bool {
        !self.pending.is_empty()
    }
}

/// Reads and decodes a picture, shrunk to `width` pixels wide (aspect kept; never enlarged).
pub fn decode(path: &str, width: u32) -> Option<image::RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let img = if width > 0 && img.width() > width {
        let h = ((img.height() as f64) * width as f64 / img.width() as f64).round().max(1.0) as u32;
        img.resize_exact(width, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Some(img.to_rgba8())
}

fn to_color_image(img: image::RgbaImage) -> ColorImage {
    let size = [img.width() as usize, img.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

/// Version 2's Img.Blurred: 64 pixels wide, premultiplied, three passes of a radius-3 box blur each way.
fn blurred(path: &str) -> Option<ColorImage> {
    let src = decode(path, 64)?;
    let (w, h) = (src.width() as usize, src.height() as usize);
    // premultiply (WPF blurred Pbgra32 pixels)
    let mut px: Vec<u8> = src
        .as_raw()
        .as_chunks::<4>().0.iter()
        .flat_map(|c| {
            let a = c[3] as u32;
            [(c[0] as u32 * a / 255) as u8, (c[1] as u32 * a / 255) as u8, (c[2] as u32 * a / 255) as u8, c[3]]
        })
        .collect();
    let mut tmp = vec![0u8; px.len()];
    for _ in 0..3 {
        box_blur(&px, &mut tmp, w, h, 3, true);
        box_blur(&tmp, &mut px, w, h, 3, false);
    }
    Some(ColorImage::from_rgba_premultiplied([w, h], &px))
}

fn box_blur(s: &[u8], d: &mut [u8], w: usize, h: usize, r: i32, horizontal: bool) {
    let (n, lines) = if horizontal { (w, h) } else { (h, w) };
    for line in 0..lines {
        for i in 0..n {
            let mut sum = [0u32; 4];
            let mut cnt = 0u32;
            for k in -r..=r {
                let j = (i as i32 + k).clamp(0, n as i32 - 1) as usize;
                let idx = if horizontal { (line * w + j) * 4 } else { (j * w + line) * 4 };
                for c in 0..4 {
                    sum[c] += s[idx + c] as u32;
                }
                cnt += 1;
            }
            let o = if horizontal { (line * w + i) * 4 } else { (i * w + line) * 4 };
            for c in 0..4 {
                d[o + c] = (sum[c] / cnt) as u8;
            }
        }
    }
}

// --------------------------------------------------------------------------------------------- accent colour

/// A vivid colour picked from a cover (version 2's AccentPicker.FromImage): 36 hue groups, each pixel
/// weighted by chroma squared, the best group scored with its neighbours.
pub fn accent_from_image(path: &str) -> Option<[u8; 3]> {
    let img = decode(path, 96)?;
    const N: usize = 36;
    let mut weight = [0f64; N];
    let (mut rs, mut gs, mut bs) = ([0f64; N], [0f64; N], [0f64; N]);
    for p in img.as_raw().as_chunks::<4>().0 {
        // WPF converted to Bgra32, which un-premultiplies; straight values are what we have
        let (r, g, b) = (p[0] as f64 / 255.0, p[1] as f64 / 255.0, p[2] as f64 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        if chroma < 0.12 || max < 0.15 {
            continue;
        }
        let k = ((hue(r, g, b, max, min) / 10.0) as usize) % N;
        let wgt = chroma * chroma;
        weight[k] += wgt;
        rs[k] += r * wgt;
        gs[k] += g * wgt;
        bs[k] += b * wgt;
    }
    let mut best: i32 = -1;
    let mut bw = 0.0;
    for k in 0..N {
        let s = weight[k] + 0.6 * (weight[(k + N - 1) % N] + weight[(k + 1) % N]);
        if s > bw {
            bw = s;
            best = k as i32;
        }
    }
    let total: f64 = weight.iter().sum();
    if best < 0 || total < (img.width() * img.height()) as f64 * 0.004 {
        return None; // a grey / black-and-white cover
    }
    let (mut w, mut r, mut g, mut b) = (0.0, 0.0, 0.0, 0.0);
    for d in -1i32..=1 {
        let k = ((best + d + N as i32) % N as i32) as usize;
        w += weight[k];
        r += rs[k];
        g += gs[k];
        b += bs[k];
    }
    Some([(r / w * 255.0) as u8, (g / w * 255.0) as u8, (b / w * 255.0) as u8])
}

fn hue(r: f64, g: f64, b: f64, max: f64, min: f64) -> f64 {
    if max == min {
        return 0.0;
    }
    if max == r {
        return 60.0 * (((g - b) / (max - min) + 6.0) % 6.0);
    }
    if max == g {
        return 60.0 * ((b - r) / (max - min) + 2.0);
    }
    60.0 * ((r - g) / (max - min) + 4.0)
}

/// What to send to the light bar for a colour (gamma-linearised, green toned down, dark colours brightened).
pub fn led(c: [u8; 3]) -> [u8; 3] {
    let vivid = led_target(c);
    let lr = linear(vivid[0]);
    let lg = linear(vivid[1]) * 0.85;
    let lb = linear(vivid[2]);
    let m = lr.max(lg).max(lb);
    if m <= 0.0 {
        return [255, 255, 255];
    }
    [net_byte(lr / m * 255.0), net_byte(lg / m * 255.0), net_byte(lb / m * 255.0)]
}

/// The colour the light bar should look like: full brightness, a bit more saturated, muted covers stay soft.
pub fn led_target(c: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let sat = if max <= 0.0 { 0.0 } else { (max - min) / max };
    let s = (sat * 1.6).min(1.0);
    if s < 0.3 {
        return [255, 255, 255];
    }
    let full = shade(c, 1.0, 0.0, 255);
    set_sat([full[0], full[1], full[2]], s)
}

fn set_sat(full: [u8; 3], s: f64) -> [u8; 3] {
    let (r, g, b) = (full[0] as f64 / 255.0, full[1] as f64 / 255.0, full[2] as f64 / 255.0);
    let min = r.min(g).min(b);
    let cur = 1.0 - min;
    if cur <= 0.0 {
        return full;
    }
    let k = s / cur;
    [
        net_byte((1.0 - (1.0 - r) * k) * 255.0),
        net_byte((1.0 - (1.0 - g) * k) * 255.0),
        net_byte((1.0 - (1.0 - b) * k) * 255.0),
    ]
}

/// (byte)Math.Round(x): banker's rounding, then the C# unchecked byte cast.
fn net_byte(x: f64) -> u8 {
    (x.round_ties_even() as i64 & 0xFF) as u8
}

fn linear(v: u8) -> f64 {
    let c = v as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// "2#rrggbb": the 2 marks colours picked by the current method, so older picks are worked out again.
pub fn hex(c: [u8; 3]) -> String {
    format!("2#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub fn parse(hex: Option<&str>) -> Option<[u8; 3]> {
    let h = hex?.strip_prefix("2#")?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Same hue, adjusted brightness and saturation (AccentPicker.Shade). Returns straight RGBA.
pub fn shade(c: [u8; 3], value: f64, min_sat: f64, alpha: u8) -> [u8; 4] {
    let (r, g, b) = (c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mut sat = if max <= 0.0 { 0.0 } else { (max - min) / max };
    let hue = hue(r, g, b, max, min);
    sat = sat.max(min_sat);
    let cc = value * sat;
    let x = cc * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let m = value - cc;
    let (rr, gg, bb) = if hue < 60.0 {
        (cc, x, 0.0)
    } else if hue < 120.0 {
        (x, cc, 0.0)
    } else if hue < 180.0 {
        (0.0, cc, x)
    } else if hue < 240.0 {
        (0.0, x, cc)
    } else if hue < 300.0 {
        (x, 0.0, cc)
    } else {
        (cc, 0.0, x)
    };
    [((rr + m) * 255.0) as u8, ((gg + m) * 255.0) as u8, ((bb + m) * 255.0) as u8, alpha]
}

/// HSV colour (MainWindow.Hsv), straight RGBA.
pub fn hsv(h: f64, s: f64, v: f64, a: u8) -> [u8; 4] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    if h < 60.0 {
        r = c;
        g = x;
    } else if h < 120.0 {
        r = x;
        g = c;
    } else if h < 180.0 {
        g = c;
        b = x;
    } else if h < 240.0 {
        g = x;
        b = c;
    } else if h < 300.0 {
        r = x;
        b = c;
    } else {
        r = c;
        b = x;
    }
    [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8, a]
}

/// A game's own colour from its name (MainWindow.GameColor).
pub fn game_color(name: &str, v: f64, a: u8) -> [u8; 4] {
    hsv((gs_core::util::hash(Some(name)) % 360) as f64, 0.55, v, a)
}

pub fn c32(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn colours() {
        assert_eq!(parse(Some(&hex([200, 30, 42]))), Some([200, 30, 42]));
        assert_eq!(parse(Some("#c81e2a")), None, "older picks are worked out again");
        assert_eq!(led_target([128, 128, 128]), [255, 255, 255]);
        let l = led([200, 30, 42]);
        assert_eq!(l[0], 255);
        assert!(l[1] < 40 && l[2] < 60);
    }
}
