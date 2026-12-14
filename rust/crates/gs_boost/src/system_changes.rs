//! Every change GameShelf makes to Windows is written down here, so it can be undone exactly (by turning the
//! setting off, or by going back to an older GameShelf version). %LOCALAPPDATA%\GameShelf\system-changes.json,
//! in the format .NET's JavaScriptSerializer wrote in version 2:
//! `{"GpuPrefsAdded":["C:\\Games\\x.exe"],"PowerModeBefore":null,"PowerBoostActive":false}`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemChanges {
    /// exe paths we set to "High performance"
    pub gpu_prefs_added: Vec<String>,
    /// the power mode to go back to after playing (a GUID, "D" format)
    pub power_mode_before: Option<String>,
    pub power_boost_active: bool,
}

static GATE: Mutex<()> = Mutex::new(());

impl SystemChanges {
    pub fn file_path() -> PathBuf {
        gs_core::store::dir().join("system-changes.json")
    }

    /// The saved changes (empty when the file is missing or unreadable).
    pub fn load() -> SystemChanges {
        Self::load_from(&Self::file_path())
    }

    pub fn save(&self) {
        self.save_to(&Self::file_path());
    }

    pub fn load_from(path: &Path) -> SystemChanges {
        let _g = GATE.lock();
        if !path.is_file() {
            return SystemChanges::default();
        }
        match std::fs::read(path) {
            Ok(bytes) => Self::parse(&bytes).unwrap_or_default(),
            Err(_) => SystemChanges::default(),
        }
    }

    pub fn save_to(&self, path: &Path) {
        let _g = GATE.lock();
        // File.WriteAllText: UTF-8 without a byte-order mark
        if let Err(e) = std::fs::write(path, self.to_json()) {
            gs_core::log::err("SystemChanges.Save", &e);
        }
    }

    /// Reads what JavaScriptSerializer wrote (property names in any case, missing ones keep their defaults,
    /// null lists read as empty).
    pub fn parse(bytes: &[u8]) -> Option<SystemChanges> {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
        let v: Value = serde_json::from_slice(bytes).ok()?;
        let obj = match v {
            Value::Object(o) => o,
            Value::Null => return Some(SystemChanges::default()),
            _ => return None,
        };
        let mut ch = SystemChanges::default();
        for (k, v) in obj {
            match k.to_ascii_lowercase().as_str() {
                "gpuprefsadded" => match v {
                    Value::Array(a) => {
                        ch.gpu_prefs_added = a.into_iter().filter_map(|x| x.as_str().map(str::to_string)).collect()
                    }
                    Value::Null => {}
                    _ => return None,
                },
                "powermodebefore" => match v {
                    Value::String(s) => ch.power_mode_before = Some(s),
                    Value::Null => ch.power_mode_before = None,
                    _ => return None,
                },
                "powerboostactive" => match v {
                    Value::Bool(b) => ch.power_boost_active = b,
                    _ => return None,
                },
                _ => {}
            }
        }
        Some(ch)
    }

    /// The text JavaScriptSerializer.Serialize produced for this class.
    pub fn to_json(&self) -> String {
        let mut s = String::from("{\"GpuPrefsAdded\":[");
        for (i, p) in self.gpu_prefs_added.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            js_string(&mut s, p);
        }
        s.push_str("],\"PowerModeBefore\":");
        match &self.power_mode_before {
            Some(p) => js_string(&mut s, p),
            None => s.push_str("null"),
        }
        s.push_str(",\"PowerBoostActive\":");
        s.push_str(if self.power_boost_active { "true" } else { "false" });
        s.push('}');
        s
    }
}

/// A JSON string the way JavaScriptSerializer escapes it (HttpUtility.JavaScriptStringEncode rules).
fn js_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || matches!(c, '\'' | '<' | '>' | '&' | '\u{85}' | '\u{2028}' | '\u{2029}') => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotnet_format_round_trip() {
        let ch = SystemChanges {
            gpu_prefs_added: vec![r"C:\Games\Tom's <Game>\a&b.exe".into(), "D:\\x.exe".into()],
            power_mode_before: Some("00000000-0000-0000-0000-000000000000".into()),
            power_boost_active: true,
        };
        let j = ch.to_json();
        assert_eq!(
            j,
            r#"{"GpuPrefsAdded":["C:\\Games\\Tom\u0027s \u003cGame\u003e\\a\u0026b.exe","D:\\x.exe"],"PowerModeBefore":"00000000-0000-0000-0000-000000000000","PowerBoostActive":true}"#
        );
        assert_eq!(SystemChanges::parse(j.as_bytes()), Some(ch));
        let empty = SystemChanges::default().to_json();
        assert_eq!(empty, r#"{"GpuPrefsAdded":[],"PowerModeBefore":null,"PowerBoostActive":false}"#);
    }

    #[test]
    fn lenient_reading() {
        let ch = SystemChanges::parse(b"\xEF\xBB\xBF{\"gpuprefsadded\":null,\"PowerBoostActive\":true,\"Other\":1}").unwrap();
        assert!(ch.gpu_prefs_added.is_empty() && ch.power_boost_active && ch.power_mode_before.is_none());
        assert!(SystemChanges::parse(b"not json").is_none());
        let dir = std::env::temp_dir().join(format!("gs_boost_sc_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("system-changes.json");
        let _ = std::fs::remove_file(&p);
        assert_eq!(SystemChanges::load_from(&p), SystemChanges::default());
        std::fs::write(&p, "garbage").unwrap();
        assert_eq!(SystemChanges::load_from(&p), SystemChanges::default());
        let ch = SystemChanges { gpu_prefs_added: vec!["C:\\g.exe".into()], ..Default::default() };
        ch.save_to(&p);
        assert_eq!(SystemChanges::load_from(&p), ch);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
