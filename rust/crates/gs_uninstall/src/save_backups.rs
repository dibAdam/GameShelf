//! Zips a game's saves and settings before an uninstall deletes them, and puts them back on request
//! (SaveBackups.cs). The zips are the same as version 2's, so backups move freely between versions:
//! %LOCALAPPDATA%\GameShelf\save-backups\<Safe(name)> <yyyy-MM-dd HHmm>.zip holding "<n>/<path>" for the
//! n-th saved folder, plus "gameshelf-backup.json" (written the .NET JavaScriptSerializer way).

use crate::paths::{combine, dir_name, ends_with_ci, full, starts_with_ci};
use crate::uninstaller::norm;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use gs_core::{dates, empty, log, s, store, util, GameEntry};
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SaveBackupInfo {
    #[serde(default)]
    pub game: Option<String>,
    #[serde(default)]
    pub game_id: Option<String>,
    /// normalized name, to find it again after a reinstall
    #[serde(default)]
    pub name_key: Option<String>,
    #[serde(default)]
    pub steam_app_id: Option<String>,
    #[serde(default)]
    pub store_app_id: Option<String>,
    /// when it was made (shown in local time: `created_local()`)
    #[serde(default = "dates::min_value", with = "dates::req")]
    pub created: DateTime<Utc>,
    /// where each numbered folder in the zip came from
    #[serde(default, deserialize_with = "null_vec")]
    pub folders: Vec<String>,
    /// size of the saved files
    #[serde(default)]
    pub bytes: i64,

    /// the zip file (not stored in the zip)
    #[serde(skip)]
    pub zip_path: String,
    /// size of the zip file (not stored in the zip)
    #[serde(skip)]
    pub zip_bytes: i64,
}

fn null_vec<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}

impl SaveBackupInfo {
    /// `created` in local time, for showing ("MMMM d, yyyy  h:mm tt").
    pub fn created_local(&self) -> DateTime<Local> {
        gs_core::to_local(self.created)
    }
    pub fn game(&self) -> &str {
        s(&self.game)
    }
}

const MANIFEST: &str = "gameshelf-backup.json";

/// %LOCALAPPDATA%\GameShelf\save-backups
pub fn dir() -> String {
    store::dir()
        .join("save-backups")
        .to_string_lossy()
        .into_owned()
}

fn zip_err(e: zip::result::ZipError) -> io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

/// A file's time as a zip (DOS, local) time; outside 1980-2107 it is clamped.
fn zip_time(t: DateTime<Local>) -> zip::DateTime {
    let fallback = zip::DateTime::default();
    if t.year() < 1980 {
        return zip::DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).unwrap_or(fallback);
    }
    if t.year() > 2107 {
        return zip::DateTime::from_date_and_time(2107, 12, 31, 23, 59, 58).unwrap_or(fallback);
    }
    zip::DateTime::from_date_and_time(
        t.year() as u16,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
    )
    .unwrap_or(fallback)
}

/// Every file under `dir` as (full path, path relative to `dir`), not following links into other folders.
/// Any folder that can't be read fails the whole backup (so the saves are kept).
fn files_under(dir: &str, rel: &str, out: &mut Vec<(String, String)>) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let mut sub = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let a = e.metadata()?.file_attributes();
        let p = combine(dir, &name);
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}\\{name}")
        };
        if a & 0x10 != 0 {
            if a & 0x400 == 0 {
                sub.push((p, r));
            }
        } else {
            out.push((p, r));
        }
    }
    for (p, r) in sub {
        files_under(&p, &r, out)?;
    }
    Ok(())
}

/// Zips `folders` (a game's saves/settings) into the backups folder. Fails rather than making a partial
/// backup; the zip is opened again to check it before this returns.
pub fn create(g: &GameEntry, folders: &[String]) -> io::Result<SaveBackupInfo> {
    let d = dir();
    fs::create_dir_all(&d)?;
    let now = Local::now();
    // .NET keeps milliseconds in the stored date
    let now = Local
        .timestamp_millis_opt(now.timestamp_millis())
        .single()
        .unwrap_or(now);
    let mut info = SaveBackupInfo {
        game: g.name.clone(),
        game_id: g.id.clone(),
        name_key: Some(norm(g.name())),
        steam_app_id: g.steam_app_id.clone(),
        store_app_id: g.store_app_id.clone(),
        created: now.with_timezone(&Utc),
        folders: folders.to_vec(),
        bytes: 0,
        zip_path: String::new(),
        zip_bytes: 0,
    };
    let base = format!(
        "{} {}",
        util::safe(g.name.as_deref()),
        now.format("%Y-%m-%d %H%M")
    );
    let mut zip_path = combine(&d, &format!("{base}.zip"));
    // Version 2 replaced a backup made in the same minute with the same name; that lost the first
    // "(before restore)" backup when two backups were restored within a minute. Pick a free name instead.
    let mut n = 2;
    while Path::new(&zip_path).exists() {
        zip_path = combine(&d, &format!("{base} ({n}).zip"));
        n += 1;
    }
    let tmp = format!("{zip_path}.partial");
    if Path::new(&tmp).exists() {
        fs::remove_file(&tmp)?;
    }
    let r = write_zip(&tmp, folders, &mut info);
    if let Err(e) = r {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, &zip_path)?;
    // the zip must open and list every file before anything gets deleted
    let check =
        zip::ZipArchive::new(io::BufReader::new(fs::File::open(&zip_path)?)).map_err(zip_err)?;
    if check.is_empty() {
        return Err(io::Error::other("The backup is empty"));
    }
    info.zip_bytes = fs::metadata(&zip_path).map(|m| m.len() as i64).unwrap_or(0);
    info.zip_path = zip_path;
    Ok(info)
}

fn write_zip(tmp: &str, folders: &[String], info: &mut SaveBackupInfo) -> io::Result<()> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)?;
    let mut zip = zip::ZipWriter::new(io::BufWriter::new(file));
    let deflate = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (i, root) in folders.iter().enumerate() {
        if !Path::new(root).is_dir() {
            continue;
        }
        let mut files = Vec::new();
        files_under(root, "", &mut files)?;
        for (f, rel) in files {
            let meta = fs::metadata(&f)?;
            let modified = meta
                .modified()
                .map(DateTime::<Local>::from)
                .unwrap_or_else(|_| Local::now());
            let opts = deflate
                .last_modified_time(zip_time(modified))
                .large_file(meta.len() >= 0xFFFF_FFFF);
            zip.start_file(format!("{i}/{}", rel.replace('\\', "/")), opts)
                .map_err(zip_err)?;
            // std opens with read/write/delete sharing, like FileShare.ReadWrite | FileShare.Delete
            let mut src = fs::File::open(&f)?;
            io::copy(&mut src, &mut zip)?;
            info.bytes += fs::metadata(&f)
                .map(|m| m.len() as i64)
                .unwrap_or(meta.len() as i64);
        }
    }
    zip.start_file(MANIFEST, deflate.last_modified_time(zip_time(Local::now())))
        .map_err(zip_err)?;
    zip.write_all(to_json(info)?.as_bytes())?;
    let mut w = zip.finish().map_err(zip_err)?;
    w.flush()?;
    w.get_ref().sync_all()?;
    Ok(())
}

/// The backup's description as .NET's JavaScriptSerializer wrote it (dates as "\/Date(ms)\/").
pub fn to_json(info: &SaveBackupInfo) -> io::Result<String> {
    let text = serde_json::to_string(info).map_err(io::Error::other)?;
    Ok(dates::escape_for_dotnet(&text))
}

/// Reads a backup's description from its zip (None if it isn't a GameShelf backup).
fn read_info(z: &str) -> Option<SaveBackupInfo> {
    let mut zip = zip::ZipArchive::new(io::BufReader::new(fs::File::open(z).ok()?)).ok()?;
    let mut m = zip.by_name(MANIFEST).ok()?;
    let mut bytes = Vec::new();
    m.read_to_end(&mut bytes).ok()?;
    let bytes = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(&bytes);
    let mut info: SaveBackupInfo = serde_json::from_slice(bytes).ok()?;
    info.zip_path = z.to_string();
    info.zip_bytes = fs::metadata(z).map(|m| m.len() as i64).unwrap_or(0);
    Some(info)
}

/// Every backup, newest first.
pub fn all() -> Vec<SaveBackupInfo> {
    let d = dir();
    let Ok(rd) = fs::read_dir(&d) else {
        return Vec::new();
    };
    let mut list: Vec<SaveBackupInfo> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| combine(&d, &e.file_name().to_string_lossy()))
        .filter(|z| ends_with_ci(z, ".zip"))
        .filter_map(|z| read_info(&z))
        .collect();
    list.sort_by_key(|b| std::cmp::Reverse(b.created));
    list
}

/// The newest backup that belongs to this game (by name or Steam id), if any. (SaveBackups.For)
pub fn for_game(g: &GameEntry) -> Option<SaveBackupInfo> {
    let key = norm(g.name());
    all().into_iter().find(|b| {
        b.name_key.as_deref() == Some(key.as_str())
            || (!empty(&g.steam_app_id) && b.steam_app_id == g.steam_app_id)
            || (!empty(&g.store_app_id) && b.store_app_id == g.store_app_id)
    })
}

/// Puts the saves back where they were and returns how many files were written. Whatever is there now is
/// zipped first, so nothing is lost. Slow: call it from a worker thread.
pub fn restore(b: &SaveBackupInfo) -> io::Result<i32> {
    let existing: Vec<String> = b
        .folders
        .iter()
        .filter(|f| {
            Path::new(f.as_str()).is_dir()
                && fs::read_dir(f.as_str()).is_ok_and(|mut r| r.next().is_some())
        })
        .cloned()
        .collect();
    if !existing.is_empty() {
        let g = GameEntry {
            name: Some(format!("{} (before restore)", s(&b.game))),
            id: b.game_id.clone(),
            steam_app_id: b.steam_app_id.clone(),
            store_app_id: b.store_app_id.clone(),
            ..Default::default()
        };
        create(&g, &existing)?;
    }
    let mut files = 0;
    let mut zip =
        zip::ZipArchive::new(io::BufReader::new(fs::File::open(&b.zip_path)?)).map_err(zip_err)?;
    for i in 0..zip.len() {
        let mut e = zip.by_index(i).map_err(zip_err)?;
        let name = match e.name() {
            Ok(n) => n.into_owned(),
            Err(_) => continue,
        };
        if name == MANIFEST || name.ends_with('/') {
            continue;
        }
        let Some(slash) = name.find('/') else {
            continue;
        };
        let Ok(idx) = name[..slash].trim().parse::<i32>() else {
            continue;
        };
        if idx < 0 || idx as usize >= b.folders.len() {
            continue;
        }
        let Some(root) = full(&b.folders[idx as usize]) else {
            continue;
        };
        let Some(dest) = full(&format!("{root}\\{}", name[slash + 1..].replace('/', "\\"))) else {
            continue;
        };
        if !starts_with_ci(&dest, &format!("{}\\", root.trim_end_matches('\\'))) {
            continue; // stays inside its folder
        }
        if let Some(parent) = dir_name(&dest) {
            fs::create_dir_all(&parent)?;
        }
        if Path::new(&dest).is_file() {
            crate::win::set_normal(&dest);
        }
        let mut out = fs::File::create(&dest)?;
        io::copy(&mut e, &mut out)?;
        if let Some(t) = e.last_modified() {
            let local = Local
                .with_ymd_and_hms(
                    t.year() as i32,
                    t.month() as u32,
                    t.day() as u32,
                    t.hour() as u32,
                    t.minute() as u32,
                    t.second() as u32,
                )
                .earliest();
            if let Some(local) = local {
                let _ = out.set_modified(local.into());
            }
        }
        files += 1;
    }
    Ok(files)
}

/// Deletes a backup (errors are logged).
pub fn delete(b: &SaveBackupInfo) {
    if let Err(e) = fs::remove_file(&b.zip_path) {
        log::err("SaveBackups.Delete", &e);
    }
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn reads_a_version_2_description() {
        // what .NET's JavaScriptSerializer wrote
        let v2 = r#"{"Game":"Fake Game 3","GameId":"folder:fake3","NameKey":"fakegame3","SteamAppId":null,"StoreAppId":null,"Created":"\/Date(1765708200123)\/","Folders":["C:\\Users\\x\\AppData\\Roaming\\Fake Game 3"],"Bytes":38912}"#;
        let b: SaveBackupInfo = serde_json::from_str(v2).unwrap();
        assert_eq!(b.game(), "Fake Game 3");
        assert_eq!(b.name_key.as_deref(), Some("fakegame3"));
        assert_eq!(b.created.timestamp_millis(), 1765708200123);
        assert_eq!(
            b.folders,
            vec!["C:\\Users\\x\\AppData\\Roaming\\Fake Game 3".to_string()]
        );
        assert_eq!(b.bytes, 38912);
        let back = to_json(&b).unwrap();
        assert_eq!(back, v2, "written back the same way");
        let nulls: SaveBackupInfo =
            serde_json::from_str(r#"{"Game":null,"Folders":null}"#).unwrap();
        assert!(nulls.folders.is_empty());
    }
}
