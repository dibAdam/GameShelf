//! The few Win32 calls the uninstaller needs: known folders, running processes, ShellExecuteEx (with the
//! "runas" verb for the admin step), .lnk targets, file attributes and registry strings.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::System::Com::{
    CoCreateGuid, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

pub fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

// ---------------------------------------------------------------------------------------------- folders

/// The folders version 2 read with Environment.GetFolderPath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folder {
    Windows,
    System,
    ProgramFiles,
    ProgramFilesX86,
    CommonProgramFiles,
    CommonProgramFilesX86,
    CommonApplicationData,
    UserProfile,
    ApplicationData,
    LocalApplicationData,
    MyDocuments,
    Desktop,
    CommonDocuments,
    CommonDesktopDirectory,
    StartMenu,
    CommonStartMenu,
    Programs,
    CommonPrograms,
}

/// Environment.GetFolderPath: the folder's path, or None when Windows has none (or it doesn't exist).
pub fn folder(f: Folder) -> Option<String> {
    let id: &GUID = match f {
        Folder::Windows => &FOLDERID_Windows,
        Folder::System => &FOLDERID_System,
        Folder::ProgramFiles => &FOLDERID_ProgramFiles,
        Folder::ProgramFilesX86 => &FOLDERID_ProgramFilesX86,
        Folder::CommonProgramFiles => &FOLDERID_ProgramFilesCommon,
        Folder::CommonProgramFilesX86 => &FOLDERID_ProgramFilesCommonX86,
        Folder::CommonApplicationData => &FOLDERID_ProgramData,
        Folder::UserProfile => &FOLDERID_Profile,
        Folder::ApplicationData => &FOLDERID_RoamingAppData,
        Folder::LocalApplicationData => &FOLDERID_LocalAppData,
        Folder::MyDocuments => &FOLDERID_Documents,
        Folder::Desktop => &FOLDERID_Desktop,
        Folder::CommonDocuments => &FOLDERID_PublicDocuments,
        Folder::CommonDesktopDirectory => &FOLDERID_PublicDesktop,
        Folder::StartMenu => &FOLDERID_StartMenu,
        Folder::CommonStartMenu => &FOLDERID_CommonStartMenu,
        Folder::Programs => &FOLDERID_Programs,
        Folder::CommonPrograms => &FOLDERID_CommonPrograms,
    };
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.filter(|x| !x.is_empty())
    }
}

/// Path.GetTempPath (with its trailing backslash).
pub fn temp_path() -> String {
    let mut t = std::env::temp_dir().to_string_lossy().into_owned();
    if !t.ends_with('\\') {
        t.push('\\');
    }
    t
}

/// The roots of the drives that are ready ("C:\", "D:\" ...), like DriveInfo.GetDrives() + IsReady.
pub fn ready_drives() -> Vec<String> {
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        if std::path::Path::new(&root).is_dir() {
            out.push(root);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------- processes

/// Full paths of every running program this user can query.
pub fn process_paths() -> Vec<String> {
    let mut pids = vec![0u32; 4096];
    loop {
        let mut needed = 0u32;
        let cb = (pids.len() * 4) as u32;
        if unsafe {
            windows::Win32::System::ProcessStatus::EnumProcesses(pids.as_mut_ptr(), cb, &mut needed)
        }
        .is_err()
        {
            return Vec::new();
        }
        if needed < cb {
            pids.truncate(needed as usize / 4);
            break;
        }
        pids = vec![0u32; pids.len() * 2];
    }
    let mut out = Vec::new();
    for pid in pids {
        let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
            continue;
        };
        let mut buf = vec![0u16; 1024];
        let mut n = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
        }
        .is_ok()
        {
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
        unsafe {
            let _ = CloseHandle(h);
        }
    }
    out
}

/// A started process (closed when dropped).
pub struct Proc(HANDLE);

// The handle is only a kernel handle; waiting on it from another thread is fine.
unsafe impl Send for Proc {}

impl Proc {
    pub fn has_exited(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
    pub fn wait(&self) {
        unsafe {
            WaitForSingleObject(self.0, u32::MAX);
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// A Win32 failure: the error code and Windows' own text for it (Win32Exception.NativeErrorCode / Message).
#[derive(Debug)]
pub struct WinError {
    pub code: u32,
    pub message: String,
}

/// Process.Start with UseShellExecute = true: runs a program, document or URL (steam://...).
/// Ok(None) when Windows started something but gave no process back (URLs).
pub fn shell_execute(
    file: &str,
    args: &str,
    verb: Option<&str>,
    dir: Option<&str>,
    hidden: bool,
) -> Result<Option<Proc>, WinError> {
    let wfile = wide(file);
    let wargs = wide(args);
    let wverb = verb.map(wide);
    let wdir = dir.map(wide);
    // shell execution wants COM, single-threaded (Process.Start switches to an STA thread for it too)
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: wverb
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(wfile.as_ptr()),
        lpParameters: if args.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(wargs.as_ptr())
        },
        lpDirectory: wdir.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: if hidden { SW_HIDE.0 } else { SW_SHOWNORMAL.0 },
        ..Default::default()
    };
    let r = unsafe { ShellExecuteExW(&mut info) };
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    match r {
        Ok(()) => Ok(if info.hProcess.is_invalid() {
            None
        } else {
            Some(Proc(info.hProcess))
        }),
        Err(e) => {
            let h = e.code().0 as u32;
            let code = if h & 0xFFFF_0000 == 0x8007_0000 {
                h & 0xFFFF
            } else {
                h
            };
            Err(WinError {
                code,
                message: e.message().trim_end().to_string(),
            })
        }
    }
}

/// Runs a console program with no window and waits for it (used by the self-test only).
pub fn run_hidden(cmdline_exe: &str, raw_args: &str) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(cmdline_exe)
        .raw_arg(raw_args)
        .creation_flags(0x0800_0000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
}

/// Environment.SystemDirectory
pub fn system_dir() -> String {
    let mut buf = vec![0u16; 520];
    let n =
        unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) }
            as usize;
    if n == 0 || n > buf.len() {
        return folder(Folder::System).unwrap_or_else(|| "C:\\Windows\\System32".into());
    }
    String::from_utf16_lossy(&buf[..n])
}

/// 32 hex digits, like Guid.NewGuid().ToString("N").
pub fn new_guid_n() -> String {
    match unsafe { CoCreateGuid() } {
        Ok(g) => {
            let mut s = format!("{:08x}{:04x}{:04x}", g.data1, g.data2, g.data3);
            for b in g.data4 {
                s.push_str(&format!("{b:02x}"));
            }
            s
        }
        Err(_) => {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{:032x}", t ^ ((std::process::id() as u128) << 64))
        }
    }
}

// ---------------------------------------------------------------------------------------------- shortcuts

/// Reads .lnk targets with the shell's ShellLink object (version 2 used WScript.Shell, which wraps it).
pub struct LinkReader {
    uninit: bool,
}

impl LinkReader {
    pub fn new() -> LinkReader {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        LinkReader { uninit: hr.is_ok() }
    }

    /// The shortcut's target path (WshShortcut.TargetPath), None when it has none or can't be read.
    pub fn target(&self, lnk: &str) -> Option<String> {
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let pf: IPersistFile = windows::core::Interface::cast(&link).ok()?;
            let w = wide(lnk);
            pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
            let mut buf = vec![0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            Some(from_wide(&buf))
        }
    }
}

impl Drop for LinkReader {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

// ---------------------------------------------------------------------------------------------- files

/// File.SetAttributes(path, FileAttributes.Normal): clears read-only, hidden and system (files and folders).
pub fn set_normal(path: &str) -> bool {
    let w = wide(&crate::paths::long_form(path));
    unsafe { SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(0x80)) }.is_ok()
}

/// File.SetAttributes with any attributes (FILE_ATTRIBUTE_* bits).
pub fn set_attrs(path: &str, attrs: u32) -> bool {
    let w = wide(&crate::paths::long_form(path));
    unsafe { SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attrs)) }.is_ok()
}

/// The attributes of the item itself (links are not followed).
pub fn attributes(path: &str) -> std::io::Result<u32> {
    use std::os::windows::fs::MetadataExt;
    Ok(std::fs::symlink_metadata(path)?.file_attributes())
}

/// ExpandEnvironmentStrings ("%ProgramFiles%\x" -> "C:\Program Files\x").
pub fn expand_env(s: &str) -> String {
    let w = wide(s);
    unsafe {
        let n = windows::Win32::System::Environment::ExpandEnvironmentStringsW(
            PCWSTR(w.as_ptr()),
            None,
        );
        if n == 0 {
            return s.to_string();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let m = windows::Win32::System::Environment::ExpandEnvironmentStringsW(
            PCWSTR(w.as_ptr()),
            Some(&mut buf),
        );
        if m == 0 || m as usize > buf.len() {
            return s.to_string();
        }
        from_wide(&buf)
    }
}

/// RegistryKey.GetValue(name) as string: REG_SZ as is, REG_EXPAND_SZ expanded, anything else None.
pub fn reg_string(k: &winreg::RegKey, name: &str) -> Option<String> {
    use winreg::enums::RegType;
    let v = k.get_raw_value(name).ok()?;
    let units: Vec<u16> = v
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    match v.vtype {
        RegType::REG_SZ => Some(from_wide(&units)),
        RegType::REG_EXPAND_SZ => Some(expand_env(&from_wide(&units))),
        _ => None,
    }
}
