//! The GameShelf window: a console-style home screen driven by controller, keyboard or mouse.
//!
//! This is a port of version 2's MainWindow (MainWindow*.cs). Everything is drawn each frame from the
//! state below on a 1920x1080 design canvas; frames are only drawn while something moves, so an idle
//! GameShelf uses no CPU or GPU.

pub mod anim;
pub mod gfx;
pub mod images;

mod actions;
mod details;
mod guide;
mod home;
mod input;
mod menus;
mod pad;
mod uninstall;
mod v2;
mod video;

use anim::{Ease, Tween};
use egui::{Pos2, Rect};
use gs_core::{GameEntry, LibraryData};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::sys::{self, Snd};

pub const ROW_X: f32 = 110.0;
pub const ROW_Y: f32 = 150.0;
pub const TILE_W: f32 = 196.0;
pub const TILE_H: f32 = 294.0;
pub const SEL_W: f32 = 252.0;
pub const SEL_H: f32 = 378.0;
pub const GAP: f32 = 26.0;
pub const DEFAULT_TINT: [u8; 4] = [46, 64, 128, 150];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiState {
    Main,
    Menu,
    Busy,
    Input,
    Capture,
    Guide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Left,
    Right,
    Up,
    Down,
    Accept,
    Back,
    Mode,
    Options,
    Menu,
    PageLeft,
    PageRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OvAnim {
    Zoom,
    Right,
    Up,
}

pub type Act = Rc<dyn Fn(&mut App)>;

/// A row in a side menu or a tile in the dock (version 2's MenuEntry).
#[derive(Clone)]
pub struct MenuEntry {
    pub label: String,
    pub detail: Option<String>,
    pub icon: Option<char>,
    pub value: Option<String>,
    /// -1 = not a switch, 0 = off, 1 = on
    pub toggle: i8,
    pub act: Option<Act>,
}

impl MenuEntry {
    pub fn new(label: impl Into<String>, detail: Option<String>, act: impl Fn(&mut App) + 'static) -> MenuEntry {
        let step = std::any::type_name_of_val(&act);
        let act = move |a: &mut App| {
            crate::hang::at(step);
            act(a)
        };
        MenuEntry { label: label.into(), detail: detail.filter(|d| !d.is_empty()), icon: None, value: None, toggle: -1, act: Some(Rc::new(act)) }
    }
    pub fn i(mut self, icon: char) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn v(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }
    pub fn vo(mut self, value: Option<String>) -> Self {
        self.value = value;
        self
    }
    pub fn t(mut self, on: bool) -> Self {
        self.toggle = if on { 1 } else { 0 };
        self
    }
}

/// Something clickable drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// covers everything under an overlay
    Block,
    Tile(usize),
    Play,
    SegXbox,
    SegPs4,
    More,
    MenuButton,
    CtrlChip,
    EmptyScan,
    EmptyFolder,
    MenuRow(usize),
    DockTile(usize),
    Key(usize, usize),
    CaptureCancel,
    BusyStop,
    InputBox,
    DetailsShot(usize),
    DetailsFiles,
    GuideNext,
    GuideBack,
}

pub struct Toast {
    pub text: String,
    pub op: Tween,
    pub y: Tween,
    pub hide_at: Option<Instant>,
}

pub struct TileAnim {
    pub x: Tween,
    pub scale: Tween,
    pub op: Tween,
    pub bounce: anim::Bounce,
    /// intro slide offset and fade
    pub intro_x: Tween,
    pub intro_op: Tween,
}

pub struct HeroLayer {
    pub path: Option<String>,
    pub blurred: bool,
    pub op: Tween,
}

/// The overlay on top of the home screen.
pub struct Ov {
    pub body: menus::OvBody,
    pub anim: OvAnim,
    pub op: Tween,
    pub shift: Tween,
    pub zoom: Tween,
}

type Done = Box<dyn FnOnce(&mut App) + Send>;

pub struct App {
    pub ctx: egui::Context,
    pub lib: LibraryData,
    pub visible: Vec<String>,
    pub sel: usize,
    pub show_hidden: bool,
    pub full_screen: bool,
    pub running: bool,
    pub running_game: Option<String>,
    pub scanning: bool,
    pub uninstalling: bool,
    pub uninstall_minimized: bool,
    pub uninstall_last_stage: Option<String>,
    pub sizes_changed: bool,
    pub art_busy: bool,
    pub cancel_wait: Arc<AtomicBool>,
    pub state: UiState,
    pub snapshot: Option<String>,
    pub snap_menu: Option<String>,
    pub returned_id: Option<String>,

    // home screen animation
    pub tiles: std::collections::HashMap<String, TileAnim>,
    pub rapid_move: bool,
    pub last_move_at: Instant,
    pub focus_scale: Tween,
    pub focus_op: Tween,
    pub info_op: Tween,
    pub info_y: Tween,
    pub design_op: Tween,
    pub design_scale: Tween,
    pub hero: [HeroLayer; 2],
    pub hero_front: usize,
    pub hero_token: u64,
    pub hero_due: Option<Instant>,
    pub tint: anim::ColorTween,
    pub toast: Toast,
    pub overlay: Option<Ov>,
    pub closing: Option<Ov>,
    pub ov_bg: Tween,

    pub details: details::DetailsState,
    pub search: v2::SearchState,
    pub status: v2::StatusState,
    pub trailer: v2::TrailerState,
    pub auto: v2::AutoDetect,
    pub capture: Option<menus::CaptureState>,

    pub pad: pad::Pad,
    pub cursor_hidden: bool,
    pub last_mouse: Pos2,
    pub hits: Vec<(Rect, Hit)>,
    pub hover: Option<Hit>,
    pub images: images::Images,
    pub grads: gfx::Gradients,
    pub focused: bool,
    pub minimized: bool,
    pub clock_next: Instant,
    pub status_next: Instant,
    pub timers: Vec<(Instant, Act)>,
    pub close_requested: bool,
    pub closed: bool,
    pub frames: u64,
    pub started: Instant,
    pub snapshot_due: Option<Instant>,
    pub snapshot_taken: bool,

    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
}

impl App {
    pub fn new(ctx: &egui::Context, waker: crate::shell::Waker, snapshot: Option<String>, snap_menu: Option<String>, returned_id: Option<String>) -> App {
        let ctx = ctx.clone();
        gfx::install_fonts(&ctx);
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
        });
        let mut lib = gs_core::store::load();
        if !lib.folders_initialized {
            lib.scan_folders.extend(sys::scanner::default_folders());
            lib.folders_initialized = true;
        }
        let (done_tx, done_rx) = channel();
        let now = Instant::now();
        anim::set_frame_time(now);
        let mut app = App {
            images: images::Images::new(&ctx),
            ctx: ctx.clone(),
            lib,
            visible: Vec::new(),
            sel: 0,
            show_hidden: false,
            full_screen: true,
            running: false,
            running_game: None,
            scanning: false,
            uninstalling: false,
            uninstall_minimized: false,
            uninstall_last_stage: None,
            sizes_changed: false,
            art_busy: false,
            cancel_wait: Arc::new(AtomicBool::new(false)),
            state: UiState::Main,
            snapshot: snapshot.clone(),
            snap_menu,
            returned_id: returned_id.clone(),
            tiles: Default::default(),
            rapid_move: false,
            last_move_at: now - Duration::from_secs(10),
            focus_scale: Tween::new(1.0),
            focus_op: Tween::new(1.0),
            info_op: Tween::new(1.0),
            info_y: Tween::new(0.0),
            design_op: Tween::new(1.0),
            design_scale: Tween::new(1.0),
            hero: [HeroLayer { path: None, blurred: false, op: Tween::new(0.0) }, HeroLayer { path: None, blurred: false, op: Tween::new(0.0) }],
            hero_front: 0,
            hero_token: 0,
            hero_due: None,
            tint: anim::ColorTween::new([DEFAULT_TINT[0], DEFAULT_TINT[1], DEFAULT_TINT[2], DEFAULT_TINT[3]]),
            toast: Toast { text: String::new(), op: Tween::new(0.0), y: Tween::new(0.0), hide_at: None },
            overlay: None,
            closing: None,
            ov_bg: Tween::new(0.0),
            details: details::DetailsState::new(),
            search: v2::SearchState::default(),
            status: v2::StatusState::new(),
            trailer: v2::TrailerState { waker: Some(waker), ..Default::default() },
            auto: v2::AutoDetect::default(),
            capture: None,
            pad: pad::Pad::start(&ctx),
            cursor_hidden: false,
            last_mouse: Pos2::ZERO,
            hits: Vec::new(),
            hover: None,
            grads: gfx::Gradients::default(),
            focused: true,
            minimized: false,
            clock_next: now,
            status_next: now,
            timers: Vec::new(),
            close_requested: false,
            closed: false,
            frames: 0,
            started: now,
            snapshot_due: None,
            snapshot_taken: false,
            done_tx,
            done_rx,
        };
        app.loaded();
        app
    }

    // ------------------------------------------------------------------------------------------ helpers

    pub fn cur_id(&self) -> Option<String> {
        self.visible.get(self.sel).cloned()
    }

    pub fn cur(&self) -> Option<&GameEntry> {
        self.visible.get(self.sel).and_then(|id| self.lib.game(id))
    }

    pub fn is_cur(&self, id: &str) -> bool {
        self.visible.get(self.sel).is_some_and(|c| c == id)
    }

    pub fn save(&self) {
        gs_core::store::save(&self.lib);
    }

    pub fn snapshotting(&self) -> bool {
        self.snapshot.is_some()
    }

    /// Runs `work` on a background thread, then `done` with its result on the UI thread.
    pub fn spawn<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        self.spawn_or(work, done, |_, _| {});
    }

    /// Like `spawn`, but if `work` fails (panics) `failed` runs on the UI thread instead of `done`, with the
    /// error text, so whatever the UI was waiting on (a busy screen, a flag) is put right, as in version 2.
    pub fn spawn_or<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut App, T) + Send + 'static,
        failed: impl FnOnce(&mut App, String) + Send + 'static,
    ) {
        let step = std::any::type_name_of_val(&done);
        let tx = self.done_tx.clone();
        let ctx = self.ctx.clone();
        let _ = std::thread::Builder::new().name("work".into()).spawn(move || {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                Ok(r) => {
                    let _ = tx.send(Box::new(move |app: &mut App| {
                        crate::hang::at(step);
                        done(app, r)
                    }));
                }
                Err(e) => {
                    let msg = panic_text(&e);
                    gs_core::log::error(&format!("background work failed: {msg}"));
                    let _ = tx.send(Box::new(move |app: &mut App| failed(app, msg)));
                }
            }
            ctx.request_repaint();
        });
    }

    /// Runs `work` on a background thread and ignores the result.
    pub fn run_bg(&self, work: impl FnOnce() + Send + 'static) {
        self.run_bg_or(work, |_, _| {});
    }

    /// Like `run_bg`, but runs `failed` on the UI thread if `work` fails (panics).
    pub fn run_bg_or(&self, work: impl FnOnce() + Send + 'static, failed: impl FnOnce(&mut App, String) + Send + 'static) {
        self.spawn_or(work, |_, ()| {}, failed);
    }

    /// A sender background threads can use to change the UI as they go.
    pub fn ui_sender(&self) -> UiSender {
        UiSender { tx: self.done_tx.clone(), ctx: self.ctx.clone() }
    }

    /// Runs `act` once after `ms` milliseconds (a one-shot DispatcherTimer).
    pub fn after(&mut self, ms: u64, act: impl Fn(&mut App) + 'static) {
        let step = std::any::type_name_of_val(&act);
        self.timers.push((
            Instant::now() + Duration::from_millis(ms),
            Rc::new(move |a: &mut App| {
                crate::hang::at(step);
                act(a)
            }),
        ));
    }

    pub fn sfx(&self, s: Snd) {
        self.sfx_at(s, 0.0, 1.0);
    }

    pub fn sfx_at(&self, s: Snd, pan: f32, gain: f32) {
        if self.snapshotting() {
            return;
        }
        sys::sfx::play(s, pan, gain);
    }

    // ------------------------------------------------------------------------------------------ toast

    pub fn toast(&mut self, msg: impl Into<String>) {
        let was_shown = self.toast.op.get() > 0.5;
        self.toast.text = msg.into();
        self.toast.op.to(1.0, 200, Ease::Linear);
        if !was_shown {
            self.toast.y.from_to(40.0, 0.0, 480, 0, Ease::Smooth);
            if !self.snapshotting() {
                sys::sfx::play(Snd::Toast, 0.0, 1.0);
            }
        }
        self.toast.hide_at = Some(Instant::now() + Duration::from_millis(3400));
    }

    // ------------------------------------------------------------------------------------------ overlays

    pub fn show_overlay(&mut self, body: menus::OvBody, a: OvAnim) {
        let was_open = self.overlay.is_some();
        self.stop_trailer();
        self.closing = None;
        self.ov_bg.to(1.0, 260, Ease::Linear);
        if !was_open && !self.snapshotting() && self.state != UiState::Busy {
            sys::sfx::play(Snd::Open, 0.0, 1.0);
        }
        sys::sfx::duck(true);
        self.design_scale.to(0.965, 520, Ease::Smooth);
        let mut ov = Ov { body, anim: a, op: Tween::new(0.0), shift: Tween::new(0.0), zoom: Tween::new(1.0) };
        match a {
            OvAnim::Zoom => ov.zoom.from_to(0.94, 1.0, 420, 0, Ease::Smooth),
            OvAnim::Right => ov.shift.from_to(140.0, 0.0, 520, 0, Ease::Smooth),
            OvAnim::Up => ov.shift.from_to(120.0, 0.0, 520, 0, Ease::Smooth),
        }
        ov.op.from_to(0.0, 1.0, 260, 0, Ease::Linear);
        self.overlay = Some(ov);
    }

    /// Replaces what's in the overlay without animating it in again (a menu redrawing itself).
    pub fn swap_overlay(&mut self, body: menus::OvBody) {
        match &mut self.overlay {
            Some(ov) => ov.body = body,
            None => self.show_overlay(body, OvAnim::Zoom),
        }
    }

    pub fn close_overlay(&mut self) {
        self.state = UiState::Main;
        self.search.searching = false;
        self.after(0, |a| a.schedule_trailer());
        self.capture = None;
        sys::sfx::duck(false);
        self.design_scale.to(1.0, 460, Ease::Smooth);
        if let Some(mut ov) = self.overlay.take() {
            let side = matches!(ov.body, menus::OvBody::Menu(_));
            if ov.anim != OvAnim::Zoom {
                ov.shift.to(if side { 90.0 } else { 70.0 }, 240, Ease::Smooth);
            }
            ov.op.to(0.0, 200, Ease::Linear);
            self.closing = Some(ov);
        }
        self.ov_bg.to(0.0, 230, Ease::Linear);
    }

    // ------------------------------------------------------------------------------------------ start-up

    fn loaded(&mut self) {
        let keep = self.returned_id.clone();
        self.rebuild_tiles(keep.as_deref());
        self.preload_facts();
        self.start_v2();
        if self.snapshot.is_none() {
            sys::sfx::set_volume(self.lib.sound_volume.clamp(0, 100) as f32 / 100.0);
            sys::sfx::start(!self.lib.sounds_off, !self.lib.music_off, true);
            self.intro();
            self.guide_first_time();
        }
        if let Some(rid) = self.returned_id.clone() {
            if let Some(g) = self.lib.game(&rid) {
                let msg = if g.is_ps4() { "Welcome back  \u{00B7}  controller is back in Xbox mode" } else { "Welcome back" };
                self.toast(msg);
            }
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.snapshot.is_some() {
            let m = self.snap_menu.clone().unwrap_or_default();
            match m.as_str() {
                "options" => self.open_options(0),
                "settings" => self.open_settings(0),
                "capture" => self.start_pad_capture(),
                "main" => self.open_main_menu(0),
                "guide" => self.show_guide(),
                "guide-2" | "guide-3" | "guide-4" => {
                    self.show_guide();
                    for _ in 1..m[6..].parse::<usize>().unwrap_or(1) {
                        self.guide_turn(1);
                    }
                }
                "main-bg" => {
                    self.lib.run_in_background = true;
                    self.open_main_menu(9);
                }
                "details" => self.show_details(true),
                "uninstall" => {
                    if let Some(id) = self.cur_id() {
                        self.start_uninstall(&id);
                    }
                }
                "storage" => self.open_storage(0),
                "search" => self.open_search(Some("el")),
                "filters" => self.open_filters(-1),
                "library" => self.open_library(0),
                "settings2" => self.open_settings(12),
                "trailer" => self.after(1000, |a| a.start_trailer()),
                "uninstall-confirm" => {
                    if let Some(id) = self.cur_id() {
                        self.snapshot_confirm_uninstall(&id);
                    }
                }
                _ => {}
            }
            // a trailer needs time to download and start (version 2 waits 30 s for it too)
            let wait = if m == "trailer" { 30 } else { 3 };
            self.snapshot_due = Some(Instant::now() + Duration::from_secs(wait));
            return;
        }
        let ps4_games: Vec<GameEntry> = self.lib.games.iter().filter(|g| g.is_ps4()).cloned().collect();
        let settings = self.lib.clone();
        self.run_bg(move || {
            sys::startup::apply(&settings); // keeps the startup entry pointing at this copy
            if settings.run_in_background {
                sys::agent::launch_current(); // an older helper (from before an update) is swapped for this version
            }
            if !sys::ds4::installed() {
                return;
            }
            sys::ds4::ensure_profile();
            sys::ds4::ensure_running();
            let st = sys::ds4::read_status();
            let ps4_running = ps4_games.iter().any(|g| sys::runner::any_running(&sys::runner::watch_names(g)));
            if !ps4_running && st.profile.as_deref().is_some_and(|p| p != "Default") {
                sys::ds4::set_mode(false);
            }
        });
        if self.lib.games.is_empty() {
            self.scan();
        } else {
            self.fetch_artwork();
        }
        self.measure_sizes();
    }

    /// Tiles glide in from the right and the info fades up, once, when GameShelf opens.
    fn intro(&mut self) {
        let sel = self.sel;
        for (i, id) in self.visible.clone().iter().enumerate() {
            if i < sel || i > sel + 8 {
                continue;
            }
            if let Some(t) = self.tiles.get_mut(id) {
                let delay = 80 + (i - sel) as u64 * 45;
                t.intro_x.from_to(260.0, 0.0, 900, delay, Ease::Smooth);
                t.intro_op.from_to(0.0, 1.0, 500, delay, Ease::Linear);
            }
        }
        self.focus_op.from_to(0.0, 1.0, 500, 250, Ease::Linear);
        self.info_op.from_to(0.0, 1.0, 500, 200, Ease::Linear);
        self.info_y.from_to(30.0, 0.0, 800, 200, Ease::Smooth);
        self.design_op.from_to(0.0, 1.0, 400, 0, Ease::Linear);
    }

    // ------------------------------------------------------------------------------------------ the frame

    /// Everything that isn't drawing: runs every pass, and also while the window is minimized (the window loop
    /// then calls only `logic`), so finished background work, timers and the controller keep going like in version 2.
    fn tick(&mut self) {
        let ctx = self.ctx.clone();
        let now = Instant::now();
        anim::set_frame_time(now);

        // window state
        crate::hang::at("tick: window state");
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false)));
        if focused != self.focused || minimized != self.minimized {
            let was_focused = self.focused;
            self.focused = focused;
            self.minimized = minimized;
            sys::sfx::set_active(focused && !minimized);
            self.pad.set_active(focused && !minimized);
            if focused && !was_focused {
                self.activated();
            } else if !focused && was_focused {
                self.deactivated();
            }
        }

        // finished background work
        crate::hang::at("tick: background results");
        while let Ok(f) = self.done_rx.try_recv() {
            f(self);
        }
        crate::hang::at("tick: pictures");
        self.images.poll();

        crate::hang::at("tick: timers");
        // timers
        if now >= self.clock_next {
            self.clock_next = now + Duration::from_secs(10);
        }
        if now >= self.status_next {
            self.status_next = now + Duration::from_secs(3);
            self.refresh_status();
        }
        if self.hero_due.is_some_and(|t| now >= t) {
            self.hero_due = None;
            self.update_hero();
        }
        if self.toast.hide_at.is_some_and(|t| now >= t) {
            self.toast.hide_at = None;
            self.toast.op.to(0.0, 300, Ease::Linear);
        }
        let due: Vec<Act> = {
            let mut d = Vec::new();
            self.timers.retain(|(t, a)| {
                if now >= *t {
                    d.push(a.clone());
                    false
                } else {
                    true
                }
            });
            d
        };
        for a in due {
            a(self);
        }
        crate::hang::at("tick: trailer and auto scan");
        self.v2_tick(now);
        if let Some(cap) = &self.capture {
            if cap.expired() {
                self.end_capture();
            }
        }

        crate::hang::at("tick: controller");
        self.pad_events();

        if self.close_requested && !self.closed {
            self.closed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // wake up again when the next timer is due (drawing asks for more while something moves)
        let mut next = self.status_next.min(self.clock_next);
        if let Some(t) = self.hero_due {
            next = next.min(t);
        }
        if let Some(t) = self.toast.hide_at {
            next = next.min(t);
        }
        for (t, _) in &self.timers {
            next = next.min(*t);
        }
        if let Some(t) = self.v2_next_wake() {
            next = next.min(t);
        }
        if let Some(t) = self.snapshot_due {
            next = next.min(t);
        }
        let wait = next.saturating_duration_since(Instant::now());
        ctx.request_repaint_after(wait.max(Duration::from_millis(1)));
    }

    /// Input from the keyboard and mouse, then drawing. Only while the window can be seen.
    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = self.ctx.clone();
        let now = Instant::now();
        self.frames += 1;
        crate::hang::at("frame: keyboard and mouse");
        self.keyboard_and_mouse(&ctx);

        // draw
        let screen = ui.max_rect();
        let painter = ui.painter().clone();
        crate::hang::at("frame: drawing");
        self.hits.clear();
        self.paint(&painter, screen);

        // cursor
        if self.cursor_hidden {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else if self.hover.is_some_and(|h| h != Hit::Block) {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // snapshot mode
        if let Some(t) = self.snapshot_due {
            if now >= t && !self.snapshot_taken {
                self.snapshot_taken = true;
                let path = self.snapshot.clone().unwrap_or_default();
                let ui = self.ui_sender();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                    save_png(&path, &image);
                    ui.send(|a| a.close_requested = true);
                })));
            }
        }

        // next frame right away while something moves (otherwise `tick` asked for the next timer)
        if anim::take_moving() || self.images.is_loading() {
            ctx.request_repaint();
        }
    }

    fn paint(&mut self, p: &egui::Painter, screen: Rect) {
        self.paint_home(p, screen);
        self.paint_overlay(p, screen);
        self.paint_toast(p, screen);
    }

    fn activated(&mut self) {
        self.refresh_status();
        self.schedule_trailer();
        self.keep_lightbar(&[400, 3000]);
        if self.lib.auto_detect && self.auto.since_last() > Duration::from_secs(15 * 60) {
            self.quiet_scan();
        }
    }

    fn deactivated(&mut self) {
        self.stop_trailer();
    }

    pub fn on_close(&mut self) {
        self.save();
        sys::sfx::shutdown();
    }

    pub fn request_close(&mut self) {
        self.close_requested = true;
        self.ctx.request_repaint();
    }
}

/// Lets a background thread change the UI.
#[derive(Clone)]
pub struct UiSender {
    tx: Sender<Done>,
    ctx: egui::Context,
}

impl UiSender {
    pub fn send(&self, f: impl FnOnce(&mut App) + Send + 'static) {
        let step = std::any::type_name_of_val(&f);
        let _ = self.tx.send(Box::new(move |a: &mut App| {
            crate::hang::at(step);
            f(a)
        }));
        self.ctx.request_repaint();
    }
}

fn save_png(path: &str, img: &egui::ColorImage) {
    let w = img.width() as u32;
    let h = img.height() as u32;
    let mut raw = Vec::with_capacity((w * h * 4) as usize);
    for c in img.pixels() {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        raw.extend_from_slice(&[r, g, b, a]);
    }
    if let Some(buf) = image::RgbaImage::from_raw(w, h, raw) {
        if let Err(e) = buf.save(path) {
            gs_core::log::err("snapshot", &e);
        }
    }
}

/// What the window loop (`crate::shell`) runs.
pub struct Shell {
    pub app: App,
}

impl crate::shell::Content for Shell {
    /// Runs every pass, and alone while the window is minimized.
    fn logic(&mut self, ctx: &egui::Context, hwnd: isize) {
        if sys::window::get() == 0 && hwnd != 0 {
            sys::window::set(hwnd);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.app.on_close();
        }
        self.app.tick();
    }

    fn ui(&mut self, ui: &mut egui::Ui, gfx: &mut crate::shell::Gfx<'_>) {
        if self.app.trailer.vtex.is_none() && self.app.trailer.player.is_some() {
            self.app.trailer.vtex = video::VideoTex::new(gfx);
        }
        self.app.frame(ui);
        // a picture the pass took goes on screen before the pass is painted
        self.app.show_incoming();
    }

    fn video_due(&self, now: Instant) -> Option<Instant> {
        self.app.video_due(now)
    }

    fn video_step(&mut self, _gfx: &mut crate::shell::Gfx<'_>) -> crate::shell::VideoStep {
        self.app.video_step()
    }

    fn clear_color(&self) -> [f32; 4] {
        let b = gfx::BASE;
        [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0, 1.0]
    }
}

/// The message a panic carried, for the log and the toast.
fn panic_text(e: &Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into())
}
