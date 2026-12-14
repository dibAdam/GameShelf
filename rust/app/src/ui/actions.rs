//! What the buttons do: playing a game, scanning, artwork, the game's options, settings and folders
//! (the "settings" and "actions" parts of MainWindow.cs).

use super::{App, MenuEntry, UiState};
use crate::sys::{self, Snd};
use gs_core::GameEntry;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub fn startup_text(mode: &str) -> &'static str {
    match mode {
        "Open" => "Open GameShelf",
        "Hidden" => "Hidden in the background",
        _ => "Off",
    }
}

/// Copies onto `dst` every field the background work changed on its copy (`before` -> `after`), so edits made
/// in the meantime (a rename, a new cover) are kept.
pub fn merge_changes(dst: &mut GameEntry, before: &GameEntry, after: &GameEntry) {
    let (Ok(serde_json::Value::Object(b)), Ok(serde_json::Value::Object(a)), Ok(serde_json::Value::Object(mut d))) =
        (serde_json::to_value(before), serde_json::to_value(after), serde_json::to_value(&*dst))
    else {
        return;
    };
    let mut changed = false;
    for (k, av) in a {
        if b.get(&k) != Some(&av) {
            d.insert(k, av);
            changed = true;
        }
    }
    if changed {
        if let Ok(g) = serde_json::from_value::<GameEntry>(serde_json::Value::Object(d)) {
            *dst = g;
        }
    }
}

impl App {
    pub fn shortcut_hint(&self) -> String {
        let mut parts = Vec::new();
        if self.lib.pad_shortcut != 0 {
            parts.push(sys::shortcuts::pad_text(self.lib.pad_shortcut));
        }
        if self.lib.key_shortcut != 0 {
            parts.push(sys::shortcuts::key_text(self.lib.key_shortcut, self.lib.key_mods));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("  \u{00B7}  open it with {}", parts.join(" or "))
        }
    }

    // ------------------------------------------------------------------------------------------ settings

    pub fn save_settings(&mut self, restart_helper: bool) {
        self.save();
        let copy = self.lib.clone();
        self.run_bg(move || {
            sys::startup::apply(&copy);
            if !restart_helper {
                return;
            }
            if copy.run_in_background {
                sys::agent::restart();
            } else {
                sys::agent::stop();
            }
        });
    }

    pub fn open_settings(&mut self, at: i64) {
        let mut items: Vec<MenuEntry> = Vec::new();
        let sm = self.lib.startup_mode().to_string();
        items.push(
            MenuEntry::new(
                "Start with Windows",
                Some(
                    match sm.as_str() {
                        "Open" => "GameShelf opens full screen when you sign in",
                        "Hidden" => "Waits in the background, ready for your shortcut",
                        _ => "Select to change",
                    }
                    .into(),
                ),
                |a| {
                    let m = a.lib.startup_mode().to_string();
                    a.lib.startup_mode = Some(
                        match m.as_str() {
                            "Off" => "Open",
                            "Open" => "Hidden",
                            _ => "Off",
                        }
                        .into(),
                    );
                    let mut helper_changed = false;
                    if a.lib.startup_mode() == "Hidden" && !a.lib.run_in_background {
                        a.lib.run_in_background = true;
                        helper_changed = true;
                    }
                    a.save_settings(helper_changed);
                    a.open_settings(0);
                },
            )
            .i('\u{E7E8}')
            .v(startup_text(&sm)),
        );
        items.push(
            MenuEntry::new(
                "Stay in the background",
                Some(if self.lib.run_in_background { "A small helper (about 40 MB) listens for your shortcut" } else { "Lets your shortcut open GameShelf any time" }.into()),
                |a| {
                    a.lib.run_in_background = !a.lib.run_in_background;
                    if !a.lib.run_in_background && a.lib.startup_mode() == "Hidden" {
                        a.lib.startup_mode = Some("Off".into());
                    }
                    a.save_settings(true);
                    a.toast(if a.lib.run_in_background { "GameShelf will stay in the background" } else { "Background helper turned off" });
                    a.open_settings(1);
                },
            )
            .i('\u{E9F5}')
            .t(self.lib.run_in_background),
        );
        items.push(
            MenuEntry::new("Controller shortcut", Some("Opens GameShelf from anywhere".into()), |a| a.open_shortcut_menu(true))
                .i('\u{E7FC}')
                .v(sys::shortcuts::pad_text(self.lib.pad_shortcut)),
        );
        items.push(
            MenuEntry::new("Keyboard shortcut", Some("Opens GameShelf from anywhere".into()), |a| a.open_shortcut_menu(false))
                .i('\u{E765}')
                .v(sys::shortcuts::key_text(self.lib.key_shortcut, self.lib.key_mods)),
        );
        items.push(
            MenuEntry::new(
                "Shortcuts during games",
                Some(
                    if self.lib.shortcuts_in_games {
                        "Your shortcut opens GameShelf even mid-game"
                    } else {
                        "Paused while you play, so the game gets those buttons and keys"
                    }
                    .into(),
                ),
                |a| {
                    a.lib.shortcuts_in_games = !a.lib.shortcuts_in_games;
                    let helper = a.lib.run_in_background;
                    a.save_settings(helper);
                    a.toast(if a.lib.shortcuts_in_games { "Shortcuts now work during games" } else { "Shortcuts pause while you play" });
                    a.open_settings(4);
                },
            )
            .i('\u{E7FC}')
            .t(self.lib.shortcuts_in_games),
        );
        items.push(
            MenuEntry::new("Sound effects", Some("Clicks and chimes as you move around".into()), |a| {
                a.lib.sounds_off = !a.lib.sounds_off;
                sys::sfx::set_sounds_on(!a.lib.sounds_off);
                a.save();
                a.sfx(Snd::Toggle);
                a.open_settings(5);
            })
            .i('\u{E767}')
            .t(!self.lib.sounds_off),
        );
        items.push(
            MenuEntry::new("Volume", Some("For sounds and music. Select to change.".into()), |a| {
                let v = if a.lib.sound_volume >= 100 { 20 } else { (a.lib.sound_volume / 20 + 1) * 20 };
                a.lib.sound_volume = v;
                sys::sfx::set_volume(v as f32 / 100.0);
                a.sfx(Snd::Select); // a sample at the new level
                a.save();
                a.open_settings(6);
            })
            .i('\u{E994}')
            .v(format!("{}%", self.lib.sound_volume)),
        );
        items.push(
            MenuEntry::new("Background music", Some("Soft ambient music on the home screen. It stops while you play.".into()), |a| {
                a.lib.music_off = !a.lib.music_off;
                sys::sfx::set_music_on(!a.lib.music_off);
                a.save();
                a.open_settings(7);
            })
            .i('\u{EC4F}')
            .t(!self.lib.music_off),
        );
        items.push(
            MenuEntry::new("Download artwork & game info", Some("From the Steam store  \u{00B7}  sends game names to Steam".into()), |a| {
                a.lib.fetch_artwork = !a.lib.fetch_artwork;
                a.save();
                if a.lib.fetch_artwork {
                    a.fetch_artwork();
                }
                a.open_settings(8);
            })
            .i('\u{E896}')
            .t(self.lib.fetch_artwork),
        );
        // ---- version 2
        fn toggle(items: &mut Vec<MenuEntry>, label: &str, detail: &str, icon: char, on: bool, apply: impl Fn(&mut App, bool) + 'static) {
            let idx = items.len() as i64;
            items.push(
                MenuEntry::new(label, Some(detail.into()), move |a| {
                    apply(a, !on);
                    a.save();
                    a.open_settings(idx);
                })
                .i(icon)
                .t(on),
            );
        }
        // only once known: the first look runs in the background at start and can take seconds
        if let Some(Some(_gpu)) = sys::boost::dedicated_gpu_if_known() {
            let short = sys::boost::short_gpu();
            let label = format!("Games use the {short}");
            toggle(&mut items, &label, "Every game runs on your strongest graphics card for more FPS", '\u{E7F4}', self.lib.gpu_boost, move |a, v| {
                a.lib.gpu_boost = v;
                let games = a.lib.games.clone();
                let short = short.clone();
                a.spawn(
                    move || {
                        if v {
                            sys::boost::apply_gpu(&games);
                        } else {
                            sys::boost::undo_gpu();
                        }
                    },
                    move |a, _| a.toast(if v { format!("Your games now use the {short}") } else { "Graphics settings put back the way they were".into() }),
                );
            });
        }
        toggle(&mut items, "Best performance while playing", "Switches Windows to Best performance during games (when plugged in), then back", '\u{EC4A}', self.lib.power_boost, |a, v| {
            a.lib.power_boost = v;
        });
        toggle(&mut items, "Controller light bar", "The light bar takes the colour of the game you're on", '\u{E781}', self.lib.lightbar_match, |a, v| {
            a.lib.lightbar_match = v;
            sys::controller::set_lightbar_enabled(v);
        });
        toggle(&mut items, "Controller rumble", "A small rumble when you select something", '\u{E7FC}', self.lib.rumble, |a, v| {
            a.lib.rumble = v;
            if v {
                sys::controller::pulse(0.45, 90);
            }
        });
        toggle(&mut items, "Trailers", "Game trailers play behind the home screen when you rest on a game", '\u{E714}', self.lib.trailers, |a, v| {
            a.lib.trailers = v;
            if !v {
                a.stop_trailer();
            }
        });
        toggle(&mut items, "Trailer sound", "Plays trailer audio (the music turns down)", '\u{E767}', self.lib.trailer_sound, |a, v| {
            a.lib.trailer_sound = v;
            a.apply_trailer_volume();
        });
        toggle(&mut items, "Find new games automatically", "Watches your game folders and stores for new installs", '\u{E721}', self.lib.auto_detect, |a, v| {
            a.lib.auto_detect = v;
            a.setup_auto_detect();
        });
        toggle(&mut items, "Back up saves before uninstalling", "Keeps a copy you can restore if you reinstall the game", '\u{E78C}', self.lib.backup_saves, |a, v| {
            a.lib.backup_saves = v;
        });
        self.show_menu("Settings", Some("Changes are saved right away".into()), items, at, Some(Rc::new(|a: &mut App| a.open_main_menu(4))), None, Some('\u{E713}'));
    }

    fn open_shortcut_menu(&mut self, pad: bool) {
        let set = if pad { self.lib.pad_shortcut != 0 } else { self.lib.key_shortcut != 0 };
        let back = if pad { 2 } else { 3 };
        let mut items = vec![MenuEntry::new(
            if set { "Choose a new shortcut" } else { "Choose a shortcut" },
            Some(if pad { "Hold the buttons for one second" } else { "Press the keys together" }.into()),
            move |a| {
                if pad {
                    a.start_pad_capture()
                } else {
                    a.start_key_capture()
                }
            },
        )
        .i('\u{E70F}')];
        if set {
            items.push(
                MenuEntry::new("Remove shortcut", None, move |a| {
                    if pad {
                        a.lib.pad_shortcut = 0;
                    } else {
                        a.lib.key_shortcut = 0;
                        a.lib.key_mods = 0;
                    }
                    a.save_settings(true);
                    a.toast("Shortcut removed");
                    a.open_settings(back);
                })
                .i('\u{E74D}'),
            );
        }
        let now = if pad { sys::shortcuts::pad_text(self.lib.pad_shortcut) } else { sys::shortcuts::key_text(self.lib.key_shortcut, self.lib.key_mods) };
        self.show_menu(
            if pad { "Controller shortcut" } else { "Keyboard shortcut" },
            Some(format!("Now: {now}")),
            items,
            0,
            Some(Rc::new(move |a: &mut App| a.open_settings(back))),
            None,
            Some(if pad { '\u{E7FC}' } else { '\u{E765}' }),
        );
    }

    /// Asks for a folder of games and adds it to the game folders. False when none was chosen (or it was
    /// already there).
    pub fn add_scan_folder(&mut self) -> bool {
        match sys::dialogs::pick_folder("Choose a folder that contains your games") {
            Some(f) if !self.lib.scan_folders.iter().any(|x| x.eq_ignore_ascii_case(&f)) => {
                self.lib.scan_folders.push(f);
                self.save();
                true
            }
            _ => false,
        }
    }

    pub fn open_folders(&mut self, at: i64) {
        let mut items = vec![MenuEntry::new("Add a folder", Some("A folder that holds game folders, like D:\\Games".into()), |a| {
            if a.add_scan_folder() {
                a.close_overlay();
                a.scan();
            } else {
                a.open_folders(0);
            }
        })
        .i('\u{E8F4}')];
        for folder in self.lib.scan_folders.clone() {
            let n = self
                .lib
                .games
                .iter()
                .filter(|x| !gs_core::empty(&x.install_dir) && starts_with_ci(gs_core::s(&x.install_dir), &folder))
                .count();
            let ff = folder.clone();
            items.push(
                MenuEntry::new(folder.clone(), Some(format!("{}  \u{00B7}  select to remove", if n == 1 { "1 game".to_string() } else { format!("{n} games") })), move |a| {
                    if let Some(i) = a.lib.scan_folders.iter().position(|x| *x == ff) {
                        a.lib.scan_folders.remove(i);
                    }
                    a.save();
                    a.toast("Folder removed. Games only found there go away after the next scan.");
                    a.open_folders(0);
                })
                .i('\u{E8B7}')
                .v("Remove"),
            );
        }
        self.show_menu(
            "Game folders",
            Some("Steam, Epic and Riot games are found by themselves. Add folders for everything else.".into()),
            items,
            at,
            Some(Rc::new(|a: &mut App| a.open_library(2))),
            None,
            Some('\u{E8B7}'),
        );
    }

    // ------------------------------------------------------------------------------------------ the game's options

    pub fn open_options(&mut self, at: i64) {
        let Some(g) = self.cur().cloned() else { return };
        let id = g.id().to_string();
        let mut items: Vec<MenuEntry> = Vec::new();
        items.push(
            MenuEntry::new("Play", Some(if g.play_minutes > 0 { format!("{} played so far", gs_core::fmt::duration(g.play_minutes)) } else { "Start the game".into() }), |a| {
                a.close_overlay();
                a.play();
            })
            .i('\u{E768}'),
        );
        items.push(
            MenuEntry::new(
                "Controller mode",
                Some(if g.is_ps4() { "Shows up as a PS4 controller in this game" } else { "Shows up as an Xbox controller in this game" }.into()),
                |a| {
                    a.toggle_mode();
                    a.open_options(1);
                },
            )
            .i('\u{E7FC}')
            .v(if g.is_ps4() { "PS4" } else { "Xbox" }),
        );
        items.push(
            MenuEntry::new("Game info", Some("Stats, play activity, details and screenshots".into()), |a| {
                a.close_overlay();
                a.show_details(true);
            })
            .i('\u{E946}'),
        );
        {
            let id = id.clone();
            items.push(
                MenuEntry::new("Rename", None, move |a| {
                    let id = id.clone();
                    let name = a.lib.game(&id).map(|g| g.name().to_string()).unwrap_or_default();
                    a.show_input("Rename game", &name, move |a, v| {
                        let v = v.trim().to_string();
                        if v.is_empty() {
                            return;
                        }
                        if let Some(g) = a.lib.game_mut(&id) {
                            g.name = Some(v);
                            g.custom_name = true;
                        }
                        a.save();
                        a.rebuild_tiles(Some(&id));
                    });
                })
                .i('\u{E8AC}'),
            );
        }
        {
            let id = id.clone();
            items.push(
                MenuEntry::new("Change cover image", Some("Tall images look best (600 \u{00D7} 900)".into()), move |a| {
                    if let Some(f) = sys::dialogs::pick_image() {
                        a.set_custom_art(&id, &f, "cover");
                    }
                    a.close_overlay();
                })
                .i('\u{EB9F}'),
            );
        }
        {
            let id = id.clone();
            items.push(
                MenuEntry::new("Change background image", Some("Wide images look best (1920 \u{00D7} 620)".into()), move |a| {
                    if let Some(f) = sys::dialogs::pick_image() {
                        a.set_custom_art(&id, &f, "hero");
                    }
                    a.close_overlay();
                })
                .i('\u{E91B}'),
            );
        }
        let src = gs_core::s(&g.source).to_string();
        if src == "PC" || src == "Manual" {
            let id = id.clone();
            items.push(
                MenuEntry::new("Change game file", g.launch_target.clone(), move |a| {
                    let dir = a.lib.game(&id).and_then(|g| g.install_dir.clone());
                    if let Some(f) = sys::dialogs::pick_exe(dir.as_deref()) {
                        if let Some(g) = a.lib.game_mut(&id) {
                            g.launch_target = Some(f);
                            g.custom_exe = true;
                        }
                        a.save();
                        a.toast("Game file updated");
                    }
                    a.close_overlay();
                })
                .i('\u{E7AC}'),
            );
        }
        {
            let id = id.clone();
            items.push(
                MenuEntry::new("Refresh artwork & info", Some("Download covers, details and screenshots again".into()), move |a| {
                    if let Some(g) = a.lib.game_mut(&id) {
                        sys::artwork::reset(g);
                        g.info_tried = false;
                    }
                    a.close_overlay();
                    a.toast("Looking for artwork and game info\u{2026}");
                    a.fetch_artwork();
                })
                .i('\u{E72C}'),
            );
        }
        let dir_exists = !gs_core::empty(&g.install_dir) && std::path::Path::new(gs_core::s(&g.install_dir)).is_dir();
        if dir_exists {
            let dir = gs_core::s(&g.install_dir).to_string();
            items.push(
                MenuEntry::new("Open game folder", Some(dir.clone()), move |a| {
                    a.close_overlay();
                    sys::shell::open_folder(&dir);
                })
                .i('\u{E838}'),
            );
        }
        if let Some(b) = sys::backups::for_game(&g) {
            let detail = format!("Backed up {}  \u{00B7}  {}", b.created_local().format("%B %-d, %Y"), gs_core::fmt::size(b.zip_bytes));
            items.push(MenuEntry::new("Restore saves", Some(detail), move |a| a.restore_backup(b.clone())).i('\u{E777}'));
        }
        if src != "Manual" || dir_exists {
            let id = id.clone();
            let frees = if g.size_bytes > 0 { format!("  \u{00B7}  frees about {}", gs_core::fmt::size(g.size_bytes)) } else { String::new() };
            items.push(MenuEntry::new("Uninstall", Some(format!("Delete the game and the files it leaves behind{frees}")), move |a| a.start_uninstall(&id)).i('\u{E74D}'));
        }
        {
            let id = id.clone();
            items.push(
                MenuEntry::new(if g.hidden { "Unhide game" } else { "Hide game" }, if g.hidden { None } else { Some("Find it again in Menu \u{2192} Hidden games".into()) }, move |a| {
                    let mut hidden = false;
                    if let Some(g) = a.lib.game_mut(&id) {
                        g.hidden = !g.hidden;
                        hidden = g.hidden;
                    }
                    a.save();
                    a.close_overlay();
                    let keep = if hidden && !a.show_hidden { None } else { Some(id.clone()) };
                    a.rebuild_tiles(keep.as_deref());
                })
                .i(if g.hidden { '\u{E7B3}' } else { '\u{ED1A}' }),
            );
        }
        if src == "Manual" {
            let id = id.clone();
            items.push(
                MenuEntry::new("Remove from GameShelf", Some("Doesn't delete the game".into()), move |a| {
                    a.lib.games.retain(|x| x.id() != id);
                    a.save();
                    a.close_overlay();
                    a.rebuild_tiles(None);
                })
                .i('\u{E74D}'),
            );
        }
        let sub = format!(
            "{}{}",
            super::home::source_label(&g),
            if g.play_minutes > 0 { format!("  \u{00B7}  {} played", gs_core::fmt::duration(g.play_minutes)) } else { String::new() }
        );
        let img = if gs_core::util::exists(&g.cover_path) {
            g.cover_path.clone()
        } else if gs_core::util::exists(&g.header_path) {
            g.header_path.clone()
        } else {
            None
        };
        let icon = if img.is_none() { Some('\u{E7FC}') } else { None };
        self.show_menu(g.name(), Some(sub), items, at, None, img, icon);
    }

    fn set_custom_art(&mut self, id: &str, file: &str, kind: &str) {
        let Some(g) = self.lib.game(id).cloned() else { return };
        match sys::artwork::copy_custom(file, &g, kind) {
            Ok(p) => {
                self.images.forget(&p);
                if let Some(g) = self.lib.game_mut(id) {
                    if kind == "cover" {
                        g.cover_path = Some(p);
                        g.custom_cover = true;
                    } else {
                        g.hero_path = Some(p);
                        g.custom_hero = true;
                    }
                }
                self.save();
                if kind == "hero" {
                    self.schedule_hero();
                }
            }
            Err(e) => gs_core::log::err("custom artwork", &e),
        }
    }

    // ------------------------------------------------------------------------------------------ actions

    pub fn set_mode(&mut self, mode: &str) {
        let Some(id) = self.cur_id() else { return };
        let Some(g) = self.lib.game_mut(&id) else { return };
        if gs_core::s(&g.controller_mode) == mode {
            return;
        }
        g.controller_mode = Some(mode.into());
        let name = g.name().to_string();
        self.save();
        self.update_info();
        self.layout_row(true);
        self.toast(if mode == "PS4" { format!("{name} will start in PS4 mode") } else { format!("{name} will start in Xbox mode") });
    }

    pub fn toggle_mode(&mut self) {
        let Some(g) = self.cur() else { return };
        let to = if g.is_ps4() { "Xbox" } else { "PS4" };
        self.set_mode(to);
    }

    pub fn apply_full_screen(&mut self, fs: bool) {
        self.full_screen = fs;
        let ctx = &self.ctx;
        if fs {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            let (wx, wy, ww, wh) = sys::shell::work_area();
            // the work area is in pixels; egui positions windows in points
            let ppp = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0).max(0.1);
            let (wa_x, wa_y, wa_w, wa_h) = (wx as f32 / ppp, wy as f32 / ppp, ww as f32 / ppp, wh as f32 / ppp);
            let w = (1600.0f32).min(wa_w - 80.0);
            let h = w * 9.0 / 16.0;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(wa_x + (wa_w - w) / 2.0, wa_y + (wa_h - h) / 2.0)));
        }
    }

    pub fn restore_window(&mut self) {
        let ctx = &self.ctx;
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        sys::shell::bring_to_front_self();
    }

    pub fn scan(&mut self) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        self.toast("Scanning your PC for games\u{2026}");
        let folders = self.lib.scan_folders.clone();
        self.spawn_or(
            move || sys::scanner::scan_all(&folders),
            |a, res| {
                a.scanning = false;
                let keep = a.cur_id();
                let apps = res.not_games;
                let (added, removed) = sys::scanner::merge(&mut a.lib, res);
                a.save();
                a.rebuild_tiles(keep.as_deref());
                let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
                let skipped = if apps > 0 { format!("  \u{00B7}  skipped {} that aren't games", plural(apps, "program", "programs")) } else { String::new() };
                if added > 0 {
                    a.toast(format!("Found {}{skipped}", plural(added, "new game", "new games")));
                } else if removed > 0 {
                    if apps > 0 {
                        a.toast(format!("Removed {} from your library: not games, or no longer installed", plural(removed, "item", "items")));
                    } else {
                        a.toast(format!("Removed {} that {} no longer there", plural(removed, "game", "games"), if removed == 1 { "is" } else { "are" }));
                    }
                } else if apps > 0 {
                    a.toast(format!("No new games{skipped}"));
                } else {
                    a.toast("Your library is up to date");
                }
                a.fetch_artwork();
            },
            |a, _| {
                a.scanning = false;
                a.toast("The scan didn't finish. Try again.");
            },
        );
    }

    /// Covers, backgrounds and store info for games that don't have them yet, one game at a time in the background.
    pub fn fetch_artwork(&mut self) {
        if self.art_busy || self.snapshotting() {
            return;
        }
        self.art_busy = true;
        let online = self.lib.fetch_artwork;
        let cur = self.cur_id();
        // the game you're looking at goes first
        let mut order: Vec<GameEntry> = self.lib.games.clone();
        order.sort_by_key(|g| if Some(g.id()) == cur.as_deref() { 0 } else { 1 });
        let ui = self.ui_sender();
        self.run_bg_or(move || {
            let steam = sys::scanner::steam_path();
            for g in order {
                let need_art = sys::artwork::needs_art(&g);
                let need_info = online && !g.info_tried;
                if !need_art && !need_info {
                    continue;
                }
                let try_online = online && !g.artwork_tried;
                if need_art && gs_core::empty(&g.steam_app_id) && !try_online && !need_info {
                    continue;
                }
                let before = g.clone();
                let mut gg = g;
                let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if need_art {
                        if let Err(e) = sys::artwork::from_steam_cache(&mut gg, steam.as_deref()) {
                            gs_core::log::err("artwork", &e);
                        }
                        if try_online && sys::artwork::needs_art(&gg) {
                            if let Err(e) = sys::artwork::fetch_online(&mut gg) {
                                gs_core::log::err("artwork", &e);
                            }
                        }
                        if try_online {
                            gg.artwork_tried = true;
                        }
                    }
                    if need_info {
                        if let Err(e) = sys::game_info::fetch_online(&mut gg) {
                            gs_core::log::error(&e);
                        }
                        gg.info_tried = true;
                    }
                    gg
                }));
                let Ok(after) = work else { continue };
                ui.send(move |a| {
                    let id = after.id().to_string();
                    if let Some(dst) = a.lib.game_mut(&id) {
                        merge_changes(dst, &before, &after);
                    }
                    for p in [&after.cover_path, &after.hero_path, &after.logo_path, &after.header_path].into_iter().flatten() {
                        a.images.forget(p);
                    }
                    if a.is_cur(&id) {
                        a.update_info();
                        a.schedule_hero();
                        if a.details.view {
                            a.details.rebuilt();
                        }
                    }
                    a.save();
                });
            }
            ui.send(|a| a.art_busy = false);
        },
        |a, _| a.art_busy = false);
    }

    pub fn add_manual(&mut self) {
        let Some(path) = sys::dialogs::pick_exe(None) else { return };
        let id = format!("manual:{}", path.to_lowercase());
        let existing = self.lib.games.iter().position(|x| x.id() == id || gs_core::s(&x.launch_target).eq_ignore_ascii_case(&path));
        if let Some(i) = existing {
            if self.lib.games[i].hidden {
                self.lib.games[i].hidden = false;
                self.save();
            }
            let eid = self.lib.games[i].id().to_string();
            let name = self.lib.games[i].name().to_string();
            self.rebuild_tiles(Some(&eid));
            self.toast(format!("{name} is already in your library"));
            return;
        }
        let g = GameEntry {
            id: Some(id.clone()),
            name: Some(friendly_name(&path)),
            source: Some("Manual".into()),
            launch_target: Some(path.clone()),
            install_dir: std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().to_string()),
            controller_mode: Some("Xbox".into()),
            added: gs_core::utc_now(),
            ..GameEntry::default()
        };
        let name = g.name().to_string();
        self.lib.games.push(g);
        self.save();
        self.rebuild_tiles(Some(&id));
        self.toast(format!("Added {name}"));
        self.fetch_artwork();
    }

    // ------------------------------------------------------------------------------------------ playing

    pub fn play(&mut self) {
        let Some(g) = self.cur().cloned() else { return };
        if self.running || self.state != UiState::Main {
            return;
        }
        self.running = true;
        self.running_game = Some(g.id().to_string());
        self.cancel_wait.store(false, Ordering::SeqCst);
        let ps4 = g.is_ps4();
        let name = g.name().to_string();
        self.update_info();
        self.show_busy(Some(g.id().to_string()), &format!("Starting {name}"), if ps4 { "Switching your controller to PS4 mode\u{2026}" } else { "Getting your controller ready\u{2026}" });
        self.sfx(Snd::Launch);
        let gpu = self.lib.gpu_boost;
        let power = self.lib.power_boost;
        let cancel = self.cancel_wait.clone();
        let ui = self.ui_sender();
        self.run_bg_or(move || {
            // the background helper pauses the shortcuts until the game ends (the watcher takes over later)
            let _playing = sys::agent::Playing::begin();
            let names = sys::runner::watch_names(&g);
            if sys::ds4::installed() {
                let st = sys::ds4::read_status();
                if ps4 || st.profile.as_deref().is_some_and(|p| p != "Default") {
                    sys::ds4::set_mode(ps4);
                } else {
                    sys::ds4::ensure_running();
                }
            }
            // the strongest graphics card and "Best performance" while the game runs
            if gpu {
                sys::boost::apply_gpu(std::slice::from_ref(&g));
            }
            if power {
                sys::boost::begin_game();
            }
            if sys::boost::has_battery() && !sys::boost::plugged_in() {
                ui.send(|a| a.toast("You're on battery \u{00B7} plug in your laptop for full performance"));
            }
            let revert = move || {
                if ps4 && sys::ds4::installed() {
                    sys::ds4::set_mode(false);
                }
                sys::boost::end_game();
            };
            if let Err(e) = sys::runner::start(&g) {
                let msg = match e {
                    sys::runner::StartError::Cancelled => "Launch cancelled".to_string(),
                    sys::runner::StartError::Failed(m) => format!("Couldn't start the game: {m}"),
                };
                revert();
                ui.send(move |a| a.finish_run(&msg));
                return;
            }
            {
                let name = name.clone();
                ui.send(move |a| {
                    a.set_busy(
                        &format!("Starting {name}"),
                        if ps4 { "Controller is in PS4 mode. Waiting for the game to open\u{2026}" } else { "Waiting for the game to open\u{2026}" },
                        Some("Stop waiting"),
                    )
                });
            }
            let started = Instant::now();
            let mut appeared = false;
            while started.elapsed() < Duration::from_secs(180) && !cancel.load(Ordering::SeqCst) {
                if !names.is_empty() && sys::runner::any_running(&names) {
                    appeared = true;
                    break;
                }
                sleep_unless(&cancel, 1500);
            }
            if appeared {
                let began = chrono::Local::now();
                sys::sfx::suspend(true);
                let id = g.id().to_string();
                // Hand the game over to a tiny background watcher and close the launcher, so it doesn't hold
                // memory while you play.
                let handed_off = sys::shell::start_self(&["--watch", &id]);
                {
                    let id = id.clone();
                    ui.send(move |a| {
                        if let Some(g) = a.lib.game_mut(&id) {
                            g.last_played = Some(gs_core::utc_now());
                        }
                        a.save();
                        if handed_off {
                            a.running = false;
                            a.request_close();
                        }
                    });
                }
                if handed_off {
                    return;
                }
                {
                    let name = name.clone();
                    ui.send(move |a| {
                        a.set_busy(
                            &format!("Playing {name}"),
                            if ps4 { "Your controller is in PS4 mode. GameShelf switches it back when you quit the game." } else { "GameShelf comes back when you quit the game." },
                            Some("I'm done playing"),
                        );
                        a.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    });
                }
                let mut misses = 0;
                while misses < 2 && !cancel.load(Ordering::SeqCst) {
                    sleep_unless(&cancel, 3000);
                    if sys::runner::any_running(&names) {
                        misses = 0;
                    } else {
                        misses += 1;
                    }
                }
                ui.send(move |a| {
                    if let Some(g) = a.lib.game_mut(&id) {
                        gs_core::record_session(g, began);
                    }
                    a.save();
                });
                sys::sfx::suspend(false);
            }
            revert();
            let cancelled = cancel.load(Ordering::SeqCst);
            ui.send(move |a| {
                a.restore_window();
                if appeared {
                    a.finish_run(if ps4 { "Welcome back  \u{00B7}  controller is back in Xbox mode" } else { "Welcome back" });
                } else if cancelled {
                    a.finish_run(if ps4 { "Stopped waiting  \u{00B7}  controller is back in Xbox mode" } else { "Stopped waiting" });
                } else {
                    a.finish_run("The game didn't open. If Windows asked for permission, try again and click Yes.");
                }
            });
        },
        move |a, _| {
            // something went wrong part-way: put the controller and power plan back, and come back to the home screen
            a.run_bg(move || {
                if ps4 && sys::ds4::installed() {
                    sys::ds4::set_mode(false);
                }
                sys::boost::end_game();
            });
            a.restore_window();
            a.finish_run("Something went wrong while starting the game. Try again.");
        });
    }

    fn finish_run(&mut self, message: &str) {
        self.running = false;
        self.running_game = None;
        self.close_overlay();
        self.update_info();
        self.refresh_status();
        self.toast(message);
    }
}

/// Waits `ms`, waking early if waiting was cancelled.
fn sleep_unless(cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// A name for a game added by hand: the exe's product name, else its folder (skipping bin, win64 and the like).
pub fn friendly_name(exe: &str) -> String {
    if let Some(vi) = sys::game_info::file_version_info(exe) {
        let pn = vi.product_name.unwrap_or_default().trim().to_string();
        let lower = pn.to_lowercase();
        let generic = ["unreal engine", "unity", "microsoft", "launcher", "bootstrap"].iter().any(|p| lower.starts_with(p));
        if pn.chars().count() > 1 && !generic {
            return gs_core::exes::clean_name(Some(&pn));
        }
    }
    let p = std::path::Path::new(exe);
    let mut dir = p.parent().map(|d| d.to_path_buf());
    let skip = |n: &str| ["bin", "binaries", "win64", "win32", "x64", "x86", "game", "retail", "shipping"].iter().any(|s| s.eq_ignore_ascii_case(n));
    let mut dn = dir.as_ref().and_then(|d| d.file_name()).map(|s| s.to_string_lossy().to_string());
    while dir.is_some() && skip(dn.as_deref().unwrap_or("")) {
        dir = dir.as_ref().and_then(|d| d.parent()).map(|d| d.to_path_buf());
        dn = dir.as_ref().and_then(|d| d.file_name()).map(|s| s.to_string_lossy().to_string());
    }
    match dn.filter(|s| !s.is_empty()) {
        Some(d) => gs_core::exes::clean_name(Some(&d)),
        None => gs_core::exes::clean_name(Some(&p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())),
    }
}
