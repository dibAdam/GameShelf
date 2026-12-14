//! Finding a game's executables inside its folder (Scanner.Collect / ExeNames / BestExe / Norm / CleanName
//! in version 2). Used by the scanner, the game watcher and the GPU boost.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Executables that are never the game itself (installers, crash reporters, tools...)
pub fn excluded_exe() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(unins\d*|uninstall.*|.*setup.*|.*redist.*|dxweb.*|dotnet.*|ndp\d.*|.*crash.*|.*report.*|.*helper.*|.*update.*|",
            r".*install.*|quicksfv|.*cef.*|.*anticheat.*|start_protected_game|.*language ?selector.*|.*config.*|.*benchmark.*|",
            r".*editor.*|.*server.*|crs-.*|.*cracktro.*|.*uploader.*|.*prereq.*|.*steamloader.*|.*artbook.*|.*soundtrack.*|",
            r".*adventure guide.*|.*activation.*|.*register.*|oalinst|physx.*|.*directx.*|.*support.*|.*error.*|.*diagnos.*|",
            r".*repair.*|.*overlay.*|.*webview.*|.*eossdk.*)\.exe$"
        ))
        .unwrap()
    })
}

/// Folders that never hold the game executable.
pub fn skip_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(_.*|\..*|redist|redistributables?|directx|dotnet|vcredist|support|installers?|easyanticheat|battleye|",
            r"commonredist|prerequisites|crashpad|nodvd|engine|__installer|.*crackfix.*|docs?|manuals?|soundtrack|ost|",
            r"artbook|extras?|bonus|mods?|logs?|screenshots|saves?)$"
        ))
        .unwrap()
    })
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub file_path: String,
    pub depth: i32,
    pub size: u64,
}

/// True for symbolic links and junctions (FILE_ATTRIBUTE_REPARSE_POINT).
pub fn is_reparse_point(p: &Path) -> std::io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p)?;
    Ok(m.file_attributes() & 0x400 != 0)
}

pub fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn file_stem(p: &str) -> String {
    Path::new(p).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Every likely executable up to 4 folders deep (at most about 400).
pub fn collect(dir: &str, depth: i32, list: &mut Vec<Cand>) {
    if depth > 4 || list.len() > 400 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path().to_string_lossy().into_owned();
        if ft.is_dir() || (ft.is_symlink() && e.path().is_dir()) {
            dirs.push(path);
        } else if path.len() > 4 && path[path.len() - 4..].eq_ignore_ascii_case(".exe") {
            files.push((path, e));
        }
    }
    for (f, e) in files {
        if excluded_exe().is_match(&file_name(&f)) {
            continue;
        }
        let Ok(m) = std::fs::metadata(e.path()) else { continue };
        let size = m.len();
        if size < 30 * 1024 {
            continue;
        }
        list.push(Cand { file_path: f, depth, size });
    }
    for d in dirs {
        if skip_dir().is_match(&file_name(&d)) {
            continue;
        }
        match is_reparse_point(Path::new(&d)) {
            Ok(false) => {}
            _ => continue,
        }
        collect(&d, depth + 1, list);
    }
}

/// The names (without .exe) of the executables in a folder, each once (case ignored).
pub fn exe_names(dir: &str) -> Vec<String> {
    let mut list = Vec::new();
    collect(dir, 0, &mut list);
    let mut out: Vec<String> = Vec::new();
    for c in list {
        let n = file_stem(&c.file_path);
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&n) || x.to_lowercase() == n.to_lowercase()) {
            out.push(n);
        }
    }
    out
}

/// Picks the most likely game executable inside a game folder.
pub fn best_exe(game_dir: &str) -> Option<String> {
    let mut cands = Vec::new();
    collect(game_dir, 0, &mut cands);
    if cands.is_empty() {
        return None;
    }
    let folder_name = file_name(game_dir.trim_end_matches('\\'));
    let folder_n = norm(&folder_name);
    let initials = initials(&folder_name);
    let mut best: Option<String> = None;
    let mut best_score = f64::MIN;
    for c in &cands {
        let nm = norm(&file_stem(&c.file_path));
        let mut s = (c.size as f64 / 1048576.0).min(200.0) / 4.0 - c.depth as f64 * 8.0 - nm.len() as f64 * 0.2;
        if nm.len() >= 3 && folder_n.len() >= 3 && (folder_n.contains(&nm) || nm.contains(&folder_n)) {
            s += 30.0;
        } else if nm.len() >= 3
            && initials.len() >= 3
            && (nm.starts_with(&initials[..initials.len().min(4)]) || initials.starts_with(&nm))
        {
            s += 25.0;
        }
        let lp = c.file_path.to_lowercase();
        if lp.contains("\\x86\\") || lp.contains("win32\\") {
            s -= 10.0;
        }
        if nm.contains("launcher") {
            s -= 6.0;
        }
        let tie_shorter = (s - best_score).abs() < 0.0001
            && best.as_ref().is_some_and(|b| utf16_len(&c.file_path) < utf16_len(b));
        if s > best_score || tie_shorter {
            best_score = s;
            best = Some(c.file_path.clone());
        }
    }
    best
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Lower-case letters a-z and digits only ("Marvel's Spider-Man 2" -> "marvelsspiderman2").
pub fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

/// First letter of every word, whole numbers kept ("Grand Theft Auto 5" -> "gta5").
pub fn initials(s: &str) -> String {
    static SPLIT: OnceLock<Regex> = OnceLock::new();
    let re = SPLIT.get_or_init(|| Regex::new("[^a-z0-9]+").unwrap());
    let lower = s.to_lowercase();
    let mut out = String::new();
    for w in re.split(&lower) {
        if w.is_empty() {
            continue;
        }
        if w.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(w);
        } else {
            out.push(w.chars().next().unwrap());
        }
    }
    out
}

/// Tidies a store or folder name: no ™ ® ©, no "[...]" / "(...)" parts, " - " becomes ": ", single spaces.
pub fn clean_name(s: Option<&str>) -> String {
    static TM: OnceLock<Regex> = OnceLock::new();
    static BR: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    let Some(s) = s else { return String::new() };
    let s = TM.get_or_init(|| Regex::new("[\u{2122}\u{00AE}\u{00A9}]").unwrap()).replace_all(s, "");
    let s = BR.get_or_init(|| Regex::new(r"\s*[\[\(][^\]\)]*[\]\)]\s*").unwrap()).replace_all(&s, " ");
    let mut s = s.into_owned();
    if let Some(i) = s.find(" - ") {
        if i > 0 {
            s = format!("{}: {}", &s[..i], &s[i + 3..]);
        }
    }
    WS.get_or_init(|| Regex::new(r"\s+").unwrap()).replace_all(&s, " ").trim().to_string()
}

// ---------------------------------------------------------------------------------------------- is it a game?

/// Files that only games ship: engines (Unity, Unreal, Godot, GameMaker, RPG Maker, Ren'Py, FNA/XNA...), store
/// and DRM libraries (Steam, GOG, Epic, Ubisoft, their emulators), game middleware (Bink, FMOD, Wwise, PhysX,
/// DLSS, AMD AGS) and the archive formats of the big studios.
fn game_file(name: &str, parent: &str) -> bool {
    const EXACT: [&str; 33] = [
        "unityplayer.dll", "gameassembly.dll", "globalgamemanagers", "data.unity3d", "steam_api.dll", "steam_api64.dll",
        "steam_appid.txt", "steam_emu.ini", "steam_interfaces.txt", "codex.ini", "cpy.ini", "rune.ini", "onlinefix.ini",
        "smartsteamemu.ini", "ali213.ini", "3dmgame.ini", "cream_api.ini", "coldclientloader.ini", "galaxy.dll",
        "galaxy64.dll", "aksoundengine.dll", "libxess.dll", "sl.interposer.dll", "fna.dll",
        "monogame.framework.dll", "microsoft.xna.framework.dll", "love.dll", "data.win", "rpg_core.js", "rmmz_core.js",
        "gameinfo.txt", "re_chunk_000.pak", "dxvk.conf",
    ];
    const PREFIX: [&str; 12] =
        ["goggame-", "rgss", "gfsdk_", "physx", "fmod", "bink", "nvngx_", "amd_ags_", "eossdk-", "uplay_r", "upc_r", "ffx_fsr"];
    const SUFFIX: [&str; 5] = ["-shipping.exe", "-windows.pak", "-windowsnoeditor.pak", "-windowsclient.pak", ".rgss3a"];
    const EXT: [&str; 29] = [
        "ucas", "utoc", "rpf", "bdt", "bhd", "forge", "psarc", "tiger", "vpk", "cpk", "ba2", "bsa", "esm", "rpa", "rpyc",
        "xp3", "upk", "assets", "ress", "wem", "bnk", "fsb", "bank", "pck", "big", "cas", "wad", "pk3", "gpk",
    ];
    if EXACT.contains(&name) || PREFIX.iter().any(|p| name.starts_with(p)) || SUFFIX.iter().any(|s| name.ends_with(s)) {
        return true;
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    EXT.contains(&ext) || (ext == "pak" && parent == "paks")
}

/// Folders that only games have (anti-cheat, store and engine folders).
fn game_dir(name: &str) -> bool {
    matches!(
        name,
        "easyanticheat" | "easyanticheat_eos" | "battleye" | "steam_settings" | ".egstore" | "renpy" | "_commonredist"
            | "commonredist" | "__installer" | "paks"
    )
}

/// Program folders that hold no games of their own, or hold other programs' folders (launchers, drivers,
/// Windows parts): never a game, whatever is inside.
pub fn never_game_dir(name: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(riot games|riot client|steam|epic games|steamlibrary|xboxgames|windowsapps|gog galaxy|ubisoft|",
            r"ubisoft game launcher|electronic arts|ea desktop|ea app|origin|battle\.net|rockstar games|amazon games|",
            r"playnite|heroic|nvidia corporation|nvidia|amd|ati technologies|intel|realtek|common files|microsoft.*|",
            r"windows.*|internet explorer|modifiablewindowsapps|ds4windows|vigem|reference assemblies|dotnet|",
            r"packages|msbuild|unity|unity hub|epic online services|programdata|appdata|users|perflogs|\$.*|",
            r"system volume information|recovery|onedrive.*|msocache|config\.msi|windows\.old|drivers|boot)$"
        ))
        .unwrap()
    })
    .is_match(name)
}

/// True when a folder holds a game rather than an ordinary program: something only games ship is found
/// within 4 folders (at most about 6000 files and folders are looked at).
pub fn looks_like_game(dir: &str) -> bool {
    let mut budget = 6000i32;
    sig_walk(Path::new(dir), "", 0, &mut budget)
}

/// True when `dir` itself is a game's folder (and not a folder of games): a game-only file or folder sits
/// right in it, or it has an Unreal/Unity-style layout (Engine, Binaries, Content, <name>_Data).
pub fn is_game_root(dir: &str) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if game_dir(&name) || matches!(name.as_str(), "engine" | "binaries" | "content") || name.ends_with("_data") {
                return true;
            }
        } else if game_file(&name, "") {
            return true;
        }
    }
    false
}

fn sig_walk(dir: &Path, dir_name: &str, depth: i32, budget: &mut i32) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut subs = Vec::new();
    for e in rd.flatten() {
        *budget -= 1;
        if *budget <= 0 {
            return false;
        }
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if game_dir(&name) {
                return true;
            }
            subs.push((e.path(), name));
        } else if game_file(&name, dir_name) {
            return true;
        }
    }
    if depth >= 4 {
        return false;
    }
    for (p, name) in subs {
        if matches!(is_reparse_point(&p), Ok(false)) && sig_walk(&p, &name, depth + 1, budget) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(norm("Marvel's Spider-Man 2"), "marvelsspiderman2");
        assert_eq!(initials("Grand Theft Auto 5"), "gta5");
        assert_eq!(clean_name(Some("DOOM™ (2016) - Deluxe  Edition")), "DOOM: Deluxe Edition");
        assert!(excluded_exe().is_match("UnityCrashHandler64.exe"));
        assert!(excluded_exe().is_match("unins000.exe"));
        assert!(!excluded_exe().is_match("MilesMorales.exe"));
        assert!(skip_dir().is_match("_CommonRedist"));
        assert!(skip_dir().is_match("Engine"));
    }
}
