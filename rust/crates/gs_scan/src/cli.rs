//! The command-line test modes of Program.cs that belong to scanning: `--scan-only` and `--fetch-info`.

use crate::{artwork, game_info, scanner};
use gs_core::util::exists;
use gs_core::{empty, log, store};

/// `GameShelf.exe --scan-only`: scans (adding the default folders the first time), merges, gets art from
/// Steam's cache and (when artwork fetching is on) online, saves the library and writes
/// %LOCALAPPDATA%\GameShelf\scan-report.txt. Returns the exit code (0).
pub fn scan_only_cli() -> i32 {
    let mut lib = store::load();
    if !lib.folders_initialized {
        lib.scan_folders.extend(scanner::default_folders());
        lib.folders_initialized = true;
    }
    let res = scanner::scan_all(&lib.scan_folders);
    let (added, removed) = scanner::merge(&mut lib, res);
    let steam = scanner::steam_path();
    let fetch = lib.fetch_artwork;
    for g in &mut lib.games {
        let r = (|| -> std::io::Result<()> {
            artwork::from_steam_cache(g, steam.as_deref())?;
            if fetch && !g.artwork_tried && artwork::needs_art(g) {
                artwork::fetch_online(g)?;
                g.artwork_tried = true;
            }
            Ok(())
        })();
        if let Err(e) = r {
            log::err("Program.ScanOnly", &e);
        }
    }
    store::save(&lib);
    let text = scan_report(&lib, added, removed);
    let path = store::dir().join("scan-report.txt");
    if let Err(e) = std::fs::write(&path, text) {
        log::err("Program.ScanOnly", &e);
        return 1;
    }
    0
}

/// The report text: a summary line, then one line per game
/// ("Name | Source | ControllerMode | LaunchTarget | LaunchArgs | cover=yes | hero=no | logo=yes").
pub fn scan_report(lib: &gs_core::LibraryData, added: usize, removed: usize) -> String {
    let yn = |p: &Option<String>| if exists(p) { "yes" } else { "no" };
    let mut sb = format!("added={} removed={} folders={}\r\n", added, removed, lib.scan_folders.join(";"));
    for g in &lib.games {
        let parts = [
            gs_core::s(&g.name).to_string(),
            gs_core::s(&g.source).to_string(),
            gs_core::s(&g.controller_mode).to_string(),
            gs_core::s(&g.launch_target).to_string(),
            gs_core::s(&g.launch_args).to_string(),
            format!("cover={}", yn(&g.cover_path)),
            format!("hero={}", yn(&g.hero_path)),
            format!("logo={}", yn(&g.logo_path)),
        ];
        sb.push_str(&parts.join(" | "));
        sb.push_str("\r\n");
    }
    sb
}

/// `GameShelf.exe --fetch-info`: store info for every game not tried yet (when artwork fetching is on) and
/// folder sizes that are missing, then saves and prints "info fetched for N games". Returns 0.
pub fn fetch_info_cli() -> i32 {
    let mut lib = store::load();
    let fetch = lib.fetch_artwork;
    let mut n = 0;
    for g in &mut lib.games {
        let r = (|| -> Result<(), String> {
            if fetch && !g.info_tried {
                game_info::fetch_online(g)?;
                g.info_tried = true;
                n += 1;
            }
            if g.size_bytes <= 0 && !empty(&g.install_dir) && std::path::Path::new(gs_core::s(&g.install_dir)).is_dir()
            {
                g.size_bytes = game_info::folder_size(gs_core::s(&g.install_dir));
                g.size_checked = Some(gs_core::utc_now());
            }
            Ok(())
        })();
        if let Err(e) = r {
            log::err("Program.FetchInfoCli", &e);
        }
    }
    store::save(&lib);
    println!("info fetched for {n} games");
    0
}
