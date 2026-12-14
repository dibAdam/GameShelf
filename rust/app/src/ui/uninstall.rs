//! Uninstall: check what the game has on the PC -> show it -> confirm twice -> remove it with progress
//! (MainWindowUninstall.cs).

use super::{App, MenuEntry, UiState};
use crate::sys::Snd;
use gs_uninstall::uninstaller::{self as un, SpecialFolder, UninstallPlan, UninstallResult};
use std::rc::Rc;
use std::sync::atomic::Ordering;

fn how_text(p: &UninstallPlan) -> &'static str {
    match p.method.as_deref() {
        Some("steam") => "Steam removes the game (it asks you to confirm), then GameShelf cleans up what's left.",
        Some("riot") => "The Riot Client removes the game (it asks you to confirm), then GameShelf cleans up what's left.",
        Some("uninstaller") => "Runs the game's own uninstaller, then deletes anything it leaves behind.",
        _ => "The files are deleted from your PC for good.",
    }
}

/// "Documents › Rockstar Games › Red Dead Redemption 2" instead of a long path
pub fn place(path: &str) -> String {
    let home = un::folder(SpecialFolder::UserProfile).unwrap_or_default();
    let join = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { format!("{}\\{}", a.trim_end_matches('\\'), b) };
    let mut places: Vec<(String, &str)> = vec![
        (un::folder(SpecialFolder::MyDocuments).unwrap_or_default(), "Documents"),
        (un::folder(SpecialFolder::CommonDocuments).unwrap_or_default(), "Public Documents"),
        (un::folder(SpecialFolder::ApplicationData).unwrap_or_default(), "AppData"),
        (un::folder(SpecialFolder::LocalApplicationData).unwrap_or_default(), "AppData"),
        (join(&home, "AppData\\LocalLow"), "AppData"),
        (join(&home, "Saved Games"), "Saved Games"),
    ];
    places.retain(|(k, _)| !k.is_empty());
    // longest first (a stable sort, like OrderByDescending)
    places.sort_by_key(|p| std::cmp::Reverse(p.0.chars().count()));
    for (k, v) in places {
        if un::is_inside(path, &k) && path.chars().count() > k.chars().count() {
            let skip = k.trim_end_matches('\\').chars().count() + 1;
            let rest: String = path.chars().skip(skip).collect();
            return format!("{v} \u{203A} {}", rest.replace('\\', " \u{203A} "));
        }
    }
    shorten(path, 50)
}

pub fn shorten(path: &str, max: usize) -> String {
    let n = path.chars().count();
    if n <= max {
        return path.to_string();
    }
    let mut p = path.to_string();
    if let Some(home) = un::folder(SpecialFolder::UserProfile) {
        if !home.is_empty() && super::actions::starts_with_ci(&p, &home) {
            let rest: String = p.chars().skip(home.chars().count()).collect();
            p = format!("~{rest}");
        }
    }
    let n = p.chars().count();
    if n <= max {
        return p;
    }
    let head: String = p.chars().take(12).collect();
    let tail: String = p.chars().skip(n - (max - 13)).collect();
    format!("{head}\u{2026}{tail}")
}

/// 12345 -> "12,345" (ToString("N0"))
fn n0(v: i64) -> String {
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn file_stem(p: &str) -> String {
    std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

impl App {
    fn cover_of(&self, g: &gs_core::GameEntry) -> Option<String> {
        if gs_core::util::exists(&g.cover_path) {
            Some(gs_core::s(&g.cover_path).to_string())
        } else if gs_core::util::exists(&g.header_path) {
            // the picture its tile shows, as in version 2 (a game with only a wide header still gets one)
            Some(gs_core::s(&g.header_path).to_string())
        } else {
            None
        }
    }

    pub fn start_uninstall(&mut self, id: &str) {
        if self.uninstalling {
            return;
        }
        let Some(g) = self.lib.game(id).cloned() else { return };
        self.cancel_wait.store(false, Ordering::SeqCst);
        self.show_busy(Some(g.id().to_string()), "Getting ready to uninstall", &format!("Checking what {} has on your PC\u{2026}", g.name()));
        self.set_busy("Getting ready to uninstall", &format!("Checking what {} has on your PC\u{2026}", g.name()), Some("Cancel"));
        let lib = self.lib.clone();
        let gg = g.clone();
        let name = g.name().to_string();
        self.spawn_or(
            move || un::plan(&gg, &lib),
            move |a, plan| {
                if a.cancel_wait.load(Ordering::SeqCst) {
                    a.close_overlay();
                    return;
                }
                if let Some(b) = plan.blocker.clone() {
                    let cover = a.cover_of(&g);
                    a.show_menu(
                        "Can't uninstall right now",
                        Some(b),
                        vec![MenuEntry::new("OK", None, |a| a.close_overlay()).i('\u{E73E}')],
                        0,
                        None,
                        cover,
                        None,
                    );
                    return;
                }
                let lo = !plan.leftovers.is_empty();
                a.show_uninstall_review(std::sync::Arc::new(plan), lo, -1);
            },
            move |a, _| {
                if a.cancel_wait.load(Ordering::SeqCst) {
                    a.close_overlay();
                    return;
                }
                a.close_overlay();
                a.toast(format!("Couldn't check {name}"));
            },
        );
    }

    /// For `--snapshot ... uninstall-confirm`: the plan is made right away, like version 2.
    pub fn snapshot_confirm_uninstall(&mut self, id: &str) {
        let Some(g) = self.lib.game(id).cloned() else { return };
        let plan = un::plan(&g, &self.lib);
        self.confirm_uninstall(std::sync::Arc::new(plan), true, 0);
    }

    fn show_uninstall_review(&mut self, p: std::sync::Arc<UninstallPlan>, leftovers: bool, at: i64) {
        let g = p.game.clone();
        let mut items: Vec<MenuEntry> = Vec::new();
        if let Some(dir) = &p.game_dir {
            items.push(MenuEntry::new(format!("Game files  ({})", gs_core::fmt::size(p.game_bytes)), Some(format!("{}  \u{00B7}  {} files", shorten(dir, 70), n0(p.game_files as i64))), |_| {}).i('\u{E8B7}'));
        }
        if !p.leftovers.is_empty() {
            let mut where_ = p.leftovers.iter().take(2).map(|x| place(x)).collect::<Vec<_>>().join("  \u{00B7}  ");
            if p.leftovers.len() > 2 {
                where_ += &format!("  +{} more", p.leftovers.len() - 2);
            }
            let idx = items.len() as i64;
            let pp = p.clone();
            items.push(
                MenuEntry::new(format!("Saves & settings  ({})", gs_core::fmt::size(p.leftover_bytes)), Some(where_), move |a| a.show_uninstall_review(pp.clone(), !leftovers, idx))
                    .i('\u{E74E}')
                    .t(leftovers),
            );
        }
        if !p.shortcuts.is_empty() {
            let mut names = p.shortcuts.iter().take(3).map(|x| file_stem(x)).collect::<Vec<_>>().join("  \u{00B7}  ");
            if p.shortcuts.len() > 3 {
                names += &format!("  +{} more", p.shortcuts.len() - 3);
            }
            items.push(MenuEntry::new(format!("Shortcuts  ({})", p.shortcuts.len()), Some(names), |_| {}).i('\u{E71B}'));
        }
        let total = p.total_bytes(leftovers);
        let u_idx = items.len() as i64;
        let pp = p.clone();
        items.push(
            MenuEntry::new(
                format!("Uninstall{}", if total > 0 { format!("  \u{00B7}  frees {}", gs_core::fmt::size(total)) } else { String::new() }),
                Some(how_text(&p).to_string()),
                move |a| a.confirm_uninstall(pp.clone(), leftovers, u_idx),
            )
            .i('\u{E74D}'),
        );
        items.push(MenuEntry::new("Cancel", None, |a| a.close_overlay()).i('\u{E711}'));
        let cover = self.cover_of(&g);
        self.show_menu(&format!("Uninstall {}", g.name()), Some("Here's everything that will be removed".into()), items, if at < 0 { u_idx } else { at }, None, cover, None);
    }

    fn confirm_uninstall(&mut self, p: std::sync::Arc<UninstallPlan>, leftovers: bool, back_to: i64) {
        let g = p.game.clone();
        let total = p.total_bytes(leftovers);
        let what = format!(
            "{}{}",
            gs_core::fmt::size(total),
            if leftovers && !p.leftovers.is_empty() {
                if self.lib.backup_saves {
                    " (your saves are backed up first)"
                } else {
                    " including your saves and settings"
                }
            } else {
                ""
            }
        );
        let (p1, p2, p3) = (p.clone(), p.clone(), p.clone());
        let items = vec![
            MenuEntry::new("Keep the game", None, move |a| a.show_uninstall_review(p1.clone(), leftovers, back_to)).i('\u{E72B}'),
            MenuEntry::new("Delete permanently", Some(format!("Removes {what}")), move |a| a.do_uninstall(p2.clone(), leftovers)).i('\u{E74D}'),
        ];
        let cover = self.cover_of(&g);
        // the safe choice is selected by default
        self.show_menu(
            &format!("Delete {}?", g.name()),
            Some(format!("This can't be undone. {what} will be removed from your PC.")),
            items,
            0,
            Some(Rc::new(move |a: &mut App| a.show_uninstall_review(p3.clone(), leftovers, back_to))),
            cover,
            None,
        );
    }

    fn do_uninstall(&mut self, p: std::sync::Arc<UninstallPlan>, leftovers: bool) {
        let g = p.game.clone();
        self.uninstalling = true;
        self.cancel_wait.store(false, Ordering::SeqCst);
        let title = format!("Uninstalling {}", g.name());
        self.show_busy(Some(g.id().to_string()), &title, "Starting\u{2026}");
        self.set_busy(&title, "Starting\u{2026}", Some("Please wait"));
        self.uninstall_minimized = false;
        self.uninstall_last_stage = None;
        let ui = self.ui_sender();
        let lib = self.lib.clone();
        let backup = self.lib.backup_saves;
        let cancel = self.cancel_wait.clone();
        let plan = (*p).clone();
        let title2 = title.clone();
        self.spawn_or(
            move || {
                un::run(
                    &plan,
                    leftovers,
                    &lib,
                    |pr| {
                        let (stage, done, total) = (pr.stage.clone(), pr.done, pr.total);
                        let title = title2.clone();
                        ui.send(move |a| a.uninstall_progress(&title, stage, done, total));
                    },
                    || cancel.load(Ordering::SeqCst),
                    backup,
                )
            },
            move |a, r| {
                a.uninstalling = false;
                if a.uninstall_minimized {
                    a.uninstall_minimized = false;
                    a.restore_window();
                }
                a.finish_uninstall(&p, r);
            },
            |a, msg| {
                a.uninstalling = false;
                if a.uninstall_minimized {
                    a.uninstall_minimized = false;
                    a.restore_window();
                }
                a.close_overlay();
                a.toast(format!("Uninstall failed: {msg}"));
            },
        );
    }

    fn uninstall_progress(&mut self, title: &str, stage: String, done: i64, total: i64) {
        if !self.uninstalling || self.state != UiState::Busy {
            return;
        }
        if stage == "confirm-steam" || stage == "confirm-riot" {
            let store = if stage == "confirm-steam" { "Steam" } else { "the Riot Client" };
            let cap = {
                let mut c = store.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            };
            self.set_busy(
                &format!("Confirm in {store}"),
                &format!("{cap} is asking you to confirm. GameShelf finishes the cleanup after."),
                Some("Stop waiting"),
            );
            // get out of the way so the store's window can be seen
            if !self.uninstall_minimized && self.full_screen {
                self.uninstall_minimized = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        } else {
            if self.uninstall_minimized && self.uninstall_last_stage.as_deref() != Some(stage.as_str()) {
                self.uninstall_minimized = false;
                self.restore_window();
            }
            let sub = if stage == "Deleting files" && total > 0 {
                format!(
                    "Deleted {} of {}  \u{00B7}  {}%",
                    gs_core::fmt::size(done),
                    gs_core::fmt::size(total),
                    (done * 100 / total.max(1)).min(100)
                )
            } else {
                stage.clone()
            };
            // the title stays what it was (version 2 passes null), unless the store step changed it
            let cur_title = match self.overlay.as_ref().map(|o| &o.body) {
                Some(super::menus::OvBody::Busy(b)) => b.title.clone(),
                _ => title.to_string(),
            };
            self.set_busy(&cur_title, &sub, Some("Please wait"));
        }
        self.uninstall_last_stage = Some(stage);
    }

    fn finish_uninstall(&mut self, p: &UninstallPlan, r: UninstallResult) {
        let g = &p.game;
        self.close_overlay();
        if r.cancelled {
            if r.error.as_deref() == Some("Cancelled") {
                self.toast("Uninstall cancelled");
            } else {
                self.toast(format!("Stopped waiting \u{00B7} {} wasn't changed by GameShelf", g.name()));
            }
            return;
        }
        if let Some(e) = &r.error {
            self.toast(format!("Couldn't uninstall {}: {e}", g.name()));
            return;
        }
        if r.backup_failed {
            self.toast("Your saves couldn't be backed up, so they were kept");
        }
        if r.game_gone {
            // neighbour to land on afterwards
            let idx = self.visible.iter().position(|x| x == g.id());
            let next_id = match idx {
                Some(i) if self.visible.len() > 1 => Some(self.visible[if i + 1 < self.visible.len() { i + 1 } else { i - 1 }].clone()),
                _ => None,
            };
            self.remove_from_library(g, p.game_dir.as_deref());
            self.rebuild_tiles(next_id.as_deref());
            self.sfx(Snd::Toast);
            self.toast(format!(
                "Uninstalled {}  \u{00B7}  {} freed{}{}",
                g.name(),
                gs_core::fmt::size(r.freed),
                if r.backup_path.is_some() { "  \u{00B7}  saves backed up" } else { "" },
                if r.failed > 0 { format!("  \u{00B7}  {} files were in use and stay for now", r.failed) } else { String::new() }
            ));
        } else {
            self.toast(format!("{} wasn't fully removed: {} files are in use or protected. Restart your PC and try again.", g.name(), r.failed));
        }
    }

    fn remove_from_library(&mut self, g: &gs_core::GameEntry, game_dir: Option<&str>) {
        let id = g.id().to_string();
        self.lib.games.retain(|x| x.id() != id);
        if let Some(dir) = game_dir {
            self.lib.scan_folders.retain(|f| !un::is_inside(f, dir));
        }
        self.save();
        // its artwork and screenshots
        let prefix = format!("{}_", gs_core::util::safe(Some(&id)));
        if let Ok(rd) = std::fs::read_dir(gs_core::store::art_dir()) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let path = e.path();
                    self.images.forget(&path.to_string_lossy());
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        self.details.facts.remove(&id);
        self.tiles.remove(&id);
    }
}
