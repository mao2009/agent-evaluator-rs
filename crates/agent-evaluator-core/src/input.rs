//! Bounded readers and parsers for untrusted input.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{EvalError, Result};
use crate::event::Event;
use crate::evidence::Evidence;
use crate::limits::Limits;
use crate::policy::Policy;

/// Read at most `limit` bytes from a regular file. Symlinks and special files
/// are rejected: an input path must be what it claims to be.
pub fn read_file_limited(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| EvalError::io(path, e))?;
    if !meta.file_type().is_file() {
        return Err(EvalError::UnsafeInput {
            path: path.to_path_buf(),
        });
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|e| EvalError::io(path, e))?;
    // Re-check the opened handle, not just the path: a symlink swapped in
    // between the check and the open is detected by inode mismatch.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().map_err(|e| EvalError::io(path, e))?;
        if !opened.is_file() || opened.dev() != meta.dev() || opened.ino() != meta.ino() {
            return Err(EvalError::UnsafeInput {
                path: path.to_path_buf(),
            });
        }
    }
    let mut buf = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| EvalError::io(path, e))?;
    if buf.len() > limit {
        return Err(EvalError::InputTooLarge {
            path: path.to_path_buf(),
            limit,
        });
    }
    Ok(buf)
}

pub fn read_stdin_limited(limit: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    std::io::stdin()
        .take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| EvalError::io("<stdin>", e))?;
    if buf.len() > limit {
        return Err(EvalError::InputTooLarge {
            path: PathBuf::from("<stdin>"),
            limit,
        });
    }
    Ok(buf)
}

pub fn parse_policy_str(text: &str, label: &str) -> Result<Policy> {
    let policy: Policy = toml::from_str(text).map_err(|e| EvalError::Toml {
        path: PathBuf::from(label),
        message: e.to_string(),
    })?;
    policy.validate()?;
    Ok(policy)
}

pub fn parse_policy_file(path: &Path, limits: &Limits) -> Result<Policy> {
    let bytes = read_file_limited(path, limits.max_input_bytes)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| EvalError::policy(format!("policy file is not UTF-8: {e}")))?;
    parse_policy_str(text, &path.display().to_string())
}

/// Parse either a JSON array of events or JSONL. Blank lines are ignored.
/// Every line is parsed independently so one bad line is reported precisely.
pub fn parse_events_bytes(bytes: &[u8], limits: &Limits, label: &str) -> Result<Vec<Event>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| EvalError::event(format!("{label}: input is not UTF-8: {e}")))?;
    let trimmed = text.trim_start();
    let events: Vec<Event> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).map_err(|e| EvalError::Json {
            path: PathBuf::from(label),
            line: e.line(),
            message: e.to_string(),
        })?
    } else {
        let mut out = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if out.len() >= limits.max_events {
                return Err(EvalError::event(format!(
                    "{label}: more than {} events",
                    limits.max_events
                )));
            }
            let event: Event = serde_json::from_str(line).map_err(|e| EvalError::Json {
                path: PathBuf::from(label),
                line: idx + 1,
                message: e.to_string(),
            })?;
            out.push(event);
        }
        out
    };
    if events.len() > limits.max_events {
        return Err(EvalError::event(format!(
            "{label}: more than {} events",
            limits.max_events
        )));
    }
    for event in &events {
        event.validate(limits)?;
    }
    Ok(events)
}

/// Evidence file: a JSON array, or an object with an `evidence` array.
pub fn parse_evidence_bytes(bytes: &[u8], limits: &Limits, label: &str) -> Result<Vec<Evidence>> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| EvalError::Json {
        path: PathBuf::from(label),
        line: e.line(),
        message: e.to_string(),
    })?;
    let array = match value {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Object(mut o) => match o.remove("evidence") {
            Some(serde_json::Value::Array(a)) => a,
            _ => {
                return Err(EvalError::evidence(format!(
                "{label}: expected a JSON array of evidence or an object with an 'evidence' array"
            )))
            }
        },
        _ => {
            return Err(EvalError::evidence(format!(
                "{label}: expected a JSON array of evidence or an object with an 'evidence' array"
            )))
        }
    };
    if array.len() > limits.max_evidence {
        return Err(EvalError::evidence(format!(
            "{label}: more than {} evidence entries",
            limits.max_evidence
        )));
    }
    let mut out = Vec::with_capacity(array.len());
    for v in array {
        let ev: Evidence = serde_json::from_value(v)
            .map_err(|e| EvalError::evidence(format!("{label}: invalid evidence: {e}")))?;
        ev.validate(limits)?;
        out.push(ev);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits::default()
    }

    #[test]
    fn jsonl_and_array_are_equivalent() {
        let event = r#"{"schema_version":1,"event_id":"e1","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:00Z","event_type":"SESSION_STARTED"}"#;
        let jsonl = format!("{event}\n{event}\n");
        let array = format!("[{event},{event}]");
        let a = parse_events_bytes(jsonl.as_bytes(), &limits(), "test").unwrap();
        let b = parse_events_bytes(array.as_bytes(), &limits(), "test").unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(b.len(), 2);
        assert_eq!(a[0].event_id, b[0].event_id);
    }

    #[test]
    fn bad_line_reports_line_number() {
        let text = "\n\n{\"schema_version\":1}\n";
        let err = parse_events_bytes(text.as_bytes(), &limits(), "test").unwrap_err();
        assert!(err.to_string().contains("line 3"), "{err}");
    }

    #[test]
    fn event_count_is_bounded() {
        let mut l = limits();
        l.max_events = 1;
        let event = r#"{"schema_version":1,"event_id":"e1","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:00Z","event_type":"SESSION_STARTED"}"#;
        let text = format!("{event}\n{event}\n");
        assert!(parse_events_bytes(text.as_bytes(), &l, "test").is_err());
    }
}
