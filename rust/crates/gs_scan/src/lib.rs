//! Finding games, their artwork and their store details (Scanner, Artwork and GameInfo in version 2),
//! plus the `--scan-only` / `--fetch-info` command-line modes.
//!
//! Everything here is blocking. Scanning, downloading and folder sizes take seconds: run them on worker
//! threads and bring the changed `GameEntry` back to the UI thread.

pub mod artwork;
mod cli;
pub mod game_info;
mod html;
mod net;
pub mod scanner;

pub use cli::{fetch_info_cli, scan_only_cli, scan_report};
pub use scanner::{
    default_folders, drive_available, epic_manifest_dir, fixed_drives, merge, scan_all, steam_path, ScanResult,
};
