//! Everything the window needs from Windows and from the GameShelf crates, in one place.

pub use gs_sound::Snd;

/// Lower-case letters and digits only (Uninstaller.Norm), used for search.
pub fn norm(s: &str) -> String {
    gs_uninstall::uninstaller::norm(s)
}

pub mod sfx {
    pub use gs_sound::{duck, set_active, set_music_on, set_sounds_on, set_volume, shutdown, start, suspend};

    pub fn play(s: super::Snd, pan: f32, gain: f32) {
        gs_sound::play_with(s, pan, gain);
    }
}

pub mod scanner {
    pub use gs_scan::scanner::{default_folders, epic_manifest_dir, merge, scan_all, steam_path};
}

pub mod artwork {
    pub use gs_scan::artwork::{copy_custom, fetch_online, from_steam_cache, needs_art, reset};
}

pub mod game_info {
    pub use gs_scan::game_info::{fetch_online, file_version_info, folder_size, installed_on, version};
}

pub mod ds4 {
    pub use gs_ds4::ds4::{ensure_profile, ensure_running, installed, read_status, set_mode};

    /// Opens DS4Windows (like double-clicking it).
    pub fn open_app() {
        let Some(exe) = gs_ds4::ds4::exe() else { return };
        let dir = std::path::Path::new(&exe).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        if let Err(e) = gs_ds4::win32::shell_execute(&exe, "", &dir) {
            gs_core::log::err("open DS4Windows", &e);
        }
    }
}

pub mod runner {
    pub use gs_ds4::runner::{any_running, watch_names};
    use gs_core::GameEntry;

    pub enum StartError {
        /// the user said No to a prompt (ERROR_CANCELLED)
        Cancelled,
        Failed(String),
    }

    pub fn start(g: &GameEntry) -> Result<(), StartError> {
        gs_ds4::runner::start(g).map_err(|e| {
            if e.raw_os_error() == Some(1223) {
                StartError::Cancelled
            } else {
                gs_core::log::err("start game", &e);
                StartError::Failed(gs_ds4::win32::error_message(&e))
            }
        })
    }
}

pub mod startup {
    pub use gs_ds4::startup::apply;
}

/// The background helper. Starting and stopping it run one at a time, in the order they were asked for, on
/// one worker thread, so a quick "stop, then start again" can never finish the wrong way round.
pub mod agent {
    pub use gs_ds4::agent::status_file;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, OnceLock};

    type Job = Box<dyn FnOnce() + Send>;

    fn queue() -> &'static Mutex<Sender<Job>> {
        static Q: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
        Q.get_or_init(|| {
            let (tx, rx) = channel::<Job>();
            let _ = std::thread::Builder::new().name("agent".into()).spawn(move || {
                for job in rx {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                        gs_core::log::error("background helper: start/stop failed");
                    }
                }
            });
            Mutex::new(tx)
        })
    }

    /// Queues `f` and returns at once.
    fn enqueue(f: impl FnOnce() + Send + 'static) -> std::sync::mpsc::Receiver<()> {
        let (done_tx, done_rx) = channel();
        let job: Job = Box::new(move || {
            f();
            let _ = done_tx.send(());
        });
        if let Ok(q) = queue().lock() {
            let _ = q.send(job);
        }
        done_rx
    }

    /// Asks for the helper to stop and returns at once.
    pub fn stop_later() {
        enqueue(gs_ds4::agent::stop);
    }

    /// Asks for the helper to start and returns at once.
    pub fn launch_later() {
        enqueue(gs_ds4::agent::launch);
    }

    /// Starts the helper, after anything already asked for, and waits for it.
    pub fn launch() {
        let _ = enqueue(gs_ds4::agent::launch).recv();
    }

    /// Stops the helper, after anything already asked for, and waits for it.
    pub fn stop() {
        let _ = enqueue(gs_ds4::agent::stop).recv();
    }

    /// Restarts the helper, after anything already asked for, and waits for it.
    pub fn restart() {
        let _ = enqueue(gs_ds4::agent::restart).recv();
    }
}

pub mod shortcuts {
    pub use gs_ds4::shortcuts::{key_text, pad_mask, pad_text, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    fn down(vk: i32) -> bool {
        // SAFETY: plain query of the keyboard state.
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    /// The modifier keys held right now (MOD_* bits).
    pub fn current_mods() -> i32 {
        let mut m = 0;
        if down(0x11) {
            m |= MOD_CTRL;
        }
        if down(0x12) {
            m |= MOD_ALT;
        }
        if down(0x10) {
            m |= MOD_SHIFT;
        }
        if down(0x5B) || down(0x5C) {
            m |= MOD_WIN;
        }
        m
    }

    pub fn is_modifier_vk(vk: i32) -> bool {
        matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
    }

    /// "Ctrl + Alt" (the modifiers alone, in key_text's order)
    pub fn mods_text(mods: i32) -> String {
        let mut parts = Vec::new();
        if mods & MOD_CTRL != 0 {
            parts.push("Ctrl");
        }
        if mods & MOD_ALT != 0 {
            parts.push("Alt");
        }
        if mods & MOD_SHIFT != 0 {
            parts.push("Shift");
        }
        if mods & MOD_WIN != 0 {
            parts.push("Win");
        }
        parts.join(" + ")
    }
}

pub mod boost {
    pub use gs_boost::{apply_gpu, begin_game, dedicated_gpu, end_game, has_battery, plugged_in, short_gpu, undo_gpu, watcher_running};

    /// "Best performance" was turned on for a game and not put back yet.
    pub fn power_boost_active() -> bool {
        gs_boost::SystemChanges::load().power_boost_active
    }
}

pub mod controller {
    use gs_ds4::Controller;

    pub fn battery() -> i32 {
        Controller::instance().battery()
    }
    pub fn charging() -> bool {
        Controller::instance().charging()
    }
    pub fn refresh_battery() {
        Controller::instance().refresh_battery();
    }
    pub fn set_pad_index(i: i32) {
        Controller::instance().set_pad_index(i);
    }
    pub fn set_lightbar_enabled(on: bool) {
        Controller::instance().set_lightbar_enabled(on);
    }
    pub fn set_lightbar(r: u8, g: u8, b: u8) {
        Controller::instance().set_lightbar(r, g, b);
    }
    pub fn reassert() {
        Controller::instance().reassert();
    }
    pub fn pulse(strength: f64, ms: i32) {
        Controller::instance().pulse(strength, ms);
    }
}

pub mod xinput {
    pub use gs_ds4::xinput::{A, B, BACK, DOWN, LB, LEFT, RB, RIGHT, START, UP, X, Y};

    pub struct State {
        pub buttons: u16,
        pub lx: i16,
        pub ly: i16,
    }

    pub fn try_get(i: u32) -> Option<State> {
        gs_ds4::xinput::try_get(i).map(|s| State { buttons: s.gamepad.w_buttons, lx: s.gamepad.s_thumb_lx, ly: s.gamepad.s_thumb_ly })
    }
}

pub mod backups {
    pub use gs_uninstall::save_backups::{all, delete, dir, for_game, restore, SaveBackupInfo};
}

pub mod trailers {
    pub use gs_trailers::trailers::{cache_bytes, clear, get};
    pub use gs_trailers::{Frame, Player};
}

/// The GameShelf window itself, once it exists.
pub mod window {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    static MAIN: AtomicIsize = AtomicIsize::new(0);

    pub fn set(h: isize) {
        MAIN.store(h, Ordering::Relaxed);
    }

    pub fn get() -> isize {
        MAIN.load(Ordering::Relaxed)
    }

    /// True while the GameShelf window is the active one (version 2's IsActive). A dialog GameShelf opened
    /// (a file picker) is a different window, so it counts as not active, as in version 2.
    pub fn is_foreground() -> bool {
        let h = get();
        if h == 0 {
            return true;
        }
        // SAFETY: plain query with no arguments.
        let fg = unsafe { GetForegroundWindow() };
        fg.0 as isize == h
    }
}

pub mod dialogs {
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use std::num::NonZeroIsize;

    /// The GameShelf window as the owner of a file picker, so the picker stays on top of it and the window
    /// waits for it (version 2's ShowDialog(this)).
    struct Owner(NonZeroIsize);

    impl HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: the GameShelf window lives for the whole time a picker is open (the picker blocks it).
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    impl HasDisplayHandle for Owner {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }

    fn new() -> rfd::FileDialog {
        let d = rfd::FileDialog::new();
        match NonZeroIsize::new(super::window::get()) {
            Some(h) => d.set_parent(&Owner(h)),
            None => d,
        }
    }

    pub fn pick_folder(title: &str) -> Option<String> {
        new().set_title(title).pick_folder().map(|p| p.to_string_lossy().to_string())
    }

    pub fn pick_image() -> Option<String> {
        new()
            .set_title("Choose an image")
            .add_filter("Images", &["jpg", "jpeg", "png", "bmp", "webp"])
            .add_filter("All files", &["*"])
            .pick_file()
            .map(|p| p.to_string_lossy().to_string())
    }

    pub fn pick_exe(start_dir: Option<&str>) -> Option<String> {
        let mut d = new().set_title("Choose the game's .exe file").add_filter("Programs (*.exe)", &["exe"]);
        if let Some(s) = start_dir {
            if !s.is_empty() && std::path::Path::new(s).is_dir() {
                d = d.set_directory(s);
            }
        }
        d.pick_file().map(|p| p.to_string_lossy().to_string())
    }
}

/// Windows string comparison (what .NET Framework's culture-aware compare uses).
pub mod text {
    use std::cmp::Ordering;
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{CompareStringEx, COMPARE_STRING_FLAGS, NORM_IGNORECASE};

    pub fn compare(a: &str, b: &str, ignore_case: bool) -> Ordering {
        let wa: Vec<u16> = a.encode_utf16().collect();
        let wb: Vec<u16> = b.encode_utf16().collect();
        let flags = if ignore_case { NORM_IGNORECASE } else { COMPARE_STRING_FLAGS(0) };
        // SAFETY: both slices live across the call; a null locale name means the user's locale.
        let r = unsafe { CompareStringEx(PCWSTR::null(), flags, &wa, &wb, None, None, None) };
        match r.0 {
            1 => Ordering::Less,
            2 => Ordering::Equal,
            3 => Ordering::Greater,
            _ => {
                if ignore_case {
                    a.to_lowercase().cmp(&b.to_lowercase())
                } else {
                    a.cmp(b)
                }
            }
        }
    }
}

pub mod shell {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Opens a folder in File Explorer.
    pub fn open_folder(dir: &str) {
        if let Err(e) = Command::new("explorer.exe").raw_arg(format!("\"{dir}\"")).spawn() {
            gs_core::log::err("open folder", &e);
        }
    }

    /// Opens a file with its app.
    pub fn open_file(path: &str) {
        if let Err(e) = gs_ds4::win32::shell_execute(path, "", "") {
            gs_core::log::err("open file", &e);
        }
    }

    /// Opens File Explorer with the file selected.
    pub fn select_in_explorer(path: &str) {
        let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
    }

    /// The screen's work area (without the taskbar), in physical pixels.
    pub fn work_area() -> (i32, i32, i32, i32) {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
        let mut r = RECT::default();
        // SAFETY: `r` is a valid RECT for SPI_GETWORKAREA to fill.
        let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        if ok.is_err() {
            return (0, 0, 1920, 1040);
        }
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    /// Brings GameShelf's own window to the front (Windows only lets a program do this in some cases).
    pub fn bring_to_front_self() {
        let h = gs_ds4::agent::find_ui_window();
        if h != 0 {
            gs_ds4::win32::force_foreground(h);
        }
    }

    /// Starts another copy of GameShelf with these arguments.
    pub fn start_self(args: &[&str]) -> bool {
        match Command::new(gs_core::exe_path()).args(args).spawn() {
            Ok(_) => true,
            Err(e) => {
                gs_core::log::err("start GameShelf", &e);
                false
            }
        }
    }

    /// Path.GetPathRoot: "C:\" for "C:\Games\x", "\\server\share" for UNC paths.
    pub fn path_root(p: &str) -> String {
        let b = p.as_bytes();
        if b.len() >= 2 && b[1] == b':' {
            if b.len() >= 3 && (b[2] == b'\\' || b[2] == b'/') {
                return p[..3].to_string();
            }
            return p[..2].to_string();
        }
        if let Some(rest) = p.strip_prefix("\\\\") {
            let parts: Vec<&str> = rest.splitn(3, '\\').collect();
            if parts.len() >= 2 {
                return format!("\\\\{}\\{}", parts[0], parts[1]);
            }
            return p.to_string();
        }
        if p.starts_with('\\') {
            return "\\".into();
        }
        String::new()
    }

    /// (total, free for this user) of the drive or folder.
    pub fn disk_space(root: &str) -> Option<(u64, u64)> {
        let w = wide(root);
        let mut free = 0u64;
        let mut total = 0u64;
        // SAFETY: `w` is NUL-terminated; the out pointers are valid.
        let r = unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut free), Some(&mut total), None) };
        if r.is_ok() && total > 0 {
            Some((total, free))
        } else {
            None
        }
    }

    /// Every fixed drive that's ready: (root, total, free).
    pub fn fixed_drives_space() -> Vec<(String, u64, u64)> {
        let mut v = Vec::new();
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            let w = wide(&root);
            // SAFETY: `w` is NUL-terminated.
            let t = unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) };
            if t != 3 {
                continue;
            }
            if let Some((total, free)) = disk_space(&root) {
                v.push((root, total, free));
            }
        }
        v
    }

    fn install_dir() -> Option<std::path::PathBuf> {
        std::path::Path::new(&gs_core::exe_path()).parent().map(|p| p.to_path_buf())
    }

    /// Versions saved next to the installed copy (versions\1\GameShelf.exe, ...), newest first.
    pub fn saved_versions() -> Vec<i32> {
        let mut list = Vec::new();
        if let Some(d) = install_dir().map(|d| d.join("versions")) {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if let Ok(n) = name.parse::<i32>() {
                        if e.path().is_dir() && e.path().join("GameShelf.exe").is_file() {
                            list.push(n);
                        }
                    }
                }
            }
        }
        list.sort_by(|a, b| b.cmp(a));
        list
    }

    pub fn switch_script() -> Option<String> {
        let p = install_dir()?.join("Switch-GameShelfVersion.ps1");
        if p.is_file() {
            Some(p.to_string_lossy().to_string())
        } else {
            None
        }
    }

    pub fn run_switch_script(script: &str, v: i32) -> std::io::Result<()> {
        Command::new("powershell.exe")
            .raw_arg(format!("-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{script}\" -Version {v} -Open"))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
    }
}

/// Watches a folder for new or removed games (FileSystemWatcher in version 2).
pub mod watch {
    use notify::{EventKind, RecursiveMode, Watcher as _};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    pub struct Watcher {
        _w: notify::RecommendedWatcher,
        changed: Arc<AtomicBool>,
    }

    /// `*.item`, `appmanifest_*.acf`: one `*` at most, case-insensitive (like Windows).
    fn matches(pattern: &str, name: &str) -> bool {
        let p = pattern.to_lowercase();
        let n = name.to_lowercase();
        match p.split_once('*') {
            Some((a, b)) => n.len() >= a.len() + b.len() && n.starts_with(a) && n.ends_with(b),
            None => n == p,
        }
    }

    impl Watcher {
        /// `pattern` None: folders appearing, going or being renamed; Some: matching files appearing, changing or going.
        pub fn new(dir: &str, pattern: Option<&'static str>, ctx: &egui::Context) -> notify::Result<Watcher> {
            let changed = Arc::new(AtomicBool::new(false));
            let flag = changed.clone();
            let ctx = ctx.clone();
            let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                let relevant = match pattern {
                    None => match ev.kind {
                        EventKind::Create(_) => ev.paths.iter().any(|p| p.is_dir()),
                        EventKind::Remove(_) => true,
                        EventKind::Modify(notify::event::ModifyKind::Name(_)) => true,
                        _ => false,
                    },
                    Some(pat) => {
                        matches!(ev.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_))
                            && ev.paths.iter().any(|p| p.file_name().is_some_and(|n| matches(pat, &n.to_string_lossy())))
                    }
                };
                if relevant {
                    flag.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            })?;
            w.watch(Path::new(dir), RecursiveMode::NonRecursive)?;
            Ok(Watcher { _w: w, changed })
        }

        pub fn take_changed(&self) -> bool {
            self.changed.swap(false, Ordering::SeqCst)
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn patterns() {
            assert!(super::matches("appmanifest_*.acf", "appmanifest_570.acf"));
            assert!(super::matches("*.item", "ABC.ITEM"));
            assert!(!super::matches("*.item", "abc.items"));
            assert!(!super::matches("appmanifest_*.acf", "libraryfolders.vdf"));
        }
    }
}
