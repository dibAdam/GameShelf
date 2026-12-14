//! Shared data for every part of GameShelf 3: the library file, the error log and small helpers.
//!
//! library.json is the same file versions 1 and 2 use (written by .NET's JavaScriptSerializer), so all three
//! versions can be switched between without losing anything:
//! * property names are PascalCase,
//! * dates are written the .NET way: "\/Date(milliseconds since 1970, UTC)\/",
//! * the file starts with a UTF-8 byte-order mark,
//! * fields this version doesn't know about are kept and written back unchanged.

use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub mod dates;
pub mod exes;

// ---------------------------------------------------------------------------------------------- models

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GameEntry {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Steam, Epic, Riot, PC, Manual
    #[serde(default)]
    pub source: Option<String>,
    /// exe path or URI
    #[serde(default)]
    pub launch_target: Option<String>,
    #[serde(default)]
    pub launch_args: Option<String>,
    #[serde(default)]
    pub install_dir: Option<String>,
    #[serde(default)]
    pub steam_app_id: Option<String>,
    /// "Xbox" or "PS4"
    #[serde(default)]
    pub controller_mode: Option<String>,
    #[serde(default)]
    pub cover_path: Option<String>,
    #[serde(default)]
    pub hero_path: Option<String>,
    #[serde(default)]
    pub logo_path: Option<String>,
    #[serde(default)]
    pub header_path: Option<String>,
    #[serde(default)]
    pub custom_cover: bool,
    #[serde(default)]
    pub custom_hero: bool,
    #[serde(default)]
    pub custom_exe: bool,
    #[serde(default)]
    pub custom_name: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub artwork_tried: bool,
    #[serde(default, with = "dates::opt")]
    pub last_played: Option<DateTime<Utc>>,
    #[serde(default)]
    pub play_minutes: i64,
    #[serde(default = "dates::min_value", with = "dates::req")]
    pub added: DateTime<Utc>,

    // Store info (from the Steam store page when the game is found there)
    #[serde(default)]
    pub store_app_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub developers: Option<String>,
    #[serde(default)]
    pub publishers: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub genres: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub features: Vec<String>,
    #[serde(default)]
    pub metacritic: i32,
    #[serde(default)]
    pub controller_support: Option<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub info_tried: bool,

    // Local info
    #[serde(default)]
    pub size_bytes: i64,
    #[serde(default, with = "dates::opt")]
    pub size_checked: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "null_vec")]
    pub sessions: Vec<PlaySession>,
    #[serde(default)]
    pub trailer_url: Option<String>,
    #[serde(default)]
    pub trailer_tried: bool,
    /// "2#rrggbb" picked from the cover, for the controller light bar
    #[serde(default)]
    pub accent_color: Option<String>,

    /// Anything a newer or older version wrote that this one doesn't know: kept as it was.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for GameEntry {
    fn default() -> Self {
        GameEntry {
            id: None,
            name: None,
            source: None,
            launch_target: None,
            launch_args: None,
            install_dir: None,
            steam_app_id: None,
            controller_mode: None,
            cover_path: None,
            hero_path: None,
            logo_path: None,
            header_path: None,
            custom_cover: false,
            custom_hero: false,
            custom_exe: false,
            custom_name: false,
            hidden: false,
            artwork_tried: false,
            last_played: None,
            play_minutes: 0,
            added: dates::min_value(),
            store_app_id: None,
            description: None,
            developers: None,
            publishers: None,
            release_date: None,
            genres: Vec::new(),
            features: Vec::new(),
            metacritic: 0,
            controller_support: None,
            screenshots: Vec::new(),
            info_tried: false,
            size_bytes: 0,
            size_checked: None,
            sessions: Vec::new(),
            trailer_url: None,
            trailer_tried: false,
            accent_color: None,
            extra: Map::new(),
        }
    }
}

impl GameEntry {
    pub fn is_ps4(&self) -> bool {
        self.controller_mode.as_deref() == Some("PS4")
    }
    /// Id, or "" (every stored game has one: Store::load drops the ones without).
    pub fn id(&self) -> &str {
        s(&self.id)
    }
    pub fn name(&self) -> &str {
        s(&self.name)
    }
}

/// The text of an optional string, "" for null (C#'s `x ?? ""`).
pub fn s(o: &Option<String>) -> &str {
    o.as_deref().unwrap_or("")
}

/// C#'s string.IsNullOrEmpty.
pub fn empty(o: &Option<String>) -> bool {
    o.as_deref().is_none_or(|x| x.is_empty())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlaySession {
    /// UTC
    #[serde(default = "dates::min_value", with = "dates::req")]
    pub start: DateTime<Utc>,
    #[serde(default)]
    pub minutes: i32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LibraryData {
    #[serde(default, deserialize_with = "null_vec")]
    pub games: Vec<GameEntry>,
    #[serde(default, deserialize_with = "null_vec")]
    pub scan_folders: Vec<String>,
    #[serde(default = "yes")]
    pub fetch_artwork: bool,
    #[serde(default)]
    pub folders_initialized: bool,
    /// the "How GameShelf works" guide was shown (it opens by itself until then)
    #[serde(default)]
    pub guide_seen: bool,

    // Settings
    /// "Off", "Open" (open GameShelf), "Hidden" (background only)
    #[serde(default = "startup_off")]
    pub startup_mode: Option<String>,
    /// keep the small helper running so shortcuts work
    #[serde(default)]
    pub run_in_background: bool,
    /// XInput button mask, 0 = not set
    #[serde(default)]
    pub pad_shortcut: i32,
    /// virtual-key code, 0 = not set
    #[serde(default)]
    pub key_shortcut: i32,
    /// 1 Alt, 2 Ctrl, 4 Shift, 8 Win
    #[serde(default)]
    pub key_mods: i32,
    /// the shortcuts also work while a game is running (off: they pause so game button combos work)
    #[serde(default)]
    pub shortcuts_in_games: bool,
    #[serde(default)]
    pub sounds_off: bool,
    #[serde(default)]
    pub music_off: bool,
    /// 20, 40, 60, 80 or 100 (%)
    #[serde(default = "sixty")]
    pub sound_volume: i32,

    // Version 2
    /// games run on the dedicated graphics card
    #[serde(default = "yes")]
    pub gpu_boost: bool,
    /// "Best performance" power mode while a game runs (plugged in)
    #[serde(default = "yes")]
    pub power_boost: bool,
    /// controller light bar takes the selected game's colour
    #[serde(default = "yes")]
    pub lightbar_match: bool,
    /// small controller rumble on select
    #[serde(default = "yes")]
    pub rumble: bool,
    /// trailers play behind the home screen
    #[serde(default = "yes")]
    pub trailers: bool,
    #[serde(default)]
    pub trailer_sound: bool,
    /// new games show up by themselves
    #[serde(default = "yes")]
    pub auto_detect: bool,
    /// saves are zipped before an uninstall deletes them
    #[serde(default = "yes")]
    pub backup_saves: bool,
    /// home screen filter: All, Recent, Most, Biggest, Unplayed, genre:<name>
    #[serde(default = "filter_all")]
    pub filter: Option<String>,

    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn yes() -> bool {
    true
}
fn sixty() -> i32 {
    60
}
fn startup_off() -> Option<String> {
    Some("Off".into())
}
fn filter_all() -> Option<String> {
    Some("All".into())
}

/// A JSON null where a list is expected reads as an empty list (C# replaced nulls the same way after loading).
fn null_vec<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

impl Default for LibraryData {
    fn default() -> Self {
        // the same defaults as the C# constructor
        LibraryData {
            games: Vec::new(),
            scan_folders: Vec::new(),
            fetch_artwork: true,
            folders_initialized: false,
            guide_seen: false,
            startup_mode: Some("Off".into()),
            run_in_background: false,
            pad_shortcut: 0,
            key_shortcut: 0,
            key_mods: 0,
            shortcuts_in_games: false,
            sounds_off: false,
            music_off: false,
            sound_volume: 60,
            gpu_boost: true,
            power_boost: true,
            lightbar_match: true,
            rumble: true,
            trailers: true,
            trailer_sound: false,
            auto_detect: true,
            backup_saves: true,
            filter: Some("All".into()),
            extra: Map::new(),
        }
    }
}

impl LibraryData {
    pub fn startup_mode(&self) -> &str {
        s(&self.startup_mode)
    }
    pub fn filter(&self) -> &str {
        match self.filter.as_deref() {
            Some(f) if !f.is_empty() => f,
            _ => "All",
        }
    }
    pub fn game(&self, id: &str) -> Option<&GameEntry> {
        self.games.iter().find(|g| g.id() == id)
    }
    pub fn game_mut(&mut self, id: &str) -> Option<&mut GameEntry> {
        self.games.iter_mut().find(|g| g.id() == id)
    }
}

// ---------------------------------------------------------------------------------------------- store

pub mod store {
    use super::*;

    /// %LOCALAPPDATA%\GameShelf
    pub fn dir() -> PathBuf {
        static D: OnceLock<PathBuf> = OnceLock::new();
        D.get_or_init(|| local_app_data().join("GameShelf")).clone()
    }

    /// %LOCALAPPDATA%\GameShelf\art
    pub fn art_dir() -> PathBuf {
        dir().join("art")
    }

    pub fn file_path() -> PathBuf {
        dir().join("library.json")
    }

    pub fn load() -> LibraryData {
        load_from(&file_path())
    }

    pub fn load_from(path: &Path) -> LibraryData {
        if path.exists() {
            match fs::read(path) {
                Ok(bytes) => match parse(&bytes) {
                    Ok(mut d) => {
                        normalize(&mut d);
                        return d;
                    }
                    Err(e) => {
                        crate::log::error(&format!("Store.Load: {e}"));
                        let mut broken = path.as_os_str().to_owned();
                        broken.push(".broken");
                        let _ = fs::copy(path, PathBuf::from(broken));
                    }
                },
                Err(e) => crate::log::error(&format!("Store.Load: {e}")),
            }
        }
        LibraryData::default()
    }

    pub fn parse(bytes: &[u8]) -> Result<LibraryData, serde_json::Error> {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
        serde_json::from_slice::<LibraryData>(bytes)
    }

    /// What C# did right after loading: drop games without an id, controller mode is PS4 or Xbox,
    /// startup mode is Open, Hidden or Off.
    pub fn normalize(d: &mut LibraryData) {
        d.games.retain(|g| !empty(&g.id));
        for g in &mut d.games {
            if g.controller_mode.as_deref() != Some("PS4") {
                g.controller_mode = Some("Xbox".into());
            }
        }
        let m = d.startup_mode.as_deref();
        if m != Some("Open") && m != Some("Hidden") {
            d.startup_mode = Some("Off".into());
        }
    }

    pub fn save(d: &LibraryData) {
        if let Err(e) = save_to(d, &file_path()) {
            crate::log::error(&format!("Store.Save: {e}"));
        }
    }

    pub fn save_to(d: &LibraryData, path: &Path) -> std::io::Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let text = to_json(d)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&[0xEF, 0xBB, 0xBF])?; // File.WriteAllText(..., Encoding.UTF8) wrote a BOM
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        // replaces the old file in one step
        if fs::rename(&tmp, path).is_err() {
            fs::copy(&tmp, path)?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    /// The library as .NET would write it (compact, dates as "\/Date(ms)\/").
    pub fn to_json(d: &LibraryData) -> std::io::Result<String> {
        let text = serde_json::to_string(d).map_err(std::io::Error::other)?;
        Ok(dates::escape_for_dotnet(&text))
    }
}

/// %LOCALAPPDATA% (falls back to %USERPROFILE%\AppData\Local).
pub fn local_app_data() -> PathBuf {
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\"));
    home.join("AppData").join("Local")
}

// ---------------------------------------------------------------------------------------------- log

pub mod log {
    use super::*;

    /// Appends to %LOCALAPPDATA%\GameShelf\error.log in the same layout as C#:
    /// "yyyy-MM-dd HH:mm:ss  <message>" followed by a blank line.
    pub fn error(message: &str) {
        let dir = store::dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(dir.join("error.log")) {
            let _ = write!(f, "{}  {}\r\n\r\n", Local::now().format("%Y-%m-%d %H:%M:%S"), message);
        }
    }

    /// Logs an error with where it happened, e.g. `log::err("Scanner.ScanSteam", &e)`.
    pub fn err(place: &str, e: &dyn std::fmt::Display) {
        error(&format!("{place}: {e}"));
    }
}

// ---------------------------------------------------------------------------------------------- util

pub mod util {
    use super::*;
    use regex::Regex;

    /// File.Exists for an optional path (false for null, empty or a folder).
    pub fn exists(p: &Option<String>) -> bool {
        match p.as_deref() {
            Some(x) if !x.is_empty() => Path::new(x).is_file(),
            _ => false,
        }
    }

    pub fn file_exists(p: &str) -> bool {
        !p.is_empty() && Path::new(p).is_file()
    }

    /// Runs of anything but A-Z, a-z, 0-9 become "_" (null becomes "x").
    pub fn safe(s: Option<&str>) -> String {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new("[^A-Za-z0-9]+").unwrap());
        re.replace_all(s.unwrap_or("x"), "_").into_owned()
    }

    /// FNV-1a over the UTF-16 code units, exactly like C#'s `foreach (var ch in s)`.
    pub fn hash(s: Option<&str>) -> u32 {
        let mut h: u32 = 2166136261;
        for ch in s.unwrap_or("").encode_utf16() {
            h ^= ch as u32;
            h = h.wrapping_mul(16777619);
        }
        h
    }
}

/// The time as .NET's DateTime.UtcNow.
pub fn utc_now() -> DateTime<Utc> {
    Utc::now()
}

/// The full path of the running GameShelf.exe (Program.ExePath).
pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Adds a finished play session (Program.RecordSession): play time, last played, and the session itself
/// when it lasted at least a minute (the newest 1000 are kept).
pub fn record_session(g: &mut GameEntry, began_local: DateTime<Local>) {
    let mins = ((Local::now() - began_local).num_milliseconds() as f64 / 60000.0).round_ties_even() as i64;
    g.play_minutes += mins;
    g.last_played = Some(Utc::now());
    if mins < 1 {
        return;
    }
    g.sessions.push(PlaySession { start: began_local.with_timezone(&Utc), minutes: mins as i32, extra: Map::new() });
    if g.sessions.len() > 1000 {
        let n = g.sessions.len() - 1000;
        g.sessions.drain(0..n);
    }
}

/// Text helpers shared by the screens (GameInfo.Size / GameInfo.Duration in version 2).
pub mod fmt {
    /// "—" for nothing, "123 GB", "12.3 GB" or "456 MB".
    pub fn size(bytes: i64) -> String {
        if bytes <= 0 {
            return "\u{2014}".into();
        }
        let gb = bytes as f64 / 1073741824.0;
        if gb >= 100.0 {
            return format!("{} GB", net_round(gb, 0));
        }
        if gb >= 1.0 {
            return format!("{} GB", net_round(gb, 1));
        }
        format!("{} MB", net_round(bytes as f64 / 1048576.0, 0))
    }

    /// "0m", "45m", "3h", "3h 20m".
    pub fn duration(minutes: i64) -> String {
        if minutes <= 0 {
            return "0m".into();
        }
        if minutes < 60 {
            return format!("{minutes}m");
        }
        let (h, m) = (minutes / 60, minutes % 60);
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    }

    /// .NET's ToString("0") / ToString("0.0"): rounds half away from zero.
    pub fn net_round(v: f64, decimals: usize) -> String {
        let p = 10f64.powi(decimals as i32);
        let r = (v * p).round() / p; // f64::round is half away from zero, like .NET formatting
        format!("{r:.decimals$}")
    }
}

/// Local time for a stored UTC date.
pub fn to_local(d: DateTime<Utc>) -> DateTime<Local> {
    Local.from_utc_datetime(&d.naive_utc())
}


#[cfg(test)]
mod tests;
