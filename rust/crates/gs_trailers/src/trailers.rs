//! Short trailer previews from the Steam store (Trailers.cs). Steam streams trailers in small pieces (HLS); the
//! first ~40 seconds of the 720p version are downloaded once, joined into one file and kept for next time.
//!
//! The cache is the one version 2 uses: %LOCALAPPDATA%\GameShelf\trailers\<appid>.mp4 / .m4a / .none, and the
//! joined files are byte-for-byte what version 2 writes (init segment followed by the first 14 chunks).

use gs_core::{empty, GameEntry};
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// The cached files of one trailer. `audio` is None when the trailer has no separate audio (or it failed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrailerFiles {
    pub video: String,
    pub audio: Option<String>,
}

/// ~3 s each
pub const CHUNKS: usize = 14;
/// oldest previews are removed past this
pub const CACHE_LIMIT: u64 = 600 * 1024 * 1024;
/// a game without a trailer is asked again after this many days
const NONE_DAYS: u64 = 14;

static GATE: Mutex<()> = Mutex::new(());

/// %LOCALAPPDATA%\GameShelf\trailers
pub fn dir() -> PathBuf {
    gs_core::store::dir().join("trailers")
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    GATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// The trailer of a game, downloaded the first time (slow: call it from a worker thread). None when the game has
/// no Steam id, no trailer, or the download failed.
pub fn get(g: &GameEntry) -> Option<TrailerFiles> {
    let id = if !empty(&g.store_app_id) { g.store_app_id.as_deref() } else { g.steam_app_id.as_deref() };
    let id = id.unwrap_or("");
    static DIGITS: OnceLock<Regex> = OnceLock::new();
    let digits = DIGITS.get_or_init(|| Regex::new(r"^\d+$").expect("static regex"));
    if id.is_empty() || !digits.is_match(id) {
        return None;
    }
    get_in(&dir(), id)
}

/// `get` with the cache folder given (tests use a temp folder).
pub fn get_in(dir: &Path, id: &str) -> Option<TrailerFiles> {
    let video = dir.join(format!("{id}.mp4"));
    let audio = dir.join(format!("{id}.m4a"));
    let none = dir.join(format!("{id}.none"));
    let _g = lock();
    if video.is_file() {
        touch_access(&video);
        return Some(files(&video, &audio));
    }
    if none.is_file() {
        if let Ok(t) = fs::metadata(&none).and_then(|m| m.modified()) {
            let age = SystemTime::now().duration_since(t).unwrap_or(Duration::ZERO);
            if age < Duration::from_secs(NONE_DAYS * 24 * 3600) {
                return None;
            }
        }
    }
    match download(dir, id, &video, &audio, &none) {
        Ok(found) => {
            if !found {
                return None;
            }
            trim_in(dir, CACHE_LIMIT);
            Some(files(&video, &audio))
        }
        Err(e) => {
            gs_core::log::err("Trailers.Get", &e);
            let _ = fs::remove_file(&video);
            // version 2 left these behind (they were never trimmed)
            let _ = fs::remove_file(partial(&video));
            let _ = fs::remove_file(partial(&audio));
            None
        }
    }
}

fn files(video: &Path, audio: &Path) -> TrailerFiles {
    TrailerFiles {
        video: video.to_string_lossy().into_owned(),
        audio: if audio.is_file() { Some(audio.to_string_lossy().into_owned()) } else { None },
    }
}

/// File.SetLastAccessTimeUtc(path, now): opened for attributes only, so it works while the file is playing.
fn touch_access(p: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    if let Ok(f) = fs::OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).share_mode(7).open(p) {
        let _ = f.set_times(fs::FileTimes::new().set_accessed(SystemTime::now()));
    }
}

fn partial(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".partial");
    PathBuf::from(s)
}

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    // WebClient's defaults: 100 s per request. ureq only speaks TLS 1.2 and 1.3.
    A.get_or_init(|| ureq::AgentBuilder::new().user_agent("GameShelf").timeout(Duration::from_secs(100)).build())
}

fn get_string(url: &str) -> io::Result<String> {
    let r = agent().get(url).call().map_err(io::Error::other)?;
    let mut s = String::new();
    io::Read::read_to_string(&mut r.into_reader(), &mut s)?;
    Ok(s)
}

/// Ok(false): the game has no trailer (the .none marker was written).
fn download(dir: &Path, id: &str, video: &Path, audio: &Path, none: &Path) -> io::Result<bool> {
    fs::create_dir_all(dir)?;
    let json = get_string(&format!("https://store.steampowered.com/api/appdetails?appids={id}&filters=movies"))?;
    let master = match find_master(&json, id) {
        Some(m) => m,
        None => {
            fs::write(none, "")?;
            return Ok(false);
        }
    };
    let m = get_string(&master)?;
    let (v, a) = (pick_video(&m), pick_audio(&m));
    let v = match v {
        Some(v) => v,
        None => {
            fs::write(none, "")?;
            return Ok(false);
        }
    };
    join(&resolve(&master, &v), video)?;
    if let Some(a) = a {
        if let Err(e) = join(&resolve(&master, &a), audio) {
            gs_core::log::err("Trailers.Get", &e);
            let _ = fs::remove_file(partial(audio));
        }
    }
    Ok(true)
}

/// The trailer's streaming playlist from the store's appdetails answer (the highlighted trailer first).
pub fn find_master(json: &str, id: &str) -> Option<String> {
    let root: Value = serde_json::from_str(json).ok()?;
    let movies = root.get(id)?.as_object()?.get("data")?.as_object()?.get("movies")?;
    let list: Vec<&serde_json::Map<String, Value>> = match movies.as_array() {
        Some(a) => a.iter().filter_map(|x| x.as_object()).collect(),
        None => Vec::new(),
    };
    let pick = list.iter().find(|x| x.get("highlight") == Some(&Value::Bool(true))).or(list.first())?;
    pick.get("hls_h264")?.as_str().map(str::to_string)
}

/// The 720p video playlist (or the closest one below it).
pub fn pick_video(master: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"#EXT-X-STREAM-INF:.*RESOLUTION=(\d+)x(\d+)").expect("static regex"));
    let lines: Vec<&str> = master.split('\n').map(str::trim).collect();
    let (mut best, mut best_h) = (None, 0u32);
    for i in 0..lines.len().saturating_sub(1) {
        let Some(c) = re.captures(lines[i]) else { continue };
        let Ok(h) = c[2].parse::<u32>() else { continue };
        if h <= 720 && h > best_h {
            best_h = h;
            best = Some(lines[i + 1].to_string());
        }
    }
    best
}

/// The audio rendition's playlist.
pub fn pick_audio(master: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"#EXT-X-MEDIA:TYPE=AUDIO[^\n]*URI="([^"]+)""#).expect("static regex"));
    re.captures(master).map(|c| c[1].to_string())
}

/// The init segment and the first `CHUNKS` chunks of a media playlist.
pub fn parse_media(pl: &str) -> io::Result<(String, Vec<String>)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"#EXT-X-MAP:URI="([^"]+)""#).expect("static regex"));
    let init = re.captures(pl).map(|c| c[1].to_string()).ok_or_else(|| io::Error::other("No init segment"))?;
    let chunks: Vec<String> =
        pl.split('\n').map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).take(CHUNKS).map(str::to_string).collect();
    if chunks.is_empty() {
        return Err(io::Error::other("No chunks"));
    }
    Ok((init, chunks))
}

/// A playlist entry as a full URL. Version 2 always put entries after the master playlist's folder; that is what
/// this gives for Steam's relative entries (the media playlists sit next to the master), but an absolute entry
/// or a playlist in another folder now resolves correctly too.
pub fn resolve(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    let no_query = base.split(['?', '#']).next().unwrap_or(base);
    if let Some(stripped) = rel.strip_prefix('/') {
        // host-relative
        if let Some(scheme_end) = no_query.find("://") {
            let host_end = no_query[scheme_end + 3..].find('/').map_or(no_query.len(), |i| scheme_end + 3 + i);
            return format!("{}/{}", &no_query[..host_end], stripped);
        }
    }
    let folder = match no_query.rfind('/') {
        Some(i) => &no_query[..=i],
        None => "",
    };
    format!("{folder}{rel}")
}

/// init segment + the first chunks -> one fragmented MP4 file
fn join(playlist_url: &str, dest: &Path) -> io::Result<()> {
    let pl = get_string(playlist_url)?;
    let (init, chunks) = parse_media(&pl)?;
    let tmp = partial(dest);
    {
        let mut f = io::BufWriter::new(fs::File::create(&tmp)?);
        for part in std::iter::once(&init).chain(chunks.iter()) {
            let r = agent().get(&resolve(playlist_url, part)).call().map_err(io::Error::other)?;
            io::copy(&mut r.into_reader(), &mut f)?;
        }
        f.flush()?;
    }
    if dest.exists() {
        fs::remove_file(dest)?;
    }
    fs::rename(&tmp, dest)
}

/// Removes the least recently used previews while the cache is over 600 MB.
pub fn trim() {
    let _g = lock();
    trim_in(&dir(), CACHE_LIMIT);
}

fn trim_in(dir: &Path, limit: u64) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
            if ext != "mp4" && ext != "m4a" {
                return None;
            }
            let m = e.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            Some((p, m.len(), m.accessed().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect();
    files.sort_by_key(|f| f.2);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (p, len, _) in files {
        if total <= limit {
            break;
        }
        total -= len;
        let _ = fs::remove_file(p);
    }
}

/// Bytes used by the cache (every file in the folder).
pub fn cache_bytes() -> u64 {
    cache_bytes_in(&dir())
}

fn cache_bytes_in(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// Deletes every cached preview.
pub fn clear() {
    let _g = lock();
    if let Ok(rd) = fs::read_dir(dir()) {
        for e in rd.flatten() {
            if e.metadata().map(|m| m.is_file()).unwrap_or(false) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",AUTOSELECT=YES,DEFAULT=YES,URI=\"hls_264_4_audio.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=5800000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1920x1080,FRAME-RATE=30,AUDIO=\"audio\"\n\
hls_264_0_video.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1280x720,FRAME-RATE=30,AUDIO=\"audio\"\n\
hls_264_1_video.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=1400000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=854x480,FRAME-RATE=30,AUDIO=\"audio\"\n\
hls_264_2_video.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=640x360,FRAME-RATE=30,AUDIO=\"audio\"\n\
hls_264_3_video.m3u8\n";

    #[test]
    fn picks_720p_and_audio() {
        assert_eq!(pick_video(MASTER).as_deref(), Some("hls_264_1_video.m3u8"));
        assert_eq!(pick_audio(MASTER).as_deref(), Some("hls_264_4_audio.m3u8"));
        // CRLF line ends work too
        let crlf = MASTER.replace('\n', "\r\n");
        assert_eq!(pick_video(&crlf).as_deref(), Some("hls_264_1_video.m3u8"));
        assert_eq!(pick_audio(&crlf).as_deref(), Some("hls_264_4_audio.m3u8"));
    }

    #[test]
    fn picks_closest_below_720() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=1920x1080\nhi.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360\nlow.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=854x480\nmid.m3u8\n";
        assert_eq!(pick_video(m).as_deref(), Some("mid.m3u8"));
        assert_eq!(pick_audio(m), None);
        let only_big = "#EXT-X-STREAM-INF:RESOLUTION=1920x1080\nhi.m3u8\n";
        assert_eq!(pick_video(only_big), None);
        // the last line has no playlist after it
        assert_eq!(pick_video("#EXT-X-STREAM-INF:RESOLUTION=640x360"), None);
    }

    #[test]
    fn media_playlist() {
        let mut pl = String::from(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-TARGETDURATION:3\n#EXT-X-MEDIA-SEQUENCE:0\n\
#EXT-X-MAP:URI=\"dash_h264/init-stream1.m4s\"\n",
        );
        for i in 1..=33 {
            pl.push_str(&format!("#EXTINF:3\ndash_h264/chunk-stream1-{i:05}.m4s\n"));
        }
        pl.push_str("#EXT-X-ENDLIST\n");
        let (init, chunks) = parse_media(&pl).unwrap();
        assert_eq!(init, "dash_h264/init-stream1.m4s");
        assert_eq!(chunks.len(), 14);
        assert_eq!(chunks[0], "dash_h264/chunk-stream1-00001.m4s");
        assert_eq!(chunks[13], "dash_h264/chunk-stream1-00014.m4s");

        let short = "#EXT-X-MAP:URI=\"i.m4s\"\r\n#EXTINF:3\r\na.m4s\r\n\r\n#EXTINF:3\r\nb.m4s\r\n#EXT-X-ENDLIST\r\n";
        let (init, chunks) = parse_media(short).unwrap();
        assert_eq!(init, "i.m4s");
        assert_eq!(chunks, vec!["a.m4s", "b.m4s"]);
        assert!(parse_media("#EXTINF:3\na.m4s\n").is_err());
        assert!(parse_media("#EXT-X-MAP:URI=\"i.m4s\"\n#EXT-X-ENDLIST\n").is_err());
    }

    #[test]
    fn master_from_appdetails() {
        let json = r#"{"1817190":{"success":true,"data":{"movies":[
            {"id":1,"name":"Teaser","hls_h264":"https://v/a/1/hls_264_master.m3u8?t=1"},
            {"id":2,"name":"Launch","hls_h264":"https://v/a/2/hls_264_master.m3u8?t=2","highlight":true}]}}}"#;
        assert_eq!(find_master(json, "1817190").as_deref(), Some("https://v/a/2/hls_264_master.m3u8?t=2"));
        let first = r#"{"5":{"success":true,"data":{"movies":[7,{"hls_h264":"u1","highlight":false},{"hls_h264":"u2"}]}}}"#;
        assert_eq!(find_master(first, "5").as_deref(), Some("u1"));
        assert_eq!(find_master(r#"{"5":{"success":true,"data":[]}}"#, "5"), None);
        assert_eq!(find_master(r#"{"5":{"success":false}}"#, "5"), None);
        assert_eq!(find_master(r#"{"5":{"success":true,"data":{"movies":[{"hls_h264":3}]}}}"#, "5"), None);
        assert_eq!(find_master(r#"{"6":{}}"#, "5"), None);
        assert_eq!(find_master("not json", "5"), None);
    }

    #[test]
    fn resolves_like_v2() {
        let m = "https://video.akamai.steamstatic.com/store_trailers/1817190/511935/155/1750737979/hls_264_master.m3u8?t=1672784168";
        let v = resolve(m, "hls_264_1_video.m3u8");
        assert_eq!(v, "https://video.akamai.steamstatic.com/store_trailers/1817190/511935/155/1750737979/hls_264_1_video.m3u8");
        assert_eq!(
            resolve(&v, "dash_h264/init-stream1.m4s"),
            "https://video.akamai.steamstatic.com/store_trailers/1817190/511935/155/1750737979/dash_h264/init-stream1.m4s"
        );
        assert_eq!(resolve(m, "https://x/y.m4s"), "https://x/y.m4s");
        assert_eq!(resolve("https://h.com/a/b.m3u8?q=/x/", "c.m4s"), "https://h.com/a/c.m4s");
        assert_eq!(resolve("https://h.com/a/b.m3u8", "/z/c.m4s"), "https://h.com/z/c.m4s");
    }

    #[test]
    fn trim_removes_oldest_past_limit() {
        let d = std::env::temp_dir().join(format!("gs_trailers_trim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let limit = 3000u64;
        let big = (limit / 3 + 10) as usize;
        let now = SystemTime::now();
        for (i, name) in ["a.mp4", "b.m4a", "c.mp4", "d.mp4"].iter().enumerate() {
            let p = d.join(name);
            let f = fs::File::create(&p).unwrap();
            f.set_len(big as u64).unwrap();
            f.set_times(fs::FileTimes::new().set_accessed(now - Duration::from_secs(1000 - i as u64 * 100))).unwrap();
        }
        fs::write(d.join("x.none"), "").unwrap();
        fs::File::create(d.join("y.mp4.partial")).unwrap().set_len(big as u64).unwrap();
        trim_in(&d, limit);
        // 4 x (limit/3) is over the limit: the two oldest go, the other kinds of files stay
        assert!(!d.join("a.mp4").exists());
        assert!(!d.join("b.m4a").exists());
        assert!(d.join("c.mp4").exists() && d.join("d.mp4").exists());
        assert!(d.join("x.none").exists() && d.join("y.mp4.partial").exists());
        assert_eq!(cache_bytes_in(&d), 3 * big as u64);
        let _ = fs::remove_dir_all(&d);
    }
}
