//! Uninstalling a game (Uninstaller.cs): work out exactly what will go (`plan`), then remove it with progress
//! (`run`). Safety first: nothing is deleted that is a drive, a system or user folder, a store's library
//! folder, or shares files with another game, and links (junctions) are never followed.

use crate::paths::{combine, dir_name, ends_with_ci, eq_ci, file_name, file_stem, starts_with_ci};
use crate::win::{self, Folder};
use gs_core::{empty, log, s, store, GameEntry, LibraryData};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use unicode_general_category::{get_general_category, GeneralCategory};
use winreg::enums::*;
use winreg::RegKey;

pub use crate::paths::{full, is_inside, same};
pub use crate::win::{folder, Folder as SpecialFolder};

/// What uninstalling one game will do. Built on a background thread before anything is touched,
/// so the user sees exactly what goes before confirming.
#[derive(Clone, Debug, Default)]
pub struct UninstallPlan {
    pub game: GameEntry,
    /// "steam", "riot", "uninstaller" (the game's own, run silently) or "delete"; None when blocked
    pub method: Option<String>,
    /// for steam/riot/uninstaller
    pub run_exe: Option<String>,
    pub run_args: Option<String>,
    /// the folder that gets deleted (None if there is none on disk)
    pub game_dir: Option<String>,
    pub game_bytes: i64,
    pub game_files: i32,
    /// saves, settings and caches found elsewhere
    pub leftovers: Vec<String>,
    pub leftover_bytes: i64,
    /// .lnk / .url files that open this game
    pub shortcuts: Vec<String>,
    /// "HKCU|64|<subkey>" entries in Windows' installed apps list
    pub registry_keys: Vec<String>,
    pub epic_manifest: Option<String>,
    /// set when it can't be done right now (game running, unsafe folder...)
    pub blocker: Option<String>,
}

impl UninstallPlan {
    pub fn total_bytes(&self, leftovers: bool) -> i64 {
        self.game_bytes + if leftovers { self.leftover_bytes } else { 0 }
    }
    fn method_is(&self, m: &str) -> bool {
        self.method.as_deref() == Some(m)
    }
}

#[derive(Clone, Debug, Default)]
pub struct UninstallProgress {
    /// "confirm-steam", "confirm-riot", "Running the game's uninstaller", "Backing up your saves",
    /// "Deleting files", "Cleaning up", "Allow GameShelf to remove the protected files"
    pub stage: String,
    pub done: i64,
    pub total: i64,
}

#[derive(Clone, Debug, Default)]
pub struct UninstallResult {
    pub freed: i64,
    pub failed: i32,
    pub game_gone: bool,
    pub cancelled: bool,
    /// "Cancelled" when the user said No to Windows' admin prompt, otherwise why the store couldn't start
    pub error: Option<String>,
    /// where the saves were zipped (None if not backed up)
    pub backup_path: Option<String>,
    /// the backup didn't work, so the saves were kept
    pub backup_failed: bool,
}

const UNINSTALL_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const INNO_ARGS: &str = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART";

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

fn env(f: Folder) -> Option<String> {
    win::folder(f)
}

fn profile() -> Option<String> {
    env(Folder::UserProfile)
}

fn dir_exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_dir()
}

fn file_exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_file()
}

/// `g` is `me` (the same library entry: the same object, or the same id).
fn is_self(g: &GameEntry, me: Option<&GameEntry>) -> bool {
    match me {
        Some(m) => std::ptr::eq(g, m) || (!empty(&g.id) && g.id == m.id),
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------- safety

/// Folders that are never deleted, and never deleted from above (a game folder can live inside them).
pub fn protected_dirs() -> Vec<String> {
    let mut l: Vec<String> = Vec::new();
    let mut add = |p: Option<String>| {
        if let Some(p) = p {
            if !p.is_empty() {
                if let Some(f) = full(&p) {
                    l.push(f);
                }
            }
        }
    };
    add(env(Folder::Windows));
    add(env(Folder::ProgramFiles));
    add(env(Folder::ProgramFilesX86));
    add(std::env::var("ProgramW6432").ok());
    add(env(Folder::CommonApplicationData));
    add(env(Folder::CommonProgramFiles));
    add(env(Folder::CommonProgramFilesX86));
    let prof = profile();
    add(prof.clone());
    if let Some(p) = &prof {
        add(dir_name(p));
        add(Some(combine(p, "AppData")));
        add(Some(combine(p, "AppData\\LocalLow")));
        add(Some(combine(p, "Saved Games")));
        add(Some(combine(p, "Downloads")));
        add(Some(combine(p, "OneDrive")));
    }
    add(env(Folder::ApplicationData));
    let lad = env(Folder::LocalApplicationData);
    add(lad.clone());
    if let Some(l) = &lad {
        add(Some(combine(l, "Programs")));
    }
    let docs = env(Folder::MyDocuments);
    add(docs.clone());
    add(env(Folder::Desktop));
    add(env(Folder::CommonDocuments));
    add(env(Folder::CommonDesktopDirectory));
    add(env(Folder::StartMenu));
    add(env(Folder::CommonStartMenu));
    add(env(Folder::Programs));
    add(env(Folder::CommonPrograms));
    add(Some(win::temp_path()));
    add(Some(store::dir().to_string_lossy().into_owned()));
    add(dir_name(&gs_core::exe_path()));
    if let Some(d) = &docs {
        add(Some(combine(d, "My Games")));
    }
    // every drive root, plus the stores' own folders on each drive
    for root in win::ready_drives() {
        add(Some(root.clone()));
        for n in [
            "Games",
            "Steam",
            "SteamLibrary",
            "Epic Games",
            "Riot Games",
            "XboxGames",
            "Program Files",
            "Program Files (x86)",
            "Program Files\\Steam",
            "Program Files (x86)\\Steam",
            "Program Files\\Epic Games",
            "Program Files (x86)\\Epic Games",
            "Users",
            "Windows",
            "ProgramData",
            "WindowsApps",
            "GOG Games",
            "Origin Games",
            "EA Games",
            "Ubisoft",
        ] {
            add(Some(combine(&root, n)));
        }
    }
    l
}

fn store_folder() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)^(steamapps|common|steam|steamlibrary|epic games|riot games|riot client|xboxgames|windowsapps|games|program files( \(x86\))?|users|windows|appdata|local|roaming|locallow|documents|my documents|my games|saved games|desktop|downloads|onedrive|pictures|videos|music|system32|programdata)$",
    )
}

/// None when `dir` is safe to delete as part of uninstalling `me`, otherwise why not.
/// `prot` is `protected_dirs()`.
pub fn safety_problem(
    dir: &str,
    lib: &LibraryData,
    me: Option<&GameEntry>,
    prot: &[String],
) -> Option<String> {
    let Some(f) = full(dir) else {
        return Some("The folder path isn't valid".into());
    };
    if f.encode_utf16().count() < 4 || eq_ci(crate::paths::path_root(&f).trim_end_matches('\\'), &f)
    {
        return Some("That's a whole drive".into());
    }
    if f.starts_with("\\\\") {
        return Some("Network folders aren't deleted".into());
    }
    for p in prot {
        if eq_ci(p, &f) {
            return Some(format!("That's a system or shared folder ({f})"));
        }
        if is_inside(p, &f) {
            return Some(format!("That folder contains {p}"));
        }
        // New in version 3: nothing inside a Windows folder either (version 2 only refused System32 by name,
        // so e.g. C:\Windows\SysWOW64 could have been picked as a game folder).
        if eq_ci(&file_name(p), "Windows") && is_inside(&f, p) {
            return Some(format!("That's a system or shared folder ({f})"));
        }
    }
    if store_folder().is_match(&file_name(&f)) {
        return Some(format!("That's a store or library folder ({f})"));
    }
    for g in &lib.games {
        if is_self(g, me) {
            continue;
        }
        if !empty(&g.install_dir)
            && (is_inside(s(&g.install_dir), &f) || is_inside(&f, s(&g.install_dir)))
        {
            return Some(format!("It shares files with {}", g.name()));
        }
        if !empty(&g.launch_target)
            && s(&g.launch_target).contains(":\\")
            && is_inside(s(&g.launch_target), &f)
        {
            return Some(format!("It contains {}", g.name()));
        }
    }
    for sf in &lib.scan_folders {
        if !sf.is_empty() && is_inside(sf, &f) && !same(sf, &f) {
            return Some(format!("It contains your game folder {sf}"));
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------- finding things

/// The folder that holds the whole game. For games added by .exe this climbs out of bin\x64 style folders.
pub fn game_root(g: &GameEntry) -> Option<String> {
    let mut dir = g.install_dir.clone().unwrap_or_default();
    if dir.is_empty() && s(&g.launch_target).contains(":\\") {
        dir = dir_name(s(&g.launch_target)).unwrap_or_default();
    }
    if dir.is_empty() {
        return None;
    }
    let mut dir = full(&dir)?;
    if g.source.as_deref() == Some("Manual") {
        static SUB: OnceLock<Regex> = OnceLock::new();
        let sub = re(
            &SUB,
            r"(?i)^(bin|bin32|bin64|binaries|win64|win32|wingdk|x64|x86|retail|shipping|game|exe)$",
        );
        for _ in 0..4 {
            let Some(parent) = dir_name(&dir) else { break };
            if !sub.is_match(&file_name(&dir)) {
                break;
            }
            dir = parent;
        }
        // Unreal games: <Game>\<Project>\Binaries\Win64 -> <Game> (it has an Engine folder next to the project)
        if let Some(up) = dir_name(&dir) {
            if dir_exists(&combine(&up, "Engine")) && dir_exists(&combine(&dir, "Content")) {
                dir = up;
            }
        }
    }
    Some(dir)
}

/// Lower-case letters and digits only (C#: ToLowerInvariant, then char.IsLetterOrDigit).
/// Any letter counts, not just a-z: "Pokémon" -> "pokémon".
pub fn norm(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if (c as u32) > 0xFFFF {
            continue; // C# looked at UTF-16 units: half a surrogate pair is never a letter
        }
        let mut lower = c.to_lowercase();
        let l = match (lower.next(), lower.next()) {
            (Some(x), None) => x,
            _ => c, // .NET has no one-to-many lower-casing (İ stays İ)
        };
        let keep = matches!(
            get_general_category(l),
            GeneralCategory::UppercaseLetter
                | GeneralCategory::LowercaseLetter
                | GeneralCategory::TitlecaseLetter
                | GeneralCategory::ModifierLetter
                | GeneralCategory::OtherLetter
                | GeneralCategory::DecimalNumber
        );
        if keep {
            out.push(l);
        }
    }
    out
}

const GENERIC: &[&str] = &[
    "launcher",
    "game",
    "games",
    "setup",
    "start",
    "play",
    "client",
    "bin",
    "binaries",
    "win64",
    "win32",
    "shipping",
    "unity",
    "unreal",
    "engine",
    "common",
    "steam",
    "epic",
    "riot",
    "microsoft",
    "nvidia",
    "amd",
    "intel",
    "google",
    "windows",
    "temp",
    "cache",
    "packages",
    "programs",
    "documents",
    "settings",
    "config",
    "saves",
    "save",
    "data",
    "local",
    "roaming",
    "locallow",
    "mygames",
    "savedgames",
    "crashdumps",
    "crashreportclient",
    "logs",
    "user",
    "users",
    "default",
    "public",
    "program",
    "application",
    "app",
    "main",
    "release",
    "retail",
    "x64",
    "x86",
    "dx11",
    "dx12",
    "vulkan",
    "unityplayer",
    "unitycrashhandler64",
    "easyanticheat",
    "battleye",
    "redist",
    "directx",
    "vcredist",
];

/// Names (normalized) a game's own leftover folders are likely to have.
pub fn leftover_names(g: &GameEntry, game_dir: Option<&str>) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut add = |t: &str| {
        let n = norm(t);
        if n.chars().count() >= 4 && !GENERIC.contains(&n.as_str()) {
            names.insert(n);
        }
    };
    add(g.name());
    // without a trailing edition/subtitle: "Game: Deluxe Edition" -> "Game"
    if let Some(name) = g.name.as_deref() {
        static ED: OnceLock<Regex> = OnceLock::new();
        static TM: OnceLock<Regex> = OnceLock::new();
        let ed = re(
            &ED,
            r"(?i)^(.+?)\s*[:\-–—]\s*(deluxe|ultimate|definitive|complete|gold|goty|game of the year|digital|standard|remastered|director'?s cut|enhanced|anniversary)\b.*$",
        );
        if let Some(m) = ed.captures(name) {
            add(&m[1]);
        }
        add(&re(&TM, "[™®©]").replace_all(name, ""));
    }
    let gd = game_dir.unwrap_or("");
    if !gd.is_empty() {
        add(&file_name(gd));
    }
    let lt = s(&g.launch_target);
    if !lt.is_empty() && ends_with_ci(lt, ".exe") {
        let exe = file_stem(lt);
        if norm(&exe).chars().count() >= 5 {
            add(&exe);
        }
    }
    // Unreal Engine games keep their saves under %LOCALAPPDATA%\<ProjectName>
    if dir_exists(gd) {
        for proj in list_dirs(gd).unwrap_or_default() {
            let w = combine(&proj, "Binaries\\Win64");
            if !dir_exists(&w) {
                continue;
            }
            for f in list_files(&w).unwrap_or_default() {
                let n = file_name(&f);
                if ends_with_ci(&n, "-Win64-Shipping.exe") {
                    add(&n.replace("-Win64-Shipping.exe", ""));
                }
            }
            add(&file_name(&proj));
        }
    }
    names
}

/// The folders (full paths) directly inside `dir`, links included (Directory.GetDirectories).
fn list_dirs(dir: &str) -> std::io::Result<Vec<String>> {
    use std::os::windows::fs::MetadataExt;
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let a = e.metadata()?.file_attributes();
        if a & 0x10 != 0 {
            out.push(combine(dir, &e.file_name().to_string_lossy()));
        }
    }
    Ok(out)
}

/// The files (full paths) directly inside `dir` (Directory.GetFiles).
fn list_files(dir: &str) -> std::io::Result<Vec<String>> {
    use std::os::windows::fs::MetadataExt;
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let a = e.metadata()?.file_attributes();
        if a & 0x10 == 0 {
            out.push(combine(dir, &e.file_name().to_string_lossy()));
        }
    }
    Ok(out)
}

/// Where games keep saves and settings: AppData (Roaming, Local, LocalLow), Saved Games, Documents,
/// Documents\My Games, Public Documents.
pub fn leftover_roots() -> Vec<String> {
    let mut r: Vec<String> = Vec::new();
    let mut add = |p: Option<String>| {
        if let Some(p) = p {
            if dir_exists(&p) {
                if let Some(f) = full(&p) {
                    if !r.iter().any(|x| eq_ci(x, &f)) {
                        r.push(f);
                    }
                }
            }
        }
    };
    add(env(Folder::ApplicationData));
    add(env(Folder::LocalApplicationData));
    if let Some(p) = profile() {
        add(Some(combine(&p, "AppData\\LocalLow")));
        add(Some(combine(&p, "Saved Games")));
    }
    let docs = env(Folder::MyDocuments);
    add(docs.clone());
    if let Some(d) = &docs {
        add(Some(combine(d, "My Games")));
    }
    add(env(Folder::CommonDocuments));
    r
}

/// Folders some games and Steam emulators keep saves in, named by the Steam app id.
fn app_id_folders(id: &str) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(ad) = env(Folder::ApplicationData) {
        for p in [
            "Goldberg SteamEmu Saves",
            "GSE Saves",
            "EMPRESS",
            "Steam\\CODEX",
            "SmartSteamEmu",
            "CreamAPI",
        ] {
            v.push(combine(&combine(&ad, p), id));
        }
    }
    if let Some(public) = env(Folder::CommonDocuments) {
        for p in [
            "Steam\\CODEX",
            "Steam\\RUNE",
            "Steam\\EMPRESS",
            "OnlineFix",
            "EMPRESS",
        ] {
            v.push(combine(&combine(&public, p), id));
        }
    }
    if let Some(lad) = env(Folder::LocalApplicationData) {
        v.push(combine(&combine(&lad, "SKIDROW"), id));
    }
    v
}

/// The game's own save/settings folders under `roots` (one or two levels down: <Game> or <Publisher>\<Game>),
/// plus the Steam-id folders of emulators. Every one passes `safety_problem`.
pub fn find_leftovers(
    g: &GameEntry,
    game_dir: Option<&str>,
    lib: &LibraryData,
    roots: &[String],
    prot: &[String],
) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut names = leftover_names(g, game_dir);
    // names that belong to other games are never matched (e.g. two games from one series)
    for x in lib.games.iter().filter(|x| !is_self(x, Some(g))) {
        names.remove(&norm(x.name()));
    }
    let gd = game_dir.unwrap_or("");
    let consider = |d: &str, found: &mut Vec<String>| {
        if found.iter().any(|x| is_inside(d, x)) {
            return;
        }
        if !gd.is_empty() && is_inside(d, gd) {
            return;
        }
        if safety_problem(d, lib, Some(g), prot).is_some() {
            return;
        }
        // New in version 3: a leftover that is itself a link is never taken (version 2 checked this for
        // folders it found by name, but not for the Steam-id folders below; deleting through a link
        // would empty the folder it points to).
        if is_reparse(d) {
            return;
        }
        found.retain(|x| !is_inside(x, d));
        if let Some(f) = full(d) {
            found.push(f);
        }
    };
    for root in roots {
        let Ok(level1) = list_dirs(root) else {
            continue;
        };
        for d1 in level1 {
            if is_reparse(&d1) {
                continue;
            }
            let n1 = norm(&file_name(&d1));
            if names.contains(&n1) {
                consider(&d1, &mut found);
                continue;
            }
            // one level down: <Publisher>\<Game>
            let Ok(level2) = list_dirs(&d1) else { continue };
            if level2.len() > 400 {
                continue;
            }
            for d2 in level2 {
                if !is_reparse(&d2) && names.contains(&norm(&file_name(&d2))) {
                    consider(&d2, &mut found);
                }
            }
        }
    }
    static ID: OnceLock<Regex> = OnceLock::new();
    let id_re = re(&ID, r"^\d{3,}$");
    let mut ids: Vec<&str> = Vec::new();
    for id in [s(&g.steam_app_id), s(&g.store_app_id)] {
        if !id.is_empty() && id_re.is_match(id) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    for id in ids {
        for d in app_id_folders(id) {
            if dir_exists(&d) {
                consider(&d, &mut found);
            }
        }
    }
    found
}

/// True for links and junctions (and when the attributes can't be read).
pub fn is_reparse(path: &str) -> bool {
    match win::attributes(path) {
        Ok(a) => a & 0x400 != 0,
        Err(_) => true,
    }
}

/// Reads a text file like File.ReadAllText (UTF-8 unless it starts with a UTF-16 byte-order mark).
pub(crate) fn read_text(path: &str) -> std::io::Result<String> {
    let b = fs::read(path)?;
    if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        let u: Vec<u16> = b[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return Ok(String::from_utf16_lossy(&u));
    }
    if b.len() >= 2 && b[0] == 0xFE && b[1] == 0xFF {
        let u: Vec<u16> = b[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return Ok(String::from_utf16_lossy(&u));
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b);
    Ok(String::from_utf8_lossy(b).into_owned())
}

/// new Uri("file:///C:/x%20y").LocalPath -> "C:\x y"
fn file_uri_path(uri: &str) -> Option<String> {
    let rest = &uri[5..];
    let local = if let Some(r) = rest.strip_prefix("///") {
        r.to_string()
    } else if let Some(r) = rest.strip_prefix("//") {
        let b = r.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && (b[1] == b':' || b[1] == b'|') {
            r.to_string()
        } else {
            format!("\\\\{r}")
        }
    } else {
        rest.to_string()
    };
    // percent-decoding (UTF-8)
    let bytes = local.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let p = String::from_utf8(out).ok()?.replace('/', "\\");
    if p.is_empty() {
        return None;
    }
    Some(p)
}

fn shortcut_files(place: &str, recurse: bool, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(place) else { return };
    let mut sub = Vec::new();
    for e in rd.flatten() {
        use std::os::windows::fs::MetadataExt;
        let Ok(m) = e.metadata() else { continue };
        let a = m.file_attributes();
        let p = combine(place, &e.file_name().to_string_lossy());
        if a & 0x10 != 0 {
            if recurse && a & 0x400 == 0 {
                sub.push(p);
            }
        } else if ends_with_ci(&p, ".lnk") || ends_with_ci(&p, ".url") {
            out.push(p);
        }
    }
    for d in sub {
        shortcut_files(&d, recurse, out);
    }
}

/// Desktop and Start menu shortcuts that open this game.
pub fn find_shortcuts(g: &GameEntry, game_dir: Option<&str>) -> Vec<String> {
    let mut hits = Vec::new();
    let desk = [env(Folder::Desktop), env(Folder::CommonDesktopDirectory)];
    let progs = [env(Folder::Programs), env(Folder::CommonPrograms)];
    let places: Vec<(String, bool)> = desk
        .into_iter()
        .flatten()
        .map(|p| (p, false))
        .chain(progs.into_iter().flatten().map(|p| (p, true)))
        .filter(|(p, _)| dir_exists(p))
        .collect();
    let reader = win::LinkReader::new();
    let steam_url = if empty(&g.steam_app_id) {
        None
    } else {
        Some(format!("steam://rungameid/{}", s(&g.steam_app_id)))
    };
    let gd = game_dir.unwrap_or("");
    static URL: OnceLock<Regex> = OnceLock::new();
    let url_re = re(&URL, r"(?m)^URL=(.+)$");
    for (place, recurse) in places {
        let mut files = Vec::new();
        shortcut_files(&place, recurse, &mut files);
        for f in files {
            let target: Option<String>;
            if ends_with_ci(&f, ".url") {
                let Ok(text) = read_text(&f) else { continue };
                let Some(m) = url_re.captures(&text) else {
                    continue;
                };
                let t = m[1].trim().to_string();
                if steam_url.as_deref().is_some_and(|u| eq_ci(&t, u)) {
                    hits.push(f);
                    continue;
                }
                if starts_with_ci(&t, "file:") {
                    let Some(p) = file_uri_path(&t) else { continue };
                    target = Some(p);
                } else {
                    continue;
                }
            } else {
                target = reader.target(&f);
            }
            if let Some(t) = target {
                if !t.is_empty() && !gd.is_empty() && t.contains(":\\") && is_inside(&t, gd) {
                    hits.push(f);
                }
            }
        }
    }
    hits
}

/// An entry of Windows' installed apps list that points into the game folder.
struct UninstallEntry {
    tag: String,
    quiet: Option<String>,
    uninstall: Option<String>,
}

/// Does an installed-apps entry (InstallLocation, UninstallString, DisplayIcon) point into the game folder?
pub(crate) fn entry_matches(
    loc: Option<&str>,
    un: Option<&str>,
    icon: Option<&str>,
    game_dir: &str,
) -> bool {
    let loc = loc.unwrap_or("");
    let un = un.unwrap_or("");
    let icon = icon.unwrap_or("");
    (!loc.is_empty() && same(loc.trim_matches('"'), game_dir))
        || (!un.is_empty() && path_in(un, game_dir))
        || (!icon.is_empty() && path_in(icon, game_dir) && loc.is_empty())
}

fn uninstall_entries(game_dir: &str) -> Vec<UninstallEntry> {
    let mut hits: Vec<UninstallEntry> = Vec::new();
    if game_dir.is_empty() {
        return hits;
    }
    for (hive, hname) in [(HKEY_CURRENT_USER, "HKCU"), (HKEY_LOCAL_MACHINE, "HKLM")] {
        for (view, vname) in [(KEY_WOW64_64KEY, "64"), (KEY_WOW64_32KEY, "32")] {
            let Ok(u) = RegKey::predef(hive).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | view)
            else {
                continue;
            };
            for name in u.enum_keys().flatten() {
                // version 2 stopped looking at the rest of this list when one entry couldn't be opened
                let Ok(k) = u.open_subkey_with_flags(&name, KEY_READ | view) else {
                    continue;
                };
                let loc = win::reg_string(&k, "InstallLocation");
                let un = win::reg_string(&k, "UninstallString");
                let icon = win::reg_string(&k, "DisplayIcon");
                if !entry_matches(loc.as_deref(), un.as_deref(), icon.as_deref(), game_dir) {
                    continue;
                }
                let tag = format!("{hname}|{vname}|{UNINSTALL_KEY}\\{name}");
                if hits.iter().any(|h| eq_ci(&h.tag, &tag)) {
                    continue;
                }
                hits.push(UninstallEntry {
                    tag,
                    quiet: win::reg_string(&k, "QuietUninstallString"),
                    uninstall: un,
                });
            }
        }
    }
    hits
}

/// Is the program a command line starts inside `dir`?
pub(crate) fn path_in(cmd: &str, dir: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"(?i)^"([^"]+)"|^([^,]+?\.exe)"#);
    let Some(m) = r.captures(cmd.trim()) else {
        return false;
    };
    let p = m.get(1).or_else(|| m.get(2)).map_or("", |x| x.as_str());
    p.contains(":\\") && is_inside(p, dir)
}

/// Splits a command line into the program and its arguments.
pub(crate) fn split_command(cmd: &str) -> (String, String) {
    static Q: OnceLock<Regex> = OnceLock::new();
    static E: OnceLock<Regex> = OnceLock::new();
    let cmd = cmd.trim();
    let m = re(&Q, r#"^"([^"]+)"\s*(.*)$"#)
        .captures(cmd)
        .or_else(|| re(&E, r"(?i)^(.+?\.exe)\s*(.*)$").captures(cmd));
    match m {
        Some(m) => (m[1].to_string(), m[2].to_string()),
        None => (cmd.to_string(), String::new()),
    }
}

/// A program running from inside the folder (the game itself, usually): its file name.
pub fn running_from(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    win::process_paths()
        .into_iter()
        .find(|p| is_inside(p, dir))
        .map(|p| file_name(&p))
}

/// Adds up the files under `dir` (links to other folders are not followed).
fn measure(dir: &str, bytes: &mut i64, files: &mut i32) {
    use std::os::windows::fs::MetadataExt;
    let mut stack = vec![dir.to_string()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let a = m.file_attributes();
            if a & 0x10 != 0 {
                if a & 0x400 == 0 {
                    stack.push(combine(&d, &e.file_name().to_string_lossy()));
                }
            } else {
                *bytes += m.len() as i64;
                *files += 1;
            }
        }
    }
}

/// The size of everything in a folder (0 if it doesn't exist).
pub fn size_of(dir: &str) -> i64 {
    let (mut b, mut n) = (0i64, 0i32);
    if dir_exists(dir) {
        measure(dir, &mut b, &mut n);
    }
    b
}

// ---------------------------------------------------------------------------------------------- plan

/// Works out what uninstalling `g` will do. Slow (reads the disk, the registry and every running
/// process): call it from a worker thread. Deletes nothing.
pub fn plan(g: &GameEntry, lib: &LibraryData) -> UninstallPlan {
    let mut p = UninstallPlan {
        game: g.clone(),
        ..Default::default()
    };
    let prot = protected_dirs();
    if let Some(dir) = game_root(g) {
        if dir_exists(&dir) {
            if let Some(why) = safety_problem(&dir, lib, Some(g), &prot) {
                p.blocker = Some(format!("GameShelf won't delete {dir}. {why}."));
                return p;
            }
            if is_reparse(&dir) {
                p.blocker = Some(format!(
                    "{dir} is a link to another folder, so GameShelf won't delete it."
                ));
                return p;
            }
            measure(&dir, &mut p.game_bytes, &mut p.game_files);
            p.game_dir = Some(dir.clone());
            if let Some(running) = running_from(&dir) {
                p.blocker = Some(format!("Close {} first ({running} is running).", g.name()));
                return p;
            }
        }
    }

    let source = s(&g.source);
    if source == "Steam"
        && !empty(&g.steam_app_id)
        && steam_exe().is_some()
        && steam_manifest(g).is_some()
    {
        p.method = Some("steam".into());
        p.run_exe = Some(format!("steam://uninstall/{}", s(&g.steam_app_id)));
    } else if source == "Riot" && file_exists(s(&g.launch_target)) {
        static PROD: OnceLock<Regex> = OnceLock::new();
        let product = re(&PROD, r"--launch-product=(\S+)")
            .captures(s(&g.launch_args))
            .map(|m| m[1].to_string())
            .unwrap_or_default();
        if !product.is_empty() {
            p.method = Some("riot".into());
            p.run_exe = g.launch_target.clone();
            p.run_args = Some(format!(
                "--uninstall-product={product} --uninstall-patchline=live"
            ));
        }
    }
    if p.method.is_none() && p.game_dir.is_none() {
        p.blocker = Some(
            "The game's folder isn't on this PC any more. Use Remove from GameShelf instead."
                .into(),
        );
        return p;
    }

    if p.method.is_none() {
        if let Some(gd) = p.game_dir.clone() {
            static UNINS: OnceLock<Regex> = OnceLock::new();
            static MSI: OnceLock<Regex> = OnceLock::new();
            let unins = re(&UNINS, r"(?i)^unins\d+\.exe$");
            // the game's own uninstaller, when it can run without questions (it also cleans its registry entries)
            for e in uninstall_entries(&gd) {
                let mut exe: Option<String> = None;
                let mut args: Option<String> = None;
                if let Some(q) = e.quiet.as_deref().filter(|q| !q.is_empty()) {
                    let (x, a) = split_command(q);
                    exe = Some(x);
                    args = Some(a);
                }
                if exe
                    .as_deref()
                    .is_some_and(|x| unins.is_match(&file_name(x)))
                {
                    args = Some(INNO_ARGS.into());
                } else if let Some(un) = e.uninstall.as_deref().filter(|u| !u.is_empty()) {
                    let (x, a) = split_command(un);
                    let n = file_name(&x);
                    if unins.is_match(&n) {
                        exe = Some(x);
                        args = Some(format!("{a} {INNO_ARGS}").trim().to_string());
                    } else if eq_ci(&n, "msiexec.exe") {
                        exe = Some(x);
                        args = Some(format!(
                            "{} /qb- /norestart",
                            re(&MSI, r"(?i)/I\{").replace_all(&a, "/X{")
                        ));
                    } else {
                        exe = None; // unknown uninstaller with its own wizard: delete directly instead
                    }
                }
                if let Some(x) = &exe {
                    if p.method.is_none()
                        && (file_exists(x)
                            || eq_ci(x, "msiexec.exe")
                            || ends_with_ci(x, "\\msiexec.exe"))
                    {
                        p.method = Some("uninstaller".into());
                        p.run_exe = Some(x.clone());
                        p.run_args = args.clone();
                    }
                }
                p.registry_keys.push(e.tag);
            }
            if p.method.is_none() {
                // Inno Setup uninstaller sitting in the game folder (common for repacks and indie installers)
                if let Ok(files) = list_files(&gd) {
                    let hit = files.into_iter().find(|f| {
                        unins.is_match(&file_name(f))
                            && file_exists(&format!("{}.dat", &f[..f.len() - 4]))
                    });
                    if let Some(u) = hit {
                        p.method = Some("uninstaller".into());
                        p.run_exe = Some(u);
                        p.run_args = Some(INNO_ARGS.into());
                    }
                }
            }
            if p.method.is_none() {
                p.method = Some("delete".into());
            }
        }
    }

    if source == "Epic" {
        if let Some(gd) = &p.game_dir {
            let md = combine(
                &env(Folder::CommonApplicationData).unwrap_or_default(),
                "Epic\\EpicGamesLauncher\\Data\\Manifests",
            );
            static LOC: OnceLock<Regex> = OnceLock::new();
            let loc = re(&LOC, r#""InstallLocation"\s*:\s*"([^"]+)""#);
            for f in list_files(&md).unwrap_or_default() {
                if !ends_with_ci(&f, ".item") {
                    continue;
                }
                let Ok(text) = read_text(&f) else { continue };
                if let Some(m) = loc.captures(&text) {
                    if same(&m[1].replace("\\\\", "\\").replace('/', "\\"), gd) {
                        p.epic_manifest = Some(f);
                    }
                }
            }
        }
    }

    p.leftovers = find_leftovers(g, p.game_dir.as_deref(), lib, &leftover_roots(), &prot);
    p.leftover_bytes = p.leftovers.iter().map(|l| size_of(l)).sum();
    p.shortcuts = find_shortcuts(g, p.game_dir.as_deref());
    p
}

/// Steam's exe when Steam is installed (HKCU\Software\Valve\Steam, SteamExe).
pub fn steam_exe() -> Option<String> {
    let k = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Valve\\Steam")
        .ok()?;
    let exe = win::reg_string(&k, "SteamExe")?;
    let exe = exe.replace('/', "\\");
    if !exe.is_empty() && file_exists(&exe) {
        Some(exe)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------- doing it

/// Uninstalls following the plan. Blocking and slow (it waits for Steam / the game's uninstaller): call it
/// from a worker thread. `report` is called from that thread with the current stage and progress;
/// `cancelled` is polled while waiting for a store or uninstaller (it can't stop a deletion that has begun).
pub fn run(
    p: &UninstallPlan,
    with_leftovers: bool,
    lib: &LibraryData,
    mut report: impl FnMut(&UninstallProgress),
    cancelled: impl Fn() -> bool,
    backup_saves: bool,
) -> UninstallResult {
    let mut with_leftovers = with_leftovers;
    let mut res = UninstallResult::default();
    let mut prog = UninstallProgress {
        stage: String::new(),
        done: 0,
        total: p.total_bytes(with_leftovers),
    };
    let prot = protected_dirs();
    let mut need_admin: Vec<String> = Vec::new();
    macro_rules! stage {
        ($s:expr) => {{
            prog.stage = String::from($s);
            report(&prog);
        }};
    }

    // 1. the store's or the game's own uninstaller, if there is one
    if p.method_is("steam") || p.method_is("riot") || p.method_is("uninstaller") {
        stage!(if p.method_is("steam") {
            "confirm-steam"
        } else if p.method_is("riot") {
            "confirm-riot"
        } else {
            "Running the game's uninstaller"
        });
        let mut proc: Option<win::Proc> = None;
        let temp = win::temp_path();
        let dir = if p.method_is("uninstaller") {
            Some(temp.as_str())
        } else {
            None
        };
        match win::shell_execute(s(&p.run_exe), s(&p.run_args), None, dir, false) {
            Ok(h) => proc = h,
            Err(e) => {
                // 1223 = the user said No to Windows' admin prompt
                if e.code == 1223 {
                    res.cancelled = true;
                    res.error = Some("Cancelled".into());
                    return res;
                }
                if !p.method_is("uninstaller") {
                    res.error = Some(e.message);
                    return res;
                }
            }
        }

        let started = Instant::now();
        let mut tick = 0u64;
        loop {
            if cancelled() {
                res.cancelled = true;
                return res;
            }
            let done = if p.method_is("steam") {
                steam_manifest(&p.game).is_none()
            } else if p.method_is("riot") {
                tick.is_multiple_of(4) && !has_exe(p.game_dir.as_deref().unwrap_or(""))
            } else {
                // the uninstaller has finished once its process is gone and the game's .exe is gone,
                // or a minute after it exits (Inno Setup hands over to a copy of itself in temp)
                let exited = proc.as_ref().is_none_or(|h| h.has_exited());
                let mut d = exited
                    && (!file_exists(s(&p.game.launch_target))
                        || started.elapsed() > Duration::from_secs(60));
                if started.elapsed() > Duration::from_secs(600) {
                    d = true;
                }
                d
            };
            if done {
                break;
            }
            tick += 1;
            std::thread::sleep(Duration::from_millis(750));
        }
        drop(proc);
        if p.method_is("uninstaller") {
            std::thread::sleep(Duration::from_millis(1500)); // let it release its own files
        }
    }

    // 1b. zip the saves first; if that fails, the saves are kept
    let existing_leftovers: Vec<String> = p
        .leftovers
        .iter()
        .filter(|d| dir_exists(d))
        .cloned()
        .collect();
    if with_leftovers && backup_saves && !existing_leftovers.is_empty() {
        stage!("Backing up your saves");
        match crate::save_backups::create(&p.game, &existing_leftovers) {
            Ok(info) => res.backup_path = Some(info.zip_path),
            Err(e) => {
                log::err("Uninstaller.Run", &e);
                res.backup_failed = true;
                with_leftovers = false;
                prog.total = p.game_bytes;
            }
        }
    }

    // 2. whatever is left of the game folder, plus saves/settings
    let mut dirs: Vec<String> = Vec::new();
    if let Some(gd) = &p.game_dir {
        if dir_exists(gd) {
            dirs.push(gd.clone());
        }
    }
    if with_leftovers {
        dirs.extend(p.leftovers.iter().filter(|d| dir_exists(d)).cloned());
    }
    stage!("Deleting files");
    let mut last_report = Instant::now();
    // what the store/uninstaller already removed counts as progress
    let remaining_at_start: i64 = dirs.iter().map(|d| size_of(d)).sum();
    let head = (prog.total - remaining_at_start).max(0);
    let mut deleted = 0i64;
    let mut failed_dummy = 0i32;
    for d in &dirs {
        // checked again right before deleting
        if safety_problem(d, lib, Some(&p.game), &prot).is_some() {
            continue;
        }
        // New in version 3: and never through a link (it may have been swapped in since the plan was made)
        if is_reparse(d) {
            continue;
        }
        delete_tree(
            d,
            &mut deleted,
            &mut failed_dummy,
            &mut need_admin,
            &mut |b| {
                prog.done = head + b;
                if last_report.elapsed() > Duration::from_millis(80) {
                    last_report = Instant::now();
                    report(&prog);
                }
            },
        );
    }

    // 3. shortcuts, store records and Windows' installed apps list
    stage!("Cleaning up");
    for sc in &p.shortcuts {
        win::set_normal(sc);
        match fs::remove_file(sc) {
            Ok(()) => try_remove_empty_parent(sc),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                need_admin.push(format!("file|{sc}"))
            }
            Err(_) => {}
        }
    }
    if let Some(m) = &p.epic_manifest {
        if file_exists(m) {
            if let Err(e) = fs::remove_file(m) {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    need_admin.push(format!("file|{m}"));
                }
            }
        }
    }
    if p.game_dir.as_deref().is_none_or(|d| !dir_exists(d)) {
        for key in &p.registry_keys {
            if !delete_uninstall_key(key) {
                need_admin.push(format!("reg|{key}"));
            }
        }
    }

    // 4. anything Windows wouldn't let us touch: one admin prompt for all of it
    if !need_admin.is_empty() {
        stage!("Allow GameShelf to remove the protected files");
        run_elevated(&need_admin);
    }

    // 5. the honest tally: measure what's actually left
    let (mut left_bytes, mut left_files) = (0i64, 0i32);
    for d in &dirs {
        if dir_exists(d) {
            measure(d, &mut left_bytes, &mut left_files);
        }
    }
    res.failed = left_files;
    res.freed = (prog.total - left_bytes).max(0);
    prog.done = res.freed;
    report(&prog);
    res.game_gone = p.game_dir.as_deref().is_none_or(|d| !has_exe(d))
        && (!p.method_is("steam") || steam_manifest(&p.game).is_none());
    res
}

/// Is there any .exe left in the folder? (true when it can't be read)
fn has_exe(dir: &str) -> bool {
    if !dir_exists(dir) {
        return false;
    }
    use std::os::windows::fs::MetadataExt;
    let mut stack = vec![dir.to_string()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else {
            return true;
        };
        for e in rd {
            let Ok(e) = e else { return true };
            let Ok(m) = e.metadata() else { return true };
            let a = m.file_attributes();
            let name = e.file_name().to_string_lossy().into_owned();
            if a & 0x10 != 0 {
                if a & 0x400 == 0 {
                    stack.push(combine(&d, &name));
                }
            } else if ends_with_ci(&name, ".exe") {
                return true;
            }
        }
    }
    false
}

/// steamapps\appmanifest_<id>.acf for a Steam game, if it is still there.
fn steam_manifest(g: &GameEntry) -> Option<String> {
    if empty(&g.install_dir) || empty(&g.steam_app_id) {
        return None;
    }
    let steamapps = dir_name(&dir_name(&full(s(&g.install_dir))?)?)?;
    let f = combine(
        &steamapps,
        &format!("appmanifest_{}.acf", s(&g.steam_app_id)),
    );
    if file_exists(&f) {
        Some(f)
    } else {
        None
    }
}

fn try_remove_empty_parent(file: &str) {
    let Some(d) = dir_name(file) else { return };
    let progs = [env(Folder::Programs), env(Folder::CommonPrograms)];
    if progs
        .iter()
        .flatten()
        .any(|x| is_inside(&d, x) && !same(&d, x))
    {
        if let Ok(mut rd) = fs::read_dir(&d) {
            if rd.next().is_none() {
                let _ = fs::remove_dir(&d);
            }
        }
    }
}

enum Del {
    Denied,
    Other,
}

/// .NET File.Delete error classes: access denied is UnauthorizedAccessException, the rest IOException.
fn delete_file(path: &str) -> bool {
    for _ in 0..3 {
        let r = (|| -> Result<(), Del> {
            let a = match win::attributes(path) {
                Ok(a) => a,
                Err(e) => return Err(classify(&e)),
            };
            if a & (0x1 | 0x2 | 0x4) != 0 {
                win::set_normal(path);
            }
            match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), // File.Delete of a missing file is fine
                Err(e) => Err(classify(&e)),
            }
        })();
        match r {
            Ok(()) => return true,
            Err(Del::Denied) => return false,
            Err(Del::Other) => std::thread::sleep(Duration::from_millis(150)),
        }
    }
    false
}

fn classify(e: &std::io::Error) -> Del {
    match e.raw_os_error() {
        Some(5) => Del::Denied,
        _ => Del::Other,
    }
}

/// Deletes a folder tree file by file (so progress can be shown), never following links into other folders:
/// a link is removed itself, never what it points to. Files Windows refuses for permission reasons are
/// collected in `need_admin` ("dir|<root>") for the admin step; files in use add to `failed`.
/// `progress` gets the running total of bytes freed (`freed` included).
/// If `root` itself is a link, only the link is removed (version 2 emptied the folder it pointed to).
pub fn delete_tree(
    root: &str,
    freed: &mut i64,
    failed: &mut i32,
    need_admin: &mut Vec<String>,
    progress: &mut dyn FnMut(i64),
) {
    use std::os::windows::fs::MetadataExt;
    if let Ok(a) = win::attributes(root) {
        if a & 0x400 != 0 {
            if fs::remove_dir(root).is_err() {
                *failed += 1;
            }
            return;
        }
    }
    let mut dirs_in_order: Vec<String> = Vec::new();
    let mut stack = vec![root.to_string()];
    let mut f = *freed;
    let mut bad = *failed;
    let mut denied_here = false;
    while let Some(d) = stack.pop() {
        dirs_in_order.push(d.clone());
        let entries: Vec<fs::DirEntry> =
            match fs::read_dir(&d).and_then(|rd| rd.collect::<std::io::Result<Vec<_>>>()) {
                Ok(v) => v,
                Err(e) => {
                    if e.raw_os_error() == Some(5) {
                        denied_here = true;
                    } else {
                        bad += 1;
                    }
                    continue;
                }
            };
        for e in entries {
            let path = combine(&d, &e.file_name().to_string_lossy());
            let (attrs, len) = match e.metadata() {
                Ok(m) => (m.file_attributes(), m.len() as i64),
                Err(_) => match win::attributes(&path) {
                    Ok(a) => (a, 0),
                    Err(_) => {
                        bad += 1;
                        continue;
                    }
                },
            };
            if attrs & 0x10 != 0 {
                if attrs & 0x400 != 0 {
                    // a link: remove the link itself, never what it points to
                    if fs::remove_dir(&path).is_err() {
                        bad += 1;
                    }
                } else {
                    stack.push(path);
                }
                continue;
            }
            if delete_file(&path) {
                f += len;
                progress(f);
            } else if Path::new(&path).is_file() {
                match fs::File::open(&path) {
                    Ok(_) => bad += 1, // readable but not deletable: in use
                    Err(e) if e.raw_os_error() == Some(5) => denied_here = true,
                    Err(_) => bad += 1,
                }
            }
        }
    }
    for d in dirs_in_order.iter().rev() {
        win::set_normal(d);
        let _ = fs::remove_dir(d);
    }
    if denied_here && dir_exists(root) {
        need_admin.push(format!("dir|{root}"));
    }
    *freed = f;
    *failed = bad;
}

/// Removes an entry from Windows' installed apps list ("HKLM|32|SOFTWARE\...\Uninstall\<name>").
/// True when it is gone (or the tag isn't one GameShelf removes); false when Windows refused.
fn delete_uninstall_key(tag: &str) -> bool {
    let parts: Vec<&str> = tag.split('|').collect();
    let prefix = format!("{UNINSTALL_KEY}\\");
    if parts.len() != 3 || !starts_with_ci(parts[2], &prefix) {
        return true;
    }
    let name = &parts[2][prefix.len()..];
    if name.is_empty() || name.contains('\\') {
        return true;
    }
    let hive = RegKey::predef(if parts[0] == "HKCU" {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    });
    let view = if parts[1] == "64" {
        KEY_WOW64_64KEY
    } else {
        KEY_WOW64_32KEY
    };
    match hive.open_subkey_with_flags(format!("{UNINSTALL_KEY}\\{name}"), KEY_READ | view) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true, // already gone (the uninstaller removed it)
        Err(_) => return false,
    }
    let u = match hive.open_subkey_with_flags(UNINSTALL_KEY, KEY_ALL_ACCESS | view) {
        Ok(u) => u,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    match u.open_subkey_with_flags(name, KEY_READ | view) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    }
    match u.delete_subkey_all(name) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

// ---------------------------------------------------------------------------------------------- admin step

/// Writes the list to %TEMP%\GameShelf-uninstall-<guid>.txt and runs GameShelf as admin
/// (`--elevated-delete <list>`), waiting for it. The user saying No just leaves the items.
fn run_elevated(items: &[String]) {
    let list = format!(
        "{}GameShelf-uninstall-{}.txt",
        win::temp_path(),
        win::new_guid_n()
    );
    let result = format!("{list}.result");
    // File.WriteAllLines(list, items, Encoding.UTF8): a byte-order mark and CRLF after every line
    let mut text = String::from("\u{FEFF}");
    for i in items {
        text.push_str(i);
        text.push_str("\r\n");
    }
    if fs::write(&list, text.as_bytes()).is_ok() {
        let args = format!("--elevated-delete \"{list}\"");
        if let Ok(Some(h)) =
            win::shell_execute(&gs_core::exe_path(), &args, Some("runas"), None, true)
        {
            h.wait();
        }
    }
    let _ = fs::remove_file(&list);
    let _ = fs::remove_file(&result);
}

/// The `--elevated-delete <list file>` mode: runs in the admin copy of GameShelf. Re-checks every path itself
/// rather than trusting the list. Returns the process exit code (2 when the list file isn't GameShelf's).
pub fn elevated_delete(list_file: &str) -> i32 {
    let (mut freed, mut failed) = (0i64, 0i32);
    let lib = store::load();
    let prot = protected_dirs();
    let tmp = full(&win::temp_path()).unwrap_or_default();
    if tmp.is_empty()
        || !is_inside(list_file, &tmp)
        || !file_name(list_file).starts_with("GameShelf-uninstall-")
    {
        return 2;
    }
    match read_text(list_file) {
        Ok(text) => {
            let programs = [
                env(Folder::CommonPrograms),
                env(Folder::CommonDesktopDirectory),
                env(Folder::Programs),
                env(Folder::Desktop),
            ];
            let epic = combine(
                &env(Folder::CommonApplicationData).unwrap_or_default(),
                "Epic\\EpicGamesLauncher\\Data\\Manifests",
            );
            for line in text.lines() {
                let Some(i) = line.find('|') else { continue };
                let (kind, val) = (&line[..i], &line[i + 1..]);
                match kind {
                    "dir" => {
                        if safety_problem(val, &lib, None, &prot).is_some()
                            && safety_problem_ignoring_self(val, &lib, &prot).is_some()
                        {
                            failed += 1;
                            continue;
                        }
                        let Some(val) = full(val) else {
                            failed += 1;
                            continue;
                        };
                        if is_reparse(&val) {
                            failed += 1; // new in version 3: never through a link
                            continue;
                        }
                        let mut dummy = Vec::new();
                        delete_tree(&val, &mut freed, &mut failed, &mut dummy, &mut |_| {});
                        if !dummy.is_empty() {
                            failed += 1;
                        }
                    }
                    "file" => {
                        let mut ok = (ends_with_ci(val, ".lnk") || ends_with_ci(val, ".url"))
                            && programs.iter().flatten().any(|pp| is_inside(val, pp));
                        ok = ok || (ends_with_ci(val, ".item") && is_inside(val, &epic));
                        if !ok {
                            failed += 1;
                            continue;
                        }
                        win::set_normal(val);
                        match fs::remove_file(val) {
                            Ok(()) => try_remove_empty_parent(val),
                            Err(_) => failed += 1,
                        }
                    }
                    "reg" => {
                        delete_uninstall_key(val);
                    }
                    _ => {}
                }
            }
        }
        Err(e) => log::err("Uninstaller.ElevatedDelete", &e),
    }
    let _ = fs::write(format!("{list_file}.result"), format!("{freed}|{failed}"));
    0
}

/// The game being uninstalled is still in the library while the admin step runs; it must not block its own folder.
fn safety_problem_ignoring_self(dir: &str, lib: &LibraryData, prot: &[String]) -> Option<String> {
    let me = lib.games.iter().find(|g| {
        !empty(&g.install_dir)
            && (is_inside(dir, s(&g.install_dir)) || is_inside(s(&g.install_dir), dir))
    });
    safety_problem(dir, lib, me, prot)
}

#[cfg(test)]
#[path = "uninstaller_tests.rs"]
mod tests;
