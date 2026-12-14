//! The controller, read on its own thread (version 2's PadTick). The window is only woken when a button or
//! direction actually does something, so holding nothing costs nothing.

use super::Cmd;
use crate::sys::xinput;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum PadEv {
    /// a command; `a_button` is true when it came from the A / cross button (which rumbles)
    Cmd(Cmd, bool),
    /// the buttons held right now, while a shortcut is being chosen
    Capture(u16),
}

pub struct Pad {
    rx: Receiver<PadEv>,
    active: Arc<AtomicBool>,
    capture: Arc<AtomicBool>,
    index: Arc<AtomicI32>,
}

impl Pad {
    pub fn start(ctx: &egui::Context) -> Pad {
        let (tx, rx) = channel();
        let active = Arc::new(AtomicBool::new(true));
        let capture = Arc::new(AtomicBool::new(false));
        let index = Arc::new(AtomicI32::new(-1));
        let (a, c, ix, ctx) = (active.clone(), capture.clone(), index.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("pad".into()).spawn(move || {
            let mut pad_index: i32 = -1;
            let mut next_scan = Instant::now();
            let mut prev: u16 = 0;
            let mut held_dir = 0;
            let mut repeat_at = Instant::now();
            loop {
                let is_active = a.load(Ordering::Relaxed);
                // in the background GameShelf only checks the controller now and then, so it stays out of the way
                std::thread::sleep(Duration::from_millis(if is_active { 16 } else { 250 }));
                // only while GameShelf is the active window: not while a game, a store's dialog or a file picker
                // is in front (version 2's IsActive check), so presses there never reach GameShelf later
                if !a.load(Ordering::Relaxed) || !crate::sys::window::is_foreground() {
                    prev = 0;
                    held_dir = 0;
                    continue;
                }
                let mut st = None;
                if pad_index >= 0 {
                    st = xinput::try_get(pad_index as u32);
                    if st.is_none() {
                        pad_index = -1;
                        ix.store(-1, Ordering::Relaxed);
                    }
                }
                if pad_index < 0 {
                    if Instant::now() < next_scan {
                        continue;
                    }
                    next_scan = Instant::now() + Duration::from_secs(2);
                    for i in 0..4u32 {
                        if let Some(s) = xinput::try_get(i) {
                            pad_index = i as i32;
                            ix.store(pad_index, Ordering::Relaxed);
                            // ignore buttons already held when the pad appears
                            prev = s.buttons;
                            break;
                        }
                    }
                    continue;
                }
                let Some(st) = st else { continue };
                crate::sys::controller::set_pad_index(pad_index);
                let b = st.buttons;
                let send = |e: PadEv| {
                    if tx.send(e).is_err() {
                        return false;
                    }
                    ctx.request_repaint();
                    true
                };
                if c.load(Ordering::Relaxed) {
                    prev = b;
                    held_dir = 0;
                    if !send(PadEv::Capture(b)) {
                        return;
                    }
                    continue;
                }
                let dir = if b & xinput::LEFT != 0 || st.lx < -20000 {
                    1
                } else if b & xinput::RIGHT != 0 || st.lx > 20000 {
                    2
                } else if b & xinput::UP != 0 || st.ly > 20000 {
                    3
                } else if b & xinput::DOWN != 0 || st.ly < -20000 {
                    4
                } else {
                    0
                };
                let now = Instant::now();
                let dir_cmd = |d: i32| match d {
                    1 => Cmd::Left,
                    2 => Cmd::Right,
                    3 => Cmd::Up,
                    _ => Cmd::Down,
                };
                if dir != held_dir {
                    held_dir = dir;
                    if dir != 0 {
                        if !send(PadEv::Cmd(dir_cmd(dir), false)) {
                            return;
                        }
                        repeat_at = now + Duration::from_millis(380);
                    }
                } else if dir != 0 && now >= repeat_at {
                    if !send(PadEv::Cmd(dir_cmd(dir), false)) {
                        return;
                    }
                    repeat_at = now + Duration::from_millis(110);
                }
                let pressed = b & !prev;
                prev = b;
                if pressed == 0 {
                    continue;
                }
                let ev = if pressed & xinput::A != 0 {
                    Some(PadEv::Cmd(Cmd::Accept, true))
                } else if pressed & xinput::B != 0 {
                    Some(PadEv::Cmd(Cmd::Back, false))
                } else if pressed & xinput::Y != 0 {
                    Some(PadEv::Cmd(Cmd::Mode, false))
                } else if pressed & xinput::X != 0 {
                    Some(PadEv::Cmd(Cmd::Options, false))
                } else if pressed & (xinput::START | xinput::BACK) != 0 {
                    // Menu on the home screen, Back elsewhere (decided on the UI side)
                    Some(PadEv::Cmd(Cmd::Menu, false))
                } else if pressed & xinput::LB != 0 {
                    Some(PadEv::Cmd(Cmd::PageLeft, false))
                } else if pressed & xinput::RB != 0 {
                    Some(PadEv::Cmd(Cmd::PageRight, false))
                } else {
                    None
                };
                if let Some(e) = ev {
                    if !send(e) {
                        return;
                    }
                }
            }
        });
        Pad { rx, active, capture, index }
    }

    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
    }

    pub fn set_capture(&self, on: bool) {
        self.capture.store(on, Ordering::Relaxed);
    }

    pub fn index(&self) -> i32 {
        self.index.load(Ordering::Relaxed)
    }

    pub fn drain(&self) -> Vec<PadEv> {
        self.rx.try_iter().collect()
    }
}
