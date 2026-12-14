//! Finds installed games (Scanner in version 2): Steam libraries, Epic manifests, Riot games and plain game
//! folders, and merges what was found into the library.
//!
//! Picking a folder's executable (Collect / ExeNames / BestExe / Norm / Initials / CleanName) lives in
//! `gs_core::exes`.

use crate::net::{
    self, combine, dir_exists, eq_ignore_case, escape_data_string, file_exists, fold, get_file_name, has_illegal,
};
use gs_core::exes::{best_exe, clean_name, is_game_root, looks_like_game, never_game_dir, skip_dir};
use gs_core::{empty, log, GameEntry, LibraryData};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

/// What a scan found (each entry has Id, Name, Source, LaunchTarget, InstallDir and for Steam SteamAppId).
#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub found: Vec<GameEntry>,
    /// Programs in the game folders that were left out because they aren't games.
    pub not_games: usize,
}

/// Steam tools that are never games (redistributables, Proton, Steam Linux Runtime...).
const STEAM_SKIP: [&str; 8] = ["228980", "1070560", "1391110", "1628350", "1493710", "250820", "1826330", "2180100"];

fn steam_skip_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)redistributable|steam linux runtime|proton|steamworks|steamvr|dedicated server|soundtrack|\bsdk\b")
            .unwrap()
    })
}

fn launcher_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new("(?i)^(riot games|steam|epic games|steamlibrary|xboxgames|windowsapps)$").unwrap())
}

/// Scans Steam, Epic, Riot, then the given game folders (skipping folders a store already owns).
/// Slow (walks folders): call it from a worker thread.
pub fn scan_all(folders: &[String]) -> ScanResult {
    let mut r = ScanResult::default();
    if let Err(e) = scan_steam(&mut r) {
        log::err("Scanner.ScanSteam", &e);
    }
    if let Err(e) = scan_epic(&mut r) {
        log::err("Scanner.ScanEpic", &e);
    }
    scan_riot(&mut r);
    let claimed: Vec<String> =
        r.found.iter().filter(|g| !empty(&g.install_dir)).map(|g| gs_core::s(&g.install_dir).to_string()).collect();
    scan_folders(&mut r, folders, &claimed);
    r
}

/// Roots of the fixed drives that are ready ("C:\", "D:\"...), in drive-letter order.
pub fn fixed_drives() -> Vec<String> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_FIXED: u32 = 3;
    let mut list = Vec::new();
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let w = net::wide(&root);
        // SAFETY: `w` is NUL-terminated and lives across the call.
        let t = unsafe { GetDriveTypeW(windows::core::PCWSTR(w.as_ptr())) };
        // DriveInfo.IsReady is Directory.Exists(root)
        if t == DRIVE_FIXED && std::path::Path::new(&root).is_dir() {
            list.push(root);
        }
    }
    list
}

/// "Games", "Game" and "My Games" at the root of every fixed drive, where they exist.
pub fn default_folders() -> Vec<String> {
    let mut l: Vec<String> = Vec::new();
    for d in fixed_drives() {
        for n in ["Games", "Game", "My Games"] {
            let p = combine(&d, n);
            if dir_exists(&p) && !l.iter().any(|x| eq_ignore_case(x, &p)) {
                l.push(p);
            }
        }
    }
    l
}

// ---------------------------------------------------------------------------------------------- Steam

fn reg_string(key: &winreg::RegKey, name: &str) -> Option<String> {
    use winreg::enums::{REG_EXPAND_SZ, REG_SZ};
    let v = key.get_raw_value(name).ok()?;
    if v.vtype != REG_SZ && v.vtype != REG_EXPAND_SZ {
        return None; // C#: `as string`
    }
    let units: Vec<u16> = v.bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let n = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..n]))
}

/// Steam's folder from the registry (HKCU SteamPath, then HKLM InstallPath, then the usual place), with
/// backslashes; None when that folder doesn't exist.
pub fn steam_path() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let mut p = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Valve\\Steam")
        .ok()
        .and_then(|k| reg_string(&k, "SteamPath"));
    if p.as_deref().is_none_or(str::is_empty) {
        p = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey("SOFTWARE\\WOW6432Node\\Valve\\Steam")
            .ok()
            .and_then(|k| reg_string(&k, "InstallPath"));
    }
    let p = match p {
        Some(x) if !x.is_empty() => x,
        _ => "C:\\Program Files (x86)\\Steam".to_string(),
    };
    let p = p.replace('/', "\\");
    if dir_exists(&p) {
        Some(p)
    } else {
        None
    }
}

/// The library folders: Steam's own folder, then every "path" in libraryfolders.vdf not already listed.
fn library_folders(steam: &str, vdf_text: Option<&str>) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#""path"\s+"([^"]+)""#).unwrap());
    let mut libs = vec![steam.to_string()];
    if let Some(t) = vdf_text {
        for m in re.captures_iter(t) {
            let lp = m[1].replace("\\\\", "\\");
            if !libs.iter().any(|x| eq_ignore_case(x.trim_end_matches('\\'), lp.trim_end_matches('\\'))) {
                libs.push(lp);
            }
        }
    }
    libs
}

/// The first `"key"  "value"` in a .acf / .vdf text (key case ignored).
fn val(text: &str, key: &str) -> Option<String> {
    let re = Regex::new(&format!(r#"(?i)"{}"\s+"([^"]*)""#, regex::escape(key))).ok()?;
    re.captures(text).map(|c| c[1].to_string())
}

/// One appmanifest_<id>.acf -> a Steam game (None for tools, soundtracks... and broken manifests).
fn steam_game(text: &str, steamapps: &str) -> Option<GameEntry> {
    let id = val(text, "appid")?;
    let name = val(text, "name")?;
    let dir = val(text, "installdir");
    if STEAM_SKIP.contains(&id.as_str()) || steam_skip_name().is_match(&name) {
        return None;
    }
    let install_dir = match dir {
        None => None,
        Some(d) => {
            if has_illegal(&d) {
                return None; // Path.Combine threw; the manifest was skipped
            }
            Some(combine(&combine(steamapps, "common"), &d))
        }
    };
    Some(GameEntry {
        id: Some(format!("steam:{id}")),
        name: Some(clean_name(Some(&name))),
        source: Some("Steam".into()),
        steam_app_id: Some(id.clone()),
        launch_target: Some(format!("steam://rungameid/{id}")),
        install_dir,
        ..Default::default()
    })
}

fn scan_steam(r: &mut ScanResult) -> Result<(), String> {
    let Some(steam) = steam_path() else { return Ok(()) };
    let vdf = combine(&steam, "steamapps\\libraryfolders.vdf");
    let text = if file_exists(&vdf) { Some(net::read_all_text(&vdf).map_err(|e| e.to_string())?) } else { None };
    for lib in library_folders(&steam, text.as_deref()) {
        if has_illegal(&lib) {
            return Err("Illegal characters in path.".into());
        }
        let sa = combine(&lib, "steamapps");
        if !dir_exists(&sa) {
            continue;
        }
        for acf in net::find(&sa, "appmanifest_*.acf", false).map_err(|e| format!("{sa}: {e}"))? {
            let Ok(t) = net::read_all_text(&acf) else { continue };
            if let Some(g) = steam_game(&t, &sa) {
                r.found.push(g);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------- Epic

/// C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests (where the *.item files are).
pub fn epic_manifest_dir() -> String {
    let pd = std::env::var("ProgramData").ok().filter(|x| !x.is_empty()).unwrap_or_else(|| "C:\\ProgramData".into());
    combine(&pd, "Epic\\EpicGamesLauncher\\Data\\Manifests")
}

fn js(o: &Map<String, Value>, k: &str) -> Option<String> {
    match o.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => Some(net::conv(v)),
    }
}

/// One Epic *.item manifest -> a game (None for engines, non-games, missing folders and bad JSON).
fn epic_game(text: &str) -> Option<GameEntry> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    let name = js(o, "DisplayName")?;
    let app = js(o, "AppName")?;
    let ns = js(o, "CatalogNamespace");
    let item = js(o, "CatalogItemId");
    let loc = js(o, "InstallLocation")?;
    if !dir_exists(&loc) {
        return None;
    }
    if name.to_lowercase().contains("unreal engine") {
        return None;
    }
    match o.get("AppCategories") {
        // a list must say "games"; a JSON object counts as a list without it
        Some(Value::Array(a)) => {
            if !a.iter().any(|c| net::conv(c).eq_ignore_ascii_case("games")) {
                return None;
            }
        }
        Some(Value::Object(_)) => return None,
        _ => {}
    }
    let triple = format!("{}:{}:{}", ns.unwrap_or_default(), item.unwrap_or_default(), app);
    Some(GameEntry {
        id: Some(format!("epic:{app}")),
        name: Some(clean_name(Some(&name))),
        source: Some("Epic".into()),
        install_dir: Some(loc),
        launch_target: Some(format!(
            "com.epicgames.launcher://apps/{}?action=launch&silent=true",
            escape_data_string(&triple)
        )),
        ..Default::default()
    })
}

fn scan_epic(r: &mut ScanResult) -> Result<(), String> {
    let dir = epic_manifest_dir();
    if !dir_exists(&dir) {
        return Ok(());
    }
    for f in net::find(&dir, "*.item", false).map_err(|e| format!("{dir}: {e}"))? {
        let Ok(t) = net::read_all_text(&f) else { continue };
        if let Some(g) = epic_game(&t) {
            r.found.push(g);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------- Riot

fn scan_riot(r: &mut ScanResult) {
    for d in fixed_drives() {
        let root = combine(&d, "Riot Games");
        if !dir_exists(&root) {
            continue;
        }
        let client = combine(&root, "Riot Client\\RiotClientServices.exe");
        if !file_exists(&client) {
            continue;
        }
        add_riot(r, &root, &client, "VALORANT", "valorant", "VALORANT");
        add_riot(r, &root, &client, "League of Legends", "league_of_legends", "League of Legends");
        add_riot(r, &root, &client, "LoR", "bacon", "Legends of Runeterra");
    }
}

fn add_riot(r: &mut ScanResult, root: &str, client: &str, folder: &str, product: &str, name: &str) {
    let dir = combine(root, folder);
    if !dir_exists(&dir) {
        return;
    }
    r.found.push(GameEntry {
        id: Some(format!("riot:{product}")),
        name: Some(name.into()),
        source: Some("Riot".into()),
        launch_target: Some(client.into()),
        launch_args: Some(format!("--launch-product={product} --launch-patchline=live")),
        install_dir: Some(dir),
        ..Default::default()
    });
}

// ---------------------------------------------------------------------------------------------- game folders

fn scan_folders(r: &mut ScanResult, folders: &[String], claimed: &[String]) {
    let mut seen = HashSet::new();
    for root in folders {
        if root.trim().is_empty() || !seen.insert(fold(root)) {
            continue;
        }
        if !dir_exists(root) {
            continue;
        }
        // a game's own folder (D:\Games\Hades) rather than a folder of games (D:\Games)
        if is_game_root(root) {
            if !is_claimed(root, claimed) {
                if let Some(exe) = best_exe(root) {
                    add_folder_game(r, root, exe);
                }
            }
            continue;
        }
        scan_games_in(r, root, claimed, 0);
    }
}

/// Adds each game folder inside `dir`. A folder inside it that is itself a folder of games (D:\Games when
/// D:\ was chosen) is looked into the same way, one level down.
fn scan_games_in(r: &mut ScanResult, dir: &str, claimed: &[String], level: u32) {
    let Ok(subs) = net::find(dir, "*", true) else { return };
    for game_dir in subs {
            let dn = get_file_name(&game_dir);
            if skip_dir().is_match(dn) || is_claimed(&game_dir, claimed) {
                continue;
            }
            if dir_exists(&combine(&game_dir, "steamapps")) {
                continue;
            }
            if launcher_dir().is_match(dn) || never_game_dir(dn) {
                continue;
            }
            let Some(exe) = best_exe(&game_dir) else { continue };
            // only games: a folder of ordinary programs (Program Files, Downloads...) adds nothing
            if !looks_like_game(&game_dir) {
                r.not_games += 1;
                continue;
            }
            if level == 0 && !is_game_root(&game_dir) && holds_games(&game_dir) {
                scan_games_in(r, &game_dir, claimed, level + 1);
                continue;
            }
            add_folder_game(r, &game_dir, exe);
    }
}

/// True when at least two folders right inside `dir` are games' own folders (a game keeps its parts in one
/// folder, like ELDEN RING\Game; a folder of games has several).
fn holds_games(dir: &str) -> bool {
    let Ok(subs) = net::find(dir, "*", true) else { return false };
    subs.iter().take(300).filter(|d| !skip_dir().is_match(get_file_name(d)) && is_game_root(d)).take(2).count() == 2
}

/// Folder names that say nothing about the game in them.
const GENERIC: [&str; 12] = ["game", "games", "bin", "binaries", "x64", "x86", "win64", "win32", "app", "client", "retail", "_retail_"];

fn add_folder_game(r: &mut ScanResult, game_dir: &str, exe: String) {
    let t = game_dir.trim_end_matches('\\');
    // "ELDEN RING\Game" is called ELDEN RING
    let mut named = t;
    if GENERIC.contains(&get_file_name(t).to_lowercase().as_str()) {
        if let Some(i) = t.rfind('\\') {
            if get_file_name(&t[..i]).len() > 2 {
                named = &t[..i];
            }
        }
    }
    r.found.push(GameEntry {
        id: Some(format!("folder:{}", net::lower_invariant(t))),
        name: Some(clean_name(Some(get_file_name(named)))),
        source: Some("PC".into()),
        launch_target: Some(exe),
        install_dir: Some(game_dir.into()),
        ..Default::default()
    });
}

/// True when `dir` is inside a claimed folder or holds one.
fn is_claimed(dir: &str, claimed: &[String]) -> bool {
    let d = fold(&format!("{}\\", dir.trim_end_matches('\\')));
    claimed.iter().any(|c| {
        let cc = fold(&format!("{}\\", c.trim_end_matches('\\')));
        d.starts_with(&cc) || cc.starts_with(&d)
    })
}

// ---------------------------------------------------------------------------------------------- merge

/// Merges a scan into the library and returns (added, removed).
/// * New ids (case ignored) are added with ControllerMode "Xbox" and Added = now.
/// * Known games get the new LaunchTarget/LaunchArgs (unless CustomExe), Name (unless CustomName),
///   InstallDir and Source; SteamAppId only when it was empty.
/// * Games no longer found are removed, except Manual ones and ones whose drive isn't there right now.
pub fn merge(lib: &mut LibraryData, r: ScanResult) -> (usize, usize) {
    let mut added = 0;
    let mut seen: HashSet<String> = HashSet::new();
    for mut f in r.found {
        let key = fold(gs_core::s(&f.id));
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(ex) = lib.games.iter_mut().find(|g| g.id.is_some() && fold(gs_core::s(&g.id)) == key) else {
            f.controller_mode = Some("Xbox".into());
            f.added = gs_core::utc_now();
            lib.games.push(f);
            added += 1;
            continue;
        };
        if !ex.custom_exe {
            ex.launch_target = f.launch_target;
            ex.launch_args = f.launch_args;
        }
        if !ex.custom_name {
            ex.name = f.name;
        }
        ex.install_dir = f.install_dir;
        ex.source = f.source;
        if empty(&ex.steam_app_id) {
            ex.steam_app_id = f.steam_app_id;
        }
    }
    let before = lib.games.len();
    lib.games.retain(|g| {
        let gone = g.source.as_deref() != Some("Manual")
            && !g.id.as_deref().is_some_and(|id| seen.contains(&fold(id)))
            && drive_available(g.install_dir.as_deref());
        !gone
    });
    (added, before - lib.games.len())
}

/// False only when the folder's drive (or network share) is missing right now, so games on an unplugged
/// drive are kept. True for no folder.
pub fn drive_available(dir: Option<&str>) -> bool {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else { return true };
    if has_illegal(dir) {
        return true; // GetPathRoot threw
    }
    let root = net::get_path_root(dir);
    !root.is_empty() && std::path::Path::new(&root).is_dir()
}

#[cfg(test)]
mod t {
    use super::*;

    const ACF: &str = r#""AppState"
{
	"appid"		"1245620"
	"Universe"		"1"
	"LauncherPath"		"C:\\Program Files (x86)\\Steam\\steam.exe"
	"name"		"ELDEN RING™"
	"StateFlags"		"4"
	"installdir"		"ELDEN RING"
	"UserConfig"
	{
		"language"		"english"
	}
}"#;

    const VDF: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"0"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
		"label"		""
	}
}"#;

    #[test]
    fn vdf_libraries() {
        let libs = library_folders("c:\\program files (x86)\\steam", Some(VDF));
        assert_eq!(libs, vec!["c:\\program files (x86)\\steam".to_string(), "D:\\SteamLibrary".to_string()]);
        assert_eq!(library_folders("C:\\S", None), vec!["C:\\S".to_string()]);
    }

    #[test]
    fn app_manifest() {
        let g = steam_game(ACF, "D:\\SteamLibrary\\steamapps").unwrap();
        assert_eq!(g.id.as_deref(), Some("steam:1245620"));
        assert_eq!(g.name.as_deref(), Some("ELDEN RING"));
        assert_eq!(g.source.as_deref(), Some("Steam"));
        assert_eq!(g.steam_app_id.as_deref(), Some("1245620"));
        assert_eq!(g.launch_target.as_deref(), Some("steam://rungameid/1245620"));
        assert_eq!(g.install_dir.as_deref(), Some("D:\\SteamLibrary\\steamapps\\common\\ELDEN RING"));
        assert!(g.launch_args.is_none());
        // keys are matched case-insensitively; the first "name" wins
        let g = steam_game("\"AppID\" \"10\"\n\"Name\" \"Counter-Strike\"", "C:\\S\\steamapps").unwrap();
        assert_eq!(g.id.as_deref(), Some("steam:10"));
        assert!(g.install_dir.is_none());
        // skipped: tools by id or name, missing id or name, illegal install dir
        assert!(steam_game("\"appid\" \"228980\" \"name\" \"Steamworks Common Redistributables\"", "x").is_none());
        assert!(steam_game("\"appid\" \"5\" \"name\" \"Proton 9.0\"", "x").is_none());
        assert!(steam_game("\"appid\" \"5\" \"name\" \"Some SDK\"", "x").is_none());
        assert!(steam_game("\"appid\" \"5\" \"name\" \"SDKless\"", "x").is_some());
        assert!(steam_game("\"appid\" \"5\" \"name\" \"Game OST Soundtrack\"", "x").is_none());
        assert!(steam_game("\"name\" \"No id\"", "x").is_none());
        assert!(steam_game("\"appid\" \"5\" \"name\" \"X\" \"installdir\" \"a|b\"", "x").is_none());
    }

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("gs_scan_test_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn epic_manifest() {
        let loc = tmp("epic");
        let j = |name: &str, cats: &str| {
            format!(
                r#"{{"FormatVersion":0,"DisplayName":"{name}","AppName":"Fortnite","CatalogNamespace":"fn","CatalogItemId":"4fe75bbc5a674f4f9b356b5c90567da5","InstallLocation":{},"AppCategories":{cats}}}"#,
                serde_json::to_string(&loc).unwrap()
            )
        };
        let g = epic_game(&j("Fortnite®", r#"["public","games","applications"]"#)).unwrap();
        assert_eq!(g.id.as_deref(), Some("epic:Fortnite"));
        assert_eq!(g.name.as_deref(), Some("Fortnite"));
        assert_eq!(g.source.as_deref(), Some("Epic"));
        assert_eq!(g.install_dir.as_deref(), Some(loc.as_str()));
        assert_eq!(
            g.launch_target.as_deref(),
            Some("com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true")
        );
        assert!(epic_game(&j("Fortnite", r#"["GAMES"]"#)).is_some());
        assert!(epic_game(&j("Fortnite", "null")).is_some());
        assert!(epic_game(&j("Fortnite", r#""software""#)).is_some());
        assert!(epic_game(&j("Fortnite", r#"["applications"]"#)).is_none());
        assert!(epic_game(&j("Fortnite", r#"{"a":"games"}"#)).is_none());
        assert!(epic_game(&j("Unreal Engine 5.4", r#"["games"]"#)).is_none());
        assert!(epic_game("not json").is_none());
        assert!(epic_game(r#"{"DisplayName":"X","AppName":"Y","InstallLocation":"Q:\\nope\\nothing"}"#).is_none());
        // no namespace / item: still a launch link
        let g = epic_game(&format!(
            r#"{{"DisplayName":"X","AppName":"Y","InstallLocation":{}}}"#,
            serde_json::to_string(&loc).unwrap()
        ))
        .unwrap();
        assert_eq!(g.launch_target.as_deref(), Some("com.epicgames.launcher://apps/%3A%3AY?action=launch&silent=true"));
        let _ = std::fs::remove_dir_all(&loc);
    }

    #[test]
    fn folders() {
        let root = tmp("folders");
        let mk = |rel: &str, size: usize| {
            let p = std::path::Path::new(&root).join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0u8; size]).unwrap();
        };
        mk("Hades II [GOG]\\Hades2.exe", 5 << 20);
        mk("Hades II [GOG]\\unins000.exe", 1 << 20);
        mk("Hades II [GOG]\\goggame-1234.info", 10);
        mk("Unreal Game\\Unreal Game.exe", 300 << 10);
        mk("Unreal Game\\UG\\Binaries\\Win64\\UG-Win64-Shipping.exe", 9 << 20);
        mk("Unreal Game\\UG\\Content\\Paks\\UG-Windows.pak", 10);
        mk("Unity Game\\Unity Game.exe", 700 << 10);
        mk("Unity Game\\UnityPlayer.dll", 10);
        // ordinary programs: not games
        mk("Notepad++\\notepad++.exe", 3 << 20);
        mk("Chat App\\Chat App.exe", 90 << 20);
        mk("Chat App\\resources.pak", 10);
        mk("Chat App\\locales\\en-US.pak", 10);
        mk("NVIDIA Corporation\\PhysX\\PhysXLoader.dll", 10);
        mk("NVIDIA Corporation\\PhysX\\tool.exe", 1 << 20);
        // a folder of games inside the chosen folder (D:\Games when D:\ was chosen) is looked into
        mk("More Games\\Game A\\GameA.exe", 2 << 20);
        mk("More Games\\Game A\\UnityPlayer.dll", 10);
        mk("More Games\\Game B\\Bin\\GameB.exe", 2 << 20);
        mk("More Games\\Game B\\data.rpf", 10);
        // but a game with its parts in one folder is one game
        mk("Souls\\Game\\souls.exe", 9 << 20);
        mk("Souls\\Game\\Data0.bdt", 10);
        mk("Claimed\\Game.exe", 1 << 20);
        mk("Steam\\steam.exe", 1 << 20);
        mk("_Redist\\x.exe", 1 << 20);
        mk("Lib\\steamapps\\x.txt", 10);
        mk("Lib\\Game.exe", 1 << 20);
        mk("Tiny\\t.exe", 100);
        let mut r = ScanResult::default();
        let claimed = vec![format!("{root}\\CLAIMED\\")];
        scan_folders(&mut r, &[root.clone(), root.to_uppercase(), "  ".into()], &claimed);
        let mut names: Vec<&str> = r.found.iter().map(|g| g.name.as_deref().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["Game A", "Game B", "Hades II", "Souls", "Unity Game", "Unreal Game"], "{:?}", r.found);
        assert_eq!(r.not_games, 2);
        let g = r.found.iter().find(|g| g.name.as_deref() == Some("Hades II")).unwrap();
        assert_eq!(g.id.as_deref(), Some(format!("folder:{}\\hades ii [gog]", root.to_lowercase()).as_str()));
        assert_eq!(g.name.as_deref(), Some("Hades II"));
        assert_eq!(g.source.as_deref(), Some("PC"));
        assert_eq!(g.launch_target.as_deref(), Some(format!("{root}\\Hades II [GOG]\\Hades2.exe").as_str()));
        assert_eq!(g.install_dir.as_deref(), Some(format!("{root}\\Hades II [GOG]").as_str()));

        // a folder that is itself a game (no game subfolders): the root becomes the game
        let solo = format!("{root}\\Hades II [GOG]");
        let mut r = ScanResult::default();
        scan_folders(&mut r, std::slice::from_ref(&solo), &[]);
        assert_eq!(r.found.len(), 1);
        assert_eq!(r.found[0].install_dir.as_deref(), Some(solo.as_str()));
        let souls = format!("{root}\\Souls");
        let mut r = ScanResult::default();
        scan_folders(&mut r, std::slice::from_ref(&souls), &[]);
        assert_eq!(r.found.len(), 1);
        assert_eq!(r.found[0].name.as_deref(), Some("Souls"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claimed() {
        let c = vec!["D:\\SteamLibrary\\steamapps\\common\\Game".to_string()];
        assert!(is_claimed("d:\\steamlibrary\\steamapps\\common\\game\\", &c));
        assert!(is_claimed("D:\\SteamLibrary", &c));
        assert!(is_claimed("D:\\SteamLibrary\\steamapps\\common\\Game\\bin", &c));
        assert!(!is_claimed("D:\\SteamLibrary\\steamapps\\common\\Game2", &c));
    }

    fn game(id: &str, src: &str) -> GameEntry {
        GameEntry {
            id: Some(id.into()),
            name: Some(format!("name of {id}")),
            source: Some(src.into()),
            launch_target: Some(format!("target {id}")),
            install_dir: Some("C:\\Games\\x".into()),
            ..Default::default()
        }
    }

    #[test]
    fn merge_rules() {
        let mut lib = LibraryData::default();
        let mut custom = game("steam:1", "Steam");
        custom.custom_exe = true;
        custom.custom_name = true;
        custom.launch_target = Some("C:\\my.exe".into());
        custom.launch_args = Some("-x".into());
        custom.name = Some("Mine".into());
        custom.controller_mode = Some("PS4".into());
        lib.games.push(custom);
        let mut plain = game("folder:c:\\games\\a", "PC");
        plain.steam_app_id = Some("77".into());
        lib.games.push(plain);
        lib.games.push(game("manual:c:\\x.exe", "Manual"));
        lib.games.push(game("epic:gone", "Epic"));
        let mut offline = game("folder:q:\\games\\b", "PC");
        offline.install_dir = Some("Q:\\Games\\b".into()); // drive that isn't there
        lib.games.push(offline);
        let mut no_dir = game("riot:gone", "Riot");
        no_dir.install_dir = None;
        lib.games.push(no_dir);

        let mut f1 = game("STEAM:1", "Steam");
        f1.steam_app_id = Some("1".into());
        f1.install_dir = Some("D:\\new".into());
        let mut f2 = game("folder:C:\\Games\\A", "PC");
        f2.name = Some("A".into());
        f2.steam_app_id = Some("88".into());
        let f3 = game("epic:new", "Epic");
        let dup = game("epic:NEW", "Epic");
        let r = ScanResult { found: vec![f1, f2, f3, dup], ..Default::default() };
        let (added, removed) = merge(&mut lib, r);
        assert_eq!((added, removed), (1, 2));

        let g = lib.game("steam:1").unwrap();
        assert_eq!(g.launch_target.as_deref(), Some("C:\\my.exe"));
        assert_eq!(g.launch_args.as_deref(), Some("-x"));
        assert_eq!(g.name.as_deref(), Some("Mine"));
        assert_eq!(g.install_dir.as_deref(), Some("D:\\new"));
        assert_eq!(g.steam_app_id.as_deref(), Some("1"));
        assert_eq!(g.controller_mode.as_deref(), Some("PS4"));

        let g = lib.game("folder:c:\\games\\a").unwrap();
        assert_eq!(g.name.as_deref(), Some("A"));
        assert_eq!(g.launch_target.as_deref(), Some("target folder:C:\\Games\\A"));
        assert_eq!(g.steam_app_id.as_deref(), Some("77"));

        assert!(lib.game("manual:c:\\x.exe").is_some());
        assert!(lib.game("folder:q:\\games\\b").is_some());
        assert!(lib.game("epic:gone").is_none());
        assert!(lib.game("riot:gone").is_none());
        let n = lib.game("epic:new").unwrap();
        assert_eq!(n.controller_mode.as_deref(), Some("Xbox"));
        assert!(n.added > gs_core::dates::min_value());
        assert!(lib.game("epic:NEW").is_none());
    }

    #[test]
    fn drives() {
        assert!(drive_available(None));
        assert!(drive_available(Some("")));
        assert!(drive_available(Some("C:\\nothing\\here")));
        assert!(!drive_available(Some("relative\\dir")));
        assert!(drive_available(Some("C:\\a|b")));
        let fd = fixed_drives();
        assert!(fd.iter().any(|d| d == "C:\\"), "{fd:?}");
    }
}
