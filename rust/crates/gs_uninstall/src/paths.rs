//! Windows path text helpers that behave like .NET's Path class (GetFullPath, GetDirectoryName, GetFileName,
//! GetPathRoot) and string.Equals/StartsWith with OrdinalIgnoreCase. Pure string work: nothing here touches
//! the disk, so every rule can be unit-tested.

/// The simple upper-case form of a character (what OrdinalIgnoreCase compares).
fn up(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn fold(s: &str) -> String {
    s.chars().map(up).collect()
}

/// string.Equals(a, b, StringComparison.OrdinalIgnoreCase)
pub fn eq_ci(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// a.StartsWith(b, StringComparison.OrdinalIgnoreCase)
pub fn starts_with_ci(a: &str, b: &str) -> bool {
    fold(a).starts_with(&fold(b))
}

/// a.EndsWith(b, StringComparison.OrdinalIgnoreCase)
pub fn ends_with_ci(a: &str, b: &str) -> bool {
    fold(a).ends_with(&fold(b))
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

fn has_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Path.GetPathRoot: "C:\" for "C:\x", "C:" for "C:x", "\\server\share" for UNC paths, "\" for "\x", "" for "x".
pub fn path_root(p: &str) -> String {
    if has_drive(p) {
        if p.len() > 2 && is_sep(p.as_bytes()[2] as char) {
            return p[..3].to_string();
        }
        return p[..2].to_string();
    }
    let ch: Vec<char> = p.chars().collect();
    if ch.len() >= 2 && is_sep(ch[0]) && is_sep(ch[1]) {
        // \\server\share
        let mut seps = 0;
        let mut end = ch.len();
        for (i, c) in ch.iter().enumerate().skip(2) {
            if is_sep(*c) {
                seps += 1;
                if seps == 2 {
                    end = i;
                    break;
                }
            }
        }
        return ch[..end].iter().collect();
    }
    if !ch.is_empty() && is_sep(ch[0]) {
        return ch[0].to_string();
    }
    String::new()
}

/// Path.GetFileName: the part after the last separator ("" for "C:\").
pub fn file_name(p: &str) -> String {
    let start = p
        .rfind(is_sep)
        .map(|i| i + 1)
        .unwrap_or(if has_drive(p) { 2 } else { 0 });
    p[start..].to_string()
}

/// Path.GetFileNameWithoutExtension
pub fn file_stem(p: &str) -> String {
    let n = file_name(p);
    match n.rfind('.') {
        Some(i) => n[..i].to_string(),
        None => n,
    }
}

/// Path.GetDirectoryName: None for a root (or nothing), the root with its separator for a top-level item
/// ("C:\x" -> "C:\"), otherwise everything before the last separator.
pub fn dir_name(p: &str) -> Option<String> {
    if p.is_empty() {
        return None;
    }
    let root = path_root(p);
    if p.len() <= root.len() {
        return None;
    }
    match p.rfind(is_sep) {
        Some(i) if i >= root.len() => {
            let mut j = i;
            let b = p.as_bytes();
            while j > root.len() && is_sep(b[j - 1] as char) {
                j -= 1;
            }
            Some(p[..j].to_string())
        }
        _ => Some(root),
    }
}

/// Path.Combine for two parts (the second wins when it is rooted).
pub fn combine(a: &str, b: &str) -> String {
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }
    if !path_root(b).is_empty() {
        return b.to_string();
    }
    if a.ends_with(is_sep) || a.ends_with(':') {
        format!("{a}{b}")
    } else {
        format!("{a}\\{b}")
    }
}

/// Path.GetFullPath for absolute paths: separators become "\", "." and ".." are resolved, doubled separators
/// collapse and trailing dots/spaces go from the last part.
///
/// Unlike .NET this never resolves against the current directory: relative ("x", "\x") and drive-relative
/// ("C:x") paths give None, and a bare drive ("C:") means its root. In version 2, `Full(@"C:\")` trimmed the
/// backslash and then resolved "C:" to the *current directory*, so a drive root could be checked (and
/// deleted) as if it were some other folder.
pub fn get_full_path(p: &str) -> Option<String> {
    if p.is_empty() {
        return None;
    }
    // Path.GetFullPath rejects these (and ':' anywhere but after the drive letter)
    if p.chars()
        .any(|c| (c as u32) < 32 || matches!(c, '"' | '<' | '>' | '|' | '*' | '?'))
    {
        return None;
    }
    let (root, rest): (String, &str) = if has_drive(p) {
        if p.len() == 2 {
            (format!("{}\\", &p[..2]), "")
        } else if is_sep(p.as_bytes()[2] as char) {
            (format!("{}\\", &p[..2]), &p[3..])
        } else {
            return None; // C:x is relative to the drive's current directory
        }
    } else if p.starts_with("\\\\")
        || p.starts_with("//")
        || p.starts_with("\\/")
        || p.starts_with("/\\")
    {
        let r = path_root(p);
        let parts: Vec<&str> = r[2..].split(is_sep).collect();
        if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
            return None; // "\\server" alone isn't a path
        }
        (format!("\\\\{}\\{}", parts[0], parts[1]), &p[r.len()..])
    } else {
        return None;
    };
    if rest.contains(':') {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = rest.split(is_sep).collect();
    let n = segs.len();
    for (i, s) in segs.into_iter().enumerate() {
        match s {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => {
                let s = if i == n - 1 {
                    s.trim_end_matches(['.', ' '])
                } else {
                    s
                };
                if !s.is_empty() {
                    out.push(s);
                }
            }
        }
    }
    let mut r = root;
    if r.starts_with("\\\\") {
        for s in out {
            r.push('\\');
            r.push_str(s);
        }
    } else {
        r.push_str(&out.join("\\"));
    }
    Some(r)
}

/// Uninstaller.Full: trimmed, made absolute, no trailing backslash ("C:\" becomes "C:").
pub fn full(p: &str) -> Option<String> {
    let t = p.trim().trim_end_matches(['\\', '/']);
    let t = if t.len() == 2 && has_drive(t) {
        format!("{t}\\")
    } else {
        t.to_string()
    };
    get_full_path(&t).map(|f| f.trim_end_matches('\\').to_string())
}

/// Same folder (case ignored, after making both full).
pub fn same(a: &str, b: &str) -> bool {
    match (full(a), full(b)) {
        (Some(x), Some(y)) => eq_ci(&x, &y),
        (None, None) => true, // string.Equals(null, null)
        _ => false,
    }
}

/// True if `inner` is `outer` itself or somewhere inside it.
pub fn is_inside(inner: &str, outer: &str) -> bool {
    let (Some(i), Some(o)) = (full(inner), full(outer)) else {
        return false;
    };
    eq_ci(&i, &o) || starts_with_ci(&i, &format!("{o}\\"))
}

/// Turns a path into the "\\?\" form when it is long, so Win32 calls work past 260 characters.
pub fn long_form(p: &str) -> String {
    if p.len() < 240 || p.starts_with("\\\\?\\") {
        return p.to_string();
    }
    if let Some(unc) = p.strip_prefix("\\\\") {
        return format!("\\\\?\\UNC\\{unc}");
    }
    format!("\\\\?\\{p}")
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn full_paths() {
        assert_eq!(full("C:\\").as_deref(), Some("C:"));
        assert_eq!(full("c:").as_deref(), Some("c:"));
        assert_eq!(
            full("  D:\\Games\\Foo\\  ").as_deref(),
            Some("D:\\Games\\Foo")
        );
        assert_eq!(full("D:/Games/Foo/").as_deref(), Some("D:\\Games\\Foo"));
        assert_eq!(full("C:\\x\\..\\..\\..\\y").as_deref(), Some("C:\\y"));
        assert_eq!(full("C:\\a\\\\b").as_deref(), Some("C:\\a\\b"));
        assert_eq!(full("C:\\a\\.\\b").as_deref(), Some("C:\\a\\b"));
        assert_eq!(full("C:\\foo. ").as_deref(), Some("C:\\foo"));
        assert_eq!(full("C:\\foo. \\bar").as_deref(), Some("C:\\foo. \\bar"));
        assert_eq!(full("\\\\srv\\sh\\x\\..").as_deref(), Some("\\\\srv\\sh"));
        assert_eq!(
            full("\\\\srv\\sh\\..\\..\\x").as_deref(),
            Some("\\\\srv\\sh\\x")
        );
        // never relative to the current directory
        assert_eq!(full("C:foo"), None);
        assert_eq!(full("\\foo"), None);
        assert_eq!(full("foo"), None);
        assert_eq!(full(""), None);
        assert_eq!(full("   "), None);
        assert_eq!(full("\\\\srv"), None);
        // what .NET's GetFullPath refuses
        assert_eq!(full("C:\\a*b"), None);
        assert_eq!(full("C:\\a?b"), None);
        assert_eq!(full("C:\\a:b"), None);
        assert_eq!(full("C:\\a<b"), None);
        assert_eq!(full("C:\\a\"b"), None);
        assert_eq!(full("\\\\?\\C:\\x"), None);
    }

    #[test]
    fn inside() {
        assert!(is_inside("D:\\Games\\Foo", "D:\\Games"));
        assert!(is_inside("d:\\games\\foo\\bar.exe", "D:\\GAMES\\FOO"));
        assert!(is_inside("D:\\Games", "D:\\Games\\"));
        assert!(!is_inside("D:\\Games", "D:\\Games\\Foo"));
        assert!(
            !is_inside("D:\\Games2", "D:\\Games"),
            "a longer name isn't inside"
        );
        assert!(
            !is_inside("D:\\Games\\..\\Other", "D:\\Games"),
            ".. is resolved"
        );
        assert!(
            is_inside("D:\\anything", "D:\\"),
            "everything on a drive is inside its root"
        );
        assert!(!is_inside("D:\\x", "E:\\"));
        assert!(!is_inside("relative", "D:\\"));
        assert!(!is_inside("steam://rungameid/1", "D:\\"));
        assert!(same("D:\\Games\\", "d:/games"));
        assert!(!same("D:\\Games", "D:\\Games2"));
    }

    #[test]
    fn names() {
        assert_eq!(file_name("C:\\a\\b.exe"), "b.exe");
        assert_eq!(file_name("C:\\"), "");
        assert_eq!(file_name("C:"), "");
        assert_eq!(file_stem("C:\\a\\b.c.exe"), "b.c");
        assert_eq!(dir_name("C:\\a\\b"), Some("C:\\a".into()));
        assert_eq!(dir_name("C:\\a"), Some("C:\\".into()));
        assert_eq!(dir_name("C:\\"), None);
        assert_eq!(dir_name("C:"), None);
        assert_eq!(dir_name("\\\\srv\\sh\\x"), Some("\\\\srv\\sh".into()));
        assert_eq!(dir_name("\\\\srv\\sh"), None);
        assert_eq!(path_root("\\\\srv\\sh\\x"), "\\\\srv\\sh");
        assert_eq!(path_root("C:\\x"), "C:\\");
        assert_eq!(path_root("C:"), "C:");
        assert_eq!(combine("C:\\a", "b"), "C:\\a\\b");
        assert_eq!(combine("C:\\a\\", "b"), "C:\\a\\b");
        assert_eq!(combine("C:\\a", "D:\\b"), "D:\\b");
        assert!(eq_ci("Straße", "STRAßE"));
        assert!(starts_with_ci("C:\\GAMES\\x", "c:\\games\\"));
        assert!(ends_with_ci("a.LNK", ".lnk"));
    }
}
