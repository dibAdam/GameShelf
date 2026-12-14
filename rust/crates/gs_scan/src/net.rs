//! Small re-creations of the .NET Framework behaviour version 2 relied on, so paths, ids and file lists come
//! out exactly the same: Path.Combine / GetFileName / GetExtension / GetPathRoot, Directory.GetFiles /
//! GetDirectories (FindFirstFile with the pattern, in the order Windows returns), ToLowerInvariant,
//! OrdinalIgnoreCase, Uri.EscapeDataString, DateTime.Now.Ticks and Convert.ToString of a JSON value.

use serde_json::Value;
use std::io;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW,
};

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Path.IsPathRooted
pub(crate) fn is_rooted(p: &str) -> bool {
    let mut it = p.chars();
    match (it.next(), it.next()) {
        (Some(a), _) if is_sep(a) => true,
        (Some(_), Some(':')) => true,
        _ => false,
    }
}

/// Characters Path.Combine / GetPathRoot reject in .NET Framework 4.6.2+ ("<>| and control characters).
pub(crate) fn has_illegal(p: &str) -> bool {
    p.chars().any(|c| matches!(c, '"' | '<' | '>' | '|') || (c as u32) < 32)
}

/// Path.Combine(a, b) (callers check `has_illegal` first where C# could throw).
pub(crate) fn combine(a: &str, b: &str) -> String {
    if b.is_empty() {
        return a.to_string();
    }
    if a.is_empty() || is_rooted(b) {
        return b.to_string();
    }
    if a.ends_with(['\\', '/', ':']) {
        format!("{a}{b}")
    } else {
        format!("{a}\\{b}")
    }
}

/// Path.GetFileName: everything after the last \ / or :.
pub(crate) fn get_file_name(p: &str) -> &str {
    match p.rfind(['\\', '/', ':']) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// Path.GetExtension: ".jpg", or "" (also for a name ending in ".").
pub(crate) fn get_extension(p: &str) -> &str {
    for (i, c) in p.char_indices().rev() {
        if c == '.' {
            return if i + 1 < p.len() { &p[i..] } else { "" };
        }
        if c == '\\' || c == '/' || c == ':' {
            break;
        }
    }
    ""
}

/// Path.GetPathRoot (.NET Framework's GetRootLength): "C:\", "C:", "\", "\\server\share" or "".
pub(crate) fn get_path_root(p: &str) -> String {
    let p = p.replace('/', "\\");
    let c: Vec<char> = p.chars().collect();
    let len = c.len();
    let mut i = 0usize;
    if len >= 1 && is_sep(c[0]) {
        i = 1;
        if len >= 2 && is_sep(c[1]) {
            i = 2;
            let mut n = 2;
            while i < len {
                if is_sep(c[i]) {
                    n -= 1;
                    if n == 0 {
                        break;
                    }
                }
                i += 1;
            }
        }
    } else if len >= 2 && c[1] == ':' {
        i = 2;
        if len >= 3 && is_sep(c[2]) {
            i += 1;
        }
    }
    c[..i].iter().collect()
}

/// String.ToLowerInvariant (one character in, one character out).
pub(crate) fn lower_invariant(s: &str) -> String {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// Key for StringComparer.OrdinalIgnoreCase (simple upper-case mapping, one character each).
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut u = c.to_uppercase();
            match (u.next(), u.next()) {
                (Some(x), None) => x,
                _ => c,
            }
        })
        .collect()
}

pub(crate) fn eq_ignore_case(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// Uri.EscapeDataString (.NET 4.5+): everything but A-Z a-z 0-9 - _ . ~ as %XX of the UTF-8 bytes.
pub(crate) fn escape_data_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// DateTime.Now.Ticks: 100 ns steps since 0001-01-01 in local time.
pub(crate) fn ticks_now() -> i64 {
    let n = chrono::Local::now().naive_local().and_utc();
    (n.timestamp() + 62_135_596_800) * 10_000_000 + (n.timestamp_subsec_nanos() / 100) as i64
}

/// Convert.ToString of what JavaScriptSerializer made of a JSON value ("" for null).
pub(crate) fn conv(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) => "System.Collections.ArrayList".into(),
        Value::Object(_) => "System.Collections.Generic.Dictionary`2[System.String,System.Object]".into(),
    }
}

/// Reads a text file like File.ReadAllText (UTF-8, byte-order mark dropped).
pub(crate) fn read_all_text(path: &str) -> io::Result<String> {
    let b = std::fs::read(path)?;
    Ok(utf8_text(&b))
}

pub(crate) fn utf8_text(b: &[u8]) -> String {
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

/// Directory.GetFiles(dir, pattern) (dirs = false) or Directory.GetDirectories(dir) (dirs = true, pattern "*"):
/// full paths built as Path.Combine(dir, name), in the order Windows lists them.
pub(crate) fn find(dir: &str, pattern: &str, dirs: bool) -> io::Result<Vec<String>> {
    if has_illegal(dir) || has_illegal(pattern) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Illegal characters in path."));
    }
    let search = wide(&combine(dir, pattern));
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `search` is NUL-terminated and outlives the call; `data` is a valid out pointer.
    let h = match unsafe { FindFirstFileW(PCWSTR(search.as_ptr()), &mut data) } {
        Ok(h) => h,
        Err(e) => {
            let code = (e.code().0 as u32) & 0xFFFF;
            if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_NO_MORE_FILES.0 {
                return Ok(Vec::new());
            }
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    };
    let mut out = Vec::new();
    loop {
        let n = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
        let name = String::from_utf16_lossy(&data.cFileName[..n]);
        let is_dir = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        if dirs {
            if is_dir && name != "." && name != ".." {
                out.push(combine(dir, &name));
            }
        } else if !is_dir {
            out.push(combine(dir, &name));
        }
        // SAFETY: `h` is the open find handle from above.
        if unsafe { FindNextFileW(h, &mut data) }.is_err() {
            break;
        }
    }
    // SAFETY: closes the handle opened above exactly once.
    unsafe {
        let _ = FindClose(h);
    }
    Ok(out)
}

/// Directory.GetFiles(dir, "*", SearchOption.AllDirectories) in .NET Framework's order: a folder's own files,
/// then each subfolder in turn (depth first). Any error fails the whole call, as in .NET.
pub(crate) fn all_files(dir: &str) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_string()];
    while !stack.is_empty() {
        let d = stack.remove(0);
        let subs = find(&d, "*", true)?;
        for (i, s) in subs.into_iter().enumerate() {
            stack.insert(i, s);
        }
        out.extend(find(&d, "*", false)?);
    }
    Ok(out)
}

pub(crate) fn dir_exists(p: &str) -> bool {
    !p.is_empty() && !has_illegal(p) && std::path::Path::new(p).is_dir()
}

pub(crate) fn file_exists(p: &str) -> bool {
    !p.is_empty() && !has_illegal(p) && std::path::Path::new(p).is_file()
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(combine("C:\\", "Games"), "C:\\Games");
        assert_eq!(combine("D:\\Lib", "steamapps"), "D:\\Lib\\steamapps");
        assert_eq!(combine("D:\\Lib", "E:\\x"), "E:\\x");
        assert_eq!(combine("D:\\Lib", ""), "D:\\Lib");
        assert_eq!(get_file_name("D:\\Games\\Hades"), "Hades");
        assert_eq!(get_extension("C:\\a\\cover.PNG"), ".PNG");
        assert_eq!(get_extension("C:\\a.b\\cover"), "");
        assert_eq!(get_extension("x."), "");
        assert_eq!(get_path_root("D:\\Games\\X"), "D:\\");
        assert_eq!(get_path_root("D:"), "D:");
        assert_eq!(get_path_root("\\\\nas\\share\\games\\x"), "\\\\nas\\share");
        assert_eq!(get_path_root("games\\x"), "");
        assert_eq!(lower_invariant("D:\\Games\\ÜBER İ"), "d:\\games\\über i");
        assert!(eq_ignore_case("steam:123", "STEAM:123"));
        assert!(eq_ignore_case("folder:straße", "FOLDER:STRAßE"));
        assert_eq!(escape_data_string("fn:4fe7:Fortnite ü"), "fn%3A4fe7%3AFortnite%20%C3%BC");
        assert_eq!(conv(&serde_json::json!(12)), "12");
        assert_eq!(conv(&serde_json::json!(true)), "True");
    }
}
