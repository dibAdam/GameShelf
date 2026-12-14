//! Test media: trailers already in the cache (%LOCALAPPDATA%\GameShelf\trailers), and short copies of them.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A cached trailer with both files: (video, audio). None (the test is skipped) when there is none.
pub fn cached() -> Option<(String, String)> {
    let dir = gs_trailers::trailers::dir();
    let mut ids: Vec<String> = fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".mp4").map(str::to_string))
        .filter(|id| dir.join(format!("{id}.m4a")).is_file())
        .collect();
    ids.sort();
    // prefer the one the download test compares with
    let id = ids.iter().find(|i| *i == "1817190").or(ids.first())?.clone();
    let v = dir.join(format!("{id}.mp4")).to_string_lossy().into_owned();
    let a = dir.join(format!("{id}.m4a")).to_string_lossy().into_owned();
    Some((v, a))
}

pub fn skip(what: &str) {
    eprintln!("SKIPPED {what}: no cached trailer in {}", gs_trailers::trailers::dir().display());
}

/// The init segment and the first `chunks` fragments of a joined trailer, as a new file in the temp folder.
pub fn shortened(src: &str, chunks: usize, name: &str) -> String {
    let data = fs::read(src).expect("read trailer");
    let mut pos = 0usize;
    let mut mdats = 0;
    let mut cut = data.len();
    while pos + 8 <= data.len() {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &data[pos + 4..pos + 8];
        if mdats == chunks && kind != b"mdat" {
            cut = pos;
            break;
        }
        if kind == b"mdat" {
            mdats += 1;
        }
        if size < 8 {
            break;
        }
        pos += size;
    }
    let out: PathBuf = std::env::temp_dir().join(format!("gs_trailers_{}_{name}", std::process::id()));
    fs::write(&out, &data[..cut]).expect("write short trailer");
    out.to_string_lossy().into_owned()
}

/// Waits (up to `max`) until `f` is true.
pub fn wait_until(max: Duration, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < max {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    f()
}
