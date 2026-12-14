//! Test helper: a visible (off-screen) top-level window titled by the first argument, for 4 s.
//! Copied to GameShelf.exe to check agent::find_ui_window from another process.
use windows::core::{w, PCWSTR};
use windows::Win32::UI::WindowsAndMessaging::*;

fn main() {
    let title: Vec<u16> = std::env::args().nth(1).unwrap_or_else(|| "GameShelf".into()).encode_utf16().chain([0]).collect();
    unsafe {
        let _ = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            -32000,
            -32000,
            50,
            50,
            None,
            None,
            None,
            None,
        );
        let start = std::time::Instant::now();
        let mut msg = MSG::default();
        while start.elapsed().as_secs() < 4 {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
