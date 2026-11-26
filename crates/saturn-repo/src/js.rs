//! The few JavaScript semantics the TS reference leans on (String(), JSON.stringify, Date.parse, parseFloat,
//! UTF-16 slicing), so ported code can keep the same behaviour without restating them at every call site.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

pub fn number(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if f.fract() == 0.0 && f.abs() < 1e21 {
        return format!("{f:.0}");
    }
    format!("{f}")
}

/// JSON.parse turns 12.0 into 12, so a re-stringified value must not grow a ".0".
fn normalized(v: &Value) -> Value {
    match v {
        Value::Number(n) if !n.is_i64() && !n.is_u64() => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => {
                Value::from(f as i64)
            }
            _ => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(normalized).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, v)| (k.clone(), normalized(v))).collect())
        }
        _ => v.clone(),
    }
}

pub fn stringify(v: &Value) -> String {
    serde_json::to_string(&normalized(v)).unwrap_or_default()
}

pub fn stringify_pretty(v: &Value) -> String {
    serde_json::to_string_pretty(&normalized(v)).unwrap_or_default()
}

pub fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// String(v), with undefined and null already handled by the caller's `?? ""`.
pub fn string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map(number).unwrap_or_else(|| n.to_string()),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(v ?? "")`.
pub fn string_or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => string(v),
    }
}

/// Like `s.slice(0, n)`, counting characters instead of UTF-16 units.
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Number.parseFloat: the longest numeric prefix after leading whitespace.
pub fn parse_float(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    if t[i..].starts_with("Infinity") {
        return Some(if b.first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let mut n = digits(&mut i);
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        let frac = digits(&mut j);
        if n + frac > 0 {
            n += frac;
            i = j;
        }
    }
    if n == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if digits(&mut j) > 0 {
            i = j;
        }
    }
    t[..i].parse().ok()
}

/// Date.parse for the shapes logs use: RFC 3339/ISO 8601 (date-only is UTC, date-time without zone is local
/// time, as in JS) and RFC 2822. Milliseconds since the epoch.
pub fn date_parse(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis() as f64);
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
    ] {
        if let Ok(d) = DateTime::parse_from_str(s, f) {
            return Some(d.timestamp_millis() as f64);
        }
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.fZ", "%Y-%m-%dT%H:%MZ"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Some(Utc.from_utc_datetime(&d).timestamp_millis() as f64);
        }
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Local
                .from_local_datetime(&d)
                .earliest()
                .map(|d| d.timestamp_millis() as f64);
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d
            .and_hms_opt(0, 0, 0)
            .map(|d| Utc.from_utc_datetime(&d).timestamp_millis() as f64);
    }
    DateTime::parse_from_rfc2822(s)
        .ok()
        .map(|d| d.timestamp_millis() as f64)
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behaves_like_js() {
        assert_eq!(parse_float("4.20%"), Some(4.2));
        assert_eq!(parse_float(" .5x"), Some(0.5));
        assert_eq!(parse_float("--"), None);
        assert_eq!(parse_float("1e3MB"), Some(1000.0));
        assert_eq!(number(12.0), "12");
        assert_eq!(number(1.5), "1.5");
        assert_eq!(
            stringify(&serde_json::json!({"a": 12.0, "b": [1.5]})),
            r#"{"a":12,"b":[1.5]}"#
        );
        assert_eq!(string(&serde_json::json!(["a", null, 1])), "a,,1");
        assert_eq!(
            date_parse("2026-11-25T07:00:00Z"),
            Some(1_795_590_000_000.0)
        );
        assert_eq!(date_parse("2026-11-25"), Some(1_795_564_800_000.0));
        assert_eq!(date_parse("nope"), None);
    }
}
