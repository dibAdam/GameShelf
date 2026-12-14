//! Xbox-controller state (XInput in version 2). DS4Windows turns the DualShock 4 into a virtual Xbox pad
//! in Xbox mode, so this is how GameShelf reads the buttons.

use std::sync::OnceLock;
use windows::core::{s, PCSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

pub const UP: u16 = 0x1;
pub const DOWN: u16 = 0x2;
pub const LEFT: u16 = 0x4;
pub const RIGHT: u16 = 0x8;
pub const START: u16 = 0x10;
pub const BACK: u16 = 0x20;
pub const LTHUMB: u16 = 0x40;
pub const RTHUMB: u16 = 0x80;
pub const LB: u16 = 0x100;
pub const RB: u16 = 0x200;
/// Only reported by XInputGetStateEx (the PS button through DS4Windows).
pub const GUIDE: u16 = 0x400;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;

/// XINPUT_GAMEPAD
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gamepad {
    pub w_buttons: u16,
    pub b_left_trigger: u8,
    pub b_right_trigger: u8,
    pub s_thumb_lx: i16,
    pub s_thumb_ly: i16,
    pub s_thumb_rx: i16,
    pub s_thumb_ry: i16,
}

/// XINPUT_STATE
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub dw_packet_number: u32,
    pub gamepad: Gamepad,
}

/// XINPUT_VIBRATION
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Vibration {
    left: u16,
    right: u16,
}

type GetStateFn = unsafe extern "system" fn(u32, *mut State) -> u32;
type SetStateFn = unsafe extern "system" fn(u32, *mut Vibration) -> u32;

struct Api {
    /// xinput1_4.dll ordinal 100 (undocumented XInputGetStateEx, also reports the Guide / PS button)
    get_ex: Option<GetStateFn>,
    /// xinput1_4.dll XInputGetState
    get14: Option<GetStateFn>,
    /// xinput9_1_0.dll XInputGetState
    get91: Option<GetStateFn>,
    /// xinput1_4.dll XInputSetState
    set14: Option<SetStateFn>,
}

fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let mut a = Api { get_ex: None, get14: None, get91: None, set14: None };
        if let Ok(m) = LoadLibraryW(windows::core::w!("xinput1_4.dll")) {
            a.get_ex = GetProcAddress(m, PCSTR(100usize as *const u8)).map(|f| std::mem::transmute::<_, GetStateFn>(f));
            a.get14 = GetProcAddress(m, s!("XInputGetState")).map(|f| std::mem::transmute::<_, GetStateFn>(f));
            a.set14 = GetProcAddress(m, s!("XInputSetState")).map(|f| std::mem::transmute::<_, SetStateFn>(f));
        }
        if a.get_ex.is_none() || a.get14.is_none() {
            if let Ok(m) = LoadLibraryW(windows::core::w!("xinput9_1_0.dll")) {
                a.get91 = GetProcAddress(m, s!("XInputGetState")).map(|f| std::mem::transmute::<_, GetStateFn>(f));
            }
        }
        a
    })
}

/// The state of pad `index` (0-3), or None when no pad is connected there (XInput.TryGet).
/// Tries XInputGetStateEx first, then xinput1_4's and xinput9_1_0's XInputGetState.
pub fn try_get(index: u32) -> Option<State> {
    let a = api();
    let mut st = State::default();
    let f = a.get_ex.or(a.get14).or(a.get91)?;
    let r = unsafe { f(index, &mut st) };
    if r == 0 {
        Some(st)
    } else {
        None
    }
}

/// XInputSetState (xinput1_4.dll only, like version 2): motor speeds 0-65535. False only when the function
/// isn't available (version 2 ignored XInputSetState's result too).
pub fn set_vibration(index: u32, left: u16, right: u16) -> bool {
    let Some(f) = api().set14 else { return false };
    let mut v = Vibration { left, right };
    unsafe {
        f(index, &mut v);
    }
    true
}
