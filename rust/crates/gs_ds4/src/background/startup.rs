//! "Start with Windows" lives in the per-user Run key (Startup in version 2).

use gs_core::LibraryData;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const NAME: &str = "GameShelf";

/// The Run value: `"<GameShelf.exe>" --startup`.
pub fn command_line(exe: &str) -> String {
    format!("\"{exe}\" --startup")
}

/// Writes HKCU\...\Run\GameShelf when the startup mode is Open or Hidden, removes it otherwise.
pub fn apply(lib: &LibraryData) {
    if let Err(e) = apply_to(lib, &gs_core::exe_path()) {
        gs_core::log::err("Startup.Apply", &e);
    }
}

fn apply_to(lib: &LibraryData, exe: &str) -> std::io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    let mode = lib.startup_mode();
    if mode == "Open" || mode == "Hidden" {
        k.set_value(NAME, &command_line(exe))?;
    } else if k.get_raw_value(NAME).is_ok() {
        let _ = k.delete_value(NAME);
    }
    Ok(())
}
