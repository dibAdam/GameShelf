//! Installing GameShelf for the signed-in user (no administrator rights needed) and removing it again.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use crate::version::Version;
use crate::wide;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GameShelf";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `%LOCALAPPDATA%\Programs\GameShelf`
pub fn install_dir() -> PathBuf {
    gs_core::local_app_data().join(r"Programs\GameShelf")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("GameShelf.exe")
}

/// The installed version (`version.txt`; "3" from before versions had three numbers counts as 3.0.0).
pub fn installed_version() -> Option<Version> {
    Version::parse(&std::fs::read_to_string(install_dir().join("version.txt")).ok()?)
}

pub(crate) fn set_installed_version(v: Version) {
    if let Err(e) = std::fs::write(install_dir().join("version.txt"), v.to_string()) {
        gs_core::log::err("Install.version", &e);
    }
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(UNINSTALL_KEY, winreg::enums::KEY_SET_VALUE) {
        let _ = k.set_value("DisplayVersion", &v.to_string());
    }
}

/// This program is the installed copy.
pub fn is_installed_copy() -> bool {
    std::env::current_exe().is_ok_and(|me| same_file(&me, &installed_exe()))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

/// Runs where it is instead of installing (`GAMESHELF_PORTABLE` set, or a `portable.txt` next to the program).
fn portable() -> bool {
    std::env::var_os("GAMESHELF_PORTABLE").is_some()
        || std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("portable.txt").is_file())).unwrap_or(false)
}

/// A plain start of a GameShelf.exe that isn't the installed one (a fresh download): installs it (or puts it
/// in place of an older installed copy) and opens the installed copy. Some(exit code) when this process should
/// end; None to carry on here (already installed, portable, or installing failed).
pub fn first_run(args: &[String]) -> Option<i32> {
    if !args.is_empty() || portable() || is_installed_copy() {
        return None;
    }
    let installed = installed_exe().is_file().then(|| installed_version().unwrap_or(Version(0, 0, 0)));
    if installed.is_none_or(|v| v < Version::current()) {
        if let Err(e) = install_self() {
            gs_core::log::error(&format!("Install: {e}"));
            message(&format!("GameShelf couldn't install itself ({e}). It runs from here this time."), MB_ICONINFORMATION);
            return None;
        }
    }
    match Command::new(installed_exe()).spawn() {
        Ok(_) => Some(0),
        Err(e) => {
            gs_core::log::err("Install.open", &e);
            None
        }
    }
}

/// Copies this program to `install_dir()`, with shortcuts and an "Installed apps" entry. Safe to run again.
pub fn install_self() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = installed_exe();
    let fresh = !exe.exists();
    if !same_file(&me, &exe) {
        let bytes = std::fs::read(&me).map_err(|e| format!("reading {}: {e}", me.display()))?;
        crate::update::swap_in(&bytes)?;
    }
    register(&exe)?;
    set_installed_version(Version::current());
    let exe_s = exe.to_string_lossy().to_string();
    if let Some(d) = shortcut_dir(&FOLDERID_Programs) {
        make_shortcut(&d.join("GameShelf.lnk"), &exe_s)?;
    }
    // the desktop shortcut only on the first install (if it was deleted since, it stays deleted)
    if fresh {
        if let Some(d) = shortcut_dir(&FOLDERID_Desktop) {
            make_shortcut(&d.join("GameShelf.lnk"), &exe_s)?;
        }
    }
    Ok(())
}

/// The "Installed apps" entry (Settings > Apps), which runs `GameShelf.exe --remove-gameshelf`.
fn register(exe: &Path) -> Result<(), String> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL_KEY).map_err(|e| format!("registering GameShelf: {e}"))?;
    let e = exe.to_string_lossy().to_string();
    let size_kb = std::fs::metadata(exe).map_or(0, |m| (m.len() / 1024) as u32);
    let set = |name: &str, v: &str| k.set_value(name, &v.to_string()).map_err(|e| format!("registering GameShelf: {e}"));
    set("DisplayName", "GameShelf")?;
    set("Publisher", "GameShelf")?;
    set("DisplayIcon", &format!("{e},0"))?;
    set("UninstallString", &format!("\"{e}\" --remove-gameshelf"))?;
    set("InstallLocation", &install_dir().to_string_lossy())?;
    set("URLInfoAbout", &format!("https://github.com/{}", crate::REPO))?;
    let _ = k.set_value("NoModify", &1u32);
    let _ = k.set_value("NoRepair", &1u32);
    let _ = k.set_value("EstimatedSize", &size_kb);
    Ok(())
}

/// Asks before removing GameShelf. True for yes.
pub fn remove_prompt() -> bool {
    message(
        "Remove GameShelf from this PC?\n\nYour games aren't touched. Your GameShelf library, artwork and save backups stay in %LOCALAPPDATA%\\GameShelf.",
        MB_YESNO | MB_ICONQUESTION,
    ) == IDYES.0
}

/// Removes the shortcuts, the start-with-Windows entry and the "Installed apps" entry, then deletes the program
/// folder a few seconds later (this program runs from it). The caller stops the other GameShelf processes first.
pub fn remove_files() {
    for id in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        if let Some(d) = shortcut_dir(id) {
            let _ = std::fs::remove_file(d.join("GameShelf.lnk"));
            let _ = std::fs::remove_file(d.join("GameShelf - Switch version.lnk"));
        }
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(k) = hkcu.open_subkey_with_flags(RUN_KEY, winreg::enums::KEY_SET_VALUE) {
        let _ = k.delete_value("GameShelf");
    }
    let _ = hkcu.delete_subkey_all(UNINSTALL_KEY);
    let dir = install_dir();
    if dir.join("GameShelf.exe").is_file() {
        let cmd = format!("/c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display());
        if let Err(e) = Command::new("cmd.exe").raw_arg(cmd).creation_flags(CREATE_NO_WINDOW).spawn() {
            gs_core::log::err("Remove", &e);
        }
    }
}

/// Tells the user GameShelf is gone (after `remove_files`).
pub fn removed_notice() {
    message("GameShelf has been removed.", MB_OK | MB_ICONINFORMATION);
}

fn message(text: &str, style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> i32 {
    let (t, c) = (wide(text), wide("GameShelf"));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), style) }.0
}

/// The Start menu's Programs folder or the desktop (`GAMESHELF_SHORTCUT_DIR` instead, for tests).
fn shortcut_dir(id: &windows::core::GUID) -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("GAMESHELF_SHORTCUT_DIR") {
        return Some(PathBuf::from(d));
    }
    // SAFETY: the returned string is freed with CoTaskMemFree as the API asks.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn make_shortcut(lnk: &Path, target: &str) -> Result<(), String> {
    // SAFETY: COM is set up for this call and torn down after; every string is NUL-terminated.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let r = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let t = wide(target);
            link.SetPath(PCWSTR(t.as_ptr()))?;
            link.SetIconLocation(PCWSTR(t.as_ptr()), 0)?;
            if let Some(dir) = Path::new(target).parent() {
                let d = wide(&dir.to_string_lossy());
                link.SetWorkingDirectory(PCWSTR(d.as_ptr()))?;
            }
            let desc = wide("Your games on one shelf");
            link.SetDescription(PCWSTR(desc.as_ptr()))?;
            let file: IPersistFile = link.cast()?;
            let l = wide(&lnk.to_string_lossy());
            file.Save(PCWSTR(l.as_ptr()), true)
        })();
        if init {
            CoUninitialize();
        }
        r.map_err(|e| format!("making the shortcut {}: {e}", lnk.display()))
    }
}
