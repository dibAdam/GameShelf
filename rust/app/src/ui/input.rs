//! Keyboard, mouse and controller input (OnPreviewKeyDown, the mouse handlers, PadTick and Do in MainWindow.cs).

use super::menus::OvBody;
use super::pad::PadEv;
use super::{App, Cmd, Hit, UiState};
use crate::sys::{self, Snd};
use egui::{Event, Key};
use std::sync::atomic::Ordering;

/// The letter or digit a key types on the home screen (MainWindow.KeyChar).
fn key_char(k: Key) -> Option<char> {
    let name = k.name();
    if name.len() == 1 {
        let c = name.chars().next()?;
        if c.is_ascii_alphabetic() {
            return Some(c.to_ascii_lowercase());
        }
        if c.is_ascii_digit() {
            return Some(c);
        }
    }
    if k == Key::Minus {
        return Some('-');
    }
    None
}

/// The Windows virtual-key code for a key (for keyboard shortcuts).
pub fn vk_of(k: Key) -> i32 {
    let name = k.name();
    if name.len() == 1 {
        let c = name.chars().next().unwrap_or(' ');
        if c.is_ascii_alphabetic() {
            return c.to_ascii_uppercase() as i32;
        }
        if c.is_ascii_digit() {
            return c as i32;
        }
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<i32>().ok()) {
        if (1..=24).contains(&n) {
            return 0x6F + n;
        }
    }
    match k {
        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,
        Key::Minus => 0xBD,
        Key::Equals | Key::Plus => 0xBB,
        Key::Comma => 0xBC,
        Key::Period => 0xBE,
        Key::Semicolon => 0xBA,
        Key::Slash => 0xBF,
        Key::Backtick => 0xC0,
        Key::OpenBracket => 0xDB,
        Key::Backslash => 0xDC,
        Key::CloseBracket => 0xDD,
        Key::Quote => 0xDE,
        Key::Escape => 0x1B,
        _ => 0,
    }
}

/// The key behind a Copy / Cut / Paste event: Insert or Delete when that's what is held, otherwise C, X or V.
fn clipboard_key_vk(e: &Event) -> i32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: plain key-state query.
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
    match e {
        Event::Copy if down(0x2D) => 0x2D,
        Event::Copy => 0x43,
        Event::Cut if down(0x2E) => 0x2E,
        Event::Cut => 0x58,
        _ if down(0x2D) => 0x2D,
        _ => 0x56,
    }
}

impl App {
    pub fn pad_events(&mut self) {
        self.pad.set_capture(self.state == UiState::Capture);
        let events = self.pad.drain();
        // presses that arrived just as the window lost focus or was minimized don't count (version 2 drops them)
        if !self.focused || self.minimized {
            return;
        }
        for e in events {
            match e {
                PadEv::Capture(b) => {
                    if self.state == UiState::Capture {
                        self.capture_pad(b);
                    }
                }
                PadEv::Cmd(c, a_button) => {
                    if self.state == UiState::Capture {
                        continue;
                    }
                    self.hide_cursor();
                    if a_button {
                        self.rumble(0.35, 60);
                    }
                    let c = if c == Cmd::Menu && self.state != UiState::Main { Cmd::Back } else { c };
                    self.do_cmd(c);
                }
            }
        }
    }

    fn hide_cursor(&mut self) {
        self.cursor_hidden = true;
    }

    fn show_cursor(&mut self) {
        self.cursor_hidden = false;
    }

    pub fn keyboard_and_mouse(&mut self, ctx: &egui::Context) {
        let (events, pointer, mods, primary_released) = ctx.input(|i| (i.events.clone(), i.pointer.latest_pos(), i.modifiers, i.pointer.primary_released()));
        // a snapshot shows the screen as opened, whatever the real mouse pointer happens to be over
        let pointer = if self.snapshotting() { None } else { pointer };

        // mouse
        if let Some(p) = pointer {
            if self.cursor_hidden && ((p.x - self.last_mouse.x).abs() > 2.0 || (p.y - self.last_mouse.y).abs() > 2.0) {
                self.show_cursor();
            }
            self.last_mouse = p;
            let hit = self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h);
            if hit != self.hover {
                self.hover = hit;
                if !self.cursor_hidden {
                    match hit {
                        Some(Hit::MenuRow(i)) | Some(Hit::DockTile(i)) if self.state == UiState::Menu => {
                            let cur = match self.overlay.as_ref().map(|o| &o.body) {
                                Some(OvBody::Menu(m)) => m.sel,
                                Some(OvBody::Dock(d)) => d.sel,
                                _ => usize::MAX,
                            };
                            if cur != i {
                                self.set_menu_sel(i);
                            }
                        }
                        _ => {}
                    }
                }
            }
            // a click works even while the cursor is hidden after using the controller (it just shows again)
            if primary_released {
                if let Some(h) = hit {
                    self.show_cursor();
                    self.click(h);
                }
            }
        }

        // keys
        if self.state == UiState::Capture {
            if let Some(cap) = self.capture.as_mut() {
                // each newly pressed Ctrl, Alt or Shift updates the "Ctrl + Alt + ..." preview (version 2 does
                // this on every modifier key press)
                let held = (mods.ctrl as u8) | ((mods.alt as u8) << 1) | ((mods.shift as u8) << 2);
                let newly = held & !cap.mods_held;
                cap.mods_held = held;
                if !cap.pad && newly != 0 {
                    cap.text = format!("{} + \u{2026}", sys::shortcuts::mods_text(sys::shortcuts::current_mods()));
                    cap.text_white = true;
                }
            }
        }
        // a key that opens the input box (Space or Enter on Rename) brings its own text event in the same frame;
        // that text belongs to the key, not to the box (version 2 marks the key handled)
        let mut skip_text = false;
        for e in events {
            match e {
                Event::Key { key, pressed: true, modifiers, .. } => {
                    self.show_cursor();
                    let was_input = self.state == UiState::Input;
                    self.key_down(key, modifiers);
                    if !was_input && self.state == UiState::Input {
                        skip_text = true;
                    }
                }
                // Ctrl+C / Ctrl+X / Ctrl+V (and Ctrl+Insert, Shift+Insert, Shift+Delete) arrive as these instead of
                // key presses, so while choosing a shortcut they are turned back into their keys
                Event::Copy | Event::Cut | Event::Paste(_) if self.state == UiState::Capture => {
                    self.capture_key(clipboard_key_vk(&e), false);
                }
                Event::Text(t) => {
                    if self.state == UiState::Input && !self.search.searching && !skip_text {
                        self.input_text(&t);
                    }
                }
                Event::Paste(t) => {
                    if self.state == UiState::Input && !self.search.searching && !skip_text {
                        self.input_text(&t);
                    }
                }
                Event::MouseWheel { unit, delta, .. } => {
                    if delta.y == 0.0 {
                        continue;
                    }
                    if self.state == UiState::Main {
                        self.move_by(if delta.y < 0.0 { 1 } else { -1 });
                    } else if self.state == UiState::Menu {
                        self.menu_wheel(unit, delta.y);
                    }
                }
                _ => {}
            }
        }
    }

    fn click(&mut self, h: Hit) {
        let main = self.state == UiState::Main;
        match h {
            Hit::Block | Hit::InputBox => {}
            Hit::Tile(i) => {
                if main {
                    if i == self.sel {
                        self.play();
                    } else {
                        self.move_to(i);
                    }
                }
            }
            Hit::Play => self.play(),
            Hit::SegXbox => {
                if main {
                    self.set_mode("Xbox");
                }
            }
            Hit::SegPs4 => {
                if main {
                    self.set_mode("PS4");
                }
            }
            Hit::More => {
                if main {
                    self.open_options(0);
                }
            }
            Hit::MenuButton => {
                if main {
                    self.open_main_menu(0);
                }
            }
            Hit::CtrlChip => {
                if self.status.ds4_installed && !self.status.ds4_running {
                    self.toast("Starting DS4Windows\u{2026}");
                    self.run_bg(|| {
                        sys::ds4::ensure_running();
                    });
                }
            }
            Hit::EmptyScan => self.scan(),
            Hit::EmptyFolder => {
                if self.add_scan_folder() {
                    self.scan();
                }
            }
            Hit::MenuRow(i) | Hit::DockTile(i) => {
                if self.state != UiState::Menu {
                    return;
                }
                self.set_menu_sel(i);
                self.activate_menu();
            }
            Hit::Key(r, c) => self.click_key(r, c),
            Hit::CaptureCancel => self.end_capture(),
            Hit::BusyStop => self.cancel_wait.store(true, Ordering::SeqCst),
            Hit::DetailsShot(i) => self.details_click_shot(i),
            Hit::DetailsFiles => self.details_click_files(),
            Hit::GuideNext => self.guide_turn(1),
            Hit::GuideBack => self.guide_command(Cmd::Back),
        }
    }

    fn key_down(&mut self, key: Key, m: egui::Modifiers) {
        if self.state == UiState::Capture {
            self.capture_key(vk_of(key), key == Key::Escape);
            return;
        }
        if self.state == UiState::Input {
            if self.search_key(key) {
                return;
            }
            self.input_key(key, m);
            return;
        }
        let no_mods = !m.ctrl && !m.alt && !m.shift && !m.command && !m.mac_cmd;
        // on the home screen, typing a letter starts a search (Y, M and O keep their shortcuts)
        if self.state == UiState::Main && !self.details.view && no_mods && !matches!(key, Key::Y | Key::M | Key::O) {
            if let Some(ch) = key_char(key) {
                self.open_search(Some(&ch.to_string()));
                return;
            }
        }
        if self.state == UiState::Main && (key == Key::F3 || (key == Key::F && m.ctrl)) {
            self.open_search(None);
            return;
        }
        let c = match key {
            Key::ArrowLeft => Some(Cmd::Left),
            Key::ArrowRight => Some(Cmd::Right),
            Key::ArrowUp => Some(Cmd::Up),
            Key::ArrowDown => Some(Cmd::Down),
            Key::Enter | Key::Space => Some(Cmd::Accept),
            Key::Escape | Key::Backspace => Some(if self.state == UiState::Main { Cmd::Menu } else { Cmd::Back }),
            Key::Y | Key::M | Key::Tab => Some(Cmd::Mode),
            Key::O => Some(Cmd::Options),
            Key::PageUp => Some(Cmd::PageLeft),
            Key::PageDown => Some(Cmd::PageRight),
            Key::Home => {
                if self.state == UiState::Main {
                    self.move_to(0);
                }
                None
            }
            Key::End => {
                if self.state == UiState::Main && !self.visible.is_empty() {
                    self.move_to(self.visible.len() - 1);
                }
                None
            }
            Key::F11 => {
                let fs = !self.full_screen;
                self.apply_full_screen(fs);
                None
            }
            Key::F5 => {
                if self.state == UiState::Main {
                    self.scan();
                }
                None
            }
            _ => None,
        };
        if let Some(c) = c {
            self.do_cmd(c);
        }
    }

    pub fn do_cmd(&mut self, c: Cmd) {
        match self.state {
            UiState::Capture => return,
            UiState::Input => {
                if self.search_command(c) {
                    return;
                }
                if c == Cmd::Back {
                    self.sfx(Snd::Back);
                    self.close_overlay();
                }
                return;
            }
            UiState::Busy => {
                if c == Cmd::Back {
                    self.sfx(Snd::Back);
                    self.cancel_wait.store(true, Ordering::SeqCst);
                }
                return;
            }
            UiState::Menu => {
                self.menu_command(c);
                return;
            }
            UiState::Guide => {
                self.guide_command(c);
                return;
            }
            UiState::Main => {}
        }
        if self.details.view {
            match c {
                Cmd::Up | Cmd::Back | Cmd::Menu => {
                    self.show_details(false);
                    return;
                }
                Cmd::Down => {
                    self.sfx(Snd::Bump);
                    return;
                }
                _ => {}
            }
        }
        match c {
            Cmd::Left => self.move_by(-1),
            Cmd::Right => self.move_by(1),
            Cmd::PageLeft => self.move_by(-5),
            Cmd::PageRight => self.move_by(5),
            Cmd::Down => {
                if self.cur().is_some() {
                    self.show_details(true);
                } else {
                    self.sfx(Snd::Bump);
                }
            }
            Cmd::Up => self.sfx(Snd::Bump),
            Cmd::Accept => self.play(),
            Cmd::Mode => self.toggle_mode(),
            Cmd::Options => self.open_options(0),
            Cmd::Back => {
                if !self.search.text.is_empty() || self.lib.filter() != "All" {
                    self.search.text.clear();
                    self.lib.filter = Some("All".into());
                    self.save();
                    let keep = self.cur_id();
                    self.rebuild_tiles(keep.as_deref());
                    self.sfx(Snd::Back);
                    self.toast("Showing all games");
                }
            }
            Cmd::Menu => self.open_main_menu(0),
        }
    }

    // ------------------------------------------------------------------------------------------ the text box

    fn input_view(&mut self) -> Option<&mut super::menus::InputView> {
        match self.overlay.as_mut().map(|o| &mut o.body) {
            Some(OvBody::Input(i)) => Some(i),
            _ => None,
        }
    }

    fn input_text(&mut self, t: &str) {
        let Some(iv) = self.input_view() else { return };
        let add: Vec<char> = t.chars().filter(|c| !c.is_control()).collect();
        if add.is_empty() {
            return;
        }
        if iv.all_selected {
            iv.text.clear();
            iv.caret = 0;
            iv.all_selected = false;
        }
        for c in add {
            iv.text.insert(iv.caret, c);
            iv.caret += 1;
        }
        iv.blink = std::time::Instant::now();
    }

    fn input_key(&mut self, key: Key, m: egui::Modifiers) {
        if key == Key::Enter {
            let (text, done) = match self.input_view() {
                Some(iv) => (iv.text.iter().collect::<String>(), iv.done.clone()),
                None => return,
            };
            self.close_overlay();
            if let Some(d) = done {
                d(self, text);
            }
            return;
        }
        if key == Key::Escape {
            self.close_overlay();
            return;
        }
        let Some(iv) = self.input_view() else { return };
        iv.blink = std::time::Instant::now();
        match key {
            Key::A if m.ctrl => iv.all_selected = true,
            Key::Backspace | Key::Delete => {
                if iv.all_selected {
                    iv.text.clear();
                    iv.caret = 0;
                    iv.all_selected = false;
                } else if key == Key::Backspace && iv.caret > 0 {
                    iv.caret -= 1;
                    iv.text.remove(iv.caret);
                } else if key == Key::Delete && iv.caret < iv.text.len() {
                    iv.text.remove(iv.caret);
                }
            }
            Key::ArrowLeft => {
                if iv.all_selected {
                    iv.caret = 0;
                } else {
                    iv.caret = iv.caret.saturating_sub(1);
                }
                iv.all_selected = false;
            }
            Key::ArrowRight => {
                if !iv.all_selected {
                    iv.caret = (iv.caret + 1).min(iv.text.len());
                } else {
                    iv.caret = iv.text.len();
                }
                iv.all_selected = false;
            }
            Key::Home => {
                iv.caret = 0;
                iv.all_selected = false;
            }
            Key::End => {
                iv.caret = iv.text.len();
                iv.all_selected = false;
            }
            _ => {}
        }
    }

    pub fn rumble(&self, strength: f64, ms: i32) {
        if self.lib.rumble && self.pad.index() >= 0 && !self.snapshotting() {
            sys::controller::pulse(strength, ms);
        }
    }
}
