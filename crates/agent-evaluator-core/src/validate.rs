//! Shared validation helpers for untrusted input.

use crate::error::{EvalError, Result};
use crate::limits::Limits;

/// Identifiers are opaque, but bounded and free of control characters.
pub fn check_id(field: &str, value: &str, limits: &Limits) -> Result<()> {
    if value.is_empty() {
        return Err(EvalError::event(format!("{field} must not be empty")));
    }
    if value.len() > limits.max_string_len {
        return Err(EvalError::event(format!(
            "{field} is {} bytes, limit is {}",
            value.len(),
            limits.max_string_len
        )));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(EvalError::event(format!(
            "{field} contains control characters"
        )));
    }
    Ok(())
}

pub fn check_string_len(field: &str, value: &str, limits: &Limits) -> Result<()> {
    if value.len() > limits.max_string_len {
        return Err(EvalError::event(format!(
            "{field} is {} bytes, limit is {}",
            value.len(),
            limits.max_string_len
        )));
    }
    Ok(())
}

/// Repository-relative paths only. Absolute paths, `..`, empty components,
/// NUL, backslashes and control characters are rejected. This keeps path
/// handling from escaping an intended root.
pub fn check_path(value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(EvalError::event("path must not be empty"));
    }
    if value.len() > 4096 {
        return Err(EvalError::event("path is too long"));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(EvalError::event(format!(
            "path {value:?} contains control characters"
        )));
    }
    if value.contains('\\') {
        return Err(EvalError::event(format!(
            "path {value:?} contains a backslash; use '/' separators"
        )));
    }
    let p = std::path::Path::new(value);
    if p.is_absolute() {
        return Err(EvalError::event(format!(
            "path {value:?} must be repository-relative"
        )));
    }
    for component in p.components() {
        use std::path::Component;
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(EvalError::event(format!(
                    "path {value:?} must not contain '..'"
                )))
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(EvalError::event(format!("path {value:?} must be relative")))
            }
        }
    }
    Ok(())
}

/// Git object names only. This is what makes passing a SHA to `git` safe.
pub fn check_sha(field: &str, value: &str) -> Result<()> {
    if !(7..=40).contains(&value.len()) || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(EvalError::event(format!(
            "{field} {value:?} is not a 7-40 character hexadecimal git object name"
        )));
    }
    Ok(())
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's
/// algorithm). No leap-second table; seconds may be 60 and are accepted.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parse an RFC3339-shaped timestamp into a UTC instant `(seconds, nanos)`.
/// Mixed UTC offsets are therefore comparable chronologically, not just
/// lexicographically. Returns None for an invalid date/time or offset.
pub fn timestamp_instant(value: &str) -> Option<(i64, u32)> {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        std::str::from_utf8(&bytes[r]).ok()?.parse::<i64>().ok()
    };
    let year = num(0..4)?;
    let month = num(5..7)?;
    let day = num(8..10)?;
    let hour = num(11..13)?;
    let minute = num(14..16)?;
    let second = num(17..19)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let rest = &value[19..];
    let (fraction, offset) = if let Some(stripped) = rest.strip_prefix('.') {
        let digits: String = stripped
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.is_empty() {
            return None;
        }
        let tail = &stripped[digits.len()..];
        (Some(digits), tail)
    } else {
        (None, rest)
    };
    let offset_seconds = match offset {
        "Z" | "z" => 0,
        o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) => {
            let oh: i64 = o[1..3].parse().ok()?;
            let om: i64 = o[4..6].parse().ok()?;
            if oh > 23 || om > 59 {
                return None;
            }
            let sign = if o.starts_with('-') { -1 } else { 1 };
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    let local = days * 86400 + hour * 3600 + minute * 60 + second;
    let nanos = match fraction {
        Some(d) => {
            let mut n = d.chars().take(9).collect::<String>();
            while n.len() < 9 {
                n.push('0');
            }
            n.parse::<u32>().ok()?
        }
        None => 0,
    };
    Some((local - offset_seconds, nanos))
}

/// RFC3339-shaped timestamp. The fixed prefix is required and the instant must
/// be parseable, so ordering can be chronological.
pub fn check_timestamp(value: &str) -> Result<()> {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return Err(EvalError::event(format!(
            "timestamp {value:?} is not RFC3339-shaped (expected YYYY-MM-DDTHH:MM:SSZ)"
        )));
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    let ok = digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b'T'
        && digits(11..13)
        && bytes[13] == b':'
        && digits(14..16)
        && bytes[16] == b':'
        && digits(17..19);
    if !ok {
        return Err(EvalError::event(format!(
            "timestamp {value:?} is not RFC3339-shaped (expected YYYY-MM-DDTHH:MM:SSZ)"
        )));
    }
    // Offset is required: Z, +HH:MM or -HH:MM.
    let rest = &value[19..];
    let offset_ok = rest == "Z"
        || rest == "z"
        || (rest.len() == 6
            && (rest.starts_with('+') || rest.starts_with('-'))
            && rest.as_bytes()[1..3].iter().all(u8::is_ascii_digit)
            && rest.as_bytes()[3] == b':'
            && rest.as_bytes()[4..6].iter().all(u8::is_ascii_digit));
    let fraction_ok = rest.starts_with('.')
        && rest
            .chars()
            .take_while(|c| *c == '.' || c.is_ascii_digit())
            .count()
            > 1
        && {
            let after = &rest[rest
                .chars()
                .take_while(|c| *c == '.' || c.is_ascii_digit())
                .count()..];
            after == "Z" || after == "z"
        };
    if !(offset_ok || fraction_ok) {
        return Err(EvalError::event(format!(
            "timestamp {value:?} must end with Z or a numeric UTC offset"
        )));
    }
    if timestamp_instant(value).is_none() {
        return Err(EvalError::event(format!(
            "timestamp {value:?} has an invalid date, time or offset"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_rooted() {
        assert!(check_path("src/main.rs").is_ok());
        assert!(check_path("./src/main.rs").is_ok());
        assert!(check_path("/etc/passwd").is_err());
        assert!(check_path("../escape").is_err());
        assert!(check_path("a/../../b").is_err());
        assert!(check_path("a\\b").is_err());
        assert!(check_path("a\0b").is_err());
    }

    #[test]
    fn shas_are_hex() {
        assert!(check_sha("sha", "a1d3c97").is_ok());
        assert!(check_sha("sha", "main").is_err());
        assert!(check_sha("sha", "--help").is_err());
        assert!(check_sha("sha", "12345").is_err());
    }

    #[test]
    fn timestamps_normalise_to_utc() {
        assert_eq!(
            timestamp_instant("2026-01-01T09:00:00+09:00"),
            timestamp_instant("2026-01-01T00:00:00Z")
        );
        assert!(
            timestamp_instant("2026-01-01T00:00:00Z").unwrap()
                < timestamp_instant("2026-01-01T00:00:01Z").unwrap()
        );
        assert!(timestamp_instant("2026-01-01T00:00:00.5Z").unwrap().1 > 0);
    }

    #[test]
    fn timestamps_are_rfc3339_shaped() {
        assert!(check_timestamp("2026-13-01T00:00:00Z").is_err());
        assert!(check_timestamp("2026-01-01T25:00:00Z").is_err());
        assert!(check_timestamp("2026-01-02T03:04:05Z").is_ok());
        assert!(check_timestamp("2026-01-02T03:04:05+09:00").is_ok());
        assert!(check_timestamp("2026-01-02T03:04:05.123Z").is_ok());
        assert!(check_timestamp("2026-01-02 03:04:05").is_err());
        assert!(check_timestamp("yesterday").is_err());
    }
}
