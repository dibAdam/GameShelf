//! The home screen: background art and glow, the shelf of covers, the game's info and buttons, the top
//! bar and the button hints (version 2's BuildUI / tiles / info + background parts of MainWindow.cs).

use super::anim::{Ease, Tween};
use super::gfx::{self, dim, rgba, HAlign, Stop, T, W};
use super::images;
use super::{App, Hit, TileAnim, DEFAULT_TINT, GAP, ROW_X, ROW_Y, SEL_H, SEL_W, TILE_H, TILE_W};
use crate::sys::Snd;
use egui::{Color32, Painter, Pos2, Rect, Stroke, Vec2};
use gs_core::GameEntry;
use std::time::{Duration, Instant};

pub const IC_CONTROLLER: char = '\u{E7FC}';

pub fn source_label(g: &GameEntry) -> &'static str {
    match gs_core::s(&g.source) {
        "Steam" => "Steam",
        "Epic" => "Epic Games",
        "Riot" => "Riot Games",
        "Manual" => "Added by you",
        _ => "PC",
    }
}

/// "today", "yesterday", "5 days ago", "Mar 3" (MainWindow.Ago)
pub fn ago(utc: chrono::DateTime<chrono::Utc>) -> String {
    let t = gs_core::to_local(utc);
    let days = (chrono::Local::now().date_naive() - t.date_naive()).num_days();
    if days < 1 {
        return "today".into();
    }
    if days < 2 {
        return "yesterday".into();
    }
    if days < 14 {
        return format!("{days} days ago");
    }
    t.format("%b %-d").to_string()
}

/// "45m" or "3h 20m" (MainWindow.Duration: always shows the minutes)
pub fn duration_hm(minutes: i64) -> String {
    if minutes < 60 {
        return format!("{minutes}m");
    }
    format!("{}h {}m", minutes / 60, minutes % 60)
}

fn shade(a: u8) -> [u8; 4] {
    gfx::shade(a)
}

impl App {
    // ------------------------------------------------------------------------------------------ tiles

    pub fn rebuild_tiles(&mut self, keep_id: Option<&str>) {
        let ids = self.filter_and_sort();
        self.visible = ids;
        // keep animation state of tiles that stay, start new ones where they belong
        self.tiles.retain(|id, _| self.visible.contains(id));
        for id in &self.visible {
            self.tiles.entry(id.clone()).or_insert_with(|| TileAnim {
                x: Tween::new(ROW_X),
                scale: Tween::new(1.0),
                op: Tween::new(1.0),
                bounce: Default::default(),
                intro_x: Tween::new(0.0),
                intro_op: Tween::new(1.0),
            });
        }
        let idx = keep_id.and_then(|k| self.visible.iter().position(|g| g == k));
        self.sel = match idx {
            Some(i) => i,
            None => self.sel.min(self.visible.len().saturating_sub(1)),
        };
        self.layout_row(false);
        self.update_info();
        self.schedule_hero();
        if self.details.view {
            if self.cur().is_none() {
                self.show_details(false);
            } else {
                self.details.rebuilt();
            }
        }
    }

    pub fn layout_row(&mut self, animate: bool) {
        let big = SEL_W / TILE_W;
        let sel = self.sel as i64;
        let rapid = self.rapid_move;
        for (i, id) in self.visible.iter().enumerate() {
            let i = i as i64;
            let Some(t) = self.tiles.get_mut(id) else { continue };
            let (x, s, op) = if i == sel {
                (ROW_X, big, 1.0)
            } else if i < sel {
                (ROW_X - (sel - i) as f32 * (TILE_W + GAP), 1.0, 0.0)
            } else {
                (ROW_X + SEL_W + GAP + (i - sel - 1) as f32 * (TILE_W + GAP), 1.0, 1.0)
            };
            let near = animate && i >= sel - 3 && i <= sel + 10;
            // a single press glides; holding the stick keeps a steady, even pace instead of lurching
            let ms = if near { if rapid { 190 } else { 320 } } else { 0 };
            let ez = if rapid { Ease::Glide } else { Ease::Smooth };
            t.bounce.cancel();
            t.x.to(x, ms, ez);
            t.scale.to(s, ms, ez);
            t.op.to(op, if near { if rapid { 150 } else { 240 } } else { 0 }, ez);
        }
    }

    pub fn move_by(&mut self, delta: i64) {
        if self.visible.is_empty() {
            self.sfx(Snd::Bump);
            return;
        }
        let to = (self.sel as i64 + delta).clamp(0, self.visible.len() as i64 - 1) as usize;
        if to == self.sel {
            self.sfx(Snd::Bump);
            self.rumble(0.2, 45);
            self.nudge(delta.signum() as f32);
            return;
        }
        self.move_to(to);
    }

    /// at the end of the row the shelf gives a little bounce instead of moving
    fn nudge(&mut self, dir: f32) {
        if let Some(id) = self.cur_id() {
            if let Some(t) = self.tiles.get_mut(&id) {
                t.x.set(ROW_X);
                t.bounce.start(0.0, dir * 14.0);
            }
        }
    }

    pub fn move_to(&mut self, i: usize) {
        if self.visible.is_empty() || i == self.sel || i >= self.visible.len() {
            return;
        }
        self.stop_trailer();
        let dir = if i > self.sel { 1.0 } else { -1.0 };
        let now = Instant::now();
        self.rapid_move = now.duration_since(self.last_move_at) < Duration::from_millis(200);
        self.last_move_at = now;
        self.sel = i;
        // held-down scrolling ticks softer so it doesn't turn into a machine gun
        self.sfx_at(Snd::Move, dir * 0.25, if self.rapid_move { 0.6 } else { 1.0 });
        self.layout_row(true);
        if !self.rapid_move {
            self.focus_scale.from_to(1.035, 1.0, 420, 0, Ease::Smooth);
        }
        self.update_info();
        if self.details.view {
            self.schedule_details();
        } else {
            let rapid = self.rapid_move;
            self.info_op.from_to(if rapid { 0.6 } else { 0.2 }, 1.0, if rapid { 200 } else { 340 }, 0, Ease::Smooth);
            if !rapid {
                self.info_y.from_to(12.0, 0.0, 420, 0, Ease::Smooth);
            }
        }
        self.schedule_hero();
    }

    /// The info under the shelf is drawn straight from the game each frame; this only starts what it needs.
    pub fn update_info(&mut self) {
        if let Some(g) = self.cur() {
            if gs_core::util::exists(&g.logo_path) {
                let p = gs_core::s(&g.logo_path).to_string();
                let _ = self.images.get(&p, 640);
            }
        }
    }

    // ------------------------------------------------------------------------------------------ background art

    pub fn schedule_hero(&mut self) {
        self.hero_due = Some(Instant::now() + Duration::from_millis(140));
    }

    pub fn update_hero(&mut self) {
        if self.snap_menu.as_deref() == Some("perf-nohero") {
            return;
        }
        self.hero_token += 1;
        let Some(g) = self.cur().cloned() else {
            self.show_hero(None, false);
            self.tint_to(DEFAULT_TINT);
            return;
        };
        self.apply_accent(&g);
        self.schedule_trailer();
        let hero = if gs_core::util::exists(&g.hero_path) { g.hero_path.clone() } else { None };
        let blur = if hero.is_none() {
            if gs_core::util::exists(&g.cover_path) {
                g.cover_path.clone()
            } else if gs_core::util::exists(&g.header_path) {
                g.header_path.clone()
            } else {
                None
            }
        } else {
            None
        };
        match (hero, blur) {
            (Some(h), _) => self.wait_hero(h, false, self.hero_token),
            (None, Some(b)) => self.wait_hero(b, true, self.hero_token),
            _ => self.show_hero(None, false),
        }
    }

    /// Starts loading the picture and shows it once it's there (unless another game was picked meanwhile).
    fn wait_hero(&mut self, path: String, blurred: bool, token: u64) {
        let ready = if blurred { self.images.blurred_settled(&path) } else { self.images.settled(&path, 1920) };
        if ready {
            let ok = if blurred { self.images.blurred(&path).is_some() } else { self.images.get(&path, 1920).is_some() };
            if token == self.hero_token {
                self.show_hero(if ok { Some(path) } else { None }, blurred);
            }
            return;
        }
        if blurred {
            let _ = self.images.blurred(&path);
        } else {
            let _ = self.images.get(&path, 1920);
        }
        // check again shortly (pictures arrive on their own thread)
        self.after(30, move |a| {
            if a.hero_token == token {
                a.wait_hero(path.clone(), blurred, token);
            }
        });
    }

    fn show_hero(&mut self, path: Option<String>, blurred: bool) {
        let front = self.hero_front;
        let back = 1 - front;
        let Some(path) = path else {
            self.hero[0].op.to(0.0, 300, Ease::Linear);
            self.hero[1].op.to(0.0, 300, Ease::Linear);
            return;
        };
        self.hero[back].path = Some(path);
        self.hero[back].blurred = blurred;
        self.hero[back].op.to(if blurred { 0.55 } else { 1.0 }, 450, Ease::Smooth);
        self.hero[front].op.to(0.0, 450, Ease::Smooth);
        self.hero_front = back;
    }

    pub fn tint_to(&mut self, c: [u8; 4]) {
        // stored as r, g, b, a
        self.tint.to(c, 500);
    }

    // ------------------------------------------------------------------------------------------ painting

    pub fn paint_home(&mut self, p: &Painter, screen: Rect) {
        let ctx = self.ctx.clone();
        // base colour + the glow (a radial gradient centred at 78% / 25%, 85% x 100% of the window)
        p.rect_filled(screen, 0.0, gfx::rgb(gfx::BASE));
        let tint = self.tint.get();
        let glow = self.grads.radial_glow(&ctx);
        let (w, h) = (screen.width(), screen.height());
        let c = Pos2::new(screen.min.x + w * 0.78, screen.min.y + h * 0.25);
        let rx = w * 0.85;
        let ry = h * 1.0;
        let glow_rect = Rect::from_center_size(c, Vec2::new(rx * 2.0, ry * 2.0));
        p.image(glow, glow_rect, gfx::full_uv(), images::c32(tint));

        // the game's artwork, faded into the background at the bottom
        let hero_h = h * 0.82;
        let hero_y = screen.min.y + self.details.hero_shift.get();
        let hero_rect = Rect::from_min_size(Pos2::new(screen.min.x, hero_y), Vec2::new(w, hero_h));
        for li in [1 - self.hero_front, self.hero_front] {
            let op = self.hero[li].op.get();
            if op <= 0.001 {
                continue;
            }
            let Some(path) = self.hero[li].path.clone() else { continue };
            let pic = if self.hero[li].blurred { self.images.blurred(&path) } else { self.images.get(&path, 1920) };
            if let Some(pic) = pic {
                let uv = gfx::uv_fill(pic.size, hero_rect, 1.0, 0.0);
                p.image(pic.tex.id(), hero_rect, uv, Color32::from_white_alpha((op * 255.0) as u8));
            }
        }
        self.paint_trailer(p, hero_rect);
        let fade = self.grads.linear(&ctx, 0.0, 0.0, 0.0, 1.0, &[(shade(0), 0.0), (shade(0), 0.45), (shade(255), 1.0)]);
        p.image(fade, hero_rect, gfx::full_uv(), Color32::WHITE);
        // below the artwork the base colour continues
        if hero_rect.max.y < screen.max.y {
            p.rect_filled(Rect::from_min_max(Pos2::new(screen.min.x, hero_rect.max.y), screen.max), 0.0, gfx::rgb(gfx::BASE));
        }

        // scrims keep text readable on any artwork
        let s1 = self.grads.linear(&ctx, 0.0, 0.5, 1.0, 0.5, &[(shade(240), 0.0), (shade(170), 0.38), (shade(40), 0.75), (shade(10), 1.0)]);
        p.image(s1, screen, gfx::full_uv(), Color32::WHITE);
        let s2 = self.grads.linear(&ctx, 0.5, 0.0, 0.5, 1.0, &[(shade(170), 0.0), (shade(0), 0.22), (shade(0), 0.45), (shade(235), 0.78), (shade(255), 1.0)]);
        p.image(s2, screen, gfx::full_uv(), Color32::WHITE);
        let dsc = self.details.dim_scrim.get();
        if dsc > 0.001 {
            p.rect_filled(screen, 0.0, gfx::fade(gfx::rgb(gfx::BASE), dsc));
        }

        // the design canvas (sinks back a little while an overlay is open)
        let base = gfx::Dz::new(screen);
        let k = self.design_scale.get();
        let dz = scaled(base, k);
        let mut dp = p.clone();
        dp.set_opacity(self.design_op.get());

        let page_y = self.details.page_y.get();
        self.paint_row(&dp, &dz, page_y);
        self.paint_info(&dp, &dz, page_y);
        self.paint_empty(&dp, &dz, page_y);
        self.paint_details(&dp, &dz, page_y + super::details::DETAILS_TOP);

        // scrims of the design canvas
        let ts = self.details.top_scrim.get();
        if ts > 0.001 {
            let g = self.grads.linear(&ctx, 0.5, 0.0, 0.5, 1.0, &[(shade(250), 0.0), (shade(220), 0.55), (shade(0), 1.0)]);
            let mut sp = dp.clone();
            sp.multiply_opacity(ts);
            sp.image(g, dz.r(0.0, 0.0, 1920.0, 190.0), gfx::full_uv(), Color32::WHITE);
        }
        let bs = self.grads.linear(&ctx, 0.5, 0.0, 0.5, 1.0, &[(shade(0), 0.0), (shade(200), 0.6), (shade(235), 1.0)]);
        dp.image(bs, dz.r(0.0, 930.0, 1920.0, 150.0), gfx::full_uv(), Color32::WHITE);

        self.paint_top_bar(&dp, &dz);
        self.paint_hints(&dp, &dz);
    }

    fn paint_row(&mut self, p: &Painter, dz: &gfx::Dz, page_y: f32) {
        let mut rp = p.clone();
        rp.multiply_opacity(self.details.row_op.get());
        let sel = self.sel as i64;
        let ids = self.visible.clone();
        // the selected tile is drawn last so it sits on top
        let mut order: Vec<usize> = (0..ids.len()).filter(|&i| (i as i64) >= sel - 2 && (i as i64) <= sel + 12).collect();
        order.sort_by_key(|&i| i == self.sel);
        for i in order {
            let id = &ids[i];
            let Some(g) = self.lib.game(id).cloned() else { continue };
            let Some(t) = self.tiles.get(id) else { continue };
            let x = t.x.get() + t.intro_x.get() + t.bounce.offset().unwrap_or(0.0);
            let s = t.scale.get();
            let op = t.op.get() * t.intro_op.get();
            if op <= 0.002 {
                continue;
            }
            let y = page_y + ROW_Y;
            let r = dz.r(x, y, TILE_W * s, TILE_H * s);
            let mut tp = rp.clone();
            tp.multiply_opacity(op);
            self.paint_tile(&tp, dz, &g, r, s);
            if self.state == super::UiState::Main {
                self.hits.push((r, Hit::Tile(i)));
            }
        }
        // one focus ring that stays put; the tiles slide underneath it
        if !ids.is_empty() {
            let fs = self.focus_scale.get();
            let mut fp = rp.clone();
            fp.multiply_opacity(self.focus_op.get());
            let (w, h) = ((SEL_W + 30.0) * fs, (SEL_H + 30.0) * fs);
            let cx = ROW_X - 15.0 + (SEL_W + 30.0) / 2.0;
            let cy = page_y + ROW_Y - 15.0 + (SEL_H + 30.0) / 2.0;
            let outer = dz.r(cx - w / 2.0, cy - h / 2.0, w, h);
            ring(&fp, outer, dz.v(31.0 * fs), dz.v(3.0 * fs), rgba(255, 255, 255, 28));
            let mid = outer.shrink(dz.v(3.0 * fs));
            ring(&fp, mid, dz.v(28.0 * fs), dz.v(3.0 * fs), rgba(255, 255, 255, 70));
            let inner = mid.shrink(dz.v(3.0 * fs));
            ring(&fp, inner, dz.v(25.0 * fs), dz.v(3.5 * fs), Color32::WHITE);
        }
    }

    /// A cover (or the game's colour with its name when there's no cover yet). `r` is in window pixels.
    pub fn paint_tile(&mut self, p: &Painter, dz: &gfx::Dz, g: &GameEntry, r: Rect, s: f32) {
        let ctx = self.ctx.clone();
        let radius = dz.v(16.0 * s);
        let mut cp = p.clone();
        if g.hidden {
            cp.multiply_opacity(0.45);
        }
        let path = if gs_core::util::exists(&g.cover_path) {
            Some(gs_core::s(&g.cover_path).to_string())
        } else if gs_core::util::exists(&g.header_path) {
            Some(gs_core::s(&g.header_path).to_string())
        } else {
            None
        };
        let pic = path.as_deref().and_then(|pp| self.images.get(pp, 520).map(|pic| (pic.tex.id(), pic.size)));
        match pic {
            Some((tex, size)) => gfx::textured(&cp, r, radius, tex, gfx::uv_fill(size, r, 0.5, 0.0), Color32::WHITE),
            None => {
                let name = g.name();
                let c1 = images::game_color(name, 0.62, 255);
                let c2 = images::game_color(name, 0.22, 255);
                let tex = self.grads.linear(&ctx, 0.0, 0.0, 1.0, 1.0, &[(c1, 0.0), (c2, 1.0)]);
                gfx::textured(&cp, r, radius, tex, gfx::full_uv(), Color32::WHITE);
                let sh = self.grads.linear(&ctx, 0.5, 0.35, 0.5, 1.0, &[([0, 0, 0, 0], 0.0), ([0, 0, 0, 170], 1.0)]);
                gfx::textured(&cp, r, radius, sh, gfx::full_uv(), Color32::WHITE);
                let o = dz.back(r.min);
                gfx::icon(&cp, dz, o.x + (18.0 + 20.0) * s, o.y + (18.0 + 26.0) * s, IC_CONTROLLER, 40.0 * s, dim(0.35));
                let t = T::new(24.0 * s).w(W::Semi).wrap((TILE_W - 36.0) * s, 6);
                let gal = gfx::layout(&cp, dz, &[(name, &t)]);
                let th = gal.size().y / dz.s;
                gfx::galley_at(&cp, dz, o.x + 18.0 * s, o.y + (TILE_H - 18.0) * s - th, gal);
            }
        }
        if g.is_ps4() {
            let o = dz.back(r.min);
            let t = T::new(15.0 * s).w(W::Bold).c(gfx::DARK_TEXT);
            let ts = gfx::measure(&cp, dz, "PS4", &t);
            let bw = ts.x + 20.0 * s;
            let bh = ts.y + 7.0 * s;
            let bx = o.x + TILE_W * s - 12.0 * s - bw;
            let by = o.y + 12.0 * s;
            gfx::boxd(&cp, dz, bx, by, bw, bh, 9.0 * s, rgba(255, 255, 255, 235), None);
            gfx::text(&cp, dz, bx + 10.0 * s, by + 3.0 * s, "PS4", &t, HAlign::Left);
        }
    }

    fn paint_info(&mut self, p: &Painter, dz: &gfx::Dz, page_y: f32) {
        let Some(g) = self.cur().cloned() else { return };
        let op = self.info_op.get() * self.details.info_op.get();
        if op <= 0.002 {
            return;
        }
        let mut ip = p.clone();
        ip.multiply_opacity(op);
        let x = ROW_X;
        let mut y = page_y + ROW_Y + SEL_H + 34.0 + self.info_y.get();

        // title: the game's logo if it has one, else its name
        let logo = if gs_core::util::exists(&g.logo_path) { self.images.get(gs_core::s(&g.logo_path), 640).map(|p| (p.tex.id(), p.size)) } else { None };
        match logo {
            Some((tex, size)) => {
                let k = (122.0 / size.y).min(560.0 / size.x);
                let (lw, lh) = (size.x * k, size.y * k);
                ip.image(tex, dz.r(x, y + 130.0 - lh, lw, lh), gfx::full_uv(), Color32::WHITE);
            }
            None => {
                let t = T::new(58.0).w(W::Semi).cut(1300.0);
                let gal = gfx::layout(&ip, dz, &[(g.name(), &t)]);
                let th = gal.size().y / dz.s;
                gfx::galley_at(&ip, dz, x, y + 130.0 - th, gal);
            }
        }
        y += 130.0;

        // meta line
        let mut parts: Vec<String> = vec![source_label(&g).to_string()];
        parts.push(match g.last_played {
            Some(lp) => format!("Last played {}", ago(lp)),
            None => "Not played yet".into(),
        });
        if g.play_minutes > 0 {
            parts.push(format!("{} played", duration_hm(g.play_minutes)));
        }
        let sc = g.sessions.len();
        if sc > 0 {
            parts.push(format!("{sc} {}", if sc == 1 { "session" } else { "sessions" }));
        }
        if !gs_core::empty(&g.developers) {
            parts.push(gs_core::s(&g.developers).to_string());
        }
        if g.hidden {
            parts.push("Hidden".into());
        }
        let meta = parts.join("   \u{00B7}   ");
        y += 14.0;
        let mt = T::new(22.0).c(dim(0.68));
        let ms = gfx::text(&ip, dz, x + 2.0, y, &meta, &mt, HAlign::Left);
        y += ms.y;

        // chips
        let chips = chips_for(&g);
        if !chips.is_empty() {
            y += 16.0;
            let mut cx = x;
            for (icon, label, good, mc) in chips {
                let w = chip(&ip, dz, cx, y, icon, &label, good, mc);
                if cx + w > x + 1300.0 {
                    break;
                }
                cx += w + 10.0;
            }
            y += 40.0;
        }

        // buttons
        y += 26.0;
        let main = self.state == super::UiState::Main;
        let play_label = if self.running {
            if self.running_game.as_deref() == Some(g.id()) {
                "Play".replace("Play", "Playing")
            } else {
                "Busy".into()
            }
        } else {
            "Play".into()
        };
        let pt = T::new(28.0).w(W::Semi).c(gfx::DARK_TEXT);
        let tw = gfx::measure(&ip, dz, &play_label, &pt).x;
        let pw = (40.0 + 24.0 + 16.0 + tw + 46.0).max(250.0);
        let hover_play = self.hover == Some(Hit::Play);
        let mut bp = ip.clone();
        if hover_play {
            bp.multiply_opacity(0.86);
        }
        let pr = gfx::boxd(&bp, dz, x, y, pw, 76.0, 38.0, Color32::WHITE, None);
        let content_w = 24.0 + 16.0 + tw;
        let cx0 = x + (pw - content_w) / 2.0;
        gfx::icon(&bp, dz, cx0 + 12.0, y + 38.0, '\u{E768}', 24.0, gfx::DARK_TEXT);
        gfx::text_vc(&bp, dz, cx0 + 40.0, y + 38.0, &play_label, &pt, HAlign::Left);
        self.hits.push((pr, Hit::Play));

        // the Xbox / PS4 switch
        let seg_t = T::new(22.0).w(W::Medium);
        let xw = gfx::measure(&ip, dz, "Xbox mode", &seg_t).x + 60.0;
        let sw = gfx::measure(&ip, dz, "PS4 mode", &seg_t).x + 60.0;
        let sx = x + pw + 22.0;
        gfx::boxd(&ip, dz, sx, y, xw + sw + 12.0, 76.0, 38.0, dim(0.13), None);
        let ps4 = g.is_ps4();
        for (i, (label, w, on, hit)) in [("Xbox mode", xw, !ps4, Hit::SegXbox), ("PS4 mode", sw, ps4, Hit::SegPs4)].into_iter().enumerate() {
            let bx = sx + 6.0 + if i == 0 { 0.0 } else { xw };
            let r = dz.r(bx, y + 6.0, w, 64.0);
            if on {
                gfx::round_rect(&ip, r, dz.v(32.0), Color32::WHITE);
            }
            gfx::text_vc(&ip, dz, bx + 30.0, y + 38.0, label, &seg_t.clone().c(if on { gfx::DARK_TEXT } else { Color32::WHITE }), HAlign::Left);
            if main {
                self.hits.push((r, hit));
            }
        }
        // the round "more" button
        let mx = sx + xw + sw + 12.0 + 22.0;
        let hover_more = self.hover == Some(Hit::More);
        let mr = gfx::boxd(&ip, dz, mx, y, 76.0, 76.0, 38.0, dim(if hover_more { 0.24 } else { 0.13 }), None);
        gfx::icon(&ip, dz, mx + 38.0, y + 38.0, '\u{E712}', 76.0 * 0.36, Color32::WHITE);
        if main {
            self.hits.push((mr, Hit::More));
        }
        y += 76.0;

        // what the controller mode means
        let hint = if ps4 {
            "PS4 mode: your controller shows up as a wired PS4 controller while this game runs. It switches back by itself when you quit."
        } else {
            "Xbox mode works with most PC games. If this game ignores your controller, switch to PS4 mode."
        };
        gfx::text(&ip, dz, x + 4.0, y + 20.0, hint, &T::new(20.0).c(dim(0.55)).wrap(980.0, 4), HAlign::Left);
    }

    fn paint_empty(&mut self, p: &Painter, dz: &gfx::Dz, page_y: f32) {
        if self.cur().is_some() {
            return;
        }
        let cy = page_y + 540.0;
        // the block is 72 + 24 + 46 + 12 + 24 + 34 + 66 tall; centre it
        let top = cy - 150.0;
        gfx::icon(p, dz, 960.0, top + 48.0, IC_CONTROLLER, 72.0, dim(0.5));
        gfx::text(p, dz, 960.0, top + 96.0 + 24.0 - 10.0, "No games yet", &T::new(46.0).w(W::Semi), HAlign::Center);
        gfx::text(p, dz, 960.0, top + 190.0, "Steam, Epic and Riot games are found by themselves. For other games, add the folder they're in.", &T::new(24.0).c(dim(0.6)), HAlign::Center);
        let t = T::new(23.0).w(W::Semi);
        let (a, b) = ("Add a game folder", "Scan again");
        let aw = gfx::measure(p, dz, a, &t).x + 76.0;
        let bw = gfx::measure(p, dz, b, &t).x + 76.0;
        let x0 = 960.0 - (aw + 16.0 + bw) / 2.0;
        let mut ap = p.clone();
        if self.hover == Some(Hit::EmptyFolder) {
            ap.multiply_opacity(0.86);
        }
        let ra = gfx::boxd(&ap, dz, x0, top + 262.0, aw, 66.0, 33.0, Color32::WHITE, None);
        gfx::text_vc(&ap, dz, x0 + aw / 2.0, top + 295.0, a, &t.clone().c(gfx::DARK_TEXT), HAlign::Center);
        let mut bp = p.clone();
        if self.hover == Some(Hit::EmptyScan) {
            bp.multiply_opacity(0.86);
        }
        let rb = gfx::boxd(&bp, dz, x0 + aw + 16.0, top + 262.0, bw, 66.0, 33.0, dim(0.15), None);
        gfx::text_vc(&bp, dz, x0 + aw + 16.0 + bw / 2.0, top + 295.0, b, &t, HAlign::Center);
        if self.state == super::UiState::Main {
            self.hits.push((ra, Hit::EmptyFolder));
            self.hits.push((rb, Hit::EmptyScan));
        }
    }

    fn paint_top_bar(&mut self, p: &Painter, dz: &gfx::Dz) {
        let title = T::new(30.0).w(W::Semi);
        let tsz = gfx::text(p, dz, ROW_X, 52.0, "GameShelf", &title, HAlign::Left);
        let count = self.count_label();
        let ct = T::new(22.0).c(dim(0.55));
        let csz = gfx::measure(p, dz, &count, &ct);
        gfx::text(p, dz, ROW_X + tsz.x + 18.0, 52.0 + tsz.y - 3.0 - csz.y, &count, &ct, HAlign::Left);

        // right side, laid out from the right edge: menu button, clock, controller chip
        let right = 1920.0 - ROW_X;
        let top = 44.0;
        let row_h = 56.0;
        let cy = top + row_h / 2.0;
        let mb = gfx::boxd(p, dz, right - 56.0, top, 56.0, 56.0, 28.0, dim(if self.hover == Some(Hit::MenuButton) { 0.24 } else { 0.13 }), None);
        gfx::icon(p, dz, right - 28.0, cy, '\u{E700}', 56.0 * 0.36, Color32::WHITE);
        if self.state == super::UiState::Main {
            self.hits.push((mb, Hit::MenuButton));
        }
        let clock = chrono::Local::now().format("%-I:%M %p").to_string();
        let clk = T::new(30.0).w(W::Medium);
        let cw = gfx::measure(p, dz, &clock, &clk).x;
        let clock_x = right - 56.0 - 28.0 - cw;
        gfx::text_vc(p, dz, clock_x, cy, &clock, &clk, HAlign::Left);

        // controller status chip
        let st = self.status_runs();
        let mut w = 20.0 + 10.0 + 12.0 + 22.0 + 10.0 + 22.0;
        let mut run_w = Vec::new();
        for (text, t) in &st {
            let m = gfx::measure(p, dz, text, t).x;
            run_w.push(m);
            w += m;
        }
        let h = 20.0 * 1.33 + 24.0;
        let chip_x = clock_x - 34.0 - w;
        let chip_y = cy - h / 2.0;
        let r = gfx::boxd(p, dz, chip_x, chip_y, w, h, 26.0, dim(0.11), None);
        self.hits.push((r, Hit::CtrlChip));
        let mut x = chip_x + 20.0;
        p.circle_filled(dz.p(x + 5.0, cy), dz.v(5.0), if self.status.good { gfx::GOOD } else { dim(0.35) });
        x += 22.0;
        gfx::icon(p, dz, x + 11.0, cy, IC_CONTROLLER, 22.0, Color32::WHITE);
        x += 32.0;
        for ((text, t), m) in st.iter().zip(run_w) {
            gfx::text_vc(p, dz, x, cy, text, t, HAlign::Left);
            x += m;
        }
    }

    fn paint_hints(&mut self, p: &Painter, dz: &gfx::Dz) {
        let det = self.details.view;
        let hints: &[(&str, &str)] = if det {
            &[("\u{2715}", "Play"), ("\u{25CB}", "Back"), ("\u{2194}", "Other games"), ("\u{25A1}", "Options")]
        } else {
            &[("\u{2715}", "Play"), ("\u{25B3}", "Controller mode"), ("\u{25A1}", "Options"), ("\u{2193}", "Game info"), ("\u{2630}", "Menu")]
        };
        let mut hp = p.clone();
        hp.multiply_opacity(self.details.hints_op.get());
        let cy = 1080.0 - 46.0 - 19.0;
        let mut x = ROW_X;
        for (sym, label) in hints {
            hp.add(egui::Shape::circle_stroke(dz.p(x + 19.0, cy), dz.v(18.0), Stroke::new(dz.v(2.0), dim(0.55))));
            gfx::text_vc(&hp, dz, x + 19.0, cy, sym, &T::new(17.0).sym(), HAlign::Center);
            let lw = gfx::text_vc(&hp, dz, x + 38.0 + 12.0, cy, label, &T::new(20.0).c(dim(0.75)), HAlign::Left).x;
            x += 38.0 + 12.0 + lw + 38.0;
        }
        let key = if det {
            "Keyboard:  \u{2191} or Esc back  \u{00B7}  \u{2190} \u{2192} other games  \u{00B7}  Enter play"
        } else {
            "Keyboard:  Enter play  \u{00B7}  \u{2193} details  \u{00B7}  Y mode  \u{00B7}  O options  \u{00B7}  Esc menu"
        };
        let kt = T::new(18.0).c(dim(0.38));
        let ks = gfx::measure(p, dz, key, &kt);
        gfx::text(p, dz, 1920.0 - ROW_X, 1080.0 - 52.0 - ks.y, key, &kt, HAlign::Right);
    }

    pub fn paint_toast(&mut self, p: &Painter, screen: Rect) {
        let op = self.toast.op.get();
        if op <= 0.002 || self.toast.text.is_empty() {
            return;
        }
        let dz = gfx::Dz::new(screen);
        let mut tp = p.clone();
        tp.set_opacity(op);
        let t = T::new(22.0).wrap(760.0 - 56.0, 8);
        let gal = gfx::layout(&tp, &dz, &[(&self.toast.text, &t)]);
        let sz = gal.size() / dz.s;
        let w = sz.x + 56.0;
        let h = sz.y + 36.0;
        let x = 1920.0 - 110.0 - w;
        let y = 1080.0 - 120.0 - h + self.toast.y.get();
        gfx::boxd(&tp, &dz, x, y, w, h, 18.0, rgba(30, 33, 41, 240), Some((1.0, dim(0.1))));
        gfx::galley_at(&tp, &dz, x + 28.0, y + 18.0, gal);
    }

    pub fn count_label(&self) -> String {
        let n = if self.visible.len() == 1 { "1 game".to_string() } else { format!("{} games", self.visible.len()) };
        if !self.search.text.is_empty() {
            return format!("{n}  \u{00B7}  \u{201C}{}\u{201D}", self.search.text);
        }
        let f = self.lib.filter();
        if f != "All" {
            return format!("{n}  \u{00B7}  {}", super::v2::filter_label(f));
        }
        n
    }
}

/// The design canvas shrunk around its centre (the home screen sinking back under an overlay).
pub fn scaled(base: gfx::Dz, k: f32) -> gfx::Dz {
    if (k - 1.0).abs() < 0.0001 {
        return base;
    }
    let s = base.s * k;
    let cx = base.ox + 960.0 * base.s;
    let cy = base.oy + 540.0 * base.s;
    gfx::Dz { s, ox: cx - 960.0 * s, oy: cy - 540.0 * s, screen: base.screen }
}

fn ring(p: &Painter, r: Rect, radius: f32, width: f32, c: Color32) {
    p.add(egui::epaint::RectShape::stroke(r, gfx::cr(radius), Stroke::new(width, c), egui::StrokeKind::Inside));
}

/// genre / year / score / size pills under the title: (icon, text, good, metacritic colour)
fn chips_for(g: &GameEntry) -> Vec<(Option<char>, String, bool, Option<Color32>)> {
    let mut v = Vec::new();
    if g.metacritic > 0 {
        let c = if g.metacritic >= 75 {
            Color32::from_rgb(102, 204, 51)
        } else if g.metacritic >= 50 {
            Color32::from_rgb(255, 204, 51)
        } else {
            Color32::from_rgb(255, 80, 80)
        };
        v.push((None, format!("{}  Metacritic", g.metacritic), false, Some(c)));
    }
    if let Some(y) = year_of(gs_core::s(&g.release_date)) {
        v.push((Some('\u{E787}'), y, false, None));
    }
    for x in g.genres.iter().take(3) {
        v.push((None, x.clone(), false, None));
    }
    if g.size_bytes > 0 {
        v.push((Some('\u{EDA2}'), gs_core::fmt::size(g.size_bytes), false, None));
    }
    if gs_core::s(&g.controller_support) == "full" {
        v.push((Some(IC_CONTROLLER), "Controller ready".into(), true, None));
    }
    v
}

/// The first 19xx / 20xx year in a text.
pub fn year_of(s: &str) -> Option<String> {
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        if (b[i] == b'1' && b[i + 1] == b'9' || b[i] == b'2' && b[i + 1] == b'0') && b[i + 2].is_ascii_digit() && b[i + 3].is_ascii_digit() {
            return Some(s[i..i + 4].to_string());
        }
    }
    None
}

/// A pill; returns its width.
#[allow(clippy::too_many_arguments)]
pub fn chip(p: &Painter, dz: &gfx::Dz, x: f32, y: f32, icon: Option<char>, label: &str, good: bool, metacritic: Option<Color32>) -> f32 {
    if let Some(c) = metacritic {
        let t = T::new(17.0).w(W::Semi).c(gfx::DARK_TEXT);
        let s = gfx::measure(p, dz, label, &t);
        let w = s.x + 25.0;
        let h = s.y + 11.0;
        gfx::boxd(p, dz, x, y, w, h, 15.0, c, None);
        gfx::text(p, dz, x + 12.0, y + 5.0, label, &t, HAlign::Left);
        return w;
    }
    // Chip(): a pill with an optional icon; accent ones are tinted blue with an outline
    let t = T::new(17.0).w(W::Medium);
    let s = gfx::measure(p, dz, label, &t);
    let iw = if icon.is_some() { 15.0 + 8.0 } else { 0.0 };
    let w = 14.0 + iw + s.x + 15.0;
    let h = s.y + 13.0;
    let a = gfx::ACCENT;
    if good {
        gfx::boxd(p, dz, x, y, w, h, 15.0, rgba(a[0], a[1], a[2], 60), Some((1.0, rgba(a[0], a[1], a[2], 120))));
    } else {
        gfx::boxd(p, dz, x, y, w, h, 15.0, dim(0.10), None);
    }
    let mut tx = x + 14.0;
    if let Some(ic) = icon {
        gfx::icon(p, dz, tx + 7.5, y + 6.0 + s.y / 2.0 + 1.0, ic, 15.0, Color32::WHITE);
        tx += iw;
    }
    gfx::text(p, dz, tx, y + 6.0, label, &t, HAlign::Left);
    w
}

#[allow(dead_code)]
fn _stops(_s: &[Stop]) {}
