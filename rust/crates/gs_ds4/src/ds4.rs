//! Talks to DS4Windows (Ds4 in version 2): keeps it running and switches between Xbox mode (Default profile)
//! and PS4 mode (PS4Mode profile, which outputs a virtual wired DualShock 4).

use chrono::NaiveDateTime;
use regex::Regex;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use crate::win32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ds4Status {
    pub installed: bool,
    pub running: bool,
    pub connected: bool,
    pub wireless: bool,
    /// The profile DS4Windows last said it's using ("Default", "PS4Mode", ...), None when not known.
    pub profile: Option<String>,
}

/// What `read_health` found in DS4Windows' log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ds4Health {
    /// DS4Windows stopped itself within 15 s of an error (not the user pressing Stop).
    pub stopped_after_error: bool,
    /// When a virtual controller last plugged in fine (local time), None = never (DateTime.MinValue in v2).
    pub last_good_plug: Option<NaiveDateTime>,
}

/// DS4Windows.exe: %LOCALAPPDATA%\Programs\DS4Windows, %USERPROFILE%\Downloads\win-x64, a running DS4Windows,
/// then other usual places (Program Files, Downloads, the desktop). None when it can't be found.
pub fn exe() -> Option<String> {
    let local = gs_core::local_app_data().join(r"Programs\DS4Windows\DS4Windows.exe");
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let first = [local, home.join(r"Downloads\win-x64\DS4Windows.exe")];
    if let Some(p) = first.iter().find(|p| p.is_file()) {
        return Some(p.to_string_lossy().into_owned());
    }
    if let Some(p) = win32::process_ids_by_name("DS4Windows").into_iter().find_map(win32::process_path) {
        return Some(p);
    }
    let mut more = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(var) {
            more.push(PathBuf::from(pf).join(r"DS4Windows\DS4Windows.exe"));
        }
    }
    for d in [r"Downloads\DS4Windows", r"Downloads\DS4Windows\win-x64", r"Desktop\DS4Windows", r"DS4Windows"] {
        more.push(home.join(d).join("DS4Windows.exe"));
    }
    more.into_iter().find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

/// Where DS4Windows keeps its settings, profiles and logs: next to the program when Profiles.xml is there
/// (portable, how GameShelf's own setup installs it), else %APPDATA%\DS4Windows (its installer's default).
pub fn config_dir() -> Option<String> {
    let d = dir()?;
    if Path::new(&d).join("Profiles.xml").is_file() {
        return Some(d);
    }
    match std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("DS4Windows")) {
        Some(a) if a.join("Profiles.xml").is_file() => Some(a.to_string_lossy().into_owned()),
        _ => Some(d),
    }
}

pub fn installed() -> bool {
    exe().is_some()
}

/// The folder DS4Windows.exe is in (None when it isn't installed).
pub fn dir() -> Option<String> {
    let e = exe()?;
    Path::new(&e).parent().map(|p| p.to_string_lossy().into_owned())
}

/// A DS4Windows process is running.
pub fn running() -> bool {
    !win32::process_ids_by_name("DS4Windows").is_empty()
}

/// Creates Profiles\PS4Mode.xml (a copy of Default.xml that outputs a DualShock 4) when it's missing.
pub fn ensure_profile() {
    let Some(dir) = config_dir() else { return };
    let prof = Path::new(&dir).join(r"Profiles\PS4Mode.xml");
    if prof.is_file() {
        return;
    }
    let src = Path::new(&dir).join(r"Profiles\Default.xml");
    if !src.is_file() {
        return;
    }
    // (an IO error here was thrown to the caller in version 2, which ran it inside a try)
    let Ok(text) = read_text(&src) else { return };
    let text = profile_text(&text);
    if let Err(e) = fs::write(&prof, text.as_bytes()) {
        gs_core::log::err("Ds4.EnsureProfile", &e);
    }
}

/// Default.xml's text with the output device switched to a DualShock 4.
pub fn profile_text(default_xml: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new("<OutputContDevice>[^<]*</OutputContDevice>").unwrap());
    re.replace_all(default_xml, "<OutputContDevice>DS4</OutputContDevice>").into_owned()
}

/// File.ReadAllText: UTF-8 (byte-order mark dropped).
fn read_text(p: &Path) -> std::io::Result<String> {
    let b = fs::read(p)?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b);
    Ok(String::from_utf8_lossy(b).into_owned())
}

/// Starts DS4Windows if it isn't running and gives it time to find the controller (up to 15 s).
/// True when it's running.
pub fn ensure_running() -> bool {
    let (Some(exe), Some(dir)) = (exe(), dir()) else { return false };
    if running() {
        return true;
    }
    if win32::shell_execute(&exe, "", &dir).is_err() {
        return false;
    }
    for _ in 0..40 {
        if running() {
            break;
        }
        sleep(Duration::from_millis(250));
    }
    sleep(Duration::from_millis(5000)); // give it time to find the controller
    running()
}

/// Switches to PS4 mode (PS4Mode profile) or Xbox mode (Default profile). Blocks for a few seconds.
pub fn set_mode(ps4: bool) {
    if !installed() || !ensure_running() {
        return;
    }
    let arg = format!("-command LoadTempProfile.1.{}", if ps4 { "PS4Mode" } else { "Default" });
    if let Err(e) = run_command(&arg) {
        gs_core::log::err("Ds4.SetMode", &e);
    }
    sleep(Duration::from_millis(1200)); // let Windows register the new virtual controller
}

/// Starts DS4Windows' controller service again (same as pressing Start in its window).
pub fn start_service() {
    if !installed() || !running() {
        return;
    }
    if let Err(e) = run_command("-command Start") {
        gs_core::log::err("Ds4.StartService", &e);
    }
}

/// `DS4Windows.exe <args>` with no window, waiting up to 8 s for it to finish.
fn run_command(args: &str) -> std::io::Result<()> {
    let (Some(exe), Some(dir)) = (exe(), dir()) else { return Ok(()) };
    let mut child = Command::new(&exe).raw_arg(args).current_dir(&dir).creation_flags(win32::CREATE_NO_WINDOW).spawn()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(8000) {
        if let Ok(Some(_)) = child.try_wait() {
            return Ok(());
        }
        sleep(Duration::from_millis(25));
    }
    Ok(()) // left running, like WaitForExit(8000)
}

fn log_path() -> Option<PathBuf> {
    config_dir().map(|d| Path::new(&d).join(r"Logs\ds4windows_log.txt"))
}

/// When DS4Windows' log was last written. None when DS4Windows isn't installed or the time can't be read
/// (a missing log reads as some fixed time, like File.GetLastWriteTime's 1601-01-01).
pub fn log_write_time() -> Option<SystemTime> {
    let p = log_path()?;
    match fs::metadata(&p) {
        Ok(m) => m.modified().ok(),
        Err(_) => Some(SystemTime::UNIX_EPOCH),
    }
}

/// The last `max` bytes of DS4Windows' log (opened so DS4Windows can keep writing and rotating it).
fn read_tail(p: &Path, max: u64) -> std::io::Result<String> {
    // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    let mut f = fs::OpenOptions::new().read(true).share_mode(0x7).open(p)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start))?;
    let mut b = Vec::new();
    f.read_to_end(&mut b)?;
    let b = if start == 0 { b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).map(|x| x.to_vec()).unwrap_or(b) } else { b };
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// Reads DS4Windows' log: did it stop itself right after an error (a failed virtual controller, not the
/// user pressing Stop), and when did a virtual controller last plug in fine.
pub fn read_health() -> Ds4Health {
    let mut h = Ds4Health::default();
    let Some(p) = log_path() else { return h };
    let Ok(text) = read_tail(&p, 32768) else { return h };
    parse_health(&text, &mut h);
    h
}

/// The log part of `read_health` (separate for testing).
pub fn parse_health(text: &str, h: &mut Ds4Health) {
    h.stopped_after_error = false;
    h.last_good_plug = None;
    let mut last_failure: Option<NaiveDateTime> = None;
    for line in text.split('\n') {
        if line.encode_utf16().count() < 19 {
            continue;
        }
        let Some(t) = parse_log_time(line) else { continue };
        if line.contains("|Starting...") {
            h.stopped_after_error = false;
        } else if line.contains("Plugin Failed") || line.contains("|ERROR|") {
            last_failure = Some(t);
        } else if line.contains("Stopped DS4Windows") {
            // (t - DateTime.MinValue) is always far more than 15 s
            h.stopped_after_error = last_failure.is_some_and(|f| ((t - f).num_milliseconds() as f64 / 1000.0) < 15.0);
        } else if line.contains("Associated input controller") {
            h.last_good_plug = Some(t);
        }
    }
}

/// DateTime.TryParse of a log line's first 19 characters ("2026-12-12 03:24:15").
fn parse_log_time(line: &str) -> Option<NaiveDateTime> {
    let end = line.char_indices().nth(19).map(|(i, _)| i).unwrap_or(line.len());
    let s = line[..end].trim();
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y/%m/%d %H:%M:%S", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Some(t);
        }
    }
    None
}

/// What DS4Windows is doing, from its log (installed, running, controller connected and how, profile).
pub fn read_status() -> Ds4Status {
    let mut s = Ds4Status { installed: installed(), ..Default::default() };
    if !s.installed {
        return s;
    }
    s.running = running();
    let Some(log) = log_path() else { return s };
    if !log.is_file() {
        return s;
    }
    let Ok(text) = read_tail(&log, 65536) else { return s };
    parse_status(&text, &mut s);
    s
}

/// The log part of `read_status` (separate for testing). `s.running` must already be set.
pub fn parse_status(text: &str, s: &mut Ds4Status) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new("using Profile \"([^\"]*)\"").unwrap());
    for line in text.split('\n') {
        if line.contains("Found Controller:") {
            s.connected = true;
            s.wireless = line.contains("(BT)");
        } else if line.contains("removed or lost connection")
            || line.contains("Stopped DS4Windows")
            || line.contains("|Starting...")
        {
            s.connected = false;
            if line.contains("Starting") {
                s.profile = None;
            }
        }
        if let Some(m) = re.captures(line) {
            s.profile = Some(m[1].to_string());
        }
    }
    if !s.running {
        s.connected = false;
    }
}
