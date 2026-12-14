//! Starting a game and telling whether it's still running (Runner in version 2).

use gs_core::GameEntry;
use std::path::Path;

use crate::win32;

/// Process names (without ".exe") that belong to a game, so we can tell when it is running and when it
/// closes: the launch target's name (not for Riot games) plus every executable in the install folder.
/// Each name once (case ignored); never DS4Windows, GameShelf or explorer.
pub fn watch_names(g: &GameEntry) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |n: String| {
        if !names.iter().any(|x| win32::eq_ignore_case(x, &n)) {
            names.push(n);
        }
    };
    let t = gs_core::s(&g.launch_target);
    if ends_with_exe(t) && g.source.as_deref() != Some("Riot") {
        add(gs_core::exes::file_stem(t));
    }
    if let Some(dir) = g.install_dir.as_deref() {
        if !dir.is_empty() && Path::new(dir).is_dir() {
            for n in gs_core::exes::exe_names(dir) {
                add(n);
            }
        }
    }
    names.retain(|n| !["DS4Windows", "GameShelf", "explorer"].iter().any(|x| win32::eq_ignore_case(n, x)));
    names
}

fn ends_with_exe(t: &str) -> bool {
    t.len() >= 4 && t.is_char_boundary(t.len() - 4) && t[t.len() - 4..].eq_ignore_ascii_case(".exe")
}

/// True when a process with any of these names is running (case ignored).
pub fn any_running(names: &[String]) -> bool {
    if names.is_empty() {
        return false;
    }
    let procs = win32::processes();
    names.iter().any(|n| procs.iter().any(|(_, p)| win32::eq_ignore_case(p, n)))
}

/// Starts a game: its launch target through the shell (an exe, a URI like steam://rungameid/..., a shortcut),
/// with its launch arguments; an exe starts in its own folder. The error's `raw_os_error()` is the Win32
/// code: 1223 (ERROR_CANCELLED) when the user said No to Windows' permission prompt.
pub fn start(g: &GameEntry) -> std::io::Result<()> {
    let t = gs_core::s(&g.launch_target);
    if t.is_empty() {
        // ProcessStartInfo with no file name: Process.Start threw InvalidOperationException
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Cannot start process because a file name has not been provided."));
    }
    let dir = if ends_with_exe(t) {
        Path::new(t).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        String::new()
    };
    win32::shell_execute(t, gs_core::s(&g.launch_args), &dir)
}
