//! The game page you scroll down into (like a PS5 game hub): stats, play activity, store info and
//! screenshots (MainWindowDetails.cs).

use super::anim::{Ease, Tween};
use super::gfx::{self, dim, HAlign, T, W};
use super::home::{ago, chip, source_label};
use super::{App, Hit, ROW_X};
use crate::sys::{self, Snd};
use chrono::{Datelike, Local, TimeZone};
use egui::{Color32, Painter, Stroke};
use gs_core::GameEntry;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const DETAILS_TOP: f32 = 1000.0;
const DETAILS_SHIFT: f32 = 852.0;
const PANEL_W: f32 = 1920.0 - 2.0 * ROW_X;

/// Folder facts (version, install date, free space) read in the background.
#[derive(Clone, Default)]
pub struct LocalFacts {
    pub exists: bool,
    pub version: Option<String>,
    pub drive: Option<String>,
    pub installed: Option<chrono::DateTime<Local>>,
    pub free: u64,
    pub total: u64,
}

fn read_facts(g: &GameEntry) -> LocalFacts {
    let mut f = LocalFacts::default();
    let dir = gs_core::s(&g.install_dir);
    f.exists = !dir.is_empty() && std::path::Path::new(dir).is_dir();
    if !f.exists {
        return f;
    }
    f.version = sys::game_info::version(g);
    f.installed = sys::game_info::installed_on(g);
    let root = sys::shell::path_root(dir);
    f.drive = Some(root.trim_end_matches('\\').to_string());
    if let Some((total, free)) = sys::shell::disk_space(&root) {
        f.total = total;
        f.free = free;
    }
    f
}

pub struct DetailsState {
    pub view: bool,
    pub page_y: Tween,
    pub dim_scrim: Tween,
    pub top_scrim: Tween,
    pub row_op: Tween,
    pub info_op: Tween,
    pub hero_shift: Tween,
    pub hints_op: Tween,
    /// the whole panel (dims while flicking between games)
    pub panel_op: Tween,
    /// when the page was built; the cards and bars animate from here
    pub built_at: Instant,
    pub animate_in: bool,
    pub due: Option<Instant>,
    pub facts: HashMap<String, LocalFacts>,
    pub pending: HashSet<String>,
    /// screenshots fade in once loaded
    shot_seen: HashMap<String, Instant>,
}

impl DetailsState {
    pub fn new() -> Self {
        DetailsState {
            view: false,
            page_y: Tween::new(0.0),
            dim_scrim: Tween::new(0.0),
            top_scrim: Tween::new(0.0),
            row_op: Tween::new(1.0),
            info_op: Tween::new(1.0),
            hero_shift: Tween::new(0.0),
            hints_op: Tween::new(1.0),
            panel_op: Tween::new(1.0),
            built_at: Instant::now(),
            animate_in: false,
            due: None,
            facts: HashMap::new(),
            pending: HashSet::new(),
            shot_seen: HashMap::new(),
        }
    }

    /// The page was rebuilt without the entrance animation (UpdateDetails(false)).
    pub fn rebuilt(&mut self) {
        self.built_at = Instant::now();
        self.animate_in = false;
        self.shot_seen.clear();
        self.panel_op.from_to(0.3, 1.0, 260, 0, Ease::Linear);
    }
}

impl App {
    pub fn preload_facts(&mut self) {
        if self.snapshotting() {
            // snapshots read them right away so the picture is complete
            for g in &self.lib.games {
                self.details.facts.insert(g.id().to_string(), read_facts(g));
            }
            return;
        }
        let games: Vec<GameEntry> = self.lib.games.iter().filter(|g| !self.details.facts.contains_key(g.id())).cloned().collect();
        self.spawn(
            move || games.iter().map(|g| (g.id().to_string(), read_facts(g))).collect::<Vec<_>>(),
            |a, list| {
                for (k, v) in list {
                    a.details.facts.insert(k, v);
                }
            },
        );
    }

    fn facts(&mut self, g: &GameEntry) -> Option<LocalFacts> {
        if let Some(f) = self.details.facts.get(g.id()) {
            return Some(f.clone());
        }
        if self.details.pending.insert(g.id().to_string()) {
            let gg = g.clone();
            let id = g.id().to_string();
            self.spawn(
                move || read_facts(&gg),
                move |a, f| {
                    a.details.pending.remove(&id);
                    a.details.facts.insert(id.clone(), f);
                    if a.details.view && a.is_cur(&id) {
                        a.details.rebuilt();
                    }
                },
            );
        }
        None
    }

    pub fn show_details(&mut self, on: bool) {
        if on && self.cur().is_none() {
            return;
        }
        if on == self.details.view {
            return;
        }
        self.details.view = on;
        if on {
            self.stop_trailer();
        } else {
            self.after(0, |a| a.schedule_trailer());
        }
        if on {
            self.details.built_at = Instant::now();
            self.details.animate_in = true;
            self.details.shot_seen.clear();
            self.details.due = None;
            self.details.panel_op.set(1.0);
        }
        self.sfx(if on { Snd::Open } else { Snd::Close });
        let d = &mut self.details;
        d.page_y.to(if on { -DETAILS_SHIFT } else { 0.0 }, 620, Ease::Smooth);
        d.dim_scrim.to(if on { 0.78 } else { 0.0 }, 520, Ease::Smooth);
        d.top_scrim.to(if on { 1.0 } else { 0.0 }, 420, Ease::Smooth);
        d.info_op.to(if on { 0.0 } else { 1.0 }, if on { 260 } else { 520 }, Ease::Smooth);
        d.row_op.to(if on { 0.0 } else { 1.0 }, if on { 300 } else { 520 }, Ease::Smooth);
        // the artwork moves up a little (at least 80 px of the real window, like version 2)
        let win_h = self.ctx.content_rect().height();
        let shift = if on { -(80.0f32).max(win_h * 0.1) } else { 0.0 };
        d.hero_shift.to(shift, 760, Ease::Smooth);
        d.hints_op.from_to(0.0, 1.0, 300, 0, Ease::Smooth);
    }

    /// Flicking through games on the info page rebuilds it once you settle, not on every step.
    pub fn schedule_details(&mut self) {
        self.details.panel_op.to(0.35, 120, Ease::Linear);
        self.details.due = Some(Instant::now() + Duration::from_millis(130));
        self.after(130, |a| {
            if a.details.due.is_some_and(|t| Instant::now() >= t) {
                a.details.due = None;
                if a.details.view {
                    a.details.rebuilt();
                }
            }
        });
    }

    pub fn measure_sizes(&mut self) {
        if self.snapshotting() {
            return;
        }
        let games: Vec<(String, String)> = self
            .lib
            .games
            .iter()
            .filter(|g| !gs_core::empty(&g.install_dir))
            .filter(|g| !(g.size_bytes > 0 && g.size_checked.is_some_and(|c| (gs_core::utc_now() - c).num_milliseconds() as f64 / 86_400_000.0 < 3.0)))
            .map(|g| (g.id().to_string(), gs_core::s(&g.install_dir).to_string()))
            .collect();
        if games.is_empty() {
            return;
        }
        let ui = self.ui_sender();
        self.run_bg(move || {
            let n = games.len();
            for (i, (id, dir)) in games.into_iter().enumerate() {
                let size = if std::path::Path::new(&dir).is_dir() { sys::game_info::folder_size(&dir) } else { 0 };
                let last = i + 1 == n;
                ui.send(move |a| {
                    if size > 0 {
                        if let Some(g) = a.lib.game_mut(&id) {
                            g.size_bytes = size;
                            g.size_checked = Some(gs_core::utc_now());
                            a.sizes_changed = true;
                        }
                        if a.is_cur(&id) {
                            a.update_info();
                            if a.details.view {
                                a.details.rebuilt();
                            }
                        }
                    }
                    if last && a.sizes_changed {
                        a.sizes_changed = false;
                        a.save();
                    }
                });
            }
        });
    }

    pub fn details_click_shot(&mut self, i: usize) {
        let Some(g) = self.cur() else { return };
        let shots: Vec<String> = g.screenshots.iter().filter(|s| gs_core::util::file_exists(s)).take(4).cloned().collect();
        if let Some(p) = shots.get(i) {
            sys::shell::open_file(p);
        }
    }

    pub fn details_click_files(&mut self) {
        let Some(g) = self.cur() else { return };
        let dir = gs_core::s(&g.install_dir).to_string();
        if !dir.is_empty() && std::path::Path::new(&dir).is_dir() {
            sys::shell::open_folder(&dir);
        }
    }

    // ------------------------------------------------------------------------------------------ drawing

    pub fn paint_details(&mut self, p: &Painter, dz: &gfx::Dz, top: f32) {
        // nothing to draw while the page is out of sight
        if !self.details.view && self.details.page_y.get() > -1.0 {
            return;
        }
        let Some(g) = self.cur().cloned() else { return };
        let facts = self.facts(&g);
        let mut pp = p.clone();
        pp.multiply_opacity(self.details.panel_op.get());
        let p = &pp;
        let t0 = self.details.built_at;
        let anim_in = self.details.animate_in;
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        // the entrance of element k (cards, then about, activity and the bottom row)
        let enter = |k: usize| -> (f32, f32) {
            if !anim_in {
                return (1.0, 0.0);
            }
            let delay = 160.0 + k as f32 * 45.0;
            let op = ((ms - delay) / 380.0).clamp(0.0, 1.0);
            let mv = ((ms - delay) / 520.0).clamp(0.0, 1.0);
            if mv < 1.0 {
                super::anim::mark_moving();
            }
            (op, 30.0 * (1.0 - Ease::Smooth.apply(mv)))
        };
        let x0 = ROW_X;
        let mut y = top;

        // ---------- row 1: stat cards
        let sessions = g.sessions.clone();
        let mut cards: Vec<StatCard> = Vec::new();
        cards.push(StatCard {
            icon: '\u{E916}',
            title: "Time played".into(),
            value: if g.play_minutes > 0 { gs_core::fmt::duration(g.play_minutes) } else { "Not yet".into() },
            sub: Some(if !sessions.is_empty() {
                format!("{}{}", sessions.len(), if sessions.len() == 1 { " session" } else { " sessions" })
            } else if g.play_minutes > 0 {
                "Tracked by GameShelf".into()
            } else {
                "Play from GameShelf to track it".into()
            }),
            bar: None,
        });
        cards.push(StatCard {
            icon: '\u{E823}',
            title: "Last played".into(),
            value: match g.last_played {
                Some(lp) => capital(&ago(lp)),
                None => "Never".into(),
            },
            sub: Some(match g.last_played {
                Some(lp) => gs_core::to_local(lp).format("%a, %b %-d  \u{00B7}  %-I:%M %p").to_string(),
                None => "Ready when you are".into(),
            }),
            bar: None,
        });
        if !sessions.is_empty() {
            let avg = sessions.iter().map(|s| s.minutes as f64).sum::<f64>() / sessions.len() as f64;
            let longest = sessions.iter().map(|s| s.minutes).max().unwrap_or(0);
            cards.push(StatCard {
                icon: '\u{E9D2}',
                title: "Average session".into(),
                value: gs_core::fmt::duration(avg.round_ties_even() as i64),
                sub: Some(format!("Longest  {}", gs_core::fmt::duration(longest as i64))),
                bar: None,
            });
        } else {
            let added = if g.added != gs_core::dates::min_value() {
                gs_core::to_local(g.added)
            } else {
                facts.as_ref().and_then(|f| f.installed).unwrap_or_else(Local::now)
            };
            cards.push(StatCard { icon: '\u{E787}', title: "In your library".into(), value: added.format("%b %-d, %Y").to_string(), sub: Some("Added to GameShelf".into()), bar: None });
        }
        let mut ranked: Vec<&GameEntry> = self.lib.games.iter().filter(|x| x.play_minutes > 0).collect();
        ranked.sort_by_key(|x| std::cmp::Reverse(x.play_minutes));
        let total_all: i64 = ranked.iter().map(|x| x.play_minutes).sum();
        let rank = ranked.iter().position(|x| x.id() == g.id()).map(|i| i + 1).unwrap_or(0);
        cards.push(StatCard {
            icon: '\u{E734}',
            title: "Library rank".into(),
            value: if rank > 0 { format!("#{rank}") } else { "\u{2014}".into() },
            sub: Some(if rank > 0 {
                format!("{}% of all your play time", gs_core::fmt::net_round(100.0 * g.play_minutes as f64 / total_all.max(1) as f64, 0))
            } else {
                format!("of {} games", self.lib.games.len())
            }),
            bar: None,
        });
        let size_text = if g.size_bytes > 0 {
            gs_core::fmt::size(g.size_bytes)
        } else if facts.as_ref().is_none_or(|f| f.exists) {
            "Measuring\u{2026}".into()
        } else {
            "\u{2014}".into()
        };
        let (drive_text, bar) = match &facts {
            Some(f) if f.total > 0 => {
                let used = 1.0 - f.free as f64 / f.total.max(1) as f64;
                (Some(format!("{}  \u{00B7}  {} free", f.drive.clone().unwrap_or_default(), gs_core::fmt::size(f.free as i64))), Some(used))
            }
            _ => (None, None),
        };
        cards.push(StatCard { icon: '\u{EDA2}', title: "Size on disk".into(), value: size_text, sub: drive_text, bar });

        let n = 5.0;
        let card_w = (PANEL_W - 4.0 * 24.0) / n;
        for (i, c) in cards.iter().enumerate() {
            let (op, dy) = enter(i);
            let mut cp = p.clone();
            cp.multiply_opacity(op);
            self.paint_stat_card(&cp, dz, x0 + i as f32 * (card_w + 24.0), y + dy, card_w, c);
        }
        y += 172.0;

        // ---------- row 2: about + play activity
        y += 22.0;
        {
            let (op, dy) = enter(cards.len());
            let mut cp = p.clone();
            cp.multiply_opacity(op);
            self.paint_about(&cp, dz, x0, y + dy, 1040.0, 380.0, &g, facts.as_ref());
        }
        {
            let (op, dy) = enter(cards.len() + 1);
            let mut cp = p.clone();
            cp.multiply_opacity(op);
            self.paint_activity(&cp, dz, x0 + 1040.0 + 24.0, y + dy, PANEL_W - 1064.0, 380.0, &g, ms);
        }
        y += 380.0;

        // ---------- row 3: screenshots (or game files when there are none)
        y += 22.0;
        let (op, dy) = enter(cards.len() + 2);
        let mut cp = p.clone();
        cp.multiply_opacity(op);
        let shots: Vec<String> = g.screenshots.iter().filter(|s| gs_core::util::file_exists(s)).take(4).cloned().collect();
        if !shots.is_empty() {
            let ls = gfx::text(&cp, dz, x0, y + dy, "Screenshots", &T::new(24.0).w(W::Semi), HAlign::Left);
            let sy = y + dy + ls.y + 14.0;
            let sw = (PANEL_W - 3.0 * 24.0) / 4.0;
            for (i, path) in shots.iter().enumerate() {
                let sx = x0 + i as f32 * (sw + 24.0);
                let r = dz.r(sx, sy, sw, 190.0);
                gfx::round_rect(&cp, r, dz.v(20.0), dim(0.06));
                let pic = self.images.get(path, 640).map(|pc| (pc.tex.id(), pc.size));
                if let Some((tex, size)) = pic {
                    let seen = *self.details.shot_seen.entry(path.clone()).or_insert_with(Instant::now);
                    let f = (seen.elapsed().as_secs_f32() * 1000.0 / 300.0).clamp(0.0, 1.0);
                    if f < 1.0 {
                        super::anim::mark_moving();
                    }
                    let uv = gfx::uv_fill(size, r, 0.5, 0.5);
                    gfx::textured(&cp, r, dz.v(20.0), tex, uv, Color32::from_white_alpha((f * 255.0) as u8));
                }
                cp.add(egui::epaint::RectShape::stroke(r, gfx::cr(dz.v(20.0)), Stroke::new(dz.v(1.0).max(0.6), dim(0.10)), egui::StrokeKind::Inside));
                self.hits.push((r, Hit::DetailsShot(i)));
            }
        } else {
            let r = self.paint_files(&cp, dz, x0, y + dy, PANEL_W, 232.0, &g);
            self.hits.push((r, Hit::DetailsFiles));
        }
    }

    fn glass(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, h: f32) {
        let ctx = self.ctx.clone();
        let tex = self.grads.linear(&ctx, 0.0, 0.0, 0.0, 1.0, &[([30, 34, 44, 200], 0.0), ([18, 20, 27, 185], 1.0)]);
        let r = dz.r(x, y, w, h);
        gfx::textured(p, r, dz.v(26.0), tex, gfx::full_uv(), Color32::WHITE);
        p.add(egui::epaint::RectShape::stroke(r, gfx::cr(dz.v(26.0)), Stroke::new(dz.v(1.0).max(0.6), dim(0.10)), egui::StrokeKind::Inside));
    }

    fn paint_stat_card(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, c: &StatCard) {
        self.glass(p, dz, x, y, w, 172.0);
        let ix = x + 28.0;
        let iw = w - 56.0;
        let mut cy = y + 24.0;
        cy += gfx::text(p, dz, ix, cy, &c.title, &T::new(18.0).w(W::Medium).c(dim(0.55)).cut(iw), HAlign::Left).y;
        cy += 6.0;
        cy += gfx::text(p, dz, ix, cy, &c.value, &T::new(40.0).w(W::Semi).cut(iw), HAlign::Left).y;
        if let Some(s) = &c.sub {
            if !s.is_empty() {
                cy += 4.0;
                cy += gfx::text(p, dz, ix, cy, s, &T::new(17.0).c(dim(0.55)).cut(iw), HAlign::Left).y;
            }
        }
        if let Some(used) = c.bar {
            cy += 8.0;
            gfx::round_rect(p, dz.r(ix, cy, iw, 5.0), dz.v(3.0), dim(0.14));
            let a = used.max(0.02);
            let b = (1.0 - used).max(0.02);
            let fw = iw * (a / (a + b)) as f32;
            let ctx = self.ctx.clone();
            let ac = gfx::ACCENT;
            let ac2 = gfx::ACCENT2;
            let tex = self.grads.angle(&ctx, [ac[0], ac[1], ac[2], 255], [ac2[0], ac2[1], ac2[2], 255], 0.0);
            gfx::textured(p, dz.r(ix, cy, fw, 5.0), dz.v(3.0), tex, gfx::full_uv(), Color32::WHITE);
        }
        // the icon sits at the top right of the content
        let ih = gfx::measure(p, dz, &c.icon.to_string(), &T::new(22.0).icon()).y;
        gfx::text(p, dz, x + w - 28.0, y + 24.0, &c.icon.to_string(), &T::new(22.0).icon().c(gfx::rgb(gfx::ACCENT)), HAlign::Right);
        let _ = ih;
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_about(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, h: f32, g: &GameEntry, lf: Option<&LocalFacts>) {
        self.glass(p, dz, x, y, w, h);
        let ix = x + 28.0;
        let iw = w - 56.0;
        let top = y + 24.0;
        let bottom = y + h - 24.0;

        // head
        let lt = T::new(24.0).w(W::Semi);
        let ls = gfx::measure(p, dz, "About", &lt);
        let head_h = if g.metacritic > 0 { ls.y.max(40.0) } else { ls.y };
        gfx::text(p, dz, ix, top + (head_h - ls.y) / 2.0, "About", &lt, HAlign::Left);
        if g.metacritic > 0 {
            let c = if g.metacritic >= 75 {
                Color32::from_rgb(102, 204, 51)
            } else if g.metacritic >= 50 {
                Color32::from_rgb(255, 204, 51)
            } else {
                Color32::from_rgb(255, 80, 80)
            };
            let bx = ix + iw - 50.0;
            let by = top + (head_h - 40.0) / 2.0;
            gfx::boxd(p, dz, bx, by, 50.0, 40.0, 10.0, c, None);
            gfx::text_vc(p, dz, bx + 25.0, by + 20.0, &g.metacritic.to_string(), &T::new(21.0).w(W::Bold).c(gfx::DARK_TEXT), HAlign::Center);
            gfx::text_vc(p, dz, bx - 12.0, by + 20.0, "Metacritic", &T::new(17.0).c(dim(0.55)), HAlign::Right);
        }
        let mut cy = top + head_h;

        // description (three lines at most)
        let has_desc = !gs_core::empty(&g.description);
        let desc = if has_desc {
            gs_core::s(&g.description).to_string()
        } else if self.lib.fetch_artwork {
            "No store description for this game.".to_string()
        } else {
            "Turn on \u{201C}Download artwork & game info\u{201D} in Settings to see a description, genres and screenshots.".to_string()
        };
        cy += 12.0;
        let dt = T::new(20.0).c(dim(if has_desc { 0.82 } else { 0.5 })).wrap(iw, 3).lh(30.0);
        cy += gfx::text(p, dz, ix, cy, &desc, &dt, HAlign::Left).y.min(90.0);

        // facts, three to a row
        cy += 18.0;
        let genre = if g.genres.is_empty() { "\u{2014}".to_string() } else { g.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", ") };
        let installed = lf.and_then(|f| f.installed).map(|d| d.format("%b %-d, %Y").to_string()).unwrap_or_else(|| "\u{2014}".into());
        let version = non_empty(lf.and_then(|f| f.version.clone()).as_deref());
        let list = [
            ("Developer", non_empty(g.developers.as_deref())),
            ("Publisher", non_empty(g.publishers.as_deref())),
            ("Released", non_empty(g.release_date.as_deref())),
            ("Genre", genre),
            ("Installed", installed),
            ("Version", version),
        ];
        let colw = iw / 3.0;
        let mut row_h: f32 = 0.0;
        for (i, (k, v)) in list.iter().enumerate() {
            if i > 0 && i % 3 == 0 {
                cy += row_h;
                row_h = 0.0;
            }
            let fx = ix + (i % 3) as f32 * colw;
            let fw = colw - 24.0;
            let kh = gfx::text(p, dz, fx, cy, k, &T::new(16.0).w(W::Medium).c(dim(0.48)).cut(fw), HAlign::Left).y;
            let vh = gfx::text(p, dz, fx, cy + kh, v, &T::new(20.0).w(W::Medium).c(dim(0.92)).cut(fw), HAlign::Left).y;
            row_h = row_h.max(kh + vh + 12.0);
        }

        // chips along the bottom (one row; the rest is cut off like version 2's 40 px high wrap panel)
        let mut chips: Vec<(Option<char>, String, bool)> = Vec::new();
        match gs_core::s(&g.controller_support) {
            "full" => chips.push((Some('\u{E7FC}'), "Full controller support".into(), true)),
            "partial" => chips.push((Some('\u{E7FC}'), "Partial controller support".into(), true)),
            _ => {}
        }
        chips.push((Some('\u{E7FC}'), if g.is_ps4() { "Starts in PS4 mode".into() } else { "Starts in Xbox mode".into() }, false));
        for f in g.features.iter().take(4) {
            chips.push((None, f.clone(), false));
        }
        let ch = gfx::measure(p, dz, "Ag", &T::new(17.0).w(W::Medium)).y + 13.0;
        let chip_y = bottom - ch;
        let clip = p.with_clip_rect(dz.r(ix, chip_y - 1.0, iw, ch + 2.0).intersect(p.clip_rect()));
        let mut cx = ix;
        for (icon, label, accent) in chips {
            // measure first: a chip that doesn't fit wraps to a row that's cut off
            let probe = p.with_clip_rect(egui::Rect::NOTHING);
            let cw = chip(&probe, dz, 0.0, 0.0, icon, &label, accent, None);
            if cx > ix && cx + cw > ix + iw {
                break;
            }
            chip(&clip, dz, cx, chip_y, icon, &label, accent, None);
            cx += cw + 10.0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_activity(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, h: f32, g: &GameEntry, ms: f32) {
        self.glass(p, dz, x, y, w, h);
        let ix = x + 28.0;
        let iw = w - 56.0;
        let top = y + 24.0;
        let bottom = y + h - 24.0;
        let today = Local::now().date_naive();
        let mut per_day = [0i64; 14];
        for s in &g.sessions {
            let d = gs_core::to_local(s.start).date_naive();
            let idx = 13 - (today - d).num_days();
            if (0..14).contains(&idx) {
                per_day[idx as usize] += s.minutes as i64;
            }
        }
        let two_weeks: i64 = per_day.iter().sum();
        let lt = T::new(24.0).w(W::Semi);
        let hs = gfx::text(p, dz, ix, top, "Play activity", &lt, HAlign::Left);
        gfx::text_vc(p, dz, ix + iw, top + hs.y / 2.0, &format!("Last 14 days  \u{00B7}  {}", gs_core::fmt::duration(two_weeks)), &T::new(17.0).c(dim(0.55)), HAlign::Right);
        let body_top = top + hs.y;

        if g.sessions.is_empty() {
            let t1 = T::new(44.0).icon().c(dim(0.3));
            let t2 = T::new(20.0).w(W::Medium);
            let t3 = T::new(18.0).c(dim(0.5));
            let a = "Your play history shows up here";
            let b = "after you play this game from GameShelf.";
            let h1 = gfx::measure(p, dz, "\u{E9D2}", &t1).y;
            let h2 = gfx::measure(p, dz, a, &t2).y;
            let h3 = gfx::measure(p, dz, b, &t3).y;
            let total = h1 + 14.0 + h2 + 4.0 + h3;
            let cx = ix + iw / 2.0;
            let mut cy = body_top + ((bottom - body_top) - total) / 2.0;
            gfx::text(p, dz, cx, cy, "\u{E9D2}", &t1, HAlign::Center);
            cy += h1 + 14.0;
            gfx::text(p, dz, cx, cy, a, &t2, HAlign::Center);
            cy += h2 + 4.0;
            gfx::text(p, dz, cx, cy, b, &t3, HAlign::Center);
            return;
        }

        let max = per_day.iter().copied().max().unwrap_or(0).max(30);
        let chart_top = body_top + 20.0;
        let label_top = bottom - 30.0;
        let base = label_top; // bottom of the bars' row
        let _ = chart_top;
        // faint guide lines
        for l in 1..=3 {
            let ly = base - 230.0 * l as f32 / 3.0;
            p.rect_filled(dz.r(ix, ly - 1.0, iw, 1.0), 0.0, dim(0.06));
        }
        let colw = iw / 14.0;
        let ctx = self.ctx.clone();
        let a1 = gfx::ACCENT2;
        let a2 = gfx::ACCENT;
        let grad = self.grads.linear(&ctx, 0.5, 0.0, 0.5, 1.0, &[([a1[0], a1[1], a1[2], 255], 0.0), ([a2[0], a2[1], a2[2], 255], 1.0)]);
        for (i, &mins) in per_day.iter().enumerate() {
            let day = today - chrono::Days::new((13 - i) as u64);
            let is_today = i == 13;
            let full_h = if mins <= 0 { 4.0 } else { (230.0 * mins as f32 / max as f32).max(10.0) };
            // bars grow up from the bottom, one after another
            let t = ((ms - 300.0 - i as f32 * 25.0) / 600.0).clamp(0.0, 1.0);
            if t < 1.0 {
                super::anim::mark_moving();
            }
            let k = Ease::Smooth.apply(t);
            let bh = full_h * k;
            let cx = ix + colw * (i as f32 + 0.5);
            let mut label_h = 0.0;
            if mins > 0 {
                let lt = T::new(12.0).c(dim(0.6));
                let ls = gfx::measure(p, dz, &gs_core::fmt::duration(mins), &lt);
                label_h = ls.y + 4.0;
                gfx::text(p, dz, cx, base - full_h - label_h, &gs_core::fmt::duration(mins), &lt, HAlign::Center);
            }
            let _ = label_h;
            if bh > 0.05 {
                let r = dz.r(cx - 11.0, base - bh, 22.0, bh);
                let cr = egui::CornerRadius { nw: dz.v(7.0).round() as u8, ne: dz.v(7.0).round() as u8, sw: dz.v(3.0).round() as u8, se: dz.v(3.0).round() as u8 };
                if mins <= 0 {
                    p.add(egui::epaint::RectShape::filled(r, cr, dim(0.12)));
                } else if is_today {
                    p.add(egui::epaint::RectShape::filled(r, cr, Color32::WHITE));
                } else {
                    p.add(egui::epaint::RectShape::filled(r, cr, Color32::WHITE).with_texture(grad, gfx::full_uv()));
                }
            }
            let letter: String = day_name(day.weekday()).chars().take(1).collect();
            let dt = if is_today { T::new(15.0).w(W::Semi) } else { T::new(15.0).c(dim(0.45)) };
            let ds = gfx::measure(p, dz, &letter, &dt);
            gfx::text(p, dz, cx, bottom - ds.y, &letter, &dt, HAlign::Center);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_files(&mut self, p: &Painter, dz: &gfx::Dz, x: f32, y: f32, w: f32, h: f32, g: &GameEntry) -> egui::Rect {
        self.glass(p, dz, x, y, w, h);
        let ix = x + 28.0;
        let iw = w - 56.0;
        let mut cy = y + 24.0;
        cy += gfx::text(p, dz, ix, cy, "Game files", &T::new(24.0).w(W::Semi), HAlign::Left).y;
        cy += 16.0;
        let target = gs_core::s(&g.launch_target);
        let uri = target.contains("://");
        let rows = [
            ("Starts with", if uri { format!("{} launcher", source_label(g)) } else { gs_core::exes::file_name(target) }),
            ("Folder", non_empty(g.install_dir.as_deref())),
            ("Store", format!("{}{}", source_label(g), if gs_core::empty(&g.steam_app_id) { String::new() } else { format!("  \u{00B7}  App {}", gs_core::s(&g.steam_app_id)) })),
            ("Controller", if g.is_ps4() { "PS4 mode (virtual DualShock 4)".into() } else { "Xbox mode (virtual Xbox controller)".into() }),
        ];
        let colw = iw / 2.0;
        let mut row_h: f32 = 0.0;
        for (i, (k, v)) in rows.iter().enumerate() {
            if i > 0 && i % 2 == 0 {
                cy += row_h;
                row_h = 0.0;
            }
            let fx = ix + (i % 2) as f32 * colw;
            let fw = colw - 30.0;
            let kh = gfx::text(p, dz, fx, cy, k, &T::new(16.0).w(W::Medium).c(dim(0.48)).cut(fw), HAlign::Left).y;
            let vh = gfx::text(p, dz, fx, cy + kh, v, &T::new(20.0).w(W::Medium).c(dim(0.92)).cut(fw), HAlign::Left).y;
            row_h = row_h.max(kh + vh + 14.0);
        }
        dz.r(x, y, w, h)
    }
}

struct StatCard {
    icon: char,
    title: String,
    value: String,
    sub: Option<String>,
    bar: Option<f64>,
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn non_empty(s: Option<&str>) -> String {
    match s {
        Some(x) if !x.trim().is_empty() => x.to_string(),
        _ => "\u{2014}".into(),
    }
}

fn day_name(d: chrono::Weekday) -> &'static str {
    match d {
        chrono::Weekday::Mon => "Mon",
        chrono::Weekday::Tue => "Tue",
        chrono::Weekday::Wed => "Wed",
        chrono::Weekday::Thu => "Thu",
        chrono::Weekday::Fri => "Fri",
        chrono::Weekday::Sat => "Sat",
        chrono::Weekday::Sun => "Sun",
    }
}

#[allow(dead_code)]
fn _tz() -> chrono::DateTime<Local> {
    Local.timestamp_opt(0, 0).single().unwrap_or_else(Local::now)
}
