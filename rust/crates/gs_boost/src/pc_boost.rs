//! PC boost (PcBoost in version 2): games on the dedicated graphics card (Windows' per-app GPU preference) and
//! Windows 11's "Best performance" power mode while a game runs. Everything it changes is recorded in
//! `SystemChanges` so it can be put back exactly. All functions block (registry, WMI, folder walks):
//! call them from a worker thread.

use crate::system_changes::SystemChanges;
use crate::win;
use gs_core::{empty, s, GameEntry};
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
use winreg::{RegKey, RegValue};

pub const GPU_KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
/// What GameShelf writes for "High performance".
pub const GPU_VALUE: &str = "GpuPreference=2;";

// ------------------------------------------------------------ graphics card

/// The strongest graphics card's name, e.g. "NVIDIA GeForce RTX 4060 Laptop GPU" (None if there's only one card).
/// Asks WMI the first time (a few hundred ms), then remembers.
static GPU_NAME: OnceLock<String> = OnceLock::new();

/// `dedicated_gpu` without waiting: None while the first look (a WMI query, up to seconds) hasn't finished.
pub fn dedicated_gpu_if_known() -> Option<Option<String>> {
    GPU_NAME.get().map(|n| if n.is_empty() { None } else { Some(n.clone()) })
}

pub fn dedicated_gpu() -> Option<String> {
    let n = GPU_NAME.get_or_init(|| {
        let names = win::wmi_strings("SELECT Name FROM Win32_VideoController", "Name").unwrap_or_default();
        let names: Vec<String> = names.into_iter().flatten().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
        pick_dedicated(&names).unwrap_or_default()
    });
    if n.is_empty() {
        None
    } else {
        Some(n.clone())
    }
}

/// With two or more cards, the first one whose name looks like a gaming card.
pub fn pick_dedicated(names: &[String]) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new("(?i)NVIDIA|GeForce|RTX|GTX|Radeon RX|Arc A").unwrap());
    if names.len() < 2 {
        return None;
    }
    names.iter().find(|n| re.is_match(n)).cloned()
}

/// "RTX 4060", or the whole name, or "your graphics card".
pub fn short_gpu() -> String {
    short_gpu_of(dedicated_gpu().as_deref())
}

pub fn short_gpu_of(name: Option<&str>) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)(RTX|GTX|RX|Arc)\s*A?\d{3,4}\s*(Ti|Super|XT)?").unwrap());
    let Some(n) = name else { return "your graphics card".into() };
    match re.find(n) {
        Some(m) => m.as_str().trim().to_string(),
        None => n.to_string(),
    }
}

/// Programs that are never the game (installers, crash reporters, tools...). Same pattern as version 2.
pub fn not_a_game() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(unins\d*|uninstall.*|setup.*|vc_?redist.*|dxsetup|dxwebsetup|ue4prereq.*|ueprereq.*|crash.*|.*crashreport.*|",
            r".*crashhandler.*|.*reporter|easyanticheat_(eos_)?setup|unitycrashhandler(32|64)|dotnet.*|vcredist.*|oalinst|physx.*|",
            r"7z.*|quicksfv|notepad.*|.*_install(er)?|crs-.*|.*uploader|.*artbook.*|.*soundtrack.*|.*adventure guide.*|ndp\d.*|",
            r"language ?selector|.*launcher_with_cracktro)$"
        ))
        .unwrap()
    })
}

/// Folders GameExes doesn't look into.
pub fn skip_folder() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(redist|_commonredist|commonredist|directx|vcredist|support|__installer|installers?|_redist|prereq.*|",
            r"easyanticheat|battleye|docs?|manual|movies?|videos?|music|soundtrack|shadercache|logs?)$"
        ))
        .unwrap()
    })
}

/// The game's programs (its .exe files), a few folders deep, without installers and crash reporters.
/// The launch target first (full path) when it's an .exe; at most about 24 (all of a folder's are taken).
pub fn game_exes(g: &GameEntry) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    let lt = s(&g.launch_target);
    if !lt.is_empty() && ends_with_ignore_case(lt, ".exe") && g.source.as_deref() != Some("Riot") && gs_core::util::file_exists(lt) {
        list.push(win::full_path(lt));
    }
    if empty(&g.install_dir) {
        return list;
    }
    let dir = s(&g.install_dir);
    if !Path::new(dir).is_dir() {
        return list;
    }
    let mut stack: Vec<(String, i32)> = vec![(dir.to_string(), 0)];
    let mut seen = 0;
    while seen < 3000 && list.len() < 24 {
        let Some((cur, depth)) = stack.pop() else { break };
        let Ok(files) = win::find(&cur, "*.exe", false) else { continue };
        for name in files {
            let f = path_combine(&cur, &name);
            seen += 1;
            if !not_a_game().is_match(&file_name_without_extension(&f)) && !list.iter().any(|x| eq_ignore_case(x, &f)) {
                list.push(f);
            }
        }
        if depth < 5 {
            let Ok(dirs) = win::find(&cur, "*", true) else { continue };
            for name in dirs {
                let d = path_combine(&cur, &name);
                if skip_folder().is_match(&file_name(&d)) {
                    continue;
                }
                stack.push((d, depth + 1));
            }
        }
    }
    list
}

/// Sets every game to run on the dedicated graphics card. Leaves alone anything the user already chose in
/// Windows' Graphics settings. Returns how many programs were newly set. Does nothing without a second card.
pub fn apply_gpu<'a, I: IntoIterator<Item = &'a GameEntry>>(games: I) -> i32 {
    if dedicated_gpu().is_none() {
        return 0;
    }
    apply_gpu_unchecked(games)
}

fn apply_gpu_unchecked<'a, I: IntoIterator<Item = &'a GameEntry>>(games: I) -> i32 {
    let mut added = 0;
    let mut ch = SystemChanges::load();
    match RegKey::predef(HKEY_CURRENT_USER).create_subkey(GPU_KEY) {
        Ok((k, _)) => {
            'all: for g in games {
                for exe in game_exes(g) {
                    if k.get_raw_value(&exe).is_ok() {
                        continue; // already set (by the user or by us)
                    }
                    if let Err(e) = k.set_value(&exe, &GPU_VALUE) {
                        gs_core::log::err("PcBoost.ApplyGpu", &e);
                        break 'all;
                    }
                    if !ch.gpu_prefs_added.iter().any(|x| eq_ignore_case(x, &exe)) {
                        ch.gpu_prefs_added.push(exe);
                    }
                    added += 1;
                }
            }
        }
        Err(e) => gs_core::log::err("PcBoost.ApplyGpu", &e),
    }
    if added > 0 {
        ch.save();
    }
    added
}

/// Puts back exactly what apply_gpu changed (only entries that still say what we wrote). Returns how many.
pub fn undo_gpu() -> i32 {
    let mut ch = SystemChanges::load();
    let mut removed = 0;
    match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(GPU_KEY, KEY_READ | KEY_SET_VALUE) {
        Ok(k) => {
            for exe in &ch.gpu_prefs_added {
                if string_value(&k, exe).as_deref() == Some(GPU_VALUE) {
                    if let Err(e) = k.delete_value(exe) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            gs_core::log::err("PcBoost.UndoGpu", &e);
                            break;
                        }
                    }
                    removed += 1;
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => gs_core::log::err("PcBoost.UndoGpu", &e),
    }
    ch.gpu_prefs_added.clear();
    ch.save();
    removed
}

/// Does any of the game's programs have "High performance" set (by us or by the user)?
pub fn is_on_gpu(g: &GameEntry) -> bool {
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(GPU_KEY, KEY_READ) else { return false };
    game_exes(g).iter().any(|e| string_value(&k, e).unwrap_or_default().contains("GpuPreference=2"))
}

/// `key.GetValue(name) as string`: REG_SZ / REG_EXPAND_SZ only.
fn string_value(k: &RegKey, name: &str) -> Option<String> {
    let v: RegValue = k.get_raw_value(name).ok()?;
    match v.vtype {
        winreg::enums::REG_SZ | winreg::enums::REG_EXPAND_SZ => k.get_value::<String, _>(name).ok(),
        _ => None,
    }
}

// ------------------------------------------------------------ power mode (Windows 11 "Power mode")

/// The "Best performance" overlay.
pub const BEST_PERFORMANCE: &str = "ded574b5-45a0-4f42-8737-46345c09c238";
/// The "Best power efficiency" overlay.
pub const BEST_POWER_EFFICIENCY: &str = "961cc777-2547-4f9d-8174-7d86181b8a7a";

/// Windows' power overlay ("Power mode") and power line, behind a trait so begin/end can be tested without
/// changing the real setting.
pub trait PowerApi {
    /// PowerGetEffectiveOverlayScheme: the current overlay GUID, or an error code.
    fn get_overlay(&self) -> Result<u128, String>;
    /// PowerSetActiveOverlayScheme: 0 on success.
    fn set_overlay(&self, guid: u128) -> Result<u32, String>;
    fn plugged_in(&self) -> bool;
}

/// The real Windows power APIs (powrprof.dll, GetSystemPowerStatus).
pub struct WindowsPower;

impl PowerApi for WindowsPower {
    fn get_overlay(&self) -> Result<u128, String> {
        win::get_overlay()
    }
    fn set_overlay(&self, guid: u128) -> Result<u32, String> {
        win::set_overlay(guid)
    }
    fn plugged_in(&self) -> bool {
        plugged_in()
    }
}

/// Not running on battery (PowerLineStatus is Online or Unknown).
pub fn plugged_in() -> bool {
    win::power_status().0 != 0
}

/// The PC has a battery (BatteryChargeStatus isn't NoSystemBattery).
pub fn has_battery() -> bool {
    win::power_status().1 != 128
}

/// Switches to "Best performance" for the game (only when plugged in). Returns true if it changed anything.
pub fn begin_game() -> bool {
    begin_game_with(&WindowsPower, &SystemChanges::file_path())
}

pub fn begin_game_with(api: &dyn PowerApi, changes: &Path) -> bool {
    if !api.plugged_in() {
        return false;
    }
    let cur = match api.get_overlay() {
        Ok(c) => c,
        Err(e) => {
            if e.starts_with("missing") {
                gs_core::log::err("PcBoost.BeginGame", &e);
            }
            return false;
        }
    };
    let best = guid(BEST_PERFORMANCE);
    if cur == best {
        return false;
    }
    let mut ch = SystemChanges::load_from(changes);
    if !ch.power_boost_active {
        ch.power_mode_before = Some(guid_string(cur));
    }
    match api.set_overlay(best) {
        Ok(0) => {}
        Ok(_) => return false,
        Err(e) => {
            gs_core::log::err("PcBoost.BeginGame", &e);
            return false;
        }
    }
    ch.power_boost_active = true;
    ch.save_to(changes);
    true
}

/// Puts the power mode back the way it was before the game (only if it's still "Best performance": the user
/// may have changed it while playing).
pub fn end_game() {
    end_game_with(&WindowsPower, &SystemChanges::file_path())
}

pub fn end_game_with(api: &dyn PowerApi, changes: &Path) {
    let mut ch = SystemChanges::load_from(changes);
    if !ch.power_boost_active {
        return;
    }
    // Guid.Empty = Balanced
    let before = ch.power_mode_before.as_deref().and_then(parse_guid).unwrap_or(0);
    match api.get_overlay() {
        Ok(cur) if cur == guid(BEST_PERFORMANCE) => {
            if let Err(e) = api.set_overlay(before) {
                gs_core::log::err("PcBoost.EndGame", &e);
                return;
            }
        }
        Ok(_) => {}
        Err(e) => {
            if e.starts_with("missing") {
                gs_core::log::err("PcBoost.EndGame", &e);
                return;
            }
        }
    }
    ch.power_boost_active = false;
    ch.power_mode_before = None;
    ch.save_to(changes);
}

/// "Best performance", "Best power efficiency", "Balanced", or None when Windows can't say.
pub fn power_mode_name() -> Option<&'static str> {
    power_mode_name_of(win::get_overlay().ok()?)
}

pub fn power_mode_name_of(cur: u128) -> Option<&'static str> {
    Some(if cur == guid(BEST_PERFORMANCE) {
        "Best performance"
    } else if cur == guid(BEST_POWER_EFFICIENCY) {
        "Best power efficiency"
    } else {
        "Balanced"
    })
}

/// Is a GameShelf watcher (the small process that waits for a game to close) running?
pub fn watcher_running() -> bool {
    win::wmi_strings("SELECT CommandLine FROM Win32_Process WHERE Name LIKE 'GameShelf%'", "CommandLine")
        .unwrap_or_default()
        .iter()
        .any(|cl| cl.as_deref().is_some_and(|c| c.contains("--watch")))
}

/// Everything at once: used by --undo-system-changes and when going back to an older version.
pub fn undo_all() -> String {
    end_game();
    let n = undo_gpu();
    format!("power mode restored, {n} graphics settings removed")
}

// ------------------------------------------------------------ command-line modes

/// `--undo-system-changes`: undo_all, result in %LOCALAPPDATA%\GameShelf\undo-result.txt. Returns 0.
pub fn undo_cli() -> i32 {
    let r = undo_all();
    let _ = std::fs::write(gs_core::store::dir().join("undo-result.txt"), r);
    0
}

/// `--boost-test <report>`: the graphics card and power state, every game's programs, then apply / apply
/// again / undo of the GPU preferences (on the real HKCU). Returns 0.
pub fn boost_test_cli(report: &str) -> i32 {
    let lib = gs_core::store::load();
    let mut sb = String::new();
    sb.push_str(&format!(
        "gpu={} power={} plugged={} battery={}\r\n",
        dedicated_gpu().unwrap_or_default(),
        power_mode_name().unwrap_or(""),
        net_bool(plugged_in()),
        net_bool(has_battery())
    ));
    for g in &lib.games {
        let names: Vec<String> = game_exes(g).iter().map(|p| file_name(p)).collect();
        sb.push_str(&format!("  {}: {}\r\n", g.name(), names.join(" | ")));
    }
    let applied = apply_gpu(&lib.games);
    let on = lib.games.iter().filter(|g| is_on_gpu(g)).count();
    sb.push_str(&format!("applied={} onGpu={}/{}\r\n", applied, on, lib.games.len()));
    sb.push_str(&format!("applied again={}\r\n", apply_gpu(&lib.games)));
    let undone = undo_gpu();
    let on = lib.games.iter().filter(|g| is_on_gpu(g)).count();
    sb.push_str(&format!("undone={} onGpu after={}\r\n", undone, on));
    if let Err(e) = std::fs::write(report, sb) {
        gs_core::log::err("Program.BoostTest", &e);
    }
    0
}

fn net_bool(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

// ------------------------------------------------------------ helpers

/// A GUID string ("D", "N", "B" or "P" format) as a number; None if it isn't one (Guid.TryParse).
pub fn parse_guid(s: &str) -> Option<u128> {
    let t = s.trim();
    let inner = if (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('(') && t.ends_with(')')) {
        &t[1..t.len() - 1]
    } else {
        t
    };
    let hex: String = if inner.len() == 36 {
        let b = inner.as_bytes();
        if b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
            return None;
        }
        inner.replace('-', "")
    } else if inner.len() == 32 && inner.len() == t.len() {
        inner.to_string()
    } else {
        return None;
    };
    if hex.len() != 32 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

/// Guid.ToString(): "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx", lower case.
pub fn guid_string(g: u128) -> String {
    let h = format!("{g:032x}");
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn guid(s: &str) -> u128 {
    parse_guid(s).unwrap_or(0)
}

fn ends_with_ignore_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s.is_char_boundary(s.len() - suffix.len()) && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// StringComparer.OrdinalIgnoreCase.
pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    let up = |c: char| {
        let mut u = c.to_uppercase();
        match (u.next(), u.next()) {
            (Some(x), None) => x,
            _ => c,
        }
    };
    a.chars().count() == b.chars().count() && a.chars().zip(b.chars()).all(|(x, y)| x == y || up(x) == up(y))
}

/// Path.Combine(dir, name) for a plain file name.
pub fn path_combine(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    match dir.chars().last() {
        Some('\\') | Some('/') | Some(':') => format!("{dir}{name}"),
        _ => format!("{dir}\\{name}"),
    }
}

/// Path.GetFileName.
pub fn file_name(p: &str) -> String {
    match p.rfind(['\\', '/', ':']) {
        Some(i) => p[i + 1..].to_string(),
        None => p.to_string(),
    }
}

/// Path.GetFileNameWithoutExtension.
pub fn file_name_without_extension(p: &str) -> String {
    let n = file_name(p);
    match n.rfind('.') {
        Some(i) => n[..i].to_string(),
        None => n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn filters_programs_that_are_not_the_game() {
        for n in [
            "unins000", "Uninstall Game", "setup", "Setup_x64", "vc_redist.x64", "VCRedist", "dxsetup", "DXWebSetup", "UE4PrereqSetup_x64",
            "UEPrereqSetup", "CrashReportClient", "UnityCrashHandler64", "UnityCrashHandler32", "MyCrashHandler", "BugReporter",
            "EasyAntiCheat_Setup", "EasyAntiCheat_EOS_Setup", "dotNetFx40", "oalinst", "PhysX_9.21_SystemSoftware", "7za", "QuickSFV",
            "notepad++", "game_installer", "redist_install", "CRS-Handler", "ScreenshotUploader", "Digital Artbook", "Soundtrack Player",
            "Adventure Guide Viewer", "NDP472-KB4054530", "Language Selector", "languageselector", "Game_launcher_with_cracktro",
            "crashpad_handler",
        ] {
            assert!(not_a_game().is_match(n), "{n} should be filtered");
        }
        for n in [
            "eldenring", "start_protected_game", "Cyberpunk2077", "MilesMorales", "witcher3", "GTA5", "Launcher", "EasyAntiCheat",
            "setup2go_game_x", "my setup", "UnityPlayer", "ReporterTool", "Language Selector 2",
        ] {
            // "setup2go_game_x" starts with setup -> filtered; keep the list honest:
            let want = n.to_lowercase().starts_with("setup");
            assert_eq!(not_a_game().is_match(n), want, "{n}");
        }
        for d in ["Redist", "_CommonRedist", "DirectX", "__Installer", "installer", "Installers", "prereqs", "EasyAntiCheat", "BattlEye", "doc",
            "Docs", "Manual", "Movies", "video", "Music", "Soundtrack", "ShaderCache", "log", "Logs", "_redist", "support"] {
            assert!(skip_folder().is_match(d), "{d}");
        }
        for d in ["Binaries", "Win64", "bin", "Engine", "manuals", "Content", "x64"] {
            assert!(!skip_folder().is_match(d), "{d}");
        }
    }

    #[test]
    fn walks_a_game_folder_like_version_2() {
        let root = std::env::temp_dir().join(format!("gs_boost_exes_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"MZ").unwrap();
        };
        mk("Game.exe");
        mk("unins000.exe");
        mk("readme.txt");
        mk("Bin\\Win64\\Game-Win64-Shipping.exe");
        mk("Bin\\Win64\\CrashReportClient.exe");
        mk("_CommonRedist\\vc\\Thing.exe");
        mk("Tools\\Editor.exe");
        mk("a\\b\\c\\d\\e\\deep5.exe");
        mk("a\\b\\c\\d\\e\\f\\deep6.exe");
        let dir = root.to_string_lossy().into_owned();
        let g = GameEntry {
            install_dir: Some(dir.clone()),
            launch_target: Some(format!("{dir}\\Bin\\..\\Game.exe")),
            source: Some("PC".into()),
            ..Default::default()
        };
        let got = game_exes(&g);
        let rel: Vec<String> = got.iter().map(|p| p[dir.len()..].to_string()).collect();
        // launch target (full path) first; then the root's files; then folders, last pushed first
        assert_eq!(
            rel,
            vec![
                "\\Game.exe",
                "\\Tools\\Editor.exe",
                "\\Bin\\Win64\\Game-Win64-Shipping.exe",
                "\\a\\b\\c\\d\\e\\deep5.exe",
            ]
        );
        // Riot games: the launch target isn't used
        let riot = GameEntry { source: Some("Riot".into()), launch_target: Some(format!("{dir}\\Tools\\Editor.exe")), ..Default::default() };
        assert!(game_exes(&riot).is_empty());
        // a trailing slash on the folder is kept the way Path.Combine does
        let g2 = GameEntry { install_dir: Some(format!("{dir}\\")), ..Default::default() };
        assert_eq!(game_exes(&g2)[0], format!("{dir}\\Game.exe"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gpu_names() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_dedicated(&v(&["Intel(R) UHD Graphics"])), None);
        assert_eq!(pick_dedicated(&v(&["NVIDIA GeForce RTX 4060 Laptop GPU"])), None, "one card: nothing to choose");
        assert_eq!(
            pick_dedicated(&v(&["Intel(R) UHD Graphics", "NVIDIA GeForce RTX 4060 Laptop GPU"])).as_deref(),
            Some("NVIDIA GeForce RTX 4060 Laptop GPU")
        );
        assert_eq!(pick_dedicated(&v(&["AMD Radeon(TM) Graphics", "Microsoft Basic Display Adapter"])), None);
        assert_eq!(short_gpu_of(Some("NVIDIA GeForce RTX 4060 Laptop GPU")), "RTX 4060");
        assert_eq!(short_gpu_of(Some("NVIDIA GeForce RTX 4070 Ti SUPER")), "RTX 4070 Ti");
        assert_eq!(short_gpu_of(Some("AMD Radeon RX 7900 XT")), "RX 7900 XT");
        assert_eq!(short_gpu_of(Some("Intel(R) Arc(TM) A770 Graphics")), "Intel(R) Arc(TM) A770 Graphics");
        assert_eq!(short_gpu_of(Some("Intel Arc A770")), "Arc A770");
        assert_eq!(short_gpu_of(None), "your graphics card");
    }

    #[test]
    fn guids() {
        let b = guid(BEST_PERFORMANCE);
        assert_eq!(guid_string(b), BEST_PERFORMANCE);
        assert_eq!(parse_guid("{DED574B5-45A0-4F42-8737-46345C09C238}"), Some(b));
        assert_eq!(parse_guid("ded574b545a04f42873746345c09c238"), Some(b));
        assert_eq!(parse_guid(""), None);
        assert_eq!(parse_guid("Balanced"), None);
        assert_eq!(guid_string(0), "00000000-0000-0000-0000-000000000000");
        assert_eq!(power_mode_name_of(b), Some("Best performance"));
        assert_eq!(power_mode_name_of(guid(BEST_POWER_EFFICIENCY)), Some("Best power efficiency"));
        assert_eq!(power_mode_name_of(0), Some("Balanced"));
    }

    #[test]
    fn paths() {
        assert_eq!(path_combine("C:\\G", "a.exe"), "C:\\G\\a.exe");
        assert_eq!(path_combine("C:/G/", "a.exe"), "C:/G/a.exe");
        assert_eq!(file_name("C:\\G\\a.b.exe"), "a.b.exe");
        assert_eq!(file_name_without_extension("C:\\G\\a.b.exe"), "a.b");
        assert!(eq_ignore_case("C:\\Ä\\x.EXE", "c:\\ä\\X.exe"));
        assert!(!eq_ignore_case("a", "ab"));
    }

    /// A pretend power overlay: begin/end are tested without touching the real setting.
    struct Fake {
        cur: Cell<u128>,
        plugged: bool,
        sets: Cell<i32>,
    }
    impl PowerApi for Fake {
        fn get_overlay(&self) -> Result<u128, String> {
            Ok(self.cur.get())
        }
        fn set_overlay(&self, g: u128) -> Result<u32, String> {
            self.cur.set(g);
            self.sets.set(self.sets.get() + 1);
            Ok(0)
        }
        fn plugged_in(&self) -> bool {
            self.plugged
        }
    }

    #[test]
    fn begin_and_end_game_dry_run() {
        let dir = std::env::temp_dir().join(format!("gs_boost_power_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("system-changes.json");
        let _ = std::fs::remove_file(&p);
        let eff = guid(BEST_POWER_EFFICIENCY);
        let best = guid(BEST_PERFORMANCE);

        // on battery: nothing
        let f = Fake { cur: Cell::new(eff), plugged: false, sets: Cell::new(0) };
        assert!(!begin_game_with(&f, &p));
        assert_eq!(f.sets.get(), 0);

        // plugged in: Best performance, the old mode remembered
        let f = Fake { cur: Cell::new(eff), plugged: true, sets: Cell::new(0) };
        assert!(begin_game_with(&f, &p));
        assert_eq!(f.cur.get(), best);
        let ch = SystemChanges::load_from(&p);
        assert!(ch.power_boost_active);
        assert_eq!(ch.power_mode_before.as_deref(), Some(BEST_POWER_EFFICIENCY));
        // already Best performance: no change
        assert!(!begin_game_with(&f, &p));
        // end: back to what it was
        end_game_with(&f, &p);
        assert_eq!(f.cur.get(), eff);
        let ch = SystemChanges::load_from(&p);
        assert!(!ch.power_boost_active && ch.power_mode_before.is_none());
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("\"PowerModeBefore\":null,\"PowerBoostActive\":false"), "{text}");

        // the user changed the mode while playing: left alone, but the record is cleared
        assert!(begin_game_with(&f, &p));
        f.cur.set(0);
        let before = f.sets.get();
        end_game_with(&f, &p);
        assert_eq!(f.sets.get(), before);
        assert!(!SystemChanges::load_from(&p).power_boost_active);

        // a second begin while still boosted keeps the first "before"
        let f = Fake { cur: Cell::new(0), plugged: true, sets: Cell::new(0) };
        assert!(begin_game_with(&f, &p));
        f.cur.set(eff); // something else changed it, then a new game starts
        assert!(begin_game_with(&f, &p));
        assert_eq!(SystemChanges::load_from(&p).power_mode_before.as_deref(), Some("00000000-0000-0000-0000-000000000000"));
        // an unreadable "before" goes back to Balanced (Guid.Empty)
        let mut ch = SystemChanges::load_from(&p);
        ch.power_mode_before = Some("junk".into());
        ch.save_to(&p);
        end_game_with(&f, &p);
        assert_eq!(f.cur.get(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
