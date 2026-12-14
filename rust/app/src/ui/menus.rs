//! What sits on top of the home screen: side-panel menus, the main-menu dock, the text box, the
//! "starting the game" screen and shortcut capture (MainWindowMenus.cs + the overlay parts of MainWindow.cs).

use super::anim::{Ease, Tween};
use super::gfx::{self, dim, rgba, HAlign, T, W};
use super::{App, Cmd, Hit, MenuEntry, OvAnim, UiState, Act};
use crate::sys::{self, Snd};
use egui::{Color32, Painter, Rect};
use std::time::Instant;

pub enum OvBody {
    Menu(MenuView),
    Dock(DockView),
    Input(InputView),
    Busy(BusyView),
    Capture,
    Search,
    Guide(super::guide::GuideView),
}

pub struct MenuView {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<MenuEntry>,
    pub sel: usize,
    pub back: Option<Act>,
    /// a cover shown next to the title
    pub image: Option<String>,
    pub icon: Option<char>,
    /// drive cards under the title (Storage)
    pub drives: Option<Vec<super::v2::DriveCard>>,
    pub hl_y: Tween,
    pub hl_h: f32,
    pub scroll: Tween,
    pub press: Option<(usize, Tween)>,
    pub placed: bool,
    /// the selection the list was last scrolled to (the wheel can scroll away from it, as in version 2)
    pub shown_sel: usize,
    /// how far the list can scroll (design pixels), from the last frame
    pub max_scroll: f32,
}

pub struct DockView {
    pub items: Vec<MenuEntry>,
    pub sel: usize,
    pub scales: Vec<Tween>,
    pub detail_op: Tween,
    pub press: Option<(usize, Tween)>,
}

/// What the input box does with the text when you press Enter.
pub type InputDone = std::rc::Rc<dyn Fn(&mut App, String)>;

pub struct InputView {
    pub title: String,
    pub text: Vec<char>,
    pub caret: usize,
    pub all_selected: bool,
    pub done: Option<InputDone>,
    pub blink: Instant,
}

pub struct BusyView {
    pub game: Option<String>,
    pub title: String,
    pub sub: String,
    pub button: String,
}

pub struct CaptureState {
    pub pad: bool,
    pub title: String,
    pub help: String,
    pub mask: i32,
    pub since: Instant,
    pub started: Instant,
    pub text: String,
    pub text_white: bool,
    /// Ctrl, Alt and Shift as held last frame (bits 1, 2, 4)
    pub mods_held: u8,
    pub bar: f32,
}

impl CaptureState {
    pub fn expired(&self) -> bool {
        self.mask == 0 && self.started.elapsed().as_secs_f32() > if self.pad { 15.0 } else { 30.0 }
    }
}

const LEGEND_SELECT: (&str, &str) = ("\u{2715}", "Select");

impl App {
    // ================================================================ side panel menus

    #[allow(clippy::too_many_arguments)]
    pub fn show_menu(&mut self, title: &str, subtitle: Option<String>, items: Vec<MenuEntry>, start_sel: i64, back: Option<Act>, image: Option<String>, icon: Option<char>) {
        self.show_menu_x(title, subtitle, items, start_sel, back, image, icon, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_menu_x(&mut self, title: &str, subtitle: Option<String>, items: Vec<MenuEntry>, start_sel: i64, back: Option<Act>, image: Option<String>, icon: Option<char>, drives: Option<Vec<super::v2::DriveCard>>) {
        // re-showing the same menu (after a toggle) swaps it in place, without the entrance animation
        let same = matches!(&self.overlay, Some(ov) if self.state == UiState::Menu && matches!(&ov.body, OvBody::Menu(m) if m.key == title));
        self.state = UiState::Menu;
        let n = items.len() as i64;
        let sel = start_sel.clamp(0, (n - 1).max(0)) as usize;
        let (hl_y, scroll) = match (&self.overlay, same) {
            (Some(ov), true) => match &ov.body {
                OvBody::Menu(m) => (m.hl_y, m.scroll),
                _ => (Tween::new(0.0), Tween::new(0.0)),
            },
            _ => (Tween::new(0.0), Tween::new(0.0)),
        };
        let view = MenuView {
            key: title.to_string(),
            title: title.to_string(),
            subtitle: subtitle.filter(|s| !s.is_empty()),
            items,
            sel,
            back,
            image,
            icon,
            drives,
            hl_y,
            hl_h: 0.0,
            scroll,
            press: None,
            placed: same,
            shown_sel: usize::MAX,
            max_scroll: 0.0,
        };
        if same {
            self.swap_overlay(OvBody::Menu(view));
        } else {
            self.show_overlay(OvBody::Menu(view), OvAnim::Right);
        }
    }

    pub fn menu_items_len(&self) -> usize {
        match self.overlay.as_ref().map(|o| &o.body) {
            Some(OvBody::Menu(m)) => m.items.len(),
            Some(OvBody::Dock(d)) => d.items.len(),
            _ => 0,
        }
    }

    pub fn activate_menu(&mut self) {
        let (entry, is_dock) = match self.overlay.as_mut().map(|o| &mut o.body) {
            Some(OvBody::Menu(m)) => {
                let Some(e) = m.items.get(m.sel).cloned() else { return };
                let mut t = Tween::new(0.95);
                t.to(1.0, 260, Ease::Smooth);
                m.press = Some((m.sel, t));
                (e, false)
            }
            Some(OvBody::Dock(d)) => {
                let Some(e) = d.items.get(d.sel).cloned() else { return };
                let mut t = Tween::new(0.95);
                t.to(1.0, 260, Ease::Smooth);
                d.press = Some((d.sel, t));
                (e, true)
            }
            _ => return,
        };
        let _ = is_dock;
        self.sfx(if entry.toggle >= 0 || entry.value.is_some() { Snd::Toggle } else { Snd::Select });
        if let Some(a) = entry.act {
            a(self);
        }
    }

    pub fn menu_command(&mut self, mut c: Cmd) {
        let n = self.menu_items_len();
        if n == 0 {
            self.close_overlay();
            return;
        }
        let dock = matches!(self.overlay.as_ref().map(|o| &o.body), Some(OvBody::Dock(_)));
        let prev = match self.overlay.as_ref().map(|o| &o.body) {
            Some(OvBody::Menu(m)) => m.sel,
            Some(OvBody::Dock(d)) => d.sel,
            _ => 0,
        };
        let mut sel = prev;
        let mut dir = false;
        if dock {
            match c {
                Cmd::Left => {
                    sel = prev.saturating_sub(1);
                    dir = true;
                }
                Cmd::Right => {
                    sel = (prev + 1).min(n - 1);
                    dir = true;
                }
                Cmd::Up | Cmd::Down => return,
                _ => {}
            }
        } else {
            match c {
                Cmd::Up => {
                    sel = prev.saturating_sub(1);
                    dir = true;
                }
                Cmd::Down => {
                    sel = (prev + 1).min(n - 1);
                    dir = true;
                }
                Cmd::PageLeft => {
                    sel = 0;
                    dir = true;
                }
                Cmd::PageRight => {
                    sel = n - 1;
                    dir = true;
                }
                Cmd::Left => c = Cmd::Back,
                _ => {}
            }
        }
        if dir {
            if sel == prev {
                self.sfx(Snd::Bump);
            } else {
                let pan = if dock { if sel > prev { 0.35 } else { -0.35 } } else { 0.0 };
                self.sfx_at(Snd::Move, pan, 1.0);
                self.set_menu_sel(sel);
            }
            return;
        }
        if c == Cmd::Accept {
            self.activate_menu();
        } else if c == Cmd::Back || c == Cmd::Menu {
            self.sfx(Snd::Back);
            let back = match self.overlay.as_ref().map(|o| &o.body) {
                Some(OvBody::Menu(m)) => m.back.clone(),
                _ => None,
            };
            match back {
                Some(b) => b(self),
                None => self.close_overlay(),
            }
        }
    }

    pub fn set_menu_sel(&mut self, sel: usize) {
        match self.overlay.as_mut().map(|o| &mut o.body) {
            Some(OvBody::Menu(m)) => {
                m.sel = sel.min(m.items.len().saturating_sub(1));
            }
            Some(OvBody::Dock(d)) if d.sel != sel => {
                d.sel = sel.min(d.items.len().saturating_sub(1));
                d.detail_op.from_to(0.2, 1.0, 220, 0, Ease::Linear);
            }
            _ => {}
        }
    }

    // ================================================================ main menu: a control-center dock

    pub fn show_dock(&mut self, items: Vec<MenuEntry>, start_sel: usize) {
        let same = matches!(&self.overlay, Some(ov) if self.state == UiState::Menu && matches!(ov.body, OvBody::Dock(_)));
        self.state = UiState::Menu;
        let sel = start_sel.min(items.len().saturating_sub(1));
        let scales = (0..items.len()).map(|i| Tween::new(if i == sel { 1.07 } else { 1.0 })).collect();
        let view = DockView { items, sel, scales, detail_op: Tween::new(1.0), press: None };
        if same {
            self.swap_overlay(OvBody::Dock(view));
        } else {
            self.show_overlay(OvBody::Dock(view), OvAnim::Up);
        }
    }

    // ================================================================ text box

    pub fn show_input(&mut self, title: &str, initial: &str, done: impl Fn(&mut App, String) + 'static) {
        self.state = UiState::Input;
        let text: Vec<char> = initial.chars().collect();
        let caret = text.len();
        self.show_overlay(
            OvBody::Input(InputView { title: title.into(), text, caret, all_selected: true, done: Some(std::rc::Rc::new(done)), blink: Instant::now() }),
            OvAnim::Zoom,
        );
    }

    // ================================================================ waiting for a game

    pub fn show_busy(&mut self, game: Option<String>, title: &str, sub: &str) {
        self.state = UiState::Busy;
        self.show_overlay(OvBody::Busy(BusyView { game, title: title.into(), sub: sub.into(), button: "Stop waiting".into() }), OvAnim::Zoom);
    }

    pub fn set_busy(&mut self, title: &str, sub: &str, button: Option<&str>) {
        if let Some(OvBody::Busy(b)) = self.overlay.as_mut().map(|o| &mut o.body) {
            b.title = title.into();
            b.sub = sub.into();
            if let Some(bt) = button {
                b.button = bt.into();
            }
        }
    }

    // ================================================================ shortcut capture

    fn show_capture(&mut self, pad: bool, title: &str, help: &str) {
        self.state = UiState::Capture;
        let now = Instant::now();
        self.capture = Some(CaptureState {
            pad,
            title: title.into(),
            help: help.into(),
            mask: 0,
            since: now,
            started: now,
            text: "Waiting\u{2026}".into(),
            text_white: false,
            mods_held: 0,
            bar: 0.0,
        });
        self.show_overlay(OvBody::Capture, OvAnim::Zoom);
        // so the old shortcut doesn't fire while choosing a new one
        sys::agent::stop_later();
    }

    pub fn start_pad_capture(&mut self) {
        self.show_capture(
            true,
            "Press your controller shortcut",
            "Hold a button, or a few buttons together, for one second. Pick buttons you don't press in games, like Share + Options or the PS button.",
        );
    }

    pub fn start_key_capture(&mut self) {
        self.show_capture(false, "Press your keyboard shortcut", "Press a key, or hold Ctrl, Alt or Shift and press a key. For example Ctrl + Alt + G, or F12.");
    }

    pub fn end_capture(&mut self) {
        let pad = self.capture.as_ref().map(|c| c.pad).unwrap_or(true);
        self.capture = None;
        if self.lib.run_in_background {
            sys::agent::launch_later();
        }
        self.open_settings(if pad { 2 } else { 3 });
    }

    pub fn capture_pad(&mut self, buttons: u16) {
        let Some(cap) = self.capture.as_mut() else { return };
        if !cap.pad {
            return;
        }
        let m = sys::shortcuts::pad_mask(buttons as i32);
        let now = Instant::now();
        if m != cap.mask {
            cap.mask = m;
            cap.since = now;
            cap.text = if m == 0 { "Waiting\u{2026}".into() } else { sys::shortcuts::pad_text(m) };
            cap.text_white = m != 0;
            cap.bar = 0.0;
            if m == 0 {
                cap.started = now;
            }
            return;
        }
        if m == 0 {
            return;
        }
        let held = now.duration_since(cap.since).as_secs_f32() * 1000.0;
        cap.bar = (held / 1000.0).min(1.0);
        if held >= 1000.0 {
            self.save_shortcut(true, m, 0);
        }
    }

    /// A key pressed while choosing a keyboard shortcut (`vk` is the Windows key code).
    pub fn capture_key(&mut self, vk: i32, escape: bool) {
        if escape {
            self.end_capture();
            return;
        }
        let Some(cap) = self.capture.as_mut() else { return };
        if cap.pad {
            return;
        }
        let mods_now = sys::shortcuts::current_mods();
        if sys::shortcuts::is_modifier_vk(vk) {
            cap.text = format!("{} + \u{2026}", sys::shortcuts::mods_text(mods_now));
            cap.text_white = true;
            return;
        }
        if vk == 0 {
            return;
        }
        cap.text = sys::shortcuts::key_text(vk, mods_now);
        cap.text_white = true;
        self.save_shortcut(false, vk, mods_now);
    }

    fn save_shortcut(&mut self, pad: bool, value: i32, mods: i32) {
        if pad {
            self.lib.pad_shortcut = value;
        } else {
            self.lib.key_shortcut = value;
            self.lib.key_mods = mods;
        }
        let turned_on = !self.lib.run_in_background;
        self.lib.run_in_background = true;
        self.save();
        let copy = self.lib.clone();
        let text = if pad { sys::shortcuts::pad_text(value) } else { sys::shortcuts::key_text(value, mods) };
        self.toast(format!("Shortcut saved: {text}{}", if turned_on { "  \u{00B7}  GameShelf will stay in the background" } else { "" }));
        self.capture = None;
        self.open_settings(if pad { 2 } else { 3 });
        self.spawn(
            move || {
                sys::startup::apply(&copy);
                sys::agent::restart();
                std::thread::sleep(std::time::Duration::from_millis(1200));
                std::fs::read_to_string(sys::agent::status_file()).map(|s| s.trim().to_string()).unwrap_or_default()
            },
            move |app, status| {
                if !pad && status == "taken" {
                    app.toast(format!("Another app already uses {text}. Pick a different key."));
                }
            },
        );
    }

    // ================================================================ painting

    pub fn paint_overlay(&mut self, p: &Painter, screen: Rect) {
        let bg = self.ov_bg.get();
        if bg <= 0.001 && self.overlay.is_none() {
            self.closing = None;
            return;
        }
        // only the dark backdrop fades as one layer
        p.rect_filled(screen, 0.0, gfx::fade(rgba(4, 5, 8, 185), bg));
        if self.overlay.is_some() {
            self.hits.push((screen, Hit::Block));
        }
        let dz0 = gfx::Dz::new(screen);
        if let Some(mut ov) = self.closing.take() {
            if ov.op.get() > 0.002 {
                self.paint_ov(p, &dz0, &mut ov, false);
                self.closing = Some(ov);
            }
        }
        if let Some(mut ov) = self.overlay.take() {
            self.paint_ov(p, &dz0, &mut ov, true);
            // the overlay may have been replaced while painting (it never is, but keep whichever is newer)
            if self.overlay.is_none() {
                self.overlay = Some(ov);
            }
        }
    }

    fn paint_ov(&mut self, p: &Painter, dz0: &gfx::Dz, ov: &mut super::Ov, live: bool) {
        let mut op = p.clone();
        op.set_opacity(ov.op.get());
        let z = ov.zoom.get();
        let mut dz = super::home::scaled(*dz0, z);
        let sh = ov.shift.get();
        match ov.anim {
            OvAnim::Right => dz.ox += dz.v(sh),
            OvAnim::Up => dz.oy += dz.v(sh),
            OvAnim::Zoom => {}
        }
        match &mut ov.body {
            OvBody::Menu(m) => self.paint_menu(&op, &dz, m, live),
            OvBody::Dock(d) => self.paint_dock(&op, &dz, d, live),
            OvBody::Input(i) => self.paint_input(&op, &dz, i),
            OvBody::Busy(b) => self.paint_busy(&op, &dz, b, live),
            OvBody::Capture => self.paint_capture(&op, &dz, live),
            OvBody::Search => self.paint_search(&op, &dz, live),
            OvBody::Guide(g) => self.paint_guide(&op, &dz, g, live),
        }
    }

    pub(crate) fn legend(&self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, items: &[(&str, &str)]) -> f32 {
        let mut cx = x;
        for (sym, label) in items {
            p.add(egui::Shape::circle_stroke(dz.p(cx + 15.0, y + 15.0), dz.v(14.25), egui::Stroke::new(dz.v(1.5), dim(0.45))));
            gfx::text_vc(p, dz, cx + 15.0, y + 15.0, sym, &T::new(13.0).sym().c(dim(0.75)), HAlign::Center);
            let w = gfx::text_vc(p, dz, cx + 40.0, y + 15.0, label, &T::new(18.0).c(dim(0.55)), HAlign::Left).x;
            cx += 40.0 + w + 30.0;
        }
        cx
    }

    fn panel_bg(&mut self, p: &Painter, r: Rect, radius: f32, top: [u8; 4], bottom: [u8; 4]) {
        let ctx = self.ctx.clone();
        let tex = self.grads.linear(&ctx, 0.0, 0.0, 0.0, 1.0, &[(top, 0.0), (bottom, 1.0)]);
        gfx::textured(p, r, radius, tex, gfx::full_uv(), Color32::WHITE);
    }

    fn paint_menu(&mut self, p: &Painter, dz: &gfx::Dz, m: &mut MenuView, live: bool) {
        let (px, py, pw, ph) = (1920.0 - 44.0 - 780.0, 44.0, 780.0, 1080.0 - 88.0);
        let panel = dz.r(px, py, pw, ph);
        self.panel_bg(p, panel, dz.v(36.0), [30, 33, 43, 252], [15, 17, 23, 252]);
        p.add(egui::epaint::RectShape::stroke(panel, gfx::cr(dz.v(36.0)), egui::Stroke::new(dz.v(1.0).max(0.6), dim(0.10)), egui::StrokeKind::Inside));
        let cx = px + 30.0;
        let cw = pw - 60.0;
        let top = py + 36.0;
        let bottom = py + ph - 28.0;

        // header
        let hx = cx + 10.0;
        let hw = cw - 20.0;
        let mut badge_w = 0.0;
        let mut badge_h = 0.0;
        let mut text_x = hx;
        let tt = T::new(36.0).w(W::Semi).wrap(1.0, 2);
        let st = T::new(19.0).c(dim(0.55)).wrap(1.0, 3);
        if m.image.is_some() {
            badge_w = 86.0 + 24.0;
            badge_h = 129.0;
        } else if m.icon.is_some() {
            badge_w = 72.0 + 22.0;
            badge_h = 72.0;
        }
        text_x += badge_w;
        let tw = hw - badge_w;
        let tg = gfx::layout(p, dz, &[(&m.title, &T { max_w: Some(tw), ..tt.clone() })]);
        let th = tg.size().y / dz.s;
        let sg = m.subtitle.as_ref().map(|s| gfx::layout(p, dz, &[(s, &T { max_w: Some(tw), ..st.clone() })]));
        let sh = sg.as_ref().map(|g| g.size().y / dz.s + 6.0).unwrap_or(0.0);
        let text_h = th + sh;
        let head_h = text_h.max(badge_h);
        if let Some(img) = &m.image {
            let r = dz.r(hx, top + (head_h - 129.0) / 2.0, 86.0, 129.0);
            if let Some(pic) = self.images.get(img, 260) {
                gfx::textured(p, r, dz.v(14.0), pic.tex.id(), gfx::uv_fill(pic.size, r, 0.5, 0.5), Color32::WHITE);
            }
        } else if let Some(ic) = m.icon {
            let ctx = self.ctx.clone();
            let a = gfx::ACCENT;
            let b = gfx::ACCENT2;
            let tex = self.grads.angle(&ctx, [a[0], a[1], a[2], 255], [b[0], b[1], b[2], 255], 45.0);
            let by = top + (head_h - 72.0) / 2.0;
            gfx::textured(p, dz.r(hx, by, 72.0, 72.0), dz.v(22.0), tex, gfx::full_uv(), Color32::WHITE);
            gfx::icon(p, dz, hx + 36.0, by + 36.0, ic, 32.0, Color32::WHITE);
        }
        let ty = top + (head_h - text_h) / 2.0;
        gfx::galley_at(p, dz, text_x, ty, tg);
        if let Some(sg) = sg {
            gfx::galley_at(p, dz, text_x, ty + th + 6.0, sg);
        }
        let mut list_top = top + head_h;
        if let Some(drives) = &m.drives {
            let h = self.paint_drive_cards(p, dz, cx + 10.0, list_top + 22.0, cw - 10.0, drives);
            list_top += 22.0 + h;
        }
        list_top += 26.0;

        // legend at the bottom
        let legend_y = bottom - 30.0;
        self.legend(p, dz, cx + 14.0, legend_y, &[LEGEND_SELECT, ("\u{25CB}", "Back")]);
        let list_bottom = legend_y - 18.0;
        let list_h = (list_bottom - list_top).max(0.0);

        // rows: measure them all first
        let mut rows: Vec<(f32, f32)> = Vec::with_capacity(m.items.len());
        let mut y = 0.0;
        let label_t = T::new(24.0).w(W::Medium);
        let detail_t = T::new(17.0);
        let lh = gfx::measure(p, dz, "Ag", &label_t).y;
        let dh = gfx::measure(p, dz, "Ag", &detail_t).y;
        for e in &m.items {
            let inner = if e.detail.is_some() { lh + 3.0 + dh } else { lh };
            let right = if e.toggle >= 0 { 34.0 } else { 0.0 };
            let h = 16.0 + inner.max(right).max(32.0) + 16.0;
            rows.push((y, h));
            y += h;
        }
        let total = y;
        m.max_scroll = (total - list_h).max(0.0);
        // bring the selected row into view when the selection changes (the wheel may scroll freely in between)
        if let Some(&(ry, rh)) = rows.get(m.sel) {
            let cur = m.scroll.target();
            let mut want = cur;
            if m.shown_sel != m.sel || !m.placed {
                if ry < cur {
                    want = ry;
                } else if ry + rh > cur + list_h {
                    want = ry + rh - list_h;
                }
                m.shown_sel = m.sel;
            }
            want = want.clamp(0.0, m.max_scroll);
            if (want - cur).abs() > 0.5 {
                if m.placed {
                    m.scroll.to(want, 200, Ease::Smooth);
                } else {
                    m.scroll.set(want);
                }
            }
            if (m.hl_y.target() - ry).abs() > 0.1 || !m.placed {
                if m.placed {
                    m.hl_y.to(ry, 230, Ease::Smooth);
                } else {
                    m.hl_y.set(ry);
                }
            }
            m.hl_h = rh;
        }
        m.placed = true;
        let scroll = m.scroll.get();
        let clip = dz.r(cx, list_top, cw, list_h);
        let lp = p.with_clip_rect(clip.intersect(p.clip_rect()));
        // the white highlight slides between rows
        let hy = list_top + m.hl_y.get() - scroll;
        gfx::round_rect(&lp, dz.r(cx, hy, cw, m.hl_h), dz.v(20.0), Color32::WHITE);
        for (i, e) in m.items.iter().enumerate() {
            let (ry, rh) = rows[i];
            let y0 = list_top + ry - scroll;
            if y0 + rh < list_top - 2.0 || y0 > list_bottom + 2.0 {
                continue;
            }
            let on = i == m.sel;
            let mut rp = lp.clone();
            let mut rdz = *dz;
            if let Some((pi, t)) = &m.press {
                if *pi == i {
                    let k = t.get();
                    let ccx = cx + cw / 2.0;
                    let ccy = y0 + rh / 2.0;
                    rdz = gfx::Dz { s: dz.s * k, ox: dz.ox + ccx * dz.s * (1.0 - k), oy: dz.oy + ccy * dz.s * (1.0 - k), screen: dz.screen };
                    rp = lp.clone();
                }
            }
            let dz = &rdz;
            let cy = y0 + rh / 2.0;
            if let Some(ic) = e.icon {
                gfx::icon(&rp, dz, cx + 20.0 + 12.0, cy, ic, 24.0, if on { gfx::DARK_TEXT } else { dim(0.78) });
            }
            // right side
            let mut right_w = 0.0;
            let rx = cx + cw - 22.0;
            if e.toggle >= 0 {
                right_w = 60.0 + 16.0;
                let val = e.toggle == 1;
                let track = if val {
                    gfx::rgb(gfx::ACCENT)
                } else if on {
                    Color32::from_rgb(196, 199, 207)
                } else {
                    dim(0.2)
                };
                gfx::boxd(&rp, dz, rx - 60.0, cy - 17.0, 60.0, 34.0, 17.0, track, None);
                let kx = if val { rx - 4.0 - 26.0 } else { rx - 60.0 + 4.0 };
                gfx::boxd(&rp, dz, kx, cy - 13.0, 26.0, 26.0, 13.0, Color32::WHITE, None);
            } else if let Some(v) = &e.value {
                let vt = T::new(20.0).w(W::Medium).c(if on { gfx::DARK_TEXT } else { dim(0.72) }).cut(270.0);
                let chev_w = 12.0 + 15.0;
                let vg = gfx::layout(&rp, dz, &[(v, &vt)]);
                let vw = vg.size().x / dz.s;
                let vh = vg.size().y / dz.s;
                gfx::galley_at(&rp, dz, rx - chev_w - vw, cy - vh / 2.0, vg);
                gfx::icon(&rp, dz, rx - 7.5, cy + 1.0, '\u{E76C}', 15.0, if on { gfx::DARK_TEXT } else { dim(0.4) });
                right_w = vw + chev_w + 16.0;
            }
            // label and detail
            let tx = cx + 20.0 + 52.0;
            let tw = (rx - right_w - tx).max(10.0);
            let inner = if e.detail.is_some() { lh + 3.0 + dh } else { lh };
            let ty = cy - inner / 2.0;
            gfx::text(&rp, dz, tx, ty, &e.label, &label_t.clone().c(if on { gfx::DARK_TEXT } else { Color32::WHITE }).cut(tw), HAlign::Left);
            if let Some(d) = &e.detail {
                gfx::text(&rp, dz, tx, ty + lh + 3.0, d, &detail_t.clone().c(if on { rgba(12, 13, 16, 165) } else { dim(0.5) }).cut(tw), HAlign::Left);
            }
            if live {
                let hr = dz.r(cx, y0, cw, rh).intersect(clip);
                if hr.height() > 0.0 {
                    self.hits.push((hr, Hit::MenuRow(i)));
                }
            }
        }
        // long lists fade out at the bottom
        if total > list_h + 0.5 {
            let ctx = self.ctx.clone();
            let tex = self.grads.linear(&ctx, 0.0, 0.0, 0.0, 1.0, &[([17, 19, 25, 0], 0.0), ([16, 18, 24, 252], 1.0)]);
            p.image(tex, dz.r(cx, list_bottom - 60.0, cw, 60.0), gfx::full_uv(), Color32::WHITE);
        }
        if let Some((_, t)) = &m.press {
            if !t.active() {
                m.press = None;
            }
        }
    }

    /// Mouse wheel over a side menu scrolls it.
    pub fn menu_wheel(&mut self, unit: egui::MouseWheelUnit, delta: f32) {
        if let Some(OvBody::Menu(m)) = self.overlay.as_mut().map(|o| &mut o.body) {
            // like a WPF ScrollViewer: three 16 px lines per notch; the selection stays where it is
            let px = match unit {
                egui::MouseWheelUnit::Line => delta * 48.0,
                egui::MouseWheelUnit::Point => delta,
                egui::MouseWheelUnit::Page => delta * 600.0,
            };
            let want = (m.scroll.target() - px).clamp(0.0, m.max_scroll);
            if (want - m.scroll.target()).abs() > 0.1 {
                m.scroll.to(want, 140, Ease::Smooth);
            }
        }
    }

    fn paint_dock(&mut self, p: &Painter, dz: &gfx::Dz, d: &mut DockView, live: bool) {
        let x = 110.0;
        let w = 1920.0 - 220.0;
        let cx = x + 50.0;
        let cw = w - 100.0;
        let now = chrono::Local::now();
        let time_t = T::new(62.0).w(W::Semi);
        let ampm_t = T::new(26.0).w(W::Medium).c(dim(0.6));
        let date_t = T::new(22.0).c(dim(0.6));
        let time_s = now.format("%-I:%M").to_string();
        let ampm_s = now.format("%p").to_string();
        let date_s = now.format("%A, %B %-d").to_string();
        let time_h = gfx::measure(p, dz, &time_s, &time_t).y;
        let date_h = gfx::measure(p, dz, &date_s, &date_t).y;
        let top_h = time_h + date_h - 4.0;
        let detail_h = 30.0;
        let h = 40.0 + top_h + 30.0 + 1.0 + 32.0 + 166.0 + 28.0 + detail_h + 14.0 + 30.0 + 34.0;
        let y = 1080.0 - 66.0 - h;
        let panel = dz.r(x, y, w, h);
        self.panel_bg(p, panel, dz.v(42.0), [31, 34, 45, 250], [15, 17, 23, 250]);
        p.add(egui::epaint::RectShape::stroke(panel, gfx::cr(dz.v(42.0)), egui::Stroke::new(dz.v(1.0).max(0.6), dim(0.10)), egui::StrokeKind::Inside));
        let mut cy = y + 40.0;

        // clock
        let tw = gfx::text(p, dz, cx, cy, &time_s, &time_t, HAlign::Left).x;
        let ah = gfx::measure(p, dz, &ampm_s, &ampm_t).y;
        gfx::text(p, dz, cx + tw + 10.0, cy + time_h - 12.0 - ah, &ampm_s, &ampm_t, HAlign::Left);
        gfx::text(p, dz, cx + 2.0, cy + time_h - 4.0, &date_s, &date_t, HAlign::Left);

        // stats on the right
        let stats = self.dock_stats();
        let val_t = T::new(30.0).w(W::Semi).cut(340.0);
        let lab_t = T::new(18.0).c(dim(0.5));
        let mut widths = Vec::new();
        for (_, v, l) in &stats {
            let vw = 34.0 + gfx::measure(p, dz, v, &val_t).x;
            let lw = 34.0 + gfx::measure(p, dz, l, &lab_t).x;
            widths.push(vw.max(lw));
        }
        let vh = gfx::measure(p, dz, "0", &val_t).y;
        let lh = gfx::measure(p, dz, "0", &lab_t).y;
        let block_h = vh + 2.0 + lh;
        let sy = cy + (top_h - block_h) / 2.0;
        let mut sx = cx + cw;
        for (i, (icon, v, l)) in stats.iter().enumerate().rev() {
            sx -= widths[i];
            gfx::icon(p, dz, sx + 11.0, sy + vh / 2.0 + 1.5, *icon, 22.0, gfx::rgb(gfx::ACCENT));
            gfx::text(p, dz, sx + 34.0, sy, v, &val_t, HAlign::Left);
            gfx::text(p, dz, sx + 34.0, sy + vh + 2.0, l, &lab_t, HAlign::Left);
            sx -= 56.0;
        }
        cy += top_h + 30.0;
        p.rect_filled(dz.r(cx, cy, cw, 1.0), 0.0, dim(0.09));
        cy += 1.0 + 32.0;

        // tiles share the width evenly
        let n = d.items.len().max(1);
        let cell = (cw + 18.0) / n as f32;
        for (i, t) in d.scales.iter_mut().enumerate() {
            let want = if i == d.sel { 1.07 } else { 1.0 };
            if (t.target() - want).abs() > 0.001 {
                t.to(want, 240, Ease::Smooth);
            }
        }
        let mut order: Vec<usize> = (0..d.items.len()).collect();
        order.sort_by_key(|&i| i == d.sel);
        for i in order {
            let e = &d.items[i];
            let on = i == d.sel;
            let mut k = d.scales.get(i).map(|t| t.get()).unwrap_or(1.0);
            if let Some((pi, t)) = &d.press {
                if *pi == i {
                    k *= t.get();
                }
            }
            let tx = cx - 9.0 + cell * i as f32 + 9.0;
            let tw = cell - 18.0;
            let (ccx, ccy) = (tx + tw / 2.0, cy + 83.0);
            let tdz = gfx::Dz { s: dz.s * k, ox: dz.ox + ccx * dz.s * (1.0 - k), oy: dz.oy + ccy * dz.s * (1.0 - k), screen: dz.screen };
            let r = gfx::boxd(p, &tdz, tx, cy, tw, 166.0, 34.0, if on { Color32::WHITE } else { dim(0.08) }, None);
            if let Some(ic) = e.icon {
                gfx::icon(p, &tdz, ccx, cy + (166.0 - 34.0) / 2.0, ic, 44.0, if on { gfx::DARK_TEXT } else { Color32::WHITE });
            }
            let lt = T::new(18.0).w(W::Medium).c(if on { gfx::DARK_TEXT } else { dim(0.85) }).wrap(tw - 20.0, 2);
            let g = gfx::layout(p, &tdz, &[(&e.label, &lt)]);
            let gs = g.size() / tdz.s;
            let gx = ccx - gs.x / 2.0;
            // center each line: egui galleys are left aligned, so lay single lines out centred
            if g.rows.len() <= 1 {
                gfx::galley_at(p, &tdz, gx, cy + 166.0 - 22.0 - gs.y, g);
            } else {
                let mut ly = cy + 166.0 - 22.0 - gs.y;
                for row in g.rows.iter() {
                    let line: String = row.row.glyphs.iter().map(|gl| gl.chr).collect();
                    let line = line.trim();
                    let lw = gfx::measure(p, &tdz, line, &T { max_w: None, ..lt.clone() });
                    gfx::text(p, &tdz, ccx - lw.x / 2.0, ly, line, &T { max_w: None, ..lt.clone() }, HAlign::Left);
                    ly += lw.y;
                }
            }
            if live {
                self.hits.push((r, Hit::DockTile(i)));
            }
        }
        cy += 166.0 + 28.0;
        if let Some(e) = d.items.get(d.sel) {
            let mut dp = p.clone();
            dp.multiply_opacity(d.detail_op.get());
            gfx::text(&dp, dz, cx + 4.0, cy, e.detail.as_deref().unwrap_or(""), &T::new(21.0).c(dim(0.62)).cut(cw - 4.0), HAlign::Left);
        }
        cy += detail_h + 14.0;
        self.legend(p, dz, cx + 2.0, cy, &[LEGEND_SELECT, ("\u{25CB}", "Close"), ("\u{2194}", "Move")]);
        if let Some((_, t)) = &d.press {
            if !t.active() {
                d.press = None;
            }
        }
    }

    fn dock_stats(&self) -> Vec<(char, String, String)> {
        let total: i64 = self.lib.games.iter().map(|g| g.play_minutes).sum();
        let most = self.lib.games.iter().filter(|g| g.play_minutes > 0).max_by(|a, b| a.play_minutes.cmp(&b.play_minutes).then(std::cmp::Ordering::Greater));
        let sessions: usize = self.lib.games.iter().map(|g| g.sessions.len()).sum();
        let mut v = vec![
            ('\u{E8F1}', self.lib.games.iter().filter(|g| !g.hidden).count().to_string(), "Games".to_string()),
            ('\u{E916}', gs_core::fmt::duration(total), "Total play time".to_string()),
        ];
        if sessions > 0 {
            v.push(('\u{E768}', sessions.to_string(), if sessions == 1 { "Session".into() } else { "Sessions".into() }));
        } else {
            let used: i64 = self.lib.games.iter().filter(|g| !g.hidden).map(|g| g.size_bytes).sum();
            v.push(('\u{EDA2}', gs_core::fmt::size(used), "Space used".into()));
        }
        v.push(('\u{E734}', most.map(|g| g.name().to_string()).unwrap_or_else(|| "\u{2014}".into()), "Most played".into()));
        v
    }

    pub(super) fn card(&self, p: &Painter, dz: &gfx::Dz, w: f32, h: f32) -> (f32, f32) {
        let x = (1920.0 - w) / 2.0;
        let y = (1080.0 - h) / 2.0;
        gfx::boxd(p, dz, x, y, w, h, 28.0, rgba(24, 26, 33, 250), Some((1.0, dim(0.09))));
        (x + 26.0 + 20.0, y + 30.0)
    }

    fn paint_input(&mut self, p: &Painter, dz: &gfx::Dz, i: &mut InputView) {
        let tt = T::new(34.0).w(W::Semi);
        let bt = T::new(28.0);
        let ht = T::new(18.0).c(dim(0.45));
        let th = gfx::measure(p, dz, "Ag", &tt).y;
        let bh = gfx::measure(p, dz, "Ag", &bt).y + 24.0 + 3.0;
        let hh = gfx::measure(p, dz, "Ag", &ht).y;
        let h = 30.0 + th + 24.0 + bh + 16.0 + hh + 26.0;
        let (x, y) = self.card(p, dz, 880.0, h);
        let w = 880.0 - 52.0 - 40.0;
        gfx::text(p, dz, x, y, &i.title, &tt, HAlign::Left);
        let by = y + th + 24.0;
        let r = gfx::boxd(p, dz, x, by, w, bh, 0.0, dim(0.08), Some((1.5, dim(0.28))));
        self.hits.push((r, Hit::InputBox));
        let text: String = i.text.iter().collect();
        let clip = r.shrink(dz.v(2.0));
        let ip = p.with_clip_rect(clip);
        let before: String = i.text[..i.caret.min(i.text.len())].iter().collect();
        let bw = gfx::measure(p, dz, &before, &bt).x;
        let tw = gfx::measure(p, dz, &text, &bt).x;
        // scroll long text so the caret stays in view
        let room = w - 32.0;
        let off = if bw > room { bw - room } else { 0.0 };
        if i.all_selected && !text.is_empty() {
            ip.rect_filled(dz.r(x + 16.0 - off, by + 12.0, tw, bh - 24.0), 0.0, Color32::from_rgb(90, 130, 255));
        }
        gfx::text(&ip, dz, x + 16.0 - off, by + 12.0, &text, &bt, HAlign::Left);
        let blink_on = (i.blink.elapsed().as_millis() / 530).is_multiple_of(2);
        if blink_on && !i.all_selected {
            ip.rect_filled(dz.r(x + 16.0 + bw - off, by + 12.0, 1.5, bh - 24.0), 0.0, Color32::WHITE);
        }
        super::anim::mark_moving_soon(&self.ctx, 530);
        gfx::text(p, dz, x + 2.0, by + bh + 16.0, "Enter to save  \u{00B7}  Esc to cancel", &ht, HAlign::Left);
    }

    fn paint_busy(&mut self, p: &Painter, dz: &gfx::Dz, b: &mut BusyView, live: bool) {
        let tt = T::new(40.0).w(W::Semi).wrap(1200.0, 4);
        let st = T::new(22.0).c(dim(0.7)).wrap(900.0, 6);
        let tg = gfx::layout(p, dz, &[(&b.title, &tt)]);
        let sg = gfx::layout(p, dz, &[(&b.sub, &st)]);
        let th = tg.size().y / dz.s;
        let sh = sg.size().y / dz.s;
        let h = 300.0 + 40.0 + 52.0 + 30.0 + th + 14.0 + sh + 40.0 + 66.0;
        let mut y = (1080.0 - h) / 2.0;
        // the cover
        let r = dz.r(960.0 - 100.0, y, 200.0, 300.0);
        let game = b.game.as_ref().and_then(|id| self.lib.game(id)).cloned();
        match game {
            Some(g) => self.paint_tile(p, dz, &g, r, 200.0 / super::TILE_W),
            None => gfx::round_rect(p, r, dz.v(18.0), dim(0.1)),
        }
        y += 340.0;
        let t = super::anim::now().duration_since(self.started).as_secs_f32();
        gfx::spinner(p, dz, 960.0, y + 26.0, t);
        super::anim::mark_moving();
        y += 52.0 + 30.0;
        for (g, gh) in [(tg, th), (sg, sh)] {
            // centre each line
            let rows = g.rows.len();
            if rows <= 1 {
                let gw = g.size().x / dz.s;
                gfx::galley_at(p, dz, 960.0 - gw / 2.0, y, g);
            } else {
                for row in g.rows.iter() {
                    let rw = row.rect().width() / dz.s;
                    let ry = row.rect().min.y / dz.s;
                    let rx = row.rect().min.x / dz.s;
                    let shift = 960.0 - rw / 2.0 - rx;
                    let gal = g.clone();
                    let clip = dz.r(960.0 - rw / 2.0 - 2.0, y + ry, rw + 4.0, row.rect().height() / dz.s);
                    let cp = p.with_clip_rect(clip);
                    gfx::galley_at(&cp, dz, shift, y, gal);
                }
            }
            y += gh + 14.0;
        }
        y += 40.0 - 14.0;
        let bt = T::new(23.0).w(W::Semi);
        let bw = gfx::measure(p, dz, &b.button, &bt).x + 76.0;
        let mut bp = p.clone();
        if self.hover == Some(Hit::BusyStop) {
            bp.multiply_opacity(0.86);
        }
        let r = gfx::boxd(&bp, dz, 960.0 - bw / 2.0, y, bw, 66.0, 33.0, dim(0.15), None);
        gfx::text_vc(&bp, dz, 960.0, y + 33.0, &b.button, &bt, HAlign::Center);
        if live {
            self.hits.push((r, Hit::BusyStop));
        }
    }

    fn paint_capture(&mut self, p: &Painter, dz: &gfx::Dz, live: bool) {
        let Some(cap) = self.capture.as_ref() else { return };
        let tt = T::new(34.0).w(W::Semi);
        let ht = T::new(20.0).c(dim(0.6)).wrap(900.0 - 92.0, 4);
        let ft = T::new(17.0).c(dim(0.4));
        let th = gfx::measure(p, dz, "Ag", &tt).y;
        let hg = gfx::layout(p, dz, &[(&cap.help, &ht)]);
        let hh = hg.size().y / dz.s;
        let fh = gfx::measure(p, dz, "Ag", &ft).y;
        let h = 30.0 + th + 10.0 + hh + 28.0 + 120.0 + 26.0 + 66.0 + 18.0 + fh + 26.0;
        let (x, mut y) = self.card(p, dz, 900.0, h);
        let w = 900.0 - 92.0;
        gfx::text(p, dz, x, y, &cap.title, &tt, HAlign::Left);
        y += th + 10.0;
        gfx::galley_at(p, dz, x, y, hg);
        y += hh + 28.0;
        let r = gfx::boxd(p, dz, x, y, w, 120.0, 18.0, dim(0.07), Some((1.0, dim(0.14))));
        if cap.bar > 0.0 {
            let bp = p.with_clip_rect(r);
            gfx::round_rect(&bp, dz.r(x, y, (w * cap.bar).max(1.0), 120.0), dz.v(18.0), dim(0.13));
            if cap.mask != 0 {
                super::anim::mark_moving();
            }
        }
        gfx::text_vc(p, dz, x + w / 2.0, y + 60.0, &cap.text, &T::new(38.0).w(W::Semi).c(if cap.text_white { Color32::WHITE } else { dim(0.5) }), HAlign::Center);
        y += 120.0 + 26.0;
        let bt = T::new(23.0).w(W::Semi);
        let bw = gfx::measure(p, dz, "Cancel", &bt).x + 76.0;
        let mut bp = p.clone();
        if self.hover == Some(Hit::CaptureCancel) {
            bp.multiply_opacity(0.86);
        }
        let br = gfx::boxd(&bp, dz, x, y, bw, 66.0, 33.0, dim(0.15), None);
        gfx::text_vc(&bp, dz, x + bw / 2.0, y + 33.0, "Cancel", &bt, HAlign::Center);
        if live {
            self.hits.push((br, Hit::CaptureCancel));
        }
        y += 66.0 + 18.0;
        gfx::text(p, dz, x + 2.0, y, if cap.pad { "Esc, or wait 15 seconds, to cancel" } else { "Esc to cancel" }, &ft, HAlign::Left);
    }
}
