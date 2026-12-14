//! Extra information about a game (GameInfo in version 2): store details from the Steam store API
//! (description, developers, genres, features, score, screenshots) and local facts (folder size, version,
//! install date). The text helpers GameInfo.Size / Duration are `gs_core::fmt::size` / `duration`.

use crate::artwork::{new_client, search};
use crate::net::{self, combine};
use chrono::{DateTime, Local};
use gs_core::util::{exists, safe};
use gs_core::{empty, store, GameEntry};
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// Steam store features worth showing, with friendlier names (store names matched case-insensitively).
const FEATURE_NAMES: [(&str, &str); 13] = [
    ("Single-player", "Single-player"),
    ("Multi-player", "Multiplayer"),
    ("PvP", "PvP"),
    ("Online PvP", "Online PvP"),
    ("Co-op", "Co-op"),
    ("Online Co-op", "Online co-op"),
    ("Shared/Split Screen", "Split screen"),
    ("Cross-Platform Multiplayer", "Cross-play"),
    ("HDR available", "HDR"),
    ("Steam Achievements", "Achievements"),
    ("Steam Cloud", "Cloud saves"),
    ("In-App Purchases", "In-game purchases"),
    ("MMO", "MMO"),
];

fn feature_name(c: &str) -> Option<&'static str> {
    FEATURE_NAMES.iter().find(|(k, _)| net::eq_ignore_case(k, c)).map(|(_, v)| *v)
}

/// Fills the store info from https://store.steampowered.com/api/appdetails: Description, Developers,
/// Publishers, ReleaseDate, Genres, Features, Metacritic, ControllerSupport, and up to four Screenshots
/// (downloaded to the art folder, only when the game has none on disk). The app id is SteamAppId, else
/// StoreAppId, else a store search by name (which then becomes StoreAppId).
/// Blocking: call it from a worker thread. Err when the store can't be reached or answers nonsense
/// (version 2 threw then; its callers logged it).
pub fn fetch_online(g: &mut GameEntry) -> Result<(), String> {
    let wc = new_client();
    let mut app_id = if !empty(&g.steam_app_id) { g.steam_app_id.clone() } else { g.store_app_id.clone() };
    if app_id.as_deref().is_none_or(str::is_empty) {
        app_id = search(&wc, g.name.as_deref());
    }
    let Some(app_id) = app_id.filter(|x| !x.is_empty()) else { return Ok(()) };
    if empty(&g.steam_app_id) {
        g.store_app_id = Some(app_id.clone());
    }
    let json = wc.download_string(&format!(
        "https://store.steampowered.com/api/appdetails?appids={app_id}&l=english&cc=US"
    ))?;
    let Some(d) = parse_details(&json, &app_id)? else { return Ok(()) };
    apply_details(g, &d);

    // up to four screenshots
    let shots = d.get("screenshots").map(iter_values).unwrap_or(None);
    if let Some(shots) = shots {
        if !g.screenshots.iter().any(|s| exists(&Some(s.clone()))) {
            let mut list = Vec::new();
            let dir = store::art_dir().to_string_lossy().into_owned();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let mut i = 0;
            for s in shots {
                let Some(sd) = s.as_object() else { continue };
                let Some(url) = sd.get("path_full").and_then(Value::as_str).filter(|u| !u.is_empty()) else { continue };
                let Ok(data) = wc.download_data(url) else { continue };
                if data.len() < 4096 {
                    continue;
                }
                let dest =
                    combine(&dir, &format!("{}_shot{}_{}.jpg", safe(g.id.as_deref()), i, net::ticks_now()));
                if std::fs::write(&dest, &data).is_err() {
                    continue;
                }
                list.push(dest);
                i += 1;
                if i >= 4 {
                    break;
                }
            }
            g.screenshots = list;
        }
    }
    Ok(())
}

/// The "data" object of a successful appdetails answer; Ok(None) when the store has nothing for the id.
fn parse_details(json: &str, app_id: &str) -> Result<Option<Map<String, Value>>, String> {
    let root: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let root = match root {
        Value::Null => return Ok(None),
        Value::Object(o) => o,
        _ => return Err("appdetails: not a JSON object".into()),
    };
    let Some(Value::Object(entry)) = root.get(app_id) else { return Ok(None) };
    if entry.get("success") != Some(&Value::Bool(true)) {
        return Ok(None);
    }
    match entry.get("data") {
        Some(Value::Object(d)) => Ok(Some(d.clone())),
        _ => Ok(None),
    }
}

/// The values a .NET `foreach` over the deserialized object would visit: list items, a string's characters
/// (never objects), a dictionary's pairs (never objects either). None for null / numbers / bools.
fn iter_values(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::Array(a) => Some(a.clone()),
        Value::String(_) | Value::Object(_) => Some(Vec::new()),
        _ => None,
    }
}

fn as_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

/// GameInfo.Strings: list items as text, trimmed (a JSON object gives "[key, value]" like .NET's KeyValuePair).
fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter(|x| !x.is_null()).map(|x| net::conv(x).trim().to_string()).collect(),
        Some(Value::Object(o)) => o.iter().map(|(k, x)| format!("[{}, {}]", k, net::conv(x)).trim().to_string()).collect(),
        _ => Vec::new(),
    }
}

/// GameInfo.Descriptions: the non-empty "description" of every object in a list, trimmed.
fn descriptions(v: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(a)) = v else { return Vec::new() };
    a.iter()
        .filter_map(|x| x.as_object()?.get("description")?.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.trim().to_string())
        .collect()
}

fn apply_details(g: &mut GameEntry, d: &Map<String, Value>) {
    g.description = clean_text(as_str(d.get("short_description")).as_deref());
    g.developers = Some(strings(d.get("developers")).into_iter().take(2).collect::<Vec<_>>().join(", "));
    g.publishers = Some(strings(d.get("publishers")).into_iter().take(2).collect::<Vec<_>>().join(", "));
    if let Some(Value::Object(rd)) = d.get("release_date") {
        g.release_date = as_str(rd.get("date"));
    }
    let mut genres: Vec<String> = Vec::new();
    for x in descriptions(d.get("genres")) {
        if !genres.contains(&x) {
            genres.push(x);
        }
    }
    genres.truncate(4);
    g.genres = genres;
    let mut feats: Vec<String> = Vec::new();
    for c in descriptions(d.get("categories")) {
        if let Some(nice) = feature_name(&c) {
            if !feats.iter().any(|f| f == nice) {
                feats.push(nice.to_string());
            }
        }
    }
    feats.truncate(6);
    g.features = feats;
    if let Some(Value::Object(mc)) = d.get("metacritic") {
        if let Some(sc) = mc.get("score").filter(|v| !v.is_null()) {
            if let Ok(n) = parse_int(&net::conv(sc)) {
                g.metacritic = n;
            }
        }
    }
    g.controller_support = as_str(d.get("controller_support"));
}

/// int.TryParse (whitespace around and a leading sign allowed).
fn parse_int(s: &str) -> Result<i32, std::num::ParseIntError> {
    s.trim().parse::<i32>()
}

/// Store HTML to plain text: tags become spaces, entities are decoded, runs of white space become one.
fn clean_text(html: Option<&str>) -> Option<String> {
    let html = html.filter(|h| !h.is_empty())?;
    static TAG: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    let s = TAG.get_or_init(|| Regex::new("<[^>]+>").unwrap()).replace_all(html, " ");
    let s = crate::html::decode(&s);
    Some(WS.get_or_init(|| Regex::new(r"\s+").unwrap()).replace_all(&s, " ").trim().to_string())
}

/// Total size in bytes of a folder and everything in it, skipping what can't be read and not following
/// links/junctions. Slow for big games: call it from a worker thread.
pub fn folder_size(dir: &str) -> i64 {
    use std::os::windows::fs::MetadataExt;
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    let mut total: i64 = 0;
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut subs = Vec::new();
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let attrs = m.file_attributes();
            if attrs & DIRECTORY == 0 {
                total += m.len() as i64;
            } else if attrs & REPARSE_POINT == 0 {
                subs.push(e.path());
            }
        }
        stack.extend(subs);
    }
    total
}

/// The version of the game's exe (ProductVersion, else FileVersion, from its version resource), tidied:
/// "1, 2, 3" -> "1.2.3", at most 22 characters. None when the target isn't an existing .exe or the version
/// says nothing (empty, 1.0.0.0, 0.0.0.0, 1.0).
pub fn version(g: &GameEntry) -> Option<String> {
    let t = gs_core::s(&g.launch_target);
    let is_exe = t.len() >= 4 && t.get(t.len() - 4..).is_some_and(|x| x.eq_ignore_ascii_case(".exe"));
    if !is_exe || !net::file_exists(t) {
        return None;
    }
    let vi = file_version_info(t)?;
    let v = vi.product_version.or(vi.file_version).unwrap_or_default();
    tidy_version(v.trim())
}

fn tidy_version(v: &str) -> Option<String> {
    static SEP: OnceLock<Regex> = OnceLock::new();
    let v = SEP.get_or_init(|| Regex::new("[, ]+").unwrap()).replace_all(v, ".");
    let v = v.trim_matches('.');
    if v.is_empty() || v == "1.0.0.0" || v == "0.0.0.0" || v == "1.0" {
        return None;
    }
    let units: Vec<u16> = v.encode_utf16().collect();
    if units.len() > 22 {
        return Some(String::from_utf16_lossy(&units[..22]));
    }
    Some(v.to_string())
}

/// When the game's folder was created (local time), None if it doesn't exist.
pub fn installed_on(g: &GameEntry) -> Option<DateTime<Local>> {
    let d = gs_core::s(&g.install_dir);
    if !net::dir_exists(d) {
        return None;
    }
    let t = std::fs::metadata(d).ok()?.created().ok()?;
    Some(DateTime::<Local>::from(t))
}

/// The strings of an exe's version resource, chosen the way .NET's FileVersionInfo chooses them (the
/// file's first translation, else US English with Unicode / Western / neutral code page). All None when the
/// file has no version resource; "" for a value the resource doesn't have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileVersionInfo {
    pub product_name: Option<String>,
    pub product_version: Option<String>,
    pub file_version: Option<String>,
    pub file_description: Option<String>,
    pub company_name: Option<String>,
}

/// FileVersionInfo.GetVersionInfo; None when the file doesn't exist. (Also what the "add a game" dialog
/// needs for a friendly name: version 2 used ProductName there.)
pub fn file_version_info(path: &str) -> Option<FileVersionInfo> {
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

    if !net::file_exists(path) {
        return None;
    }
    let w = net::wide(path);
    let mut handle = 0u32;
    // SAFETY: `w` is NUL-terminated; `handle` is a valid out pointer.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), Some(&mut handle)) };
    if size == 0 {
        return Some(FileVersionInfo::default());
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: `buf` has the `size` bytes the call may write.
    if unsafe { GetFileVersionInfoW(PCWSTR(w.as_ptr()), Some(0), size, buf.as_mut_ptr() as *mut c_void) }.is_err() {
        return Some(FileVersionInfo::default());
    }

    // VerQueryValue -> the bytes it points at, checked to lie inside `buf`
    let query = |sub: &str| -> Option<&[u8]> {
        let ws = net::wide(sub);
        let mut p: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: `buf` holds the block GetFileVersionInfoW filled; out pointers are valid.
        let ok = unsafe { VerQueryValueW(buf.as_ptr() as *const c_void, PCWSTR(ws.as_ptr()), &mut p, &mut len) };
        if !ok.as_bool() || p.is_null() {
            return None;
        }
        let start = (p as usize).checked_sub(buf.as_ptr() as usize)?;
        if start > buf.len() {
            return None;
        }
        Some(&buf[start..])
    };
    let string = |sub: &str| -> String {
        match query(sub) {
            Some(b) => {
                let units: Vec<u16> =
                    b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&c| c != 0).collect();
                String::from_utf16_lossy(&units)
            }
            None => String::new(),
        }
    };

    // GetVarEntry: (language << 16) + code page of the first translation, read as signed 16-bit values
    let langid: i32 = match query("\\VarFileInfo\\Translation") {
        Some(b) if b.len() >= 4 => {
            let lang = i16::from_le_bytes([b[0], b[1]]) as i32;
            let cp = i16::from_le_bytes([b[2], b[3]]) as i32;
            (lang << 16).wrapping_add(cp)
        }
        _ => 0x040904E4,
    };
    let read = |cp: i32| -> FileVersionInfo {
        let t = |name: &str| Some(string(&format!("\\StringFileInfo\\{cp:08X}\\{name}")));
        FileVersionInfo {
            product_name: t("ProductName"),
            product_version: t("ProductVersion"),
            file_version: t("FileVersion"),
            file_description: t("FileDescription"),
            company_name: t("CompanyName"),
        }
    };
    let mut vi = read(langid);
    if vi.file_version.as_deref() == Some("") {
        for id in [0x040904B0, 0x040904E4, 0x04090000] {
            if id != langid {
                vi = read(id);
                if vi.file_version.as_deref() != Some("") {
                    break;
                }
            }
        }
    }
    Some(vi)
}

#[cfg(test)]
mod t {
    use super::*;

    const DETAILS: &str = r#"{"1145350":{"success":true,"data":{
        "type":"game","name":"Hades II","steam_appid":1145350,
        "short_description":"Battle beyond the Underworld &amp; <b>defy</b>\r\n the Titan of Time&#39;s   wrath &mdash; now.",
        "developers":[" Supergiant Games ","Second","Third"],
        "publishers":["Supergiant Games"],
        "release_date":{"coming_soon":false,"date":"25 Sep, 2025"},
        "genres":[{"id":"1","description":"Action"},{"id":"25","description":"Adventure"},{"id":"1","description":"Action"},
                  {"id":"23","description":"Indie"},{"id":"3","description":"RPG"},{"id":"9","description":"Strategy"}],
        "categories":[{"id":2,"description":"single-player"},{"id":22,"description":"Steam Achievements"},
                      {"id":28,"description":"Full controller support"},{"id":23,"description":"Steam Cloud"},
                      {"id":61,"description":"HDR available"},{"id":44,"description":"Remote Play Together"}],
        "metacritic":{"score":95,"url":"x"},
        "controller_support":"full",
        "screenshots":[{"id":0,"path_full":"https://x/1.jpg"}]}}}"#;

    #[test]
    fn details() {
        let d = parse_details(DETAILS, "1145350").unwrap().unwrap();
        let mut g = GameEntry { controller_support: Some("old".into()), ..Default::default() };
        apply_details(&mut g, &d);
        assert_eq!(
            g.description.as_deref(),
            Some("Battle beyond the Underworld & defy the Titan of Time's wrath \u{2014} now.")
        );
        assert_eq!(g.developers.as_deref(), Some("Supergiant Games, Second"));
        assert_eq!(g.publishers.as_deref(), Some("Supergiant Games"));
        assert_eq!(g.release_date.as_deref(), Some("25 Sep, 2025"));
        assert_eq!(g.genres, vec!["Action", "Adventure", "Indie", "RPG"]);
        assert_eq!(g.features, vec!["Single-player", "Achievements", "Cloud saves", "HDR"]);
        assert_eq!(g.metacritic, 95);
        assert_eq!(g.controller_support.as_deref(), Some("full"));

        // missing values: description/controller support become null, developers "" ...
        let d = parse_details(r#"{"5":{"success":true,"data":{"metacritic":{"score":"n/a"}}}}"#, "5").unwrap().unwrap();
        let mut g = GameEntry { release_date: Some("kept".into()), metacritic: 7, ..Default::default() };
        apply_details(&mut g, &d);
        assert!(g.description.is_none() && g.controller_support.is_none());
        assert_eq!(g.developers.as_deref(), Some(""));
        assert_eq!(g.release_date.as_deref(), Some("kept"));
        assert_eq!(g.metacritic, 7);

        assert!(parse_details(r#"{"5":{"success":false}}"#, "5").unwrap().is_none());
        assert!(parse_details(r#"{"6":{"success":true,"data":{}}}"#, "5").unwrap().is_none());
        assert!(parse_details("null", "5").unwrap().is_none());
        assert!(parse_details("[]", "5").is_err());
        assert!(parse_details("<html>", "5").is_err());
    }

    #[test]
    fn text_and_versions() {
        assert_eq!(clean_text(None), None);
        assert_eq!(clean_text(Some("")), None);
        assert_eq!(clean_text(Some("  <br/> ")).as_deref(), Some(""));
        assert_eq!(tidy_version("1, 2, 3, 4").as_deref(), Some("1.2.3.4"));
        assert_eq!(tidy_version("1.0.0.0"), None);
        assert_eq!(tidy_version("1, 0"), None);
        assert_eq!(tidy_version(".2.5."), Some("2.5".into()));
        assert_eq!(tidy_version("12345678901234567890123456").as_deref(), Some("1234567890123456789012"));
    }

    #[test]
    fn local_facts() {
        let dir = std::env::temp_dir().join(format!("gs_scan_size_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a").join("b")).unwrap();
        std::fs::write(dir.join("x.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("a").join("b").join("y.bin"), vec![0u8; 234]).unwrap();
        let d = dir.to_string_lossy().into_owned();
        assert_eq!(folder_size(&d), 1234);
        assert_eq!(folder_size("Q:\\no\\such\\dir"), 0);
        let g = GameEntry { install_dir: Some(d.clone()), ..Default::default() };
        assert!(installed_on(&g).is_some());
        assert!(installed_on(&GameEntry::default()).is_none());
        let _ = std::fs::remove_dir_all(&dir);

        // notepad.exe carries a version resource
        let np = format!("{}\\System32\\notepad.exe", std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()));
        if net::file_exists(&np) {
            let vi = file_version_info(&np).unwrap();
            assert!(!vi.file_version.unwrap_or_default().is_empty());
            let g = GameEntry { launch_target: Some(np.to_uppercase()), ..Default::default() };
            let v = version(&g).unwrap();
            assert!(v.chars().next().unwrap().is_ascii_digit(), "{v}");
        }
        assert!(file_version_info("Q:\\nothing.exe").is_none());
        assert!(version(&GameEntry { launch_target: Some("steam://rungameid/1".into()), ..Default::default() }).is_none());
    }
}
