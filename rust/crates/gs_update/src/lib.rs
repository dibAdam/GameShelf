//! Installing GameShelf for the signed-in user and keeping it up to date from GitHub.
//!
//! People download `GameShelf.exe` from the repository's Releases page and run it. On that first start it copies
//! itself to `%LOCALAPPDATA%\Programs\GameShelf`, adds Start-menu and desktop shortcuts and an "Installed apps"
//! entry (so it can be removed like any app), and opens the installed copy.
//!
//! The installed copy then looks for a newer release now and then (the window shortly after it opens, the
//! background helper every few hours). A release is made by `.github/workflows/release.yml` whenever the version
//! in the repository's VERSION file goes up; it carries `GameShelf.exe` and `GameShelf.exe.sha256`. A newer one
//! is downloaded, checked against its SHA-256 and swapped in (the running program keeps going; the new version
//! starts next time).

mod install;
mod update;
mod version;

pub use install::{first_run, install_dir, install_self, installed_exe, installed_version, is_installed_copy, remove_files, remove_prompt, removed_notice};
pub use update::{check_and_apply, cleanup_old, installed_is_newer, Outcome};
pub use version::Version;

/// The GitHub repository releases come from.
pub const REPO: &str = "dibAdam/GameShelf";

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
