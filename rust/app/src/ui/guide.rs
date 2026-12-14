//! "How GameShelf works": a few pages shown the first time GameShelf opens, and from Menu → Help.

use super::anim::{Ease, Tween};
use super::gfx::{self, dim, HAlign, T, W};
use super::menus::OvBody;
use super::{App, Cmd, Hit, OvAnim, UiState};
use crate::sys::Snd;
use egui::{Color32, Painter};

pub struct GuideView {
    pub page: usize,
    /// the page's text fades in when it changes
    pub fade: Tween,
}

/// A run of text: (text, highlighted).
type Run = (&'static str, bool);

struct Page {
    icon: char,
    title: &'static str,
    body: &'static [Run],
    controls: bool,
}

const PAGES: [Page; 4] = [
    Page {
        icon: '\u{E7FC}',
        title: "Welcome to GameShelf",
        body: &[
            ("All your PC games on one shelf, made for playing from the couch. Use a controller, the keyboard or the mouse: ", false),
            ("whatever is closest.", true),
        ],
        controls: true,
    },
    Page {
        icon: '\u{E8F1}',
        title: "Add your games",
        body: &[
            ("Steam, Epic Games and Riot games ", false),
            ("show up by themselves.", true),
            ("\n\nGames installed somewhere else? Open ", false),
            ("Menu \u{2192} Library \u{2192} Game folders \u{2192} Add a folder", true),
            (" and choose the folder your games are in, like D:\\Games. GameShelf adds the games in it and leaves other programs out.", false),
            ("\n\nJust one game? ", false),
            ("Menu \u{2192} Library \u{2192} Add a game", true),
            (", then choose its .exe file.", false),
            ("\n\nGames you install later appear by themselves.", false),
        ],
        controls: false,
    },
    Page {
        icon: '\u{E768}',
        title: "Play",
        body: &[
            ("Pick a game and press ", false),
            ("\u{2715} / Enter", true),
            (" to play. GameShelf steps aside while you play and comes back when you quit.", false),
            ("\n\nPress ", false),
            ("Down", true),
            (" for a game's details and screenshots, and ", false),
            ("\u{25FB} / O", true),
            (" for its options: rename it, change its cover, restore saves or uninstall it.", false),
            ("\n\nXbox and most other controllers just work. For a PlayStation controller, install the free ", false),
            ("DS4Windows", true),
            (" app: GameShelf then plays each game in ", false),
            ("Xbox mode", true),
            (" (works with most games) or ", false),
            ("PS4 mode", true),
            (" (PlayStation buttons in games that have them). Switch with \u{25B3} / Y.", false),
        ],
        controls: false,
    },
    Page {
        icon: '\u{E713}',
        title: "Open it from anywhere",
        body: &[
            ("In ", false),
            ("Menu \u{2192} Settings", true),
            (" you can choose a ", false),
            ("controller shortcut", true),
            (" or a ", false),
            ("keyboard shortcut", true),
            (" that opens GameShelf from anywhere, and have it start with Windows. While you play, the shortcut pauses so the game gets those buttons.", false),
            ("\n\nGameShelf keeps itself up to date.", false),
            ("\n\nYou can read this again any time from ", false),
            ("Menu \u{2192} Help", true),
            (".", false),
        ],
        controls: false,
    },
];

/// (what it does, controller, keyboard)
const CONTROLS: [(&str, &str, &str); 7] = [
    ("Move", "Left stick or D-pad", "Arrow keys"),
    ("Play / select", "\u{2715}   (A on Xbox)", "Enter"),
    ("Back", "\u{25CB}   (B)", "Esc"),
    ("Game options", "\u{25FB}   (X)", "O"),
    ("Xbox / PS4 mode", "\u{25B3}   (Y)", "Y"),
    ("Menu", "Options   (\u{2261} on Xbox)", "Esc on the home screen"),
    ("Search", "Menu \u{2192} Search", "Just start typing"),
];

const CARD_W: f32 = 1180.0;

impl App {
    /// Shows the guide from its first page.
    pub fn show_guide(&mut self) {
        self.state = UiState::Guide;
        let mut fade = Tween::new(0.0);
        fade.from_to(0.0, 1.0, 300, 120, Ease::Linear);
        self.show_overlay(OvBody::Guide(GuideView { page: 0, fade }), OvAnim::Zoom);
    }

    /// Shows the guide once, the first time GameShelf opens.
    pub fn guide_first_time(&mut self) {
        if self.lib.guide_seen || self.snapshotting() {
            return;
        }
        self.after(900, |a| {
            if a.state == UiState::Main && !a.running && !a.lib.guide_seen {
                a.show_guide();
            }
        });
    }

    fn guide_view(&mut self) -> Option<&mut GuideView> {
        match self.overlay.as_mut().map(|o| &mut o.body) {
            Some(OvBody::Guide(g)) => Some(g),
            _ => None,
        }
    }

    /// Goes to another page; past the last one (or back from the first) the guide closes.
    pub fn guide_turn(&mut self, by: i32) {
        let Some(g) = self.guide_view() else { return };
        let next = g.page as i32 + by;
        if next < 0 || next >= PAGES.len() as i32 {
            self.guide_close();
            return;
        }
        g.page = next as usize;
        g.fade.from_to(0.0, 1.0, 260, 0, Ease::Linear);
        self.sfx(if by > 0 { Snd::Move } else { Snd::Back });
    }

    pub fn guide_close(&mut self) {
        if !self.lib.guide_seen {
            self.lib.guide_seen = true;
            self.save();
        }
        self.sfx(Snd::Back);
        self.close_overlay();
    }

    pub fn guide_command(&mut self, c: Cmd) {
        match c {
            Cmd::Right | Cmd::Accept | Cmd::PageRight => self.guide_turn(1),
            Cmd::Left | Cmd::PageLeft => self.guide_turn(-1),
            Cmd::Back => {
                if self.guide_view().is_some_and(|g| g.page > 0) {
                    self.guide_turn(-1);
                } else {
                    self.guide_close();
                }
            }
            Cmd::Menu => self.guide_close(),
            _ => {}
        }
    }

    pub(super) fn paint_guide(&mut self, p: &Painter, dz: &gfx::Dz, g: &mut GuideView, live: bool) {
        let page = &PAGES[g.page.min(PAGES.len() - 1)];
        let w = CARD_W - 92.0;
        let step = T::new(18.0).w(W::Medium).c(dim(0.45));
        let title = T::new(42.0).w(W::Semi);
        let plain = T::new(23.0).c(dim(0.68)).wrap(w, 30).lh(34.0);
        let strong = T::new(23.0).w(W::Semi).c(Color32::WHITE).lh(34.0);
        let runs: Vec<(&str, &T)> = page.body.iter().map(|(s, b)| (*s, if *b { &strong } else { &plain })).collect();
        let body = gfx::layout(p, dz, &runs);
        let body_h = body.size().y / dz.s;
        let title_h = gfx::measure(p, dz, "Ag", &title).y;
        let row_h = 46.0;
        let table_h = if page.controls { 30.0 + 40.0 + row_h * CONTROLS.len() as f32 + 18.0 + 30.0 } else { 0.0 };
        // the card keeps one height for every page, so the buttons stay put
        let h = 30.0 + 64.0 + 22.0 + 26.0 + title_h + 22.0 + body_h.max(if page.controls { 0.0 } else { 300.0 }) + table_h + 44.0 + 66.0 + 34.0;
        let h = h.max(870.0);
        let (x, y0) = self.card(p, dz, CARD_W, h);

        let mut cp = p.clone();
        cp.multiply_opacity(g.fade.get());
        if g.fade.get() < 1.0 {
            super::anim::mark_moving();
        }
        let mut y = y0 + 12.0;
        gfx::boxd(&cp, dz, x, y, 64.0, 64.0, 18.0, dim(0.1), None);
        gfx::icon(&cp, dz, x + 32.0, y + 32.0, page.icon, 30.0, Color32::WHITE);
        gfx::text(&cp, dz, x + w, y + 20.0, &format!("{} of {}", g.page + 1, PAGES.len()), &step, HAlign::Right);
        y += 64.0 + 26.0;
        gfx::text(&cp, dz, x, y, page.title, &title, HAlign::Left);
        y += title_h + 22.0;
        gfx::galley_at(&cp, dz, x, y, body);
        y += body_h;

        if page.controls {
            y += 30.0;
            let cols = [x, x + 300.0, x + 680.0];
            let head = T::new(17.0).w(W::Semi).c(dim(0.45));
            for (cx, s) in cols.iter().zip(["", "CONTROLLER", "KEYBOARD"]) {
                gfx::text(&cp, dz, *cx, y, s, &head, HAlign::Left);
            }
            y += 40.0;
            let what = T::new(21.0).c(dim(0.6));
            let val = T::new(21.0).w(W::Medium);
            for (i, (a, b, c)) in CONTROLS.iter().enumerate() {
                if i % 2 == 0 {
                    gfx::boxd(&cp, dz, x - 16.0, y, w + 32.0, row_h, 12.0, dim(0.04), None);
                }
                gfx::text_vc(&cp, dz, cols[0], y + row_h / 2.0, a, &what, HAlign::Left);
                gfx::text_vc(&cp, dz, cols[1], y + row_h / 2.0, b, &val, HAlign::Left);
                gfx::text_vc(&cp, dz, cols[2], y + row_h / 2.0, c, &val, HAlign::Left);
                y += row_h;
            }
            y += 18.0;
            gfx::text(&cp, dz, x, y, "With a mouse, point and click. The \u{2261} button at the top right opens the menu.", &T::new(19.0).c(dim(0.5)), HAlign::Left);
        }

        // buttons and page dots along the bottom of the card
        let by = (1080.0 - h) / 2.0 + h - 34.0 - 66.0;
        let last = g.page + 1 == PAGES.len();
        let bt = T::new(23.0).w(W::Semi);
        let next = if last { "Start playing" } else { "Next" };
        let nw = gfx::measure(p, dz, next, &bt).x + 84.0;
        let mut np = p.clone();
        if self.hover == Some(Hit::GuideNext) {
            np.multiply_opacity(0.86);
        }
        let nr = gfx::boxd(&np, dz, x + w - nw, by, nw, 66.0, 33.0, Color32::WHITE, None);
        gfx::text_vc(&np, dz, x + w - nw / 2.0, by + 33.0, next, &bt.clone().c(gfx::DARK_TEXT), HAlign::Center);
        let back = if g.page == 0 { "Skip" } else { "Back" };
        let bw = gfx::measure(p, dz, back, &bt).x + 76.0;
        let mut bp = p.clone();
        if self.hover == Some(Hit::GuideBack) {
            bp.multiply_opacity(0.86);
        }
        let br = gfx::boxd(&bp, dz, x + w - nw - 16.0 - bw, by, bw, 66.0, 33.0, dim(0.15), None);
        gfx::text_vc(&bp, dz, x + w - nw - 16.0 - bw / 2.0, by + 33.0, back, &bt, HAlign::Center);
        let mut dx = x;
        for i in 0..PAGES.len() {
            let dw = if i == g.page { 26.0 } else { 10.0 };
            gfx::boxd(p, dz, dx, by + 33.0 - 5.0, dw, 10.0, 5.0, dim(if i == g.page { 0.9 } else { 0.25 }), None);
            dx += dw + 10.0;
        }
        if live {
            self.hits.push((nr, Hit::GuideNext));
            self.hits.push((br, Hit::GuideBack));
        }
    }
}
