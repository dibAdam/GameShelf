//! The background helper (Agent + AgentHost in version 2): a tray icon plus the shortcut listeners, and a
//! watchdog that presses Start in DS4Windows when it stops itself after an error. No UI toolkit: a plain
//! Win32 message loop, so it stays small.
//!
//! The mutex and event names are the ones version 2 uses, so a v2 helper and a v3 helper (and either UI)
//! see each other.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use chrono::{Local, NaiveDateTime};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{
    E_ACCESSDENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, ReleaseMutex, SetEvent, WaitForSingleObject,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS};
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHQueryUserNotificationState, Shell_NotifyIconW, QUNS_RUNNING_D3D_FULL_SCREEN, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumWindows, GetCursorPos, GetMessageW, GetWindow, GetWindowRect, GetWindowLongW, GWL_STYLE, WS_CAPTION, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, KillTimer, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, SetTimer, TrackPopupMenu,
    TranslateMessage, GW_OWNER, HICON, HMENU, HWND_MESSAGE, IDI_APPLICATION, MF_STRING, MSG, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COMMAND, WM_HOTKEY, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
};

use super::shortcuts;
use crate::{ds4, win32, xinput};

pub const MUTEX_NAME: &str = "GameShelf.Agent.v1";
pub const QUIT_NAME: &str = "GameShelf.Agent.Quit.v1";
/// Held while a game started from GameShelf runs (by the game watcher, or by GameShelf while it waits).
pub const PLAYING_NAME: &str = "GameShelf.Playing.v1";

/// This helper was started by an older one after an update (`--background --updated`).
pub static AFTER_UPDATE: AtomicBool = AtomicBool::new(false);

const SYNCHRONIZE: u32 = 0x0010_0000;
const MUTEX_MODIFY_STATE: u32 = 0x0001;
const EVENT_MODIFY_STATE: u32 = 0x0002;

/// %LOCALAPPDATA%\GameShelf\shortcut-status.txt: "none", "ok" or "taken" (whether the keyboard shortcut
/// could be registered), written by the helper when it starts.
pub fn status_file() -> std::path::PathBuf {
    gs_core::store::dir().join("shortcut-status.txt")
}

/// The helper (v2's or v3's) is running.
pub fn is_running() -> bool {
    let name = win32::wide(MUTEX_NAME);
    match unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE | MUTEX_MODIFY_STATE), false, PCWSTR(name.as_ptr())) } {
        Ok(h) => {
            win32::close(h);
            true
        }
        // it exists but belongs to someone else (.NET threw here)
        Err(e) => e.code() == E_ACCESSDENIED,
    }
}

/// Starts the helper (`GameShelf.exe --background`) unless it's already running.
pub fn launch() {
    if is_running() {
        return;
    }
    if let Err(e) = win32::spawn(&gs_core::exe_path(), "--background") {
        gs_core::log::err("Agent.Launch", &e);
    }
}

/// Asks the helper to quit and waits up to 2 s for it to go.
pub fn stop() {
    let name = win32::wide(QUIT_NAME);
    if let Ok(ev) = unsafe { OpenEventW(SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE | EVENT_MODIFY_STATE), false, PCWSTR(name.as_ptr())) } {
        if let Err(e) = unsafe { SetEvent(ev) } {
            gs_core::log::err("Agent.Stop", &e);
        }
        win32::close(ev);
    }
    for _ in 0..40 {
        if !is_running() {
            break;
        }
        sleep(Duration::from_millis(50));
    }
}

pub fn restart() {
    stop();
    launch();
}

/// %LOCALAPPDATA%\GameShelf\helper-version.txt: the version of the helper that runs (written when it starts;
/// helpers older than 3.1.4 never write it).
fn version_file() -> std::path::PathBuf {
    gs_core::store::dir().join("helper-version.txt")
}

/// Starts the helper, or restarts it when the running one is older than this GameShelf (an old helper keeps
/// its old shortcut behaviour until it restarts; helpers from before 3.1.0 never update themselves).
pub fn launch_current() {
    if !is_running() {
        launch();
        return;
    }
    let running = std::fs::read_to_string(version_file()).ok().and_then(|s| gs_update::Version::parse(&s));
    if running.is_none_or(|v| v < gs_update::Version::current()) {
        restart();
    }
}

/// Tells the helper a game started from GameShelf is running, for as long as this lives (so it pauses the
/// shortcuts). Several can live at once (GameShelf while it waits, then the game watcher).
pub struct Playing(Option<HANDLE>);

impl Playing {
    pub fn begin() -> Playing {
        let name = win32::wide(PLAYING_NAME);
        Playing(unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok())
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            win32::close(h);
        }
    }
}

/// A game started from GameShelf is running (some `Playing` lives).
pub fn game_playing() -> bool {
    let name = win32::wide(PLAYING_NAME);
    match unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE), false, PCWSTR(name.as_ptr())) } {
        Ok(h) => {
            win32::close(h);
            true
        }
        Err(e) => e.code() == E_ACCESSDENIED,
    }
}

/// A game is on: one of the library's games is running (in front or not), or the program in front covers
/// the whole screen (a game started outside GameShelf, in full screen or borderless). Never GameShelf itself,
/// and never the desktop.
fn game_on(game_names: &[String]) -> bool {
    if !game_names.is_empty() {
        let procs = win32::processes();
        if procs.iter().any(|(_, p)| game_names.iter().any(|n| win32::eq_ignore_case(n, p))) {
            return true;
        }
    }
    front_fills_screen()
}

/// The window in front covers its whole monitor (or runs in exclusive full screen), and isn't GameShelf or
/// the desktop/Explorer.
fn front_fills_screen() -> bool {
    let fg = win32::get_foreground_window();
    if fg == 0 {
        return false;
    }
    let h = win32::hwnd(fg);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let name = win32::process_path(pid).map(|p| gs_core::exes::file_stem(&p)).unwrap_or_default();
    if name.is_empty() || ["GameShelf", "explorer", "ShellExperienceHost", "StartMenuExperienceHost", "SearchHost", "LockApp"].iter().any(|x| win32::eq_ignore_case(&name, x)) {
        return false;
    }
    if matches!(unsafe { SHQueryUserNotificationState() }, Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN) {
        return true;
    }
    unsafe {
        // a window with a title bar (a maximized browser with the taskbar hidden) isn't a game
        if (GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0) == WS_CAPTION.0 {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

/// The process names of every game in the library (read off the UI thread: it looks inside game folders).
fn library_game_names() -> Vec<String> {
    let lib = gs_core::store::load();
    let mut out: Vec<String> = Vec::new();
    for g in &lib.games {
        for n in crate::runner::watch_names(g) {
            if !out.iter().any(|x| win32::eq_ignore_case(x, &n)) {
                out.push(n);
            }
        }
    }
    out
}

/// Finds GameShelf's main window (not this helper and not the game watcher): the main window of another
/// GameShelf process — its first visible, unowned top-level window, like .NET's Process.MainWindowHandle —
/// when its title is exactly "GameShelf". 0 when there is none.
pub fn find_ui_window() -> isize {
    let me = std::process::id();
    let pids: Vec<u32> = win32::process_ids_by_name("GameShelf").into_iter().filter(|&p| p != me).collect();
    if pids.is_empty() {
        return 0;
    }
    struct Ctx {
        pids: Vec<u32>,
        first: HashMap<u32, isize>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp.0 as *mut Ctx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if ctx.pids.contains(&pid) && !ctx.first.contains_key(&pid) {
            let owned = GetWindow(h, GW_OWNER).map(|o| !o.0.is_null()).unwrap_or(false);
            if !owned && IsWindowVisible(h).as_bool() {
                ctx.first.insert(pid, win32::raw(h));
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pids, first: HashMap::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    for p in &ctx.pids {
        if let Some(&h) = ctx.first.get(p) {
            if window_text(h) == "GameShelf" {
                return h;
            }
        }
    }
    0
}

/// A window's title.
pub fn window_text(h: isize) -> String {
    unsafe {
        let n = GetWindowTextLengthW(win32::hwnd(h));
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(win32::hwnd(h), &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

/// Brings the other GameShelf window to the front (it may still be starting: tries for 3 s).
/// What a second GameShelf.exe does before exiting (Program.ActivateExisting).
pub fn activate_existing() {
    for _ in 0..20 {
        let h = find_ui_window();
        if h != 0 {
            win32::force_foreground(h);
            return;
        }
        sleep(Duration::from_millis(150)); // the other copy may still be starting
    }
}

/// Runs the helper until it's told to quit (`--background`). Returns at once (0) when another helper
/// already runs. Must be called on a thread that does nothing else: it runs that thread's message loop.
pub fn run() -> i32 {
    let mname = win32::wide(MUTEX_NAME);
    let mutex = match unsafe { CreateMutexW(None, true, PCWSTR(mname.as_ptr())) } {
        Ok(h) => h,
        Err(e) => {
            gs_core::log::err("Agent.Run", &e);
            return 0;
        }
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        win32::close(mutex);
        return 0;
    }
    let _ = std::fs::write(version_file(), gs_update::Version::current().to_string());
    let qname = win32::wide(QUIT_NAME);
    match unsafe { CreateEventW(None, false, false, PCWSTR(qname.as_ptr())) } {
        Ok(quit) => {
            host_run(quit);
            win32::close(quit);
        }
        Err(e) => gs_core::log::err("Agent.Run", &e),
    }
    unsafe {
        let _ = ReleaseMutex(mutex);
    }
    win32::close(mutex);
    0
}

// ---------------------------------------------------------------------------------------------- host

const TRAY_MSG: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
const HOTKEY_ID: i32 = 1;
const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;

/// The DS4Windows watchdog's state, shared with its worker thread.
struct Watchdog {
    checking: AtomicBool,
    gave_up: AtomicBool,
    warning_shown: AtomicBool,
    st: Mutex<WatchState>,
}

struct WatchState {
    /// DS4Windows' log time last looked at (None = DateTime.MinValue: look again)
    last_log_seen: Option<SystemTime>,
    /// local time of the last Start press
    last_restart: Option<NaiveDateTime>,
    restarts: i32,
}

struct Host {
    quit: HANDLE,
    tray_hwnd: HWND,
    hotkey_hwnd: HWND,
    icon: HICON,
    own_icon: bool,
    tip: String,
    taskbar_created: u32,
    pad_mask: i32,
    pad_index: i32,
    /// the keyboard shortcut (virtual key, modifiers), 0 = not set
    key: (i32, i32),
    hotkey_on: bool,
    /// the shortcuts keep working during games (the setting)
    in_games: bool,
    /// a game is running or in front: the shortcuts are paused
    paused: bool,
    next_game_check: Instant,
    /// the library games' process names, refreshed off this thread
    game_names: Arc<Mutex<Vec<String>>>,
    next_names: Instant,
    next_pad_scan: Option<Instant>,
    last_trigger: Option<Instant>,
    wait_for_ui_until: Option<Instant>,
    /// ignore buttons already held when the helper starts
    was_held: bool,
    next_ds4_check: Instant,
    /// next look for a newer GameShelf on GitHub
    next_update: Instant,
    /// next look whether a newer GameShelf was installed (then this helper restarts on it)
    next_version_look: Instant,
    wd: Arc<Watchdog>,
    exiting: bool,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(f)))
}

/// The tray icon's tooltip: "GameShelf — <pad shortcut> or <key shortcut>", at most 63 characters.
pub fn tray_text(lib: &gs_core::LibraryData) -> String {
    let mut hint = Vec::new();
    if lib.pad_shortcut != 0 {
        hint.push(shortcuts::pad_text(lib.pad_shortcut));
    }
    if lib.key_shortcut != 0 {
        hint.push(shortcuts::key_text(lib.key_shortcut, lib.key_mods));
    }
    let text = format!("GameShelf{}", if hint.is_empty() { String::new() } else { format!(" \u{2014} {}", hint.join(" or ")) });
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() > 63 {
        String::from_utf16_lossy(&units[..63])
    } else {
        text
    }
}

fn host_run(quit: HANDLE) {
    let lib = gs_core::store::load();
    unsafe {
        let Ok(hmod) = GetModuleHandleW(PCWSTR::null()) else { return };
        let class = win32::wide("GameShelf.Agent");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hmod.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = win32::wide("GameShelf helper");
        // a hidden top-level window for the tray icon (it also hears "TaskbarCreated" when Explorer restarts)
        let Ok(tray_hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hmod.into()),
            None,
        ) else {
            return;
        };
        // a message-only window for the hotkey
        let hotkey_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hmod.into()),
            None,
        )
        .unwrap_or(tray_hwnd);

        let exe = win32::wide(&gs_core::exe_path());
        let mut small = HICON::default();
        let mut own_icon = ExtractIconExW(PCWSTR(exe.as_ptr()), 0, None, Some(&mut small), 1) > 0 && !small.is_invalid();
        let icon = if own_icon {
            small
        } else {
            own_icon = false;
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        };

        let tb = win32::wide("TaskbarCreated");
        let mut host = Host {
            quit,
            tray_hwnd,
            hotkey_hwnd,
            icon,
            own_icon,
            tip: tray_text(&lib),
            taskbar_created: RegisterWindowMessageW(PCWSTR(tb.as_ptr())),
            pad_mask: lib.pad_shortcut,
            pad_index: -1,
            key: (lib.key_shortcut, lib.key_mods),
            hotkey_on: false,
            in_games: lib.shortcuts_in_games,
            paused: false,
            next_game_check: Instant::now(),
            game_names: Arc::new(Mutex::new(Vec::new())),
            next_names: Instant::now(),
            next_pad_scan: None,
            last_trigger: None,
            wait_for_ui_until: None,
            was_held: true,
            next_ds4_check: Instant::now() + Duration::from_secs(20),
            next_update: Instant::now() + Duration::from_secs(180),
            next_version_look: Instant::now() + Duration::from_secs(60),
            wd: Arc::new(Watchdog {
                checking: AtomicBool::new(false),
                gave_up: AtomicBool::new(false),
                warning_shown: AtomicBool::new(false),
                st: Mutex::new(WatchState { last_log_seen: None, last_restart: None, restarts: 0 }),
            }),
            exiting: false,
        };
        add_tray(&host);
        let status = register_key(&mut host);
        let _ = std::fs::write(status_file(), status);

        HOST.with(|h| *h.borrow_mut() = Some(host));
        SetTimer(Some(tray_hwnd), TIMER_ID, 40, None);

        // Make sure DS4Windows is up (this is what runs at Windows startup).
        let _ = std::thread::Builder::new().name("Agent.Ds4".into()).spawn(|| {
            if ds4::installed() {
                ds4::ensure_running();
            }
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if let Some(host) = HOST.with(|h| h.borrow_mut().take()) {
            if host.hotkey_hwnd != host.tray_hwnd {
                let _ = DestroyWindow(host.hotkey_hwnd);
            }
            let _ = DestroyWindow(host.tray_hwnd);
            if host.own_icon {
                let _ = DestroyIcon(host.icon);
            }
        }
    }
}

/// Registers the keyboard shortcut with Windows: "none" (not set), "ok" or "taken" (another app has it).
fn register_key(host: &mut Host) -> &'static str {
    let (vk, mods) = host.key;
    if vk == 0 || host.hotkey_on {
        return if vk == 0 { "none" } else { "ok" };
    }
    let ok = unsafe {
        RegisterHotKey(Some(host.hotkey_hwnd), HOTKEY_ID, HOT_KEY_MODIFIERS((mods | shortcuts::MOD_NO_REPEAT) as u32), vk as u32)
    }
    .is_ok();
    host.hotkey_on = ok;
    if ok { "ok" } else { "taken" }
}

/// Gives the keyboard shortcut back to Windows, so the game in front gets those keys.
fn unregister_key(host: &mut Host) {
    if host.hotkey_on {
        unsafe {
            let _ = UnregisterHotKey(Some(host.hotkey_hwnd), HOTKEY_ID);
        }
        host.hotkey_on = false;
    }
}

/// Once a second: pauses the shortcuts while a game runs or is in front (unless they should work in games),
/// and turns them back on after.
fn check_games(host: &mut Host) {
    if host.in_games || (host.pad_mask == 0 && host.key.0 == 0) {
        return;
    }
    let now = Instant::now();
    if now < host.next_game_check {
        return;
    }
    host.next_game_check = now + Duration::from_secs(1);
    if now >= host.next_names {
        host.next_names = now + Duration::from_secs(10 * 60);
        let names = host.game_names.clone();
        let _ = std::thread::Builder::new().name("Agent.GameNames".into()).spawn(move || {
            let list = library_game_names();
            *names.lock().unwrap_or_else(|e| e.into_inner()) = list;
        });
    }
    let paused = game_playing() || {
        let names = host.game_names.lock().unwrap_or_else(|e| e.into_inner());
        game_on(&names)
    };
    if paused == host.paused {
        return;
    }
    host.paused = paused;
    host.was_held = true; // buttons held when the game ends don't open GameShelf
    if paused {
        unregister_key(host);
    } else {
        register_key(host);
    }
}

fn notify_data(host: &Host) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: host.tray_hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn copy_into(dst: &mut [u16], s: &str) {
    let units: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..units.len()].copy_from_slice(&units);
    dst[units.len()] = 0;
}

fn add_tray(host: &Host) {
    let mut d = notify_data(host);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = TRAY_MSG;
    d.hIcon = host.icon;
    copy_into(&mut d.szTip, &host.tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

fn remove_tray(host: &Host) {
    let d = notify_data(host);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &d);
    }
}

fn balloon(host: &Host, title: &str, text: &str) {
    let mut d = notify_data(host);
    d.uFlags = NIF_INFO;
    copy_into(&mut d.szInfoTitle, title);
    copy_into(&mut d.szInfo, text);
    d.dwInfoFlags = NIIF_WARNING;
    d.Anonymous.uTimeout = 10000;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

unsafe extern "system" fn wnd_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_ID => {
            with_host(tick);
            LRESULT(0)
        }
        WM_HOTKEY => {
            with_host(|host| {
                if !host.paused {
                    show_ui(host);
                }
            });
            LRESULT(0)
        }
        TRAY_MSG => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => {
                    with_host(show_ui);
                }
                WM_RBUTTONUP => {
                    let tray = with_host(|host| host.tray_hwnd);
                    if let Some(tray) = tray {
                        let cmd = show_menu(tray);
                        if cmd == CMD_OPEN {
                            with_host(show_ui);
                        } else if cmd == CMD_QUIT {
                            with_host(exit_thread);
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => LRESULT(0),
        _ => {
            let tb = with_host(|host| host.taskbar_created).unwrap_or(0);
            if tb != 0 && msg == tb {
                with_host(|host| add_tray(host)); // Explorer restarted: put the icon back
                return LRESULT(0);
            }
            DefWindowProcW(h, msg, wp, lp)
        }
    }
}

/// The tray menu: "Open GameShelf" (bold) and "Quit GameShelf". Returns the chosen command (0 = none).
fn show_menu(owner: HWND) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let open = win32::wide("Open GameShelf");
        let quit = win32::wide("Quit GameShelf");
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit.as_ptr()));
        let _ = SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, owner, None).0 as usize;
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        destroy_menu(menu);
        cmd
    }
}

fn destroy_menu(m: HMENU) {
    unsafe {
        let _ = DestroyMenu(m);
    }
}

fn exit_thread(host: &mut Host) {
    if host.exiting {
        return;
    }
    host.exiting = true;
    unsafe {
        let _ = KillTimer(Some(host.tray_hwnd), TIMER_ID);
        let _ = UnregisterHotKey(Some(host.hotkey_hwnd), HOTKEY_ID);
    }
    remove_tray(host);
    unsafe { PostQuitMessage(0) };
}

/// Looks for a newer GameShelf every few hours (off this thread), and restarts the helper on a newer installed
/// version. True when the helper is quitting for that.
fn updates(host: &mut Host) -> bool {
    let now = Instant::now();
    if now >= host.next_update {
        host.next_update = now + Duration::from_secs(6 * 3600);
        let _ = std::thread::Builder::new().name("update".into()).spawn(|| {
            gs_update::cleanup_old();
            gs_update::check_and_apply();
        });
    }
    if now >= host.next_version_look {
        host.next_version_look = now + Duration::from_secs(60);
        // once per helper: a helper started for an update never restarts itself again (no loop if the swap failed)
        if !AFTER_UPDATE.load(Ordering::Relaxed) && gs_update::installed_is_newer() {
            match win32::spawn(&gs_core::exe_path(), "--background --updated") {
                Ok(_) => {
                    exit_thread(host);
                    return true;
                }
                Err(e) => gs_core::log::err("Agent.update", &e),
            }
        }
    }
    false
}

fn tick(host: &mut Host) {
    if host.exiting {
        return;
    }
    if unsafe { WaitForSingleObject(host.quit, 0) } == WAIT_OBJECT_0 {
        exit_thread(host);
        return;
    }
    if updates(host) {
        return;
    }

    if host.wait_for_ui_until.is_some_and(|t| t > Instant::now()) {
        let h = find_ui_window();
        if h != 0 {
            host.wait_for_ui_until = None;
            win32::force_foreground(h);
        }
    }

    check_ds4(host);
    check_games(host);

    if host.pad_mask == 0 {
        return;
    }
    let mut st = None;
    if host.pad_index >= 0 {
        st = xinput::try_get(host.pad_index as u32);
        if st.is_none() {
            host.pad_index = -1;
        }
    }
    if host.pad_index < 0 {
        let now = Instant::now();
        if host.next_pad_scan.is_some_and(|t| now < t) {
            return;
        }
        host.next_pad_scan = Some(now + Duration::from_secs(2));
        for i in 0..4u32 {
            if let Some(s) = xinput::try_get(i) {
                host.pad_index = i as i32;
                st = Some(s);
                break;
            }
        }
        if st.is_none() {
            return;
        }
        host.was_held = true;
    }
    let Some(st) = st else { return };
    let held = (st.gamepad.w_buttons as i32 & host.pad_mask) == host.pad_mask;
    if held && !host.was_held && !host.paused {
        show_ui(host);
    }
    host.was_held = held;
}

/// Every 5 s, only when DS4Windows' log changed: if it stopped itself after an error (for example
/// "ViGEm Device Plugin Failed" after a Bluetooth reconnect), press Start for it. Up to 3 tries, 30 s apart;
/// the count resets once a controller plugs in fine again.
fn check_ds4(host: &mut Host) {
    let wd = host.wd.clone();
    if wd.gave_up.load(Ordering::SeqCst) && !wd.warning_shown.load(Ordering::SeqCst) {
        wd.warning_shown.store(true, Ordering::SeqCst);
        balloon(
            host,
            "Controller not working",
            "DS4Windows keeps failing to set up the controller. Restart the PC (use Update and restart if offered).",
        );
    }
    let now = Instant::now();
    if wd.checking.load(Ordering::SeqCst) || now < host.next_ds4_check {
        return;
    }
    host.next_ds4_check = now + Duration::from_secs(5);
    let stamp = ds4::log_write_time();
    {
        let mut st = wd.st.lock().unwrap_or_else(|e| e.into_inner());
        if stamp == st.last_log_seen {
            return; // nothing new in DS4Windows' log: no work
        }
        st.last_log_seen = stamp;
    }
    wd.checking.store(true, Ordering::SeqCst);
    let spawned = std::thread::Builder::new().name("Agent.CheckDs4".into()).spawn({
        let wd = wd.clone();
        move || {
            watchdog_pass(&wd);
            wd.checking.store(false, Ordering::SeqCst);
        }
    });
    if spawned.is_err() {
        wd.checking.store(false, Ordering::SeqCst);
    }
}

fn watchdog_pass(wd: &Watchdog) {
    if !ds4::running() {
        return;
    }
    let h = ds4::read_health();
    let mut st = wd.st.lock().unwrap_or_else(|e| e.into_inner());
    let now = Local::now().naive_local();
    // seconds since the last Start press (forever when there was none)
    let since = st.last_restart.map(|t| (now - t).num_milliseconds() as f64 / 1000.0).unwrap_or(f64::MAX);
    if h.last_good_plug > st.last_restart || (!h.stopped_after_error && since / 60.0 > 2.0) {
        st.restarts = 0;
        if h.last_good_plug > st.last_restart {
            wd.gave_up.store(false, Ordering::SeqCst);
            wd.warning_shown.store(false, Ordering::SeqCst);
        }
    }
    if !h.stopped_after_error || wd.gave_up.load(Ordering::SeqCst) {
        return;
    }
    if since < 30.0 {
        st.last_log_seen = None; // look again in 5 s
        return;
    }
    if st.restarts >= 3 {
        wd.gave_up.store(true, Ordering::SeqCst);
        return;
    }
    st.restarts += 1;
    st.last_restart = Some(now);
    drop(st);
    ds4::start_service();
}

fn show_ui(host: &mut Host) {
    if host.last_trigger.is_some_and(|t| t.elapsed() < Duration::from_millis(700)) {
        return;
    }
    host.last_trigger = Some(Instant::now());
    let h = find_ui_window();
    if h != 0 {
        win32::force_foreground(h);
        return;
    }
    match win32::spawn(&gs_core::exe_path(), "") {
        Ok(()) => host.wait_for_ui_until = Some(Instant::now() + Duration::from_secs(15)),
        Err(e) => gs_core::log::err("AgentHost.ShowUi", &e),
    }
}
