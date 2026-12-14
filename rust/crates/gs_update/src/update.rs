//! Looking for a newer release on GitHub and swapping it in.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};

use crate::install::{install_dir, installed_exe, installed_version, is_installed_copy, set_installed_version};
use crate::version::Version;

/// What `check_and_apply` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// not running from the installed copy (a download that wasn't installed, a development build): no updates
    NotInstalled,
    /// another GameShelf process is updating right now
    Busy,
    UpToDate,
    /// this version is now installed; it starts the next time GameShelf starts
    Updated(Version),
    Failed(String),
}

/// Exes larger than this are refused (GameShelf.exe is about 14 MB).
const MAX_EXE: u64 = 200 * 1024 * 1024;

/// Looks for a newer release and installs it. Blocks for as long as the download takes: call it off the UI
/// thread. Logs failures (as "Update").
pub fn check_and_apply() -> Outcome {
    if !is_installed_copy() || std::env::var_os("GAMESHELF_NO_UPDATE").is_some() {
        return Outcome::NotInstalled;
    }
    let Some(_lock) = UpdateLock::take() else { return Outcome::Busy };
    let have = installed_version().map_or(Version::current(), |v| v.max(Version::current()));
    let out = match latest_release() {
        Ok(Some(r)) if r.version > have => match download_and_swap(&r) {
            Ok(()) => Outcome::Updated(r.version),
            Err(e) => Outcome::Failed(e),
        },
        Ok(_) => Outcome::UpToDate,
        Err(e) => Outcome::Failed(e),
    };
    if let Outcome::Failed(e) = &out {
        gs_core::log::error(&format!("Update: {e}"));
    }
    out
}

/// A newer version was installed after this program started (the background helper restarts itself then).
pub fn installed_is_newer() -> bool {
    is_installed_copy() && installed_version().is_some_and(|v| v > Version::current())
}

/// Deletes program files left over from earlier updates (an older GameShelf.exe still in use can't be
/// deleted; it goes next time).
pub fn cleanup_old() {
    let Ok(rd) = std::fs::read_dir(install_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("gameshelf.exe.old") || name == "gameshelf.exe.new" {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

struct Release {
    version: Version,
    exe_url: String,
    sha_url: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent("GameShelf-updater")
        .redirects(10)
        .build()
}

/// The newest published release (GitHub leaves out drafts and pre-releases). None when there is none, or it
/// has no GameShelf.exe and checksum.
fn latest_release() -> Result<Option<Release>, String> {
    // GAMESHELF_RELEASES_URL: another address with the same answer, for testing updates before publishing
    let url = std::env::var("GAMESHELF_RELEASES_URL").unwrap_or_else(|_| format!("https://api.github.com/repos/{}/releases/latest", crate::REPO));
    let resp = match agent().get(&url).set("Accept", "application/vnd.github+json").call() {
        Ok(r) => r,
        // no release yet (or the repository isn't public): nothing to do
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(format!("looking for a new version: {e}")),
    };
    let body = resp.into_string().map_err(|e| format!("reading the release: {e}"))?;
    parse_release(&body)
}

fn parse_release(body: &str) -> Result<Option<Release>, String> {
    let j: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("reading the release: {e}"))?;
    let Some(version) = j["tag_name"].as_str().and_then(Version::parse) else { return Ok(None) };
    let asset = |name: &str| {
        j["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))?["browser_download_url"]
            .as_str()
            .map(str::to_string)
    };
    match (asset("GameShelf.exe"), asset("GameShelf.exe.sha256")) {
        (Some(exe_url), Some(sha_url)) => Ok(Some(Release { version, exe_url, sha_url })),
        _ => Ok(None),
    }
}

/// The 64 hex digits at the start of a `.sha256` file ("<hash>  GameShelf.exe").
fn parse_sha(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

fn download_and_swap(r: &Release) -> Result<(), String> {
    let a = agent();
    let sha_text = a.get(&r.sha_url).call().map_err(|e| format!("downloading the checksum: {e}"))?.into_string().map_err(|e| e.to_string())?;
    let want = parse_sha(&sha_text).ok_or("the release's checksum file is not valid")?;
    let mut bytes = Vec::new();
    a.get(&r.exe_url)
        .call()
        .map_err(|e| format!("downloading version {}: {e}", r.version))?
        .into_reader()
        .take(MAX_EXE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("downloading version {}: {e}", r.version))?;
    check_exe(&bytes, &want)?;
    swap_in(&bytes)?;
    set_installed_version(r.version);
    Ok(())
}

/// The download is a whole Windows program with the published checksum.
fn check_exe(bytes: &[u8], want_sha: &str) -> Result<(), String> {
    if bytes.len() as u64 > MAX_EXE {
        return Err("the download is too large".into());
    }
    if bytes.len() < 64 * 1024 || !bytes.starts_with(b"MZ") {
        return Err("the download is not a Windows program".into());
    }
    let got: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    if got != want_sha {
        return Err(format!("the download doesn't match its checksum (got {got}, expected {want_sha})"));
    }
    Ok(())
}

/// Writes the new program next to the installed one, then swaps them: a running GameShelf.exe can't be
/// overwritten, but it can be renamed out of the way.
pub(crate) fn swap_in(bytes: &[u8]) -> Result<(), String> {
    let exe = installed_exe();
    let new = install_dir().join("GameShelf.exe.new");
    std::fs::create_dir_all(install_dir()).map_err(|e| format!("making {}: {e}", install_dir().display()))?;
    std::fs::write(&new, bytes).map_err(|e| format!("saving the new version: {e}"))?;
    replace(&exe, &new).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// Puts `new` in place of `exe` (which may be running).
pub(crate) fn replace(exe: &Path, new: &Path) -> Result<(), String> {
    let old = old_name(exe);
    let moved = exe.exists();
    if moved {
        std::fs::rename(exe, &old).map_err(|e| format!("moving the old version aside: {e}"))?;
    }
    if let Err(e) = std::fs::rename(new, exe) {
        if moved {
            let _ = std::fs::rename(&old, exe);
        }
        return Err(format!("putting the new version in place: {e}"));
    }
    if moved {
        let _ = std::fs::remove_file(&old); // fails while the old one runs; cleanup_old gets it later
    }
    Ok(())
}

fn old_name(exe: &Path) -> PathBuf {
    let ticks = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    exe.with_file_name(format!("GameShelf.exe.old{ticks}"))
}

/// Only one GameShelf process updates at a time (the window and the background helper both look).
struct UpdateLock(HANDLE);

impl UpdateLock {
    fn take() -> Option<UpdateLock> {
        let name = crate::wide("GameShelf.Updater.v1");
        // SAFETY: a named mutex owned by this thread until dropped.
        let h = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) }.ok()?;
        // SAFETY: reads the last error CreateMutexW set.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: our handle; not owned (someone else holds the mutex).
            unsafe {
                let _ = CloseHandle(h);
            }
            return None;
        }
        Some(UpdateLock(h))
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // SAFETY: owned since `take`, released and closed once.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_github_release_json() {
        let body = r#"{"tag_name":"v3.2.0","draft":false,"assets":[
            {"name":"GameShelf.exe.sha256","browser_download_url":"https://example.invalid/s"},
            {"name":"GameShelf.exe","browser_download_url":"https://example.invalid/e"}]}"#;
        let r = parse_release(body).unwrap().unwrap();
        assert_eq!(r.version, Version(3, 2, 0));
        assert_eq!(r.exe_url, "https://example.invalid/e");
        assert_eq!(r.sha_url, "https://example.invalid/s");
        // a release without the program, or with an odd tag, is ignored
        assert!(parse_release(r#"{"tag_name":"v3.2.0","assets":[]}"#).unwrap().is_none());
        assert!(parse_release(r#"{"tag_name":"nightly","assets":[]}"#).unwrap().is_none());
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn reads_checksum_files() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha(&format!("{h}  GameShelf.exe\n")), Some(h.clone()));
        assert_eq!(parse_sha(&h.to_uppercase()), Some(h));
        assert_eq!(parse_sha("abc"), None);
        assert_eq!(parse_sha(""), None);
    }

    #[test]
    fn checks_the_download() {
        let mut exe = b"MZ".to_vec();
        exe.resize(100 * 1024, 7);
        let sha: String = Sha256::digest(&exe).iter().map(|b| format!("{b:02x}")).collect();
        assert!(check_exe(&exe, &sha).is_ok());
        assert!(check_exe(&exe, &"0".repeat(64)).is_err(), "wrong checksum");
        let mut not_exe = exe.clone();
        not_exe[0] = b'X';
        assert!(check_exe(&not_exe, &sha).is_err(), "not a program");
        assert!(check_exe(b"MZ", &sha).is_err(), "too small");
    }

    #[test]
    fn swaps_a_file_that_is_in_use() {
        let dir = std::env::temp_dir().join(format!("gs_update_swap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("GameShelf.exe");
        let new = dir.join("GameShelf.exe.new");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();
        // an open handle, like a running program (files opened by Rust allow renaming)
        let held = std::fs::File::open(&exe).unwrap();
        replace(&exe, &new).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!new.exists());
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
