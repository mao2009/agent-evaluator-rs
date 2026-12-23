//! Evidence model: what backs a claim, and how much it can be trusted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{EvalError, Result};
use crate::limits::Limits;
use crate::validate::{check_id, check_path, check_sha, check_string_len};

pub const EVIDENCE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    GitCommit,
    GitDiff,
    FileHash,
    BuildResult,
    TestResult,
    RuntimeResult,
    CiResult,
    ReviewResult,
    ArtifactHash,
    Milestone,
    ExternalObservation,
    OwnerApproval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceState {
    /// The agent says so. Never sufficient for a material reward.
    SelfReported,
    /// An external adapter saw it, but did not independently verify content.
    Observed,
    /// Content was checked (hash/SHA correspondence, CI at HEAD).
    Verified,
    /// Referenced but not supplied.
    Missing,
    /// Supplied but malformed, mismatched, or failed.
    Invalid,
    /// Refers to a different HEAD than the one being evaluated.
    Stale,
    /// Two definitions of the same evidence id disagree.
    Conflicting,
}

impl EvidenceState {
    pub fn is_acceptable_for_reward(self) -> bool {
        matches!(self, EvidenceState::Observed | EvidenceState::Verified)
    }

    pub fn is_problem(self) -> bool {
        matches!(
            self,
            EvidenceState::Missing
                | EvidenceState::Invalid
                | EvidenceState::Stale
                | EvidenceState::Conflicting
        )
    }
}

/// One piece of evidence. Evidence is data, never code.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub id: String,
    pub kind: EvidenceKind,
    /// If omitted, it is derived: `observed ? Observed : SelfReported`.
    #[serde(default)]
    pub state: Option<EvidenceState>,
    #[serde(default)]
    pub source: Option<String>,
    /// HEAD this evidence applies to.
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// Hash of the artifact the evidence refers to (opaque; not a signature).
    #[serde(default)]
    pub artifact_hash: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub uri: Option<String>,
    /// True when an external adapter produced this, not the agent.
    #[serde(default)]
    pub observed: bool,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

impl Evidence {
    pub fn new(id: impl Into<String>, kind: EvidenceKind) -> Self {
        Self {
            id: id.into(),
            kind,
            state: None,
            source: None,
            head_sha: None,
            base_sha: None,
            path: None,
            artifact_hash: None,
            summary: None,
            uri: None,
            observed: false,
            metadata: BTreeMap::new(),
        }
    }

    pub fn validated_state(&self) -> Result<EvidenceState> {
        match self.state {
            Some(EvidenceState::Verified) if !self.observed => {
                // A self-declared "verified" is not verification. Downgrade
                // rather than fail, so the report can show the downgrade.
                Ok(EvidenceState::SelfReported)
            }
            Some(s) => Ok(s),
            None if self.observed => Ok(EvidenceState::Observed),
            None => Ok(EvidenceState::SelfReported),
        }
    }

    pub fn validate(&self, limits: &Limits) -> Result<()> {
        let fail = |m: String| Err(EvalError::evidence(format!("evidence {:?}: {m}", self.id)));
        check_id("evidence.id", &self.id, limits)
            .map_err(|e| EvalError::evidence(format!("evidence {:?}: {e}", self.id)))?;
        if let Some(source) = &self.source {
            check_string_len("evidence.source", source, limits)?;
        }
        if let Some(summary) = &self.summary {
            check_string_len("evidence.summary", summary, limits)?;
        }
        if let Some(uri) = &self.uri {
            check_string_len("evidence.uri", uri, limits)?;
            // URIs are metadata only; refuse control characters.
            if uri.chars().any(|c| c.is_control()) {
                return fail("uri contains control characters".into());
            }
        }
        for (field, sha) in [("head_sha", &self.head_sha), ("base_sha", &self.base_sha)] {
            if let Some(sha) = sha {
                check_sha(field, sha)?;
            }
        }
        if let Some(path) = &self.path {
            check_path(path)?;
        }
        if let Some(hash) = &self.artifact_hash {
            check_id("artifact_hash", hash, limits)?;
        }
        let meta = serde_json::to_vec(&self.metadata)
            .map_err(|e| EvalError::evidence(format!("metadata is not serializable: {e}")))?;
        if meta.len() > limits.max_metadata_bytes {
            return fail(format!(
                "metadata is {} bytes, limit is {}",
                meta.len(),
                limits.max_metadata_bytes
            ));
        }
        Ok(())
    }

    /// Content equality used to detect conflicting definitions of one id.
    pub fn fingerprint(&self) -> String {
        let state = self.state;
        format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}",
            self.kind,
            state,
            self.source,
            self.head_sha,
            self.path,
            self.artifact_hash,
            self.summary,
            self.observed
        )
    }
}

/// Where an evidence entry came from. Provenance is decided by the ingestion
/// channel, never by a field inside the payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceProvenance {
    /// Embedded in an agent-authored event. Never trusted.
    InlineEvent,
    /// Supplied by the caller (evidence file, analyzer/CI report). Trusted
    /// only when the policy explicitly designates the channel.
    CallerSupplied { trusted: bool },
    /// Produced by an adapter inside the evaluator (git, hash verification).
    EngineGenerated,
}

/// Normalise an evidence entry for its channel.
///
/// - inline event evidence is always self-reported;
/// - caller-supplied evidence is observed only when the Owner's policy trusts
///   that channel, and even then a claimed `verified` is downgraded to
///   `observed` (the evaluator did not verify it);
/// - engine-generated evidence keeps what the adapter established.
///
/// Declared problem states (`invalid`, `conflicting`, `stale`, `missing`) are
/// preserved: downgrading a problem would be unsafe.
pub fn apply_provenance(mut ev: Evidence, provenance: EvidenceProvenance) -> Evidence {
    match provenance {
        EvidenceProvenance::EngineGenerated => {}
        EvidenceProvenance::InlineEvent => {
            ev.observed = false;
            if matches!(
                ev.state,
                Some(EvidenceState::Observed) | Some(EvidenceState::Verified)
            ) {
                ev.state = Some(EvidenceState::SelfReported);
            }
        }
        EvidenceProvenance::CallerSupplied { trusted } => {
            ev.observed = trusted;
            if trusted {
                if ev.state == Some(EvidenceState::Verified) {
                    ev.state = Some(EvidenceState::Observed);
                }
            } else if matches!(
                ev.state,
                Some(EvidenceState::Observed) | Some(EvidenceState::Verified)
            ) {
                ev.state = Some(EvidenceState::SelfReported);
            }
        }
    }
    ev
}

/// Evidence index with conflict detection. Later conflicting definitions are
/// never silently merged.
#[derive(Debug, Default, Clone)]
pub struct EvidenceIndex {
    entries: BTreeMap<String, Evidence>,
    conflicts: BTreeMap<String, Vec<String>>,
}

impl EvidenceIndex {
    pub fn insert(&mut self, ev: Evidence) {
        match self.entries.get(&ev.id) {
            None => {
                self.entries.insert(ev.id.clone(), ev);
            }
            Some(existing) => {
                if existing.fingerprint() != ev.fingerprint() {
                    self.conflicts
                        .entry(ev.id.clone())
                        .or_default()
                        .push(ev.fingerprint());
                    // Keep the first definition but mark it conflicting.
                    if let Some(e) = self.entries.get_mut(&ev.id) {
                        e.state = Some(EvidenceState::Conflicting);
                    }
                }
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&Evidence> {
        self.entries.get(id)
    }

    pub fn is_conflicting(&self, id: &str) -> bool {
        self.conflicts.contains_key(id)
    }

    pub fn conflicts(&self) -> &BTreeMap<String, Vec<String>> {
        &self.conflicts
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Evidence)> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Effective state after staleness and conflict checks.
    pub fn effective_state(&self, id: &str, current_head: Option<&str>) -> EvidenceState {
        let Some(ev) = self.entries.get(id) else {
            return EvidenceState::Missing;
        };
        if self.conflicts.contains_key(id) {
            return EvidenceState::Conflicting;
        }
        if let (Some(head), Some(ev_head)) = (current_head, ev.head_sha.as_deref()) {
            if !sha_matches(head, ev_head) {
                return EvidenceState::Stale;
            }
        }
        ev.validated_state().unwrap_or(EvidenceState::Invalid)
    }
}

/// A SHA may be abbreviated. Compare as a prefix in either direction, but
/// require at least 7 hex characters (guaranteed by validation).
pub fn sha_matches(a: &str, b: &str) -> bool {
    let a = a.to_ascii_lowercase();
    let b = b.to_ascii_lowercase();
    a.starts_with(&b) || b.starts_with(&a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_verified_without_observation_downgrades() {
        let mut e = Evidence::new("e1", EvidenceKind::TestResult);
        e.state = Some(EvidenceState::Verified);
        assert_eq!(e.validated_state().unwrap(), EvidenceState::SelfReported);
        e.observed = true;
        assert_eq!(e.validated_state().unwrap(), EvidenceState::Verified);
    }

    #[test]
    fn conflicting_definitions_are_detected() {
        let mut idx = EvidenceIndex::default();
        let mut a = Evidence::new("e1", EvidenceKind::TestResult);
        a.summary = Some("pass".into());
        let mut b = Evidence::new("e1", EvidenceKind::TestResult);
        b.summary = Some("fail".into());
        idx.insert(a);
        idx.insert(b);
        assert!(idx.is_conflicting("e1"));
        assert_eq!(idx.effective_state("e1", None), EvidenceState::Conflicting);
    }

    #[test]
    fn stale_head_is_not_acceptable() {
        let mut idx = EvidenceIndex::default();
        let mut e = Evidence::new("ci", EvidenceKind::CiResult);
        e.head_sha = Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
        e.observed = true;
        idx.insert(e);
        assert_eq!(
            idx.effective_state("ci", Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")),
            EvidenceState::Stale
        );
    }
}
