//! Small Win32 helpers (Win32 in version 2): bringing a window to the front, process lookups by name and
//! starting programs the way .NET's Process.Start did.
//!
//! Window handles are passed around as `isize` (0 = none) so callers don't depend on this crate's
//! `windows` version.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYBD_EVENT_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SetForegroundWindow,
    ShowWindow, SHOW_WINDOW_CMD,
};

/// CREATE_NO_WINDOW (ProcessStartInfo.CreateNoWindow).
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub(crate) fn hwnd(h: isize) -> HWND {
    HWND(h as *mut core::ffi::c_void)
}

pub(crate) fn raw(h: HWND) -> isize {
    h.0 as isize
}

pub fn set_foreground_window(h: isize) -> bool {
    unsafe { SetForegroundWindow(hwnd(h)).as_bool() }
}

pub fn show_window(h: isize, cmd: i32) -> bool {
    unsafe { ShowWindow(hwnd(h), SHOW_WINDOW_CMD(cmd)).as_bool() }
}

pub fn get_foreground_window() -> isize {
    unsafe { raw(GetForegroundWindow()) }
}

pub fn is_iconic(h: isize) -> bool {
    unsafe { IsIconic(hwnd(h)).as_bool() }
}

/// Brings a window to the front even when another app (like a game) has focus.
pub fn force_foreground(h: isize) {
    if h == 0 {
        return;
    }
    unsafe {
        let w = hwnd(h);
        let _ = ShowWindow(w, SHOW_WINDOW_CMD(if IsIconic(w).as_bool() { 9 } else { 5 }));
        let fg = GetForegroundWindow();
        if fg == w {
            return;
        }
        let fg_thread = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(w);
        let _ = SetForegroundWindow(w);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if GetForegroundWindow() != w {
            keybd_event(0x12, 0, KEYBD_EVENT_FLAGS(0), 0); // a tap of Alt lets this process take the foreground
            keybd_event(0x12, 0, KEYBD_EVENT_FLAGS(2), 0);
            let _ = SetForegroundWindow(w);
        }
    }
}

// ------------------------------------------------------------------------------------------ processes

/// Every running process as (pid, name), the name the way .NET's Process.ProcessName gives it
/// (file name without a ".exe" ending).
pub fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let mut name = String::from_utf16_lossy(&e.szExeFile[..len]);
            if name.len() >= 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
                name.truncate(name.len() - 4);
            }
            out.push((e.th32ProcessID, name));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Process.GetProcessesByName: the ids of the processes with this name (case ignored).
pub fn process_ids_by_name(name: &str) -> Vec<u32> {
    processes().into_iter().filter(|(_, n)| eq_ignore_case(n, name)).map(|(id, _)| id).collect()
}

/// The full path of a running program (None when it can't be read, e.g. it already ended).
pub fn process_path(pid: u32) -> Option<String> {
    // SAFETY: a query-only handle, closed below; the buffer's size is passed in and updated by the call.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// String.Equals(a, b, StringComparison.OrdinalIgnoreCase).
pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_uppercase() == b.to_uppercase()
}

// ------------------------------------------------------------------------------------------ starting programs

/// Process.Start with UseShellExecute = false: `"<exe>" <args>` with the arguments passed exactly as written
/// (quotes included). The process handle is closed right away.
pub fn spawn(exe: &str, args: &str) -> io::Result<()> {
    let mut c = Command::new(exe);
    if !args.is_empty() {
        c.raw_arg(args);
    }
    c.spawn().map(drop)
}

/// Process.Start with UseShellExecute = true (ShellExecuteEx, as .NET calls it: on a single-threaded COM
/// apartment, no error dialogs). Errors carry the Win32 code: 1223 means the user said No to Windows'
/// permission prompt.
pub fn shell_execute(file: &str, args: &str, dir: &str) -> io::Result<()> {
    let (file, args, dir) = (file.to_string(), args.to_string(), dir.to_string());
    // ShellExecuteEx wants an STA thread; a fresh one is always safe to initialise.
    match std::thread::Builder::new().name("ShellExecute".into()).spawn(move || shell_execute_sta(&file, &args, &dir)) {
        Ok(t) => t.join().unwrap_or_else(|_| Err(io::Error::other("ShellExecute failed"))),
        Err(e) => Err(e),
    }
}

fn shell_execute_sta(file: &str, args: &str, dir: &str) -> io::Result<()> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_DDEWAIT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    let wf = wide(file);
    let wa = wide(args);
    let wd = wide(dir);
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_DDEWAIT | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(wf.as_ptr()),
            lpParameters: if args.is_empty() { PCWSTR::null() } else { PCWSTR(wa.as_ptr()) },
            lpDirectory: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(wd.as_ptr()) },
            nShow: 1, // SW_SHOWNORMAL
            ..Default::default()
        };
        let r = ShellExecuteExW(&mut info);
        let result = match r {
            Ok(()) => {
                if !info.hProcess.is_invalid() && !info.hProcess.0.is_null() {
                    let _ = CloseHandle(info.hProcess);
                }
                Ok(())
            }
            Err(e) => Err(io::Error::from_raw_os_error(e.code().0 & 0xFFFF)),
        };
        if hr.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// Closes a handle if it's valid.
pub(crate) fn close(h: HANDLE) {
    if !h.is_invalid() && !h.0.is_null() {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

/// An error's text the way .NET's Win32Exception.Message showed it: Windows' message without Rust's
/// " (os error N)" ending ("The system cannot find the file specified.").
pub fn error_message(e: &io::Error) -> String {
    let text = e.to_string();
    match e.raw_os_error() {
        Some(c) => text.strip_suffix(&format!(" (os error {c})")).unwrap_or(&text).trim().to_string(),
        None => text,
    }
}
