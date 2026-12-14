//! .NET JavaScriptSerializer dates: "\/Date(1702400000000)\/" (milliseconds since 1970-01-01 UTC).
//! serde_json reads the "\/" escape as "/", so values arrive as "/Date(ms)/"; on writing,
//! `escape_for_dotnet` puts the backslashes back, which .NET needs to recognise a date.

use chrono::{DateTime, TimeZone, Utc};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serializer};
use std::sync::OnceLock;

/// DateTime.MinValue (0001-01-01), what .NET writes for a date that was never set.
pub fn min_value() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(1, 1, 1, 0, 0, 0).unwrap()
}

pub fn to_dotnet(d: &DateTime<Utc>) -> String {
    format!("/Date({})/", d.timestamp_millis())
}

/// Reads "/Date(ms)/", "/Date(ms+hhmm)/" (the offset only says how it was displayed; ms is UTC)
/// or an ISO-8601 date.
pub fn parse(s: &str) -> Option<DateTime<Utc>> {
    let t = s.trim();
    if let Some(inner) = t.strip_prefix("/Date(").and_then(|x| x.strip_suffix(")/")) {
        // the millisecond count may be followed by a +hhmm / -hhmm offset
        let digits_end = inner
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '+' || *c == '-')
            .map(|(i, _)| i)
            .unwrap_or(inner.len());
        let ms: i64 = inner[..digits_end].parse().ok()?;
        return Utc.timestamp_millis_opt(ms).single();
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.with_timezone(&Utc));
    }
    None
}

/// Puts the "\/" back around every date in serde_json output: "/Date(123)/" -> "\/Date(123)\/".
pub fn escape_for_dotnet(json: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#""/Date\((-?\d+)\)/""#).unwrap());
    re.replace_all(json, r#""\/Date($1)\/""#).into_owned()
}

pub mod req {
    use super::*;
    pub fn serialize<S: Serializer>(d: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&to_dotnet(d))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let v = Option::<String>::deserialize(d)?;
        Ok(v.as_deref().and_then(parse).unwrap_or_else(min_value))
    }
}

pub mod opt {
    use super::*;
    pub fn serialize<S: Serializer>(d: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        match d {
            Some(d) => s.serialize_str(&to_dotnet(d)),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        let v = Option::<String>::deserialize(d)?;
        Ok(v.as_deref().and_then(parse))
    }
}
