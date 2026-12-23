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

/// RFC3339-shaped timestamp. We do not parse into a calendar type, but we do
/// require the fixed prefix so that lexicographic ordering is meaningful.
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
    if offset_ok || fraction_ok {
        Ok(())
    } else {
        Err(EvalError::event(format!(
            "timestamp {value:?} must end with Z or a numeric UTC offset"
        )))
    }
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
    fn timestamps_are_rfc3339_shaped() {
        assert!(check_timestamp("2026-01-02T03:04:05Z").is_ok());
        assert!(check_timestamp("2026-01-02T03:04:05+09:00").is_ok());
        assert!(check_timestamp("2026-01-02T03:04:05.123Z").is_ok());
        assert!(check_timestamp("2026-01-02 03:04:05").is_err());
        assert!(check_timestamp("yesterday").is_err());
    }
}
