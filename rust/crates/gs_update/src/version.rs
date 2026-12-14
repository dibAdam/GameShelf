//! Version numbers like 3.1.0 (the repository's VERSION file, release tags like v3.1.0).

use std::fmt;

/// The VERSION file at the top of the repository, built into the program.
const VERSION_FILE: &str = include_str!("../../../../VERSION");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// "3.1.0", "v3.1.0" or "3" (= 3.0.0, how versions were written before). None for anything else.
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let mut parts = s.split('.');
        let mut n = [0u32; 3];
        for (i, slot) in n.iter_mut().enumerate() {
            match parts.next() {
                Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.len() <= 9 => *slot = p.parse().ok()?,
                None if i > 0 => break,
                _ => return None,
            }
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Version(n[0], n[1], n[2]))
    }

    /// This program's version.
    pub fn current() -> Version {
        Version::parse(VERSION_FILE).unwrap_or(Version(0, 0, 0))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_file_is_valid() {
        let v = Version::parse(VERSION_FILE).expect("VERSION must hold a version like 3.1.0");
        assert_eq!(v.to_string(), VERSION_FILE.trim(), "VERSION must be written as major.minor.patch");
        assert_eq!(Version::current(), v);
    }

    #[test]
    fn parses_and_orders() {
        assert_eq!(Version::parse("v3.1.2"), Some(Version(3, 1, 2)));
        assert_eq!(Version::parse(" 3.1.2\r\n"), Some(Version(3, 1, 2)));
        assert_eq!(Version::parse("3"), Some(Version(3, 0, 0)));
        assert_eq!(Version::parse("3.1"), Some(Version(3, 1, 0)));
        for bad in ["", "v", "3.", "3..1", "3.1.2.4", "3.1.x", "-3", "3.1.2-beta", "1234567890"] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
        assert!(Version(3, 1, 0) > Version(3, 0, 9));
        assert!(Version(3, 10, 0) > Version(3, 9, 0));
        assert!(Version(4, 0, 0) > Version(3, 99, 99));
    }
}
