//! Canonical digests for audit and policy locking.
//!
//! A digest proves identity of bytes, not authenticity. Who owns the expected
//! digest is a separate trust decision (CLI `--policy-lock`, MCP `--locked`).

use sha2::{Digest, Sha256};

use crate::policy::Policy;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{:x}", h.finalize())
}

/// Canonical policy digest: SHA-256 over the canonical JSON of the parsed
/// policy. Two policies with the same meaning but different TOML formatting
/// produce the same digest; any semantic field change changes it.
pub fn policy_digest(policy: &Policy) -> String {
    match serde_json::to_vec(policy) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(_) => "sha256:unavailable".into(),
    }
}

/// Session input digest: canonical JSON of events (already sorted) and
/// caller-supplied evidence. Git facts are included when present.
pub fn input_digest(
    events: &[crate::event::Event],
    evidence: &[crate::evidence::Evidence],
    git: Option<&crate::context::GitContext>,
) -> String {
    #[derive(serde::Serialize)]
    struct Input<'a> {
        events: &'a [crate::event::Event],
        evidence: &'a [crate::evidence::Evidence],
        git: Option<Git<'a>>,
    }
    #[derive(serde::Serialize)]
    struct Git<'a> {
        head: &'a str,
        base: Option<&'a str>,
        branch: Option<&'a str>,
        changed: Vec<(&'a str, &'a str)>,
    }
    let git = git.map(|g| Git {
        head: &g.head_sha,
        base: g.base_sha.as_deref(),
        branch: g.branch.as_deref(),
        changed: g
            .changed_files
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect(),
    });
    match serde_json::to_vec(&Input {
        events,
        evidence,
        git,
    }) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(_) => "sha256:unavailable".into(),
    }
}

/// Normalise a user-supplied digest: bare 64 hex is accepted as sha256.
pub fn normalize_digest(value: &str) -> Option<String> {
    let v = value.trim();
    let hex = v.strip_prefix("sha256:").unwrap_or(v);
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("sha256:{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_format_and_normalisation() {
        let d = sha256_hex(b"abc");
        assert!(d.starts_with("sha256:"));
        assert_eq!(d.len(), 7 + 64);
        assert_eq!(normalize_digest(&d), Some(d.clone()));
        assert_eq!(normalize_digest(&d[7..]), Some(d));
        assert_eq!(normalize_digest("nope"), None);
    }

    #[test]
    fn policy_digest_is_stable_and_sensitive() {
        let a =
            Policy::from_toml_str("schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"o\"\n")
                .unwrap();
        let b =
            Policy::from_toml_str("schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"o\"\n")
                .unwrap();
        let c = Policy::from_toml_str(
            "schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"different\"\n",
        )
        .unwrap();
        assert_eq!(policy_digest(&a), policy_digest(&b));
        assert_ne!(policy_digest(&a), policy_digest(&c));
    }
}
