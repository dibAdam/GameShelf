//! Drawing helpers: the 1920x1080 design canvas, fonts, text, rounded boxes, gradients, images, icons.
//!
//! Everything on screen is laid out on a 1920x1080 design canvas (like version 2's Viewbox) and scaled to the
//! window. Colours follow WPF: gradients interpolate straight (not premultiplied) colours, as WPF does.

use egui::epaint::{CornerRadius, RectShape, StrokeKind};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Color32, FontFamily, FontId, Galley, Painter, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

pub const BASE: [u8; 3] = [9, 11, 16];
pub const ACCENT: [u8; 3] = [76, 141, 255];
pub const ACCENT2: [u8; 3] = [146, 96, 255];
pub const DARK_TEXT: Color32 = Color32::from_rgb(12, 13, 16);
pub const GOOD: Color32 = Color32::from_rgb(61, 220, 132);

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
/// White at an opacity (version 2's Dim()).
pub fn dim(a: f32) -> Color32 {
    Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
}
/// The base colour at an alpha (version 2's Shade()).
pub fn shade(a: u8) -> [u8; 4] {
    [BASE[0], BASE[1], BASE[2], a]
}

// --------------------------------------------------------------------------------------------- fonts

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum W {
    Normal,
    Medium,
    Semi,
    Bold,
}

pub fn ui_family(w: W) -> FontFamily {
    FontFamily::Name(
        match w {
            W::Normal => "ui400",
            W::Medium => "ui500",
            W::Semi => "ui600",
            W::Bold => "ui700",
        }
        .into(),
    )
}
pub fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}
pub fn sym_family() -> FontFamily {
    FontFamily::Name("sym".into())
}

fn read_font(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    std::fs::read(dir.join("Fonts").join(name)).ok()
}

/// Segoe UI Variable Display at four weights (or the separate Segoe UI files on older Windows),
/// Segoe Fluent Icons (or MDL2 Assets) for icons and Segoe UI Symbol for the button symbols.
pub fn install_fonts(ctx: &egui::Context) {
    use egui::epaint::text::{FontData, FontDefinitions, FontTweak, VariationCoords};
    let mut defs = FontDefinitions::default();
    let add = |defs: &mut FontDefinitions, key: &str, data: FontData| {
        defs.font_data.insert(key.to_string(), Arc::new(data));
    };
    let sym = read_font("seguisym.ttf");
    let emoji = read_font("seguiemj.ttf");
    let var = read_font("SegUIVar.ttf");
    for (w, wt, file) in [(W::Normal, 400.0, "segoeui.ttf"), (W::Medium, 500.0, "seguisb.ttf"), (W::Semi, 600.0, "seguisb.ttf"), (W::Bold, 700.0, "segoeuib.ttf")] {
        let key = format!("ui{}", wt as i32);
        let data = match &var {
            Some(bytes) => Some(FontData::from_owned(bytes.clone()).tweak(FontTweak {
                coords: VariationCoords::new([(b"wght", wt), (b"opsz", 36.0)]),
                ..Default::default()
            })),
            None => read_font(if w == W::Medium { "segoeui.ttf" } else { file }).map(FontData::from_owned),
        };
        let mut fam = Vec::new();
        if let Some(d) = data {
            add(&mut defs, &key, d);
            fam.push(key.clone());
        }
        if let Some(s) = &sym {
            add(&mut defs, "sym-fallback", FontData::from_owned(s.clone()));
            fam.push("sym-fallback".into());
        }
        if let Some(e) = &emoji {
            add(&mut defs, "emoji", FontData::from_owned(e.clone()));
            fam.push("emoji".into());
        }
        // egui's own font last, so nothing ever shows as a box
        fam.extend(defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        defs.families.insert(ui_family(w), fam);
    }
    let mut icons = Vec::new();
    if let Some(b) = read_font("SegoeIcons.ttf") {
        add(&mut defs, "fluent", FontData::from_owned(b));
        icons.push("fluent".to_string());
    }
    if let Some(b) = read_font("segmdl2.ttf") {
        add(&mut defs, "mdl2", FontData::from_owned(b));
        icons.push("mdl2".to_string());
    }
    icons.extend(defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    defs.families.insert(icon_family(), icons);
    let mut symf = Vec::new();
    if sym.is_some() {
        symf.push("sym-fallback".to_string());
    }
    symf.extend(defs.families.get(&ui_family(W::Normal)).cloned().unwrap_or_default());
    defs.families.insert(sym_family(), symf);
    // egui's own widgets (only the text box) use the UI font too
    let normal = defs.families.get(&ui_family(W::Normal)).cloned().unwrap_or_default();
    defs.families.insert(FontFamily::Proportional, normal);
    ctx.set_fonts(defs);
}

// --------------------------------------------------------------------------------------------- design canvas

/// Maps the 1920x1080 design canvas onto the window (uniform scale, centred).
#[derive(Clone, Copy, Debug)]
pub struct Dz {
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
    pub screen: Rect,
}

impl Dz {
    pub fn new(screen: Rect) -> Dz {
        let s = (screen.width() / 1920.0).min(screen.height() / 1080.0).max(0.01);
        Dz { s, ox: screen.min.x + (screen.width() - 1920.0 * s) / 2.0, oy: screen.min.y + (screen.height() - 1080.0 * s) / 2.0, screen }
    }
    pub fn p(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.ox + x * self.s, self.oy + y * self.s)
    }
    pub fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.p(x, y), Vec2::new(w * self.s, h * self.s))
    }
    pub fn v(&self, d: f32) -> f32 {
        d * self.s
    }
    /// A window point back in design units.
    pub fn back(&self, p: Pos2) -> Pos2 {
        Pos2::new((p.x - self.ox) / self.s, (p.y - self.oy) / self.s)
    }
}

// --------------------------------------------------------------------------------------------- text

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct T {
    pub size: f32,
    pub weight: W,
    pub color: Color32,
    pub family: Option<FontFamily>,
    /// wrap (or cut with "…") at this width, in design units
    pub max_w: Option<f32>,
    pub max_rows: usize,
    pub wrap: bool,
    pub line_height: Option<f32>,
}

impl T {
    pub fn new(size: f32) -> T {
        T { size, weight: W::Normal, color: Color32::WHITE, family: None, max_w: None, max_rows: 1, wrap: false, line_height: None }
    }
    pub fn w(mut self, w: W) -> T {
        self.weight = w;
        self
    }
    pub fn c(mut self, c: Color32) -> T {
        self.color = c;
        self
    }
    pub fn icon(mut self) -> T {
        self.family = Some(icon_family());
        self
    }
    pub fn sym(mut self) -> T {
        self.family = Some(sym_family());
        self
    }
    /// one line, cut with "…" past this width
    pub fn cut(mut self, max_w: f32) -> T {
        self.max_w = Some(max_w);
        self.max_rows = 1;
        self.wrap = false;
        self
    }
    /// wraps at this width, at most `rows` lines (the last one cut with "…")
    pub fn wrap(mut self, max_w: f32, rows: usize) -> T {
        self.max_w = Some(max_w);
        self.max_rows = rows.max(1);
        self.wrap = true;
        self
    }
    pub fn lh(mut self, h: f32) -> T {
        self.line_height = Some(h);
        self
    }
}

/// Lays out text at design size (scaled to the window). Runs let one text mix colours/fonts.
pub fn layout(p: &Painter, dz: &Dz, runs: &[(&str, &T)]) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    let first = runs.first().map(|r| r.1.clone()).unwrap_or_else(|| T::new(16.0));
    for (text, t) in runs {
        let fam = t.family.clone().unwrap_or_else(|| ui_family(t.weight));
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: FontId::new(dz.v(t.size), fam),
                color: t.color,
                line_height: t.line_height.map(|h| dz.v(h)),
                ..Default::default()
            },
        );
    }
    if let Some(mw) = first.max_w {
        job.wrap = TextWrapping {
            max_width: dz.v(mw),
            max_rows: first.max_rows,
            break_anywhere: !first.wrap,
            overflow_character: Some('\u{2026}'),
        };
    }
    p.layout_job(job)
}

/// Draws text with its top-left (or top-centre / top-right, per `align`) at design point (x, y).
/// Returns the drawn size in design units.
pub fn text(p: &Painter, dz: &Dz, x: f32, y: f32, s: &str, t: &T, align: HAlign) -> Vec2 {
    let g = layout(p, dz, &[(s, t)]);
    let size = g.size();
    let mut pos = dz.p(x, y);
    match align {
        HAlign::Left => {}
        HAlign::Center => pos.x -= size.x / 2.0,
        HAlign::Right => pos.x -= size.x,
    }
    p.galley(pos, g, t.color);
    size / dz.s
}

/// Text centred vertically on `cy` (design units).
pub fn text_vc(p: &Painter, dz: &Dz, x: f32, cy: f32, s: &str, t: &T, align: HAlign) -> Vec2 {
    let g = layout(p, dz, &[(s, t)]);
    let h = g.size().y / dz.s;
    text(p, dz, x, cy - h / 2.0, s, t, align)
}

pub fn measure(p: &Painter, dz: &Dz, s: &str, t: &T) -> Vec2 {
    layout(p, dz, &[(s, t)]).size() / dz.s
}

/// Draws already laid-out text at a design point.
pub fn galley_at(p: &Painter, dz: &Dz, x: f32, y: f32, g: Arc<Galley>) {
    p.galley(dz.p(x, y), g, Color32::WHITE);
}

// --------------------------------------------------------------------------------------------- shapes

pub fn cr(r: f32) -> CornerRadius {
    CornerRadius::same(r.round().clamp(0.0, 255.0) as u8)
}

pub fn round_rect(p: &Painter, rect: Rect, radius: f32, fill: Color32) {
    p.add(RectShape::filled(rect, cr(radius), fill));
}

pub fn round_rect_stroke(p: &Painter, rect: Rect, radius: f32, fill: Color32, stroke: Stroke) {
    p.add(RectShape::new(rect, cr(radius), fill, stroke, StrokeKind::Inside));
}

/// A rounded box in design units, with an optional 1px-ish border (also in design units).
#[allow(clippy::too_many_arguments)] // a drawing call, like version 2's Box(...) helper
pub fn boxd(p: &Painter, dz: &Dz, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color32, border: Option<(f32, Color32)>) -> Rect {
    let r = dz.r(x, y, w, h);
    match border {
        Some((bw, bc)) => round_rect_stroke(p, r, dz.v(radius), fill, Stroke::new(dz.v(bw).max(0.6), bc)),
        None => round_rect(p, r, dz.v(radius), fill),
    }
    r
}

/// A filled rectangle with a texture (an image or a gradient), rounded corners and an optional tint.
pub fn textured(p: &Painter, rect: Rect, radius: f32, tex: egui::TextureId, uv: Rect, tint: Color32) {
    p.add(RectShape::filled(rect, cr(radius), tint).with_texture(tex, uv));
}

/// UV rectangle that makes an image of size `img` fill `rect` (UniformToFill), aligned by `ax`/`ay` (0 = left/top,
/// 0.5 = centre, 1 = right/bottom).
pub fn uv_fill(img: Vec2, rect: Rect, ax: f32, ay: f32) -> Rect {
    if img.x <= 0.0 || img.y <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let sx = rect.width() / img.x;
    let sy = rect.height() / img.y;
    let s = sx.max(sy);
    let vw = rect.width() / s / img.x; // visible fraction
    let vh = rect.height() / s / img.y;
    let u0 = (1.0 - vw) * ax;
    let v0 = (1.0 - vh) * ay;
    Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u0 + vw, v0 + vh))
}

/// Icon glyph (Segoe Fluent Icons) centred at a design point.
pub fn icon(p: &Painter, dz: &Dz, cx: f32, cy: f32, glyph: char, size: f32, color: Color32) {
    let t = T::new(size).icon().c(color);
    let s = glyph.to_string();
    let g = layout(p, dz, &[(&s, &t)]);
    let sz = g.size();
    let pos = dz.p(cx, cy) - sz / 2.0;
    p.galley(pos, g, color);
}

/// The spinning arc shown while waiting.
pub fn spinner(p: &Painter, dz: &Dz, cx: f32, cy: f32, t: f32) {
    let r = dz.v(24.0);
    let c = dz.p(cx, cy);
    let start = t * std::f32::consts::TAU / 0.9;
    let sweep = 36.0 / 24.0; // dash of 9 x stroke 4 = 36 design units of arc
    let n = 16;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = start + sweep * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(egui::Shape::line(pts.clone(), Stroke::new(dz.v(4.0), Color32::WHITE)));
    p.circle_filled(pts[0], dz.v(2.0), Color32::WHITE);
    p.circle_filled(pts[n], dz.v(2.0), Color32::WHITE);
}

// --------------------------------------------------------------------------------------------- gradients

/// Gradients are small textures drawn stretched over a (rounded) rectangle, so they get anti-aliased
/// rounded corners for free and cost nothing to draw. Built once per look.
#[derive(Default)]
pub struct Gradients {
    cache: HashMap<String, TextureHandle>,
}

/// A colour stop: straight RGBA and its position 0..1.
pub type Stop = ([u8; 4], f32);

fn lerp_stops(stops: &[Stop], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    let mut prev = stops[0];
    if t <= prev.1 {
        return prev.0.map(|x| x as f32);
    }
    for s in &stops[1..] {
        if t <= s.1 {
            let k = if s.1 > prev.1 { (t - prev.1) / (s.1 - prev.1) } else { 1.0 };
            let mut out = [0f32; 4];
            for i in 0..4 {
                out[i] = prev.0[i] as f32 + (s.0[i] as f32 - prev.0[i] as f32) * k;
            }
            return out;
        }
        prev = *s;
    }
    prev.0.map(|x| x as f32)
}

fn premul(c: [f32; 4]) -> Color32 {
    let a = c[3] / 255.0;
    Color32::from_rgba_premultiplied((c[0] * a).round() as u8, (c[1] * a).round() as u8, (c[2] * a).round() as u8, c[3].round() as u8)
}

impl Gradients {
    /// Linear gradient from (x1,y1) to (x2,y2) in the box's own 0..1 coordinates (WPF StartPoint/EndPoint).
    pub fn linear(&mut self, ctx: &egui::Context, x1: f32, y1: f32, x2: f32, y2: f32, stops: &[Stop]) -> egui::TextureId {
        let key = format!("lin{x1},{y1},{x2},{y2}{stops:?}");
        if let Some(t) = self.cache.get(&key) {
            return t.id();
        }
        let axis_aligned = (x1 == x2) || (y1 == y2);
        let (w, h) = if x1 == x2 { (1, 256) } else if y1 == y2 { (256, 1) } else { (64, 64) };
        let _ = axis_aligned;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len2 = (dx * dx + dy * dy).max(1e-6);
        let mut px = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                let u = (i as f32 + 0.5) / w as f32;
                let v = (j as f32 + 0.5) / h as f32;
                let t = ((u - x1) * dx + (v - y1) * dy) / len2;
                px.push(premul(lerp_stops(stops, t)));
            }
        }
        let img = egui::ColorImage::new([w, h], px);
        let tex = ctx.load_texture(key.clone(), img, TextureOptions::LINEAR);
        let id = tex.id();
        self.cache.insert(key, tex);
        id
    }

    /// WPF's LinearGradientBrush(c1, c2, angle).
    pub fn angle(&mut self, ctx: &egui::Context, c1: [u8; 4], c2: [u8; 4], angle: f32) -> egui::TextureId {
        let (x2, y2) = match angle as i32 {
            0 => (1.0, 0.0),
            90 => (0.0, 1.0),
            _ => (1.0, 1.0),
        };
        self.linear(ctx, 0.0, 0.0, x2, y2, &[(c1, 0.0), (c2, 1.0)])
    }

    /// The radial glow behind the home screen: white fading to nothing the way WPF fades a colour to
    /// transparent black, to be tinted with the glow colour.
    pub fn radial_glow(&mut self, ctx: &egui::Context) -> egui::TextureId {
        let key = "radial".to_string();
        if let Some(t) = self.cache.get(&key) {
            return t.id();
        }
        let (w, h) = (128usize, 128usize);
        let mut px = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                // texture covers the ellipse's bounding box: centre at 0.5, radius 0.5
                let u = (i as f32 + 0.5) / w as f32 - 0.5;
                let v = (j as f32 + 0.5) / h as f32 - 0.5;
                let t = ((u * u + v * v).sqrt() / 0.5).min(1.0);
                let k = 1.0 - t; // straight colour and alpha both fade: premultiplied colour fades as k^2
                px.push(Color32::from_rgba_premultiplied((k * k * 255.0) as u8, (k * k * 255.0) as u8, (k * k * 255.0) as u8, (k * 255.0) as u8));
            }
        }
        let img = egui::ColorImage::new([w, h], px);
        let tex = ctx.load_texture(key.clone(), img, TextureOptions::LINEAR);
        let id = tex.id();
        self.cache.insert(key, tex);
        id
    }
}

pub fn full_uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
}

/// Multiplies a colour's opacity.
pub fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}
