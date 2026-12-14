//! Uninstalling games and backing up their saves (GameShelf 2's Uninstaller.cs, SaveBackups.cs and
//! UninstallerTest.cs).
//!
//! * `uninstaller`: `plan` what an uninstall removes, then `run` it with progress; `elevated_delete` is the
//!   `--elevated-delete <list>` mode of the admin copy of GameShelf.
//! * `save_backups`: zips of a game's saves, made before an uninstall deletes them; restorable.
//! * `selftest`: the `--uninstall-plan <report>` and `--uninstall-selftest <report> <work>` modes.

mod paths;
mod win;

pub mod save_backups;
pub mod selftest;
pub mod uninstaller;

pub use save_backups::SaveBackupInfo;
pub use uninstaller::{
    delete_tree, elevated_delete, find_leftovers, find_shortcuts, folder, full, game_root,
    is_inside, is_reparse, leftover_roots, norm, plan, protected_dirs, run, running_from,
    safety_problem, same, size_of, steam_exe, SpecialFolder, UninstallPlan, UninstallProgress,
    UninstallResult,
};
