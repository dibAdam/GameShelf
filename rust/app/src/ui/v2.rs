//! Version 2's additions (MainWindowV2.cs): the game's colour on the glow and the light bar, the controller
//! status and battery, trailers, finding new games by themselves, sort & filter, search with an on-screen
//! keyboard, the main menu, library, storage, save backups and versions.

use super::anim::{Ease, Tween};
use super::gfx::{self, dim, HAlign, T, W};
use super::images;
use super::menus::OvBody;
use super::{App, Cmd, Hit, MenuEntry, OvAnim, UiState};
use crate::sys::{self, Snd};
use egui::{Color32, Painter, Rect};
use gs_core::GameEntry;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CURRENT_VERSION: i32 = 3;

/// One GL texture that trailer pictures are copied straight into, so a picture goes from the decoder to the
/// graphics card in one copy (not through an egui image and its texture manager first). It is made once and
/// shrunk to a single pixel while no trailer plays.
pub struct VideoTex {
    gl: std::sync::Arc<eframe::glow::Context>,
    tex: eframe::glow::Texture,
    pub id: egui::TextureId,
    size: [u32; 2],
}

impl VideoTex {
    pub fn new(frame: &mut eframe::Frame) -> Option<VideoTex> {
        use eframe::glow::{self, HasContext};
        let gl = frame.gl()?.clone();
        // SAFETY: the window's GL context is current while eframe runs the UI; the texture is only used by it.
        let tex = unsafe { gl.create_texture() }.ok()?;
        // SAFETY: as above; the texture was just made.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            // the same settings egui uses for TextureOptions::LINEAR
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        }
        let id = frame.register_native_glow_texture(tex);
        let mut v = VideoTex { gl, tex, id, size: [0, 0] };
        v.release();
        Some(v)
    }

    /// Copies one picture (straight RGBA, `w * h * 4` bytes) into the texture.
    pub fn upload(&mut self, w: u32, h: u32, rgba: &[u8]) {
        use eframe::glow::{self, HasContext};
        if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return;
        }
        let data = glow::PixelUnpackData::Slice(Some(&rgba[..(w * h * 4) as usize]));
        // SAFETY: the GL context is current during the UI pass; `data` holds exactly w*h RGBA texels.
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            if self.size == [w, h] {
                self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, data);
            } else {
                // egui's own textures are plain RGBA8 too (not sRGB), so colours come out the same
                self.gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w as i32, h as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, data);
                self.size = [w, h];
            }
        }
    }

    /// Frees the picture's memory (keeps a single black pixel).
    pub fn release(&mut self) {
        if self.size != [1, 1] {
            self.upload(1, 1, &[0, 0, 0, 255]);
        }
    }
}

// ================================================================ state

#[derive(Default)]
pub struct SearchState {
    pub text: String,
    pub before: String,
    pub searching: bool,
    pub row: usize,
    pub col: usize,
}

pub struct StatusState {
    pub text: String,
    pub good: bool,
    pub ds4_installed: bool,
    pub ds4_running: bool,
    pub reading: bool,
    last_base: Option<String>,
    last_reassert: Instant,
    next_battery: Instant,
    low_warned: bool,
}

impl StatusState {
    pub fn new() -> Self {
        StatusState {
            text: "Checking controller\u{2026}".into(),
            good: false,
            ds4_installed: false,
            ds4_running: false,
            reading: false,
            last_base: None,
            last_reassert: Instant::now() - Duration::from_secs(60),
            next_battery: Instant::now(),
            low_warned: false,
        }
    }
}

#[derive(Default)]
pub struct TrailerState {
    pub due: Option<Instant>,
    pub token: u64,
    pub playing: bool,
    pub player: Option<sys::trailers::Player>,
    /// where pictures go (made on the first frame, kept for the session)
    pub vtex: Option<VideoTex>,
    /// the texture holds a picture of the current trailer
    pub has_frame: bool,
    pub size: egui::Vec2,
    pub op: Option<Tween>,
    pub shown: bool,
    pub has_audio: bool,
}

#[derive(Default)]
pub struct AutoDetect {
    pub watchers: Vec<sys::watch::Watcher>,
    pub due: Option<Instant>,
    pub first_due: Option<Instant>,
    pub last_quiet_scan: Option<Instant>,
}

impl AutoDetect {
    pub fn since_last(&self) -> Duration {
        self.last_quiet_scan.map(|t| t.elapsed()).unwrap_or(Duration::ZERO)
    }
}

pub struct DriveCard {
    pub root: String,
    pub total: u64,
    pub free: u64,
    pub games: u64,
}

const KEY_ROWS: [&str; 4] = ["1234567890", "QWERTYUIOP", "ASDFGHJKL'", "ZXCVBNM-:."];

pub fn filter_label(f: &str) -> String {
    match f {
        "" | "All" => "All games".into(),
        "Recent" => "Recently played".into(),
        "Most" => "Most played".into(),
        "Biggest" => "Biggest first".into(),
        "Unplayed" => "Not played yet".into(),
        _ => f.strip_prefix("genre:").unwrap_or(f).to_string(),
    }
}

/// "Played today", "Played 3 weeks ago" ... (MainWindowV2.Ago)
fn played_ago(utc: Option<chrono::DateTime<chrono::Utc>>) -> String {
    let Some(u) = utc else { return "Not played yet".into() };
    let days = (gs_core::utc_now() - u).num_milliseconds() as f64 / 86_400_000.0;
    if days < 1.0 {
        "Played today".into()
    } else if days < 2.0 {
        "Played yesterday".into()
    } else if days < 14.0 {
        format!("Played {} days ago", days as i64)
    } else if days < 60.0 {
        format!("Played {} weeks ago", (days / 7.0) as i64)
    } else if days < 365.0 {
        format!("Played {} months ago", (days / 30.0) as i64)
    } else {
        "Played over a year ago".into()
    }
}

impl App {
    // ================================================================ start-up

    pub fn start_v2(&mut self) {
        if self.snapshotting() {
            return;
        }
        self.setup_auto_detect();
        self.keep_lightbar(&[2500, 6000, 10000]);
        self.auto.last_quiet_scan = Some(Instant::now());
        if self.lib.auto_detect {
            // a quiet look for new or removed games a few seconds after opening, once everything has settled
            self.auto.first_due = Some(Instant::now() + Duration::from_secs(6));
        }
        let games = self.lib.games.clone();
        let gpu = self.lib.gpu_boost;
        self.run_bg(move || {
            let _ = sys::boost::dedicated_gpu(); // asks WMI once, so the settings menu opens at once
            if gpu {
                sys::boost::apply_gpu(&games);
            }
            // a game that crashed (or a PC that restarted mid-game) could leave "Best performance" on
            if sys::boost::power_boost_active() && !sys::boost::watcher_running() {
                sys::boost::end_game();
            }
        });
    }

    pub fn v2_tick(&mut self, now: Instant) {
        if self.trailer.due.is_some_and(|t| now >= t) {
            self.trailer.due = None;
            self.start_trailer();
        }
        if self.auto.first_due.is_some_and(|t| now >= t) {
            self.auto.first_due = None;
            self.quiet_scan();
        }
        if self.auto.due.is_some_and(|t| now >= t) {
            self.auto.due = None;
            self.quiet_scan();
        }
        // file changes from the watchers restart the 12 second wait
        let mut changed = false;
        for w in &self.auto.watchers {
            if w.take_changed() {
                changed = true;
            }
        }
        if changed {
            self.auto.due = Some(now + Duration::from_secs(12));
        }
    }

    pub fn v2_next_wake(&self) -> Option<Instant> {
        [self.trailer.due, self.auto.due, self.auto.first_due].into_iter().flatten().min()
    }

    // ================================================================ accent colour, light bar, battery

    pub fn apply_accent(&mut self, g: &GameEntry) {
        if let Some(c) = images::parse(g.accent_color.as_deref()) {
            self.use_accent(c);
            return;
        }
        let gc = images::game_color(g.name(), 0.5, 150);
        self.tint_to(gc);
        if !gs_core::util::exists(&g.cover_path) {
            let c = images::game_color(g.name(), 1.0, 255);
            self.lightbar_for([c[0], c[1], c[2]]);
            return;
        }
        let path = gs_core::s(&g.cover_path).to_string();
        let id = g.id().to_string();
        let name = g.name().to_string();
        self.spawn(
            move || images::accent_from_image(&path),
            move |a, c| {
                let c = c.unwrap_or_else(|| {
                    let x = images::game_color(&name, 0.9, 255);
                    [x[0], x[1], x[2]]
                });
                if let Some(g) = a.lib.game_mut(&id) {
                    g.accent_color = Some(images::hex(c));
                }
                if a.is_cur(&id) {
                    a.use_accent(c);
                }
            },
        );
    }

    fn use_accent(&mut self, c: [u8; 3]) {
        let s = images::shade(c, 0.52, 0.45, 150);
        self.tint_to(s);
        self.lightbar_for(c);
    }

    fn lightbar_for(&self, c: [u8; 3]) {
        if !self.lib.lightbar_match || self.snapshotting() {
            return;
        }
        let full = images::led(c);
        sys::controller::set_lightbar(full[0], full[1], full[2]);
    }

    /// DS4Windows puts its own light bar colour back when it starts, connects the controller or loads a
    /// profile. Send the game's colour again shortly after any of those.
    pub fn keep_lightbar(&mut self, delays: &[u64]) {
        if !self.lib.lightbar_match || self.snapshotting() {
            return;
        }
        for &ms in delays {
            self.after(ms, |a| {
                if a.focused {
                    a.status.last_reassert = Instant::now();
                    sys::controller::reassert();
                }
            });
        }
    }

    pub fn refresh_status(&mut self) {
        if self.status.reading {
            return;
        }
        self.status.reading = true;
        let pad_ok = self.pad.index() >= 0;
        self.spawn(sys::ds4::read_status, move |a, s| {
            a.status.reading = false;
            a.status.ds4_installed = s.installed;
            a.status.ds4_running = s.running;
            let (good, text) = if !s.installed {
                let good = pad_ok || a.pad.index() >= 0;
                (good, if good { "Controller connected".to_string() } else { "No controller".to_string() })
            } else if !s.running {
                (false, "DS4Windows is off  \u{00B7}  click to start".to_string())
            } else if !s.connected {
                (false, "Controller off  \u{00B7}  press the PS button".to_string())
            } else {
                let xbox = s.profile.as_deref().is_none_or(|p| p == "Default");
                (true, format!("{}{}", if s.wireless { "Wireless" } else { "Wired" }, if xbox { "  \u{00B7}  Xbox mode" } else { "  \u{00B7}  PS4 mode" }))
            };
            a.update_battery_status(text);
            a.status.good = good;
        });
    }

    fn update_battery_status(&mut self, base: String) {
        if self.status.last_base.as_ref().is_some_and(|b| *b != base) {
            self.keep_lightbar(&[1500, 4000]);
        }
        self.status.last_base = Some(base.clone());
        if self.focused && self.lib.lightbar_match && self.status.last_reassert.elapsed() > Duration::from_secs(20) {
            self.status.last_reassert = Instant::now();
            sys::controller::reassert();
        }
        if Instant::now() >= self.status.next_battery && !self.snapshotting() {
            self.status.next_battery = Instant::now() + Duration::from_secs(30);
            self.run_bg(sys::controller::refresh_battery);
        }
        self.status.text = base;
        let (bat, charging) = (sys::controller::battery(), sys::controller::charging());
        if bat >= 0 {
            if bat <= 20 && !charging && !self.status.low_warned {
                self.status.low_warned = true;
                self.toast(format!("Controller battery is low ({bat}%)  \u{00B7}  plug it in soon"));
            }
            if bat > 30 || charging {
                self.status.low_warned = false;
            }
        }
    }

    /// The status pill's text: the status, then the battery icon and level if known.
    pub fn status_runs(&self) -> Vec<(String, T)> {
        let mut v = vec![(self.status.text.clone(), T::new(20.0))];
        let (bat, charging) = (sys::controller::battery(), sys::controller::charging());
        if bat >= 0 {
            let glyph = if charging { '\u{E83E}' } else { char::from_u32(0xE850 + (bat / 10).min(10) as u32).unwrap_or('\u{E850}') };
            v.push(("  \u{00B7}  ".into(), T::new(20.0)));
            v.push((glyph.to_string(), T::new(20.0).icon()));
            let low = bat <= 20 && !charging;
            v.push((format!(" {bat}%"), T::new(20.0).c(if low { Color32::from_rgb(255, 120, 110) } else { Color32::WHITE })));
        }
        v
    }

    // ================================================================ trailers

    fn trailer_allowed(&self) -> bool {
        self.lib.trailers
            && self.lib.fetch_artwork
            && (self.focused || self.snapshotting())
            && !self.minimized
            && self.state == UiState::Main
            && self.overlay.is_none()
            && !self.details.view
            && !self.running
            && (!self.snapshotting() || self.snap_menu.as_deref() == Some("trailer"))
    }

    pub fn schedule_trailer(&mut self) {
        self.trailer.due = None;
        if self.trailer_allowed() {
            self.trailer.due = Some(Instant::now() + Duration::from_millis(2600));
        }
    }

    pub fn start_trailer(&mut self) {
        let Some(g) = self.cur().cloned() else { return };
        if !self.trailer_allowed() {
            return;
        }
        self.trailer.token += 1;
        let token = self.trailer.token;
        let sound = self.lib.trailer_sound;
        let id = g.id().to_string();
        self.spawn(
            move || sys::trailers::get(&g),
            move |a, tr| {
                let Some(tr) = tr else { return };
                if token != a.trailer.token || !a.is_cur(&id) || !a.trailer_allowed() {
                    return;
                }
                let audio = if sound { tr.audio.clone() } else { None };
                let vol = a.trailer_volume();
                match sys::trailers::Player::open(&tr.video, audio.as_deref(), vol) {
                    Ok(p) => {
                        a.trailer.player = Some(p);
                        a.trailer.playing = true;
                        a.trailer.shown = false;
                        a.trailer.has_audio = audio.is_some();
                        a.trailer.op = Some(Tween::new(0.0));
                        a.apply_trailer_volume();
                    }
                    Err(e) => gs_core::log::error(&format!("trailer: {e}")),
                }
            },
        );
    }

    fn trailer_volume(&self) -> f32 {
        0.55 * self.lib.sound_volume as f32 / 100.0
    }

    pub fn apply_trailer_volume(&mut self) {
        let vol = self.trailer_volume();
        // like version 2, turning trailer sound off drops this trailer's audio for good
        if !self.lib.trailer_sound {
            self.trailer.has_audio = false;
        }
        if let Some(p) = &self.trailer.player {
            p.set_volume(if self.trailer.has_audio { vol } else { 0.0 });
        }
        let audible = self.trailer.playing && self.lib.trailer_sound && self.trailer.has_audio;
        sys::sfx::duck(audible || self.overlay.is_some());
    }

    pub fn stop_trailer(&mut self) {
        self.trailer.due = None;
        self.trailer.token += 1;
        if !self.trailer.playing {
            return;
        }
        self.trailer.playing = false;
        if let Some(op) = &mut self.trailer.op {
            op.to(0.0, 260, Ease::Linear);
        }
        if self.overlay.is_none() {
            sys::sfx::duck(false);
        }
    }

    pub fn paint_trailer(&mut self, p: &Painter, hero: Rect) {
        // a stopped trailer fades out, then its player goes away
        if !self.trailer.playing {
            let gone = self.trailer.op.as_ref().is_none_or(|t| !t.active() && t.get() <= 0.001);
            if gone {
                if self.trailer.player.is_some() || self.trailer.has_frame {
                    self.trailer.player = None;
                    self.trailer.has_frame = false;
                    if let Some(v) = &mut self.trailer.vtex {
                        v.release();
                    }
                    self.trailer.op = None;
                }
                return;
            }
        }
        if let Some(pl) = &mut self.trailer.player {
            // the player has logged why; stop like version 2 does on MediaFailed
            if pl.failed().is_some() {
                self.stop_trailer();
                self.trailer.player = None;
                self.trailer.op = None;
                return;
            }
            if let Some(f) = pl.take_frame() {
                // straight into the texture (pictures are opaque, so straight and premultiplied are the same)
                if let Some(v) = &mut self.trailer.vtex {
                    v.upload(f.width, f.height, &f.rgba);
                    self.trailer.has_frame = true;
                }
                self.trailer.size = egui::vec2(f.width as f32, f.height as f32);
                pl.recycle(f);
                if !self.trailer.shown && self.trailer.playing {
                    self.trailer.shown = true;
                    if let Some(op) = &mut self.trailer.op {
                        op.to(1.0, 1100, Ease::Smooth);
                    }
                }
            }
            // a video is playing: draw again when its next picture is due (not on every screen refresh, so a
            // 30 fps trailer costs 30 redraws a second, not 60)
            let wait = pl.next_due_in().map(|d| d.clamp(Duration::from_millis(1), Duration::from_millis(50))).unwrap_or(Duration::from_millis(8));
            self.ctx.request_repaint_after(wait);
        }
        let op = self.trailer.op.as_ref().map(|t| t.get()).unwrap_or(0.0);
        if let (Some(v), true) = (&self.trailer.vtex, self.trailer.has_frame) {
            if op > 0.001 {
                let uv = gfx::uv_fill(self.trailer.size, hero, 0.5, 0.5);
                p.image(v.id, hero, uv, Color32::from_white_alpha((op * 255.0) as u8));
            }
        }
    }

    // ================================================================ new games show up by themselves

    pub fn setup_auto_detect(&mut self) {
        self.auto.watchers.clear();
        if !self.lib.auto_detect || self.snapshotting() {
            return;
        }
        let mut places: Vec<(String, Option<&'static str>)> = Vec::new();
        for f in &self.lib.scan_folders {
            places.push((f.clone(), None));
        }
        for g in self.lib.games.iter().filter(|x| gs_core::s(&x.source) == "Steam" && !gs_core::empty(&x.install_dir)) {
            let p = std::path::Path::new(gs_core::s(&g.install_dir));
            if let Some(lib) = p.parent().and_then(|x| x.parent()) {
                places.push((lib.to_string_lossy().to_string(), Some("appmanifest_*.acf")));
            }
        }
        if let Some(steam) = sys::scanner::steam_path() {
            places.push((std::path::Path::new(&steam).join("steamapps").to_string_lossy().to_string(), Some("appmanifest_*.acf")));
        }
        places.push((sys::scanner::epic_manifest_dir(), Some("*.item")));
        let mut seen = std::collections::HashSet::new();
        for (dir, pat) in places {
            if dir.is_empty() || !seen.insert(format!("{}|{}", dir.to_lowercase(), pat.unwrap_or(""))) {
                continue;
            }
            if !std::path::Path::new(&dir).is_dir() {
                continue;
            }
            match sys::watch::Watcher::new(&dir, pat, &self.ctx) {
                Ok(w) => self.auto.watchers.push(w),
                Err(e) => gs_core::log::error(&format!("watch {dir}: {e}")),
            }
        }
    }

    pub fn quiet_scan(&mut self) {
        if self.scanning || self.uninstalling || self.running {
            return;
        }
        self.scanning = true;
        self.auto.last_quiet_scan = Some(Instant::now());
        let folders = self.lib.scan_folders.clone();
        self.spawn(
            move || sys::scanner::scan_all(&folders),
            |a, res| {
                a.scanning = false;
                let before: std::collections::HashSet<String> = a.lib.games.iter().map(|g| g.id().to_string()).collect();
                let keep = a.cur_id();
                let (added, removed) = sys::scanner::merge(&mut a.lib, res);
                if added == 0 && removed == 0 {
                    return;
                }
                a.save();
                a.rebuild_tiles(keep.as_deref());
                let fresh: Vec<GameEntry> = a.lib.games.iter().filter(|g| !before.contains(g.id())).cloned().collect();
                if fresh.len() == 1 {
                    a.toast(format!("New game found: {}", fresh[0].name()));
                } else if fresh.len() > 1 {
                    a.toast(format!("{} new games found", fresh.len()));
                }
                for g in fresh.clone() {
                    let name = g.name().to_string();
                    a.spawn(
                        move || sys::backups::for_game(&g),
                        move |a, b| {
                            if let Some(b) = b {
                                a.toast(format!("Saves for {name} from {} can be restored  \u{00B7}  Options \u{2192} Restore saves", b.created_local().format("%b %-d")));
                            }
                        },
                    );
                }
                if a.lib.gpu_boost && !fresh.is_empty() {
                    let list = fresh.clone();
                    a.run_bg(move || {
                        sys::boost::apply_gpu(&list);
                    });
                }
                a.fetch_artwork();
                a.setup_auto_detect();
            },
        );
    }

    // ================================================================ filters and search

    pub fn filter_and_sort(&self) -> Vec<String> {
        let f = self.lib.filter().to_string();
        let q = sys::norm(&self.search.text);
        let mut games: Vec<&GameEntry> = self
            .lib
            .games
            .iter()
            .filter(|g| self.show_hidden || !g.hidden)
            .filter(|g| q.is_empty() || sys::norm(g.name()).contains(&q) || (g.developers.is_some() && sys::norm(gs_core::s(&g.developers)).contains(&q)))
            .collect();
        match f.as_str() {
            "Unplayed" => games.retain(|g| g.play_minutes == 0 && g.last_played.is_none()),
            "Recent" => games.retain(|g| g.last_played.is_some()),
            _ => {
                if let Some(gn) = f.strip_prefix("genre:") {
                    games.retain(|g| g.genres.iter().any(|x| x == gn));
                }
            }
        }
        // stable sort: the primary key, then the name (case-insensitive)
                games.sort_by(|a, b| {
            let primary = match f.as_str() {
                "Most" => b.play_minutes.cmp(&a.play_minutes),
                "Biggest" => b.size_bytes.cmp(&a.size_bytes),
                _ => {
                    let ka = a.last_played.unwrap_or_else(gs_core::dates::min_value);
                    let kb = b.last_played.unwrap_or_else(gs_core::dates::min_value);
                    kb.cmp(&ka)
                }
            };
            primary.then_with(|| sys::text::compare(a.name(), b.name(), true))
        });
        games.into_iter().map(|g| g.id().to_string()).collect()
    }

    pub fn open_filters(&mut self, at: i64) {
        let mut items: Vec<MenuEntry> = Vec::new();
        let cur = self.lib.filter().to_string();
        let add = |items: &mut Vec<MenuEntry>, key: String, detail: String, icon: char| {
            let on = cur == key;
            let k = key.clone();
            items.push(
                MenuEntry::new(filter_label(&key), Some(detail), move |a| {
                    a.lib.filter = Some(k.clone());
                    a.save();
                    let keep = a.cur_id();
                    a.rebuild_tiles(keep.as_deref());
                    a.close_overlay();
                    if a.visible.is_empty() {
                        a.toast(format!("No games match {}", filter_label(&k)));
                    }
                })
                .i(icon)
                .vo(if on { Some("\u{2713}".into()) } else { None }),
            );
        };
        add(&mut items, "All".into(), "Everything, most recently played first".into(), '\u{E8FD}');
        add(&mut items, "Recent".into(), "Only games you've played".into(), '\u{E81C}');
        add(&mut items, "Most".into(), "Sorted by play time".into(), '\u{E916}');
        add(&mut items, "Biggest".into(), "Sorted by space used".into(), '\u{EDA2}');
        add(&mut items, "Unplayed".into(), "Games you haven't started yet".into(), '\u{E734}');
        let mut counts: Vec<(String, usize)> = Vec::new();
        for g in &self.lib.games {
            for x in &g.genres {
                match counts.iter_mut().find(|(k, _)| k == x) {
                    Some(c) => c.1 += 1,
                    None => counts.push((x.clone(), 1)),
                }
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| sys::text::compare(&a.0, &b.0, false)));
        for (k, n) in counts.into_iter().take(8) {
            add(&mut items, format!("genre:{k}"), format!("{n}{}", if n == 1 { " game" } else { " games" }), '\u{E8EC}');
        }
        let sel = items.iter().position(|x| x.value.as_deref() == Some("\u{2713}")).unwrap_or(0) as i64;
        self.show_menu("Sort & filter", Some("Choose what the home screen shows".into()), items, if at >= 0 { at } else { sel }, Some(Rc::new(|a: &mut App| a.open_main_menu(1))), None, Some('\u{E71C}'));
    }

    pub fn open_search(&mut self, first: Option<&str>) {
        self.search.before = self.search.text.clone();
        self.state = UiState::Input;
        self.search.searching = true;
        self.search.row = 1;
        self.search.col = 0;
        self.show_overlay(OvBody::Search, OvAnim::Up);
        if let Some(f) = first {
            self.search.text.push_str(f);
        }
        self.search_changed();
    }

    fn key_label(r: usize, c: usize) -> (String, usize, usize) {
        if r < KEY_ROWS.len() {
            let ch = KEY_ROWS[r].chars().nth(c).unwrap_or(' ');
            return (ch.to_string(), c, 1);
        }
        if c < 4 {
            ("Space".into(), 0, 4)
        } else if c < 7 {
            ("\u{232B}  Delete".into(), 4, 3)
        } else {
            ("Done".into(), 7, 3)
        }
    }

    fn press_key(&mut self) {
        let (label, _, _) = Self::key_label(self.search.row, self.search.col);
        if label == "Space" {
            self.type_search(" ");
        } else if label.ends_with("Delete") {
            self.delete_search_char();
        } else if label == "Done" {
            self.finish_search(true);
        } else {
            self.type_search(&label.to_lowercase());
        }
    }

    pub fn click_key(&mut self, r: usize, c: usize) {
        if !self.search.searching {
            return;
        }
        self.search.row = r;
        self.search.col = c;
        self.press_key();
    }

    fn type_search(&mut self, s: &str) {
        if self.search.text.chars().count() >= 40 {
            return;
        }
        if s == " " && (self.search.text.is_empty() || self.search.text.ends_with(' ')) {
            return;
        }
        self.search.text.push_str(s);
        self.sfx_at(Snd::Move, 0.0, 0.7);
        self.search_changed();
    }

    fn delete_search_char(&mut self) {
        if self.search.text.is_empty() {
            self.finish_search(false);
            return;
        }
        self.search.text.pop();
        self.sfx_at(Snd::Back, 0.0, 0.6);
        self.search_changed();
    }

    fn search_changed(&mut self) {
        let keep = self.cur_id();
        self.rebuild_tiles(keep.as_deref());
        if !self.visible.is_empty() {
            self.move_to(0);
        }
    }

    fn finish_search(&mut self, keep_results: bool) {
        self.search.searching = false;
        if !keep_results {
            self.search.text = self.search.before.clone();
        }
        if keep_results && self.visible.is_empty() && !self.search.text.is_empty() {
            let t = self.search.text.clone();
            self.toast(format!("No games match \u{201C}{t}\u{201D}"));
            self.search.text.clear();
        }
        self.search.text = self.search.text.trim().to_string();
        self.close_overlay();
        let keep = self.cur_id();
        self.rebuild_tiles(keep.as_deref());
        if !self.search.text.is_empty() {
            let t = self.search.text.clone();
            self.toast(format!("Showing results for \u{201C}{t}\u{201D}  \u{00B7}  press Back to see everything"));
        }
    }

    /// controller/keyboard input while searching; returns true if it was used
    pub fn search_command(&mut self, c: Cmd) -> bool {
        if !self.search.searching {
            return false;
        }
        let rows = KEY_ROWS.len() + 1;
        match c {
            Cmd::Left => {
                self.search.col = (self.search.col + 9) % 10;
                self.snap_key();
                self.sfx_at(Snd::Move, 0.0, 0.6);
            }
            Cmd::Right => {
                self.search.col = (self.search.col + 1) % 10;
                self.snap_key();
                self.sfx_at(Snd::Move, 0.0, 0.6);
            }
            Cmd::Up => {
                self.search.row = (self.search.row + KEY_ROWS.len()) % rows;
                self.sfx_at(Snd::Move, 0.0, 0.6);
            }
            Cmd::Down => {
                self.search.row = (self.search.row + 1) % rows;
                self.sfx_at(Snd::Move, 0.0, 0.6);
            }
            Cmd::Accept => {
                self.press_key();
                self.rumble(0.25, 40);
            }
            Cmd::Back => self.delete_search_char(),
            Cmd::Mode => self.type_search(" "),
            Cmd::Menu | Cmd::Options => self.finish_search(true),
            _ => {}
        }
        true
    }

    /// wide keys (Space, Delete, Done) count as one stop when moving sideways
    fn snap_key(&mut self) {
        let (_, start, span) = Self::key_label(self.search.row, self.search.col);
        if span > 1 {
            self.search.col = start;
        }
    }

    pub fn search_key(&mut self, key: egui::Key) -> bool {
        if !self.search.searching {
            return false;
        }
        use egui::Key;
        match key {
            Key::Enter => self.finish_search(true),
            Key::Escape => self.finish_search(false),
            Key::Backspace => self.delete_search_char(),
            Key::Space => self.type_search(" "),
            k => {
                let name = k.name();
                let ch = if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric()) {
                    Some(name.to_lowercase())
                } else if k == Key::Minus {
                    Some("-".into())
                } else {
                    None
                };
                match ch {
                    Some(c) => self.type_search(&c),
                    None => return false,
                }
            }
        }
        true
    }

    pub fn paint_search(&mut self, p: &Painter, dz: &gfx::Dz, live: bool) {
        let (w, h) = (1240.0, 30.0 + 64.0 + 22.0 + 74.0 * 5.0 + 18.0 + 30.0 + 26.0);
        let x = (1920.0 - w) / 2.0;
        let y = 1080.0 - 56.0 - h;
        let ctx = self.ctx.clone();
        let tex = self.grads.linear(&ctx, 0.0, 0.0, 0.0, 1.0, &[([31, 34, 45, 252], 0.0), ([15, 17, 23, 252], 1.0)]);
        let panel = dz.r(x, y, w, h);
        gfx::textured(p, panel, dz.v(36.0), tex, gfx::full_uv(), Color32::WHITE);
        p.add(egui::epaint::RectShape::stroke(panel, gfx::cr(dz.v(36.0)), egui::Stroke::new(dz.v(1.0).max(0.6), dim(0.10)), egui::StrokeKind::Inside));
        let cx = x + 36.0;
        let cw = w - 72.0;
        let mut cy = y + 30.0;
        // the search box
        gfx::boxd(p, dz, cx, cy, cw, 64.0, 20.0, dim(0.08), None);
        gfx::icon(p, dz, cx + 22.0 + 13.0, cy + 32.0, '\u{E721}', 26.0, dim(0.6));
        let tx = cx + 22.0 + 26.0 + 16.0;
        let t = T::new(30.0);
        let (shown, col) = if self.search.text.is_empty() { ("Search your games".to_string(), dim(0.35)) } else { (self.search.text.clone(), Color32::WHITE) };
        let tw = gfx::text_vc(p, dz, tx, cy + 32.0, &shown, &t.clone().c(col), HAlign::Left).x;
        gfx::text_vc(p, dz, tx + tw, cy + 32.0, "|", &t.c(dim(0.5)), HAlign::Left);
        cy += 64.0 + 22.0;
        // the keys
        let colw = cw / 10.0;
        let (_, cur_start, _) = Self::key_label(self.search.row, self.search.col);
        for r in 0..=KEY_ROWS.len() {
            let mut c = 0;
            while c < 10 {
                let (label, start, span) = Self::key_label(r, c);
                let on = r == self.search.row && start == cur_start;
                let kx = cx + colw * start as f32 + 5.0;
                let ky = cy + 74.0 * r as f32 + 5.0;
                let kw = colw * span as f32 - 10.0;
                let kr = gfx::boxd(p, dz, kx, ky, kw, 64.0, 16.0, if on { Color32::WHITE } else { dim(0.07) }, None);
                let size = if label.chars().count() == 1 { 26.0 } else { 21.0 };
                gfx::text_vc(p, dz, kx + kw / 2.0, ky + 32.0, &label, &T::new(size).w(W::Medium).c(if on { gfx::DARK_TEXT } else { Color32::WHITE }), HAlign::Center);
                if live {
                    self.hits.push((kr, Hit::Key(r, start)));
                }
                c += span;
            }
        }
        cy += 74.0 * 5.0 + 18.0;
        let lx = self.legend(p, dz, cx + 4.0, cy, &[("\u{2715}", "Type"), ("\u{25CB}", "Delete"), ("\u{25B3}", "Space"), ("\u{2261}", "Done")]);
        gfx::text_vc(p, dz, lx, cy + 15.0, "or just type on your keyboard", &T::new(18.0).c(dim(0.4)), HAlign::Left);
    }

    // ================================================================ main menu (version 2 layout)

    pub fn open_main_menu(&mut self, at: usize) {
        let mut items = vec![
            MenuEntry::new("Search", Some("Find a game by name. On the home screen you can also just start typing.".into()), |a| a.open_search(None)).i('\u{E721}'),
            MenuEntry::new("Sort & filter", Some(format!("Showing: {}", filter_label(self.lib.filter()))), |a| a.open_filters(-1)).i('\u{E71C}'),
            MenuEntry::new("Storage", Some("See what's using space and free some up".into()), |a| a.open_storage(0)).i('\u{EDA2}'),
            MenuEntry::new("Library", Some("Scan for games, add a game, game folders, hidden games".into()), |a| a.open_library(0)).i('\u{E8F1}'),
            MenuEntry::new("Settings", Some("Performance, controller, trailers, sounds, shortcuts and more".into()), |a| a.open_settings(0)).i('\u{E713}'),
        ];
        if sys::ds4::installed() {
            items.push(
                MenuEntry::new("DS4Windows", Some("Open the controller app".into()), |a| {
                    a.close_overlay();
                    sys::ds4::open_app();
                })
                .i('\u{E7FC}'),
            );
        }
        let fs = self.full_screen;
        items.push(
            MenuEntry::new(if fs { "Window" } else { "Full screen" }, Some(if fs { "Show GameShelf in a window (F11)" } else { "Fill the screen (F11)" }.into()), move |a| {
                a.close_overlay();
                a.apply_full_screen(!fs);
            })
            .i(if fs { '\u{E73F}' } else { '\u{E740}' }),
        );
        if self.lib.run_in_background {
            items.push(MenuEntry::new("Close", Some(format!("GameShelf keeps waiting in the background{}", self.shortcut_hint())), |a| a.request_close()).i('\u{E711}'));
            items.push(
                MenuEntry::new("Quit", Some("Close GameShelf and stop the background helper".into()), |a| {
                    sys::agent::stop();
                    a.request_close();
                })
                .i('\u{E7E8}'),
            );
        } else {
            items.push(MenuEntry::new("Exit", Some("Close GameShelf".into()), |a| a.request_close()).i('\u{E7E8}'));
        }
        self.show_dock(items, at);
    }

    pub fn open_library(&mut self, at: i64) {
        let hidden = self.lib.games.iter().filter(|g| g.hidden).count();
        let sh = self.show_hidden;
        let items = vec![
            MenuEntry::new("Scan for games", Some("Look for new games in Steam, Epic, Riot and your game folders".into()), |a| {
                a.close_overlay();
                a.scan();
            })
            .i('\u{E72C}'),
            MenuEntry::new("Add a game", Some("Pick any game's .exe file to add it".into()), |a| {
                a.close_overlay();
                a.add_manual();
            })
            .i('\u{E710}'),
            MenuEntry::new(
                "Game folders",
                Some(if self.lib.scan_folders.is_empty() { "No folders yet".into() } else { self.lib.scan_folders.join(",  ") }),
                |a| a.open_folders(0),
            )
            .i('\u{E8B7}'),
            MenuEntry::new(
                if sh { "Hide hidden games" } else { "Show hidden games" },
                Some(if sh {
                    "Hidden games are showing".into()
                } else if hidden == 0 {
                    "No hidden games".into()
                } else {
                    format!("{hidden} hidden")
                }),
                |a| {
                    a.show_hidden = !a.show_hidden;
                    let keep = a.cur_id();
                    a.rebuild_tiles(keep.as_deref());
                    a.open_library(3);
                },
            )
            .i(if sh { '\u{ED1A}' } else { '\u{E7B3}' }),
        ];
        let sub = format!("{} games  \u{00B7}  new games {}", self.lib.games.len(), if self.lib.auto_detect { "show up by themselves" } else { "appear when you scan" });
        self.show_menu("Library", Some(sub), items, at, Some(Rc::new(|a: &mut App| a.open_main_menu(3))), None, Some('\u{E8F1}'));
    }

    // ================================================================ storage

    fn drive_cards(&self) -> Vec<DriveCard> {
        let mut v = Vec::new();
        for (root, total, free) in sys::shell::fixed_drives_space() {
            let games: i64 = self
                .lib
                .games
                .iter()
                .filter(|g| !gs_core::empty(&g.install_dir) && super::actions::starts_with_ci(gs_core::s(&g.install_dir), &root))
                .map(|g| g.size_bytes)
                .sum();
            if games == 0 && !root.to_uppercase().starts_with('C') {
                continue;
            }
            v.push(DriveCard { root, total, free, games: games.max(0) as u64 });
        }
        v
    }

    /// Draws the drive cards (two per row); returns their height.
    pub fn paint_drive_cards(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, cards: &[DriveCard]) -> f32 {
        let ctx = self.ctx.clone();
        let card_w = 330.0;
        let card_h = 16.0 + 28.0 + 12.0 + 10.0 + 10.0 + 21.0 + 18.0;
        let mut cx = x;
        let mut cy = y;
        let mut bottom = y;
        for d in cards {
            if cx + card_w > x + w + 0.5 && cx > x {
                cx = x;
                cy += card_h;
            }
            gfx::boxd(p, dz, cx, cy, card_w, card_h, 20.0, dim(0.06), None);
            let total = d.total.max(1) as f64;
            let name = format!("{}  {}", d.root.trim_end_matches('\\'), gs_core::fmt::size(d.total as i64));
            let nt = T::new(21.0).w(W::Semi);
            let nh = gfx::measure(p, dz, &name, &nt).y;
            gfx::text(p, dz, cx + 20.0, cy + 16.0, &name, &nt, HAlign::Left);
            let low = (d.free as f64) / total < 0.1;
            let ft = T::new(18.0).c(if low { Color32::from_rgb(255, 130, 120) } else { dim(0.6) });
            let free_s = format!("{} free", gs_core::fmt::size(d.free as i64));
            let fh = gfx::measure(p, dz, &free_s, &ft).y;
            gfx::text(p, dz, cx + card_w - 20.0, cy + 16.0 + nh - fh, &free_s, &ft, HAlign::Right);
            let by = cy + 16.0 + nh + 12.0;
            let bw = card_w - 40.0;
            let bar = dz.r(cx + 20.0, by, bw, 10.0);
            gfx::round_rect(p, bar, dz.v(5.0), dim(0.1));
            let used = total - d.free as f64;
            let gpart = (d.games as f64 / total).max(0.0001);
            let opart = ((used - d.games as f64) / total).max(0.0001);
            let fpart = (d.free as f64 / total).max(0.0001);
            let sum = gpart + opart + fpart;
            let gw = (bw as f64 * gpart / sum) as f32;
            let ow = (bw as f64 * opart / sum) as f32;
            let bp = p.with_clip_rect(bar);
            let a = gfx::ACCENT;
            let b = gfx::ACCENT2;
            let tex = self.grads.angle(&ctx, [a[0], a[1], a[2], 255], [b[0], b[1], b[2], 255], 0.0);
            let gr = dz.r(cx + 20.0, by, gw, 10.0);
            bp.add(egui::epaint::RectShape::filled(gr, egui::CornerRadius { nw: dz.v(5.0) as u8, sw: dz.v(5.0) as u8, ne: 0, se: 0 }, Color32::WHITE).with_texture(tex, gfx::full_uv()));
            bp.rect_filled(dz.r(cx + 20.0 + gw, by, ow, 10.0), 0.0, dim(0.35));
            let label = format!("Games {}  \u{00B7}  other {}", gs_core::fmt::size(d.games as i64), gs_core::fmt::size((used - d.games as f64).max(0.0) as i64));
            gfx::text(p, dz, cx + 20.0, by + 20.0, &label, &T::new(16.0).c(dim(0.5)), HAlign::Left);
            bottom = cy + card_h;
            cx += card_w + 14.0;
        }
        bottom - y
    }

    pub fn open_storage(&mut self, at: i64) {
        let mut items: Vec<MenuEntry> = Vec::new();
        let backups = sys::backups::all();
        let bsum: i64 = backups.iter().map(|b| b.zip_bytes).sum();
        items.push(
            MenuEntry::new(
                "Save backups",
                Some(if backups.is_empty() { "None yet. Saves are backed up when you uninstall a game.".into() } else { format!("{} backups  \u{00B7}  {}", backups.len(), gs_core::fmt::size(bsum)) }),
                |a| a.open_backups(0),
            )
            .i('\u{E78C}')
            .v(backups.len().to_string()),
        );
        let trailer_bytes = sys::trailers::cache_bytes();
        if trailer_bytes > 0 {
            items.push(
                MenuEntry::new("Trailer previews", Some("Kept so they play instantly  \u{00B7}  select to clear".into()), |a| {
                    a.stop_trailer();
                    sys::trailers::clear();
                    a.toast("Trailer previews cleared");
                    a.open_storage(1);
                })
                .i('\u{E714}')
                .v(gs_core::fmt::size(trailer_bytes as i64)),
            );
        }
        let mut games: Vec<GameEntry> = self.lib.games.iter().filter(|g| g.size_bytes > 0).cloned().collect();
        games.sort_by_key(|g| std::cmp::Reverse(g.size_bytes));
        for g in &games {
            let stale = g.last_played.is_none_or(|lp| (gs_core::utc_now() - lp).num_milliseconds() as f64 / 86_400_000.0 > 30.0);
            let drive = if gs_core::empty(&g.install_dir) { String::new() } else { format!("  \u{00B7}  {}", sys::shell::path_root(gs_core::s(&g.install_dir)).trim_end_matches('\\').to_uppercase()) };
            let big = stale && g.size_bytes > 10 * 1_073_741_824;
            let id = g.id().to_string();
            items.push(
                MenuEntry::new(g.name(), Some(format!("{}{drive}{}", played_ago(g.last_played), if big { "  \u{00B7}  could free up space" } else { "" })), move |a| a.start_uninstall(&id))
                    .i(if stale { '\u{E7BA}' } else { '\u{E7FC}' })
                    .v(gs_core::fmt::size(g.size_bytes)),
            );
        }
        let total: i64 = games.iter().map(|g| g.size_bytes).sum();
        let drives = self.drive_cards();
        self.show_menu_x(
            "Storage",
            Some(format!("Your games use {}. Select a game to uninstall it.", gs_core::fmt::size(total))),
            items,
            at,
            Some(Rc::new(|a: &mut App| a.open_main_menu(2))),
            None,
            Some('\u{EDA2}'),
            Some(drives),
        );
    }

    pub fn open_backups(&mut self, at: i64) {
        let mut items: Vec<MenuEntry> = Vec::new();
        for b in sys::backups::all() {
            let n = b.folders.len();
            let detail = format!("{}  \u{00B7}  {n}{}", b.created_local().format("%B %-d, %Y  %-I:%M %p"), if n == 1 { " folder" } else { " folders" });
            let size = gs_core::fmt::size(b.zip_bytes);
            let name = b.game().to_string();
            items.push(MenuEntry::new(name, Some(detail), move |a| a.open_backup(b.clone())).i('\u{E78C}').v(size));
        }
        if items.is_empty() {
            items.push(MenuEntry::new("No backups yet", Some("Saves are backed up when you uninstall a game".into()), |a| a.open_storage(0)).i('\u{E946}'));
        }
        self.show_menu("Save backups", Some(format!("Kept in {}", sys::backups::dir())), items, at, Some(Rc::new(|a: &mut App| a.open_storage(0))), None, Some('\u{E78C}'));
    }

    fn open_backup(&mut self, b: sys::backups::SaveBackupInfo) {
        let (b1, b2, b3) = (b.clone(), b.clone(), b.clone());
        let items = vec![
            MenuEntry::new("Restore these saves", Some("Puts them back where they were. What's there now is backed up first.".into()), move |a| a.restore_backup(b1.clone())).i('\u{E777}'),
            MenuEntry::new("Show the file", Some(b.zip_path.clone()), move |a| {
                a.close_overlay();
                sys::shell::select_in_explorer(&b2.zip_path);
            })
            .i('\u{E838}'),
            MenuEntry::new("Delete this backup", Some(format!("Frees {}. This can't be undone.", gs_core::fmt::size(b.zip_bytes))), move |a| {
                let (k1, k2, k3) = (b3.clone(), b3.clone(), b3.clone());
                a.show_menu(
                    "Delete this backup?",
                    Some(format!("{}  \u{00B7}  {}. This can't be undone.", b3.game(), b3.created_local().format("%B %-d"))),
                    vec![
                        MenuEntry::new("Keep it", None, move |a| a.open_backup(k1.clone())).i('\u{E72B}'),
                        MenuEntry::new("Delete backup", None, move |a| {
                            sys::backups::delete(&k2);
                            a.toast("Backup deleted");
                            a.open_backups(0);
                        })
                        .i('\u{E74D}'),
                    ],
                    0,
                    Some(Rc::new(move |a: &mut App| a.open_backup(k3.clone()))),
                    None,
                    Some('\u{E74D}'),
                );
            })
            .i('\u{E74D}'),
        ];
        let places: Vec<String> = b.folders.iter().map(|f| super::uninstall::place(f)).collect();
        self.show_menu(
            b.game(),
            Some(format!("Backed up {}  \u{00B7}  {}", b.created_local().format("%B %-d, %Y  %-I:%M %p"), places.join(",  "))),
            items,
            0,
            Some(Rc::new(|a: &mut App| a.open_backups(0))),
            None,
            Some('\u{E78C}'),
        );
    }

    pub fn restore_backup(&mut self, b: sys::backups::SaveBackupInfo) {
        self.close_overlay();
        let name = b.game().to_string();
        self.toast(format!("Restoring saves for {name}\u{2026}"));
        self.spawn(
            move || sys::backups::restore(&b),
            move |a, r| match r {
                Ok(n) => a.toast(format!("Saves restored for {name}  \u{00B7}  {n} files")),
                Err(e) => {
                    gs_core::log::err("restore saves", &e);
                    a.toast(format!("Couldn't restore the saves: {e}"));
                }
            },
        );
    }

    // ================================================================ versions

    pub fn open_versions(&mut self, back: i64) {
        let mut saved = sys::shell::saved_versions();
        if !saved.contains(&CURRENT_VERSION) {
            saved.insert(0, CURRENT_VERSION);
        }
        let mut items: Vec<MenuEntry> = Vec::new();
        for v in saved {
            let cur = v == CURRENT_VERSION;
            items.push(
                MenuEntry::new(format!("Version {v}{}", if cur { "  (this one)" } else { "" }), Some(if cur { "You're using this version".into() } else { version_blurb(v) }), move |a| {
                    if cur {
                        a.sfx(Snd::Bump);
                        return;
                    }
                    a.confirm_switch_version(v, back);
                })
                .i(if cur { '\u{E73E}' } else { '\u{E777}' }),
            );
        }
        self.show_menu(
            "Versions",
            Some("Switch to another version of GameShelf any time. Your games, play time and save backups stay.".into()),
            items,
            0,
            Some(Rc::new(move |a: &mut App| a.open_settings(back))),
            None,
            Some('\u{E946}'),
        );
    }

    fn confirm_switch_version(&mut self, v: i32, back: i64) {
        let Some(script) = sys::shell::switch_script() else {
            self.toast("The version switcher isn't installed");
            return;
        };
        let sub = if v < CURRENT_VERSION {
            format!("GameShelf closes and reopens as version {v}. The graphics card and power settings version {CURRENT_VERSION} made are put back. Your library, play time and save backups stay.")
        } else {
            format!("GameShelf closes and reopens as version {v}.")
        };
        self.show_menu(
            &format!("Go to version {v}?"),
            Some(sub),
            vec![
                MenuEntry::new(format!("Stay on version {CURRENT_VERSION}"), None, move |a| a.open_versions(back)).i('\u{E72B}'),
                MenuEntry::new(format!("Switch to version {v}"), None, move |a| match sys::shell::run_switch_script(&script, v) {
                    Ok(()) => {
                        a.save();
                        // the switcher closes the background helper itself and starts it again on the chosen version
                        a.request_close();
                    }
                    Err(e) => {
                        gs_core::log::err("switch version", &e);
                        a.toast(format!("Couldn't switch: {e}"));
                    }
                })
                .i('\u{E777}'),
            ],
            0,
            Some(Rc::new(move |a: &mut App| a.open_versions(back))),
            None,
            Some('\u{E946}'),
        );
    }

}

fn version_blurb(v: i32) -> String {
    match v {
        1 => "Before graphics card boost, trailers, search, storage, save backups and light bar".into(),
        2 => "The version before this rebuild (same features, built with .NET)".into(),
        _ => format!("Switch to version {v}"),
    }
}

