//! Shared evaluation context: a validated, deterministic view over one
//! session's events, evidence, task graph and optional git facts.

use std::collections::BTreeMap;

use crate::event::Event;
use crate::evidence::{Evidence, EvidenceIndex, EvidenceKind, EvidenceState};
use crate::policy::Policy;
use crate::tasks::TaskGraph;

/// Facts read from a git repository by the git adapter. Read-only.
#[derive(Debug, Clone, Default)]
pub struct GitContext {
    pub head_sha: String,
    pub base_sha: Option<String>,
    pub branch: Option<String>,
    pub tree_sha: Option<String>,
    /// Uncommitted changes exist, so test evidence cannot be attributed to
    /// HEAD without a worktree digest.
    pub dirty: bool,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub path: String,
    pub status: String,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub blob_sha: Option<String>,
}

impl GitContext {
    pub fn product_changed(&self, policy: &Policy) -> bool {
        self.changed_files.iter().any(|f| {
            matches!(
                policy.scope.classify(&f.path),
                crate::policy::FileClass::Product
            )
        })
    }

    pub fn documentation_changed(&self, policy: &Policy) -> bool {
        self.changed_files.iter().any(|f| {
            matches!(
                policy.scope.classify(&f.path),
                crate::policy::FileClass::Documentation
            )
        })
    }

    pub fn policy_changed(&self, policy: &Policy) -> bool {
        self.changed_files.iter().any(|f| {
            matches!(
                policy.scope.classify(&f.path),
                crate::policy::FileClass::Policy
            )
        })
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.changed_files.iter().map(|f| f.path.as_str())
    }
}

/// All inputs for one evaluation.
#[derive(Debug, Clone, Default)]
pub struct SessionInput {
    pub events: Vec<Event>,
    pub evidence: Vec<Evidence>,
    pub git: Option<GitContext>,
}

pub struct EvalContext<'a> {
    pub policy: &'a Policy,
    pub events: &'a [Event],
    pub tasks: &'a TaskGraph,
    pub evidence: &'a EvidenceIndex,
    pub head: Option<&'a str>,
    pub base: Option<&'a str>,
    pub git: Option<&'a GitContext>,
}

impl<'a> EvalContext<'a> {
    pub fn new(
        policy: &'a Policy,
        events: &'a [Event],
        tasks: &'a TaskGraph,
        evidence: &'a EvidenceIndex,
        git: Option<&'a GitContext>,
    ) -> Self {
        let head = git
            .map(|g| g.head_sha.as_str())
            .or_else(|| events.iter().rev().find_map(|e| e.commit_sha.as_deref()));
        let base = git.and_then(|g| g.base_sha.as_deref());
        Self {
            policy,
            events,
            tasks,
            evidence,
            head,
            base,
            git,
        }
    }

    pub fn evidence_state(&self, id: &str) -> EvidenceState {
        self.evidence.effective_state(id, self.head)
    }

    pub fn event_evidence_ids(&self, event: &Event) -> Vec<String> {
        let mut ids: Vec<String> = event.evidence.iter().map(|e| e.id.clone()).collect();
        ids.extend(event.evidence_refs.iter().cloned());
        ids.sort();
        ids.dedup();
        ids
    }

    pub fn evidence_of_kind(&self, kind: EvidenceKind) -> Vec<(String, EvidenceState)> {
        self.evidence
            .iter()
            .filter(|(_, e)| e.kind == kind)
            .map(|(id, _)| (id.clone(), self.evidence_state(id)))
            .collect()
    }

    /// Find acceptable evidence of a kind among the event's own references.
    pub fn event_evidence_acceptable(
        &self,
        event: &Event,
        kind: EvidenceKind,
        accepted_states: &[EvidenceState],
        accepted_results: &[crate::evidence::EvidenceResult],
    ) -> Option<String> {
        self.event_evidence_ids(event).into_iter().find(|id| {
            self.evidence.get(id).is_some_and(|e| {
                e.kind == kind
                    && accepted_states.contains(&self.evidence_state(id))
                    && accepted_results.contains(&e.effective_result())
            })
        })
    }

    /// Find acceptable evidence of a kind anywhere in the session.
    pub fn session_evidence_acceptable(
        &self,
        kind: EvidenceKind,
        accepted: &[EvidenceState],
    ) -> Option<String> {
        self.evidence_of_kind(kind)
            .into_iter()
            .find(|(_, st)| accepted.contains(st))
            .map(|(id, _)| id)
    }

    pub fn has_runtime_evidence(&self) -> bool {
        self.evidence_of_kind(EvidenceKind::RuntimeResult)
            .iter()
            .any(|(_, st)| st.is_acceptable_for_reward())
    }

    /// All paths the session actually claims to have touched, tagged with
    /// their source event.
    pub fn repository(&self) -> Option<&str> {
        self.events
            .iter()
            .find_map(|e| e.repository.as_deref())
            .filter(|r| !r.is_empty())
    }

    /// A stop reason is established only by acceptable evidence attached to
    /// the event whose metadata records it. The event's own `reason` string or
    /// `source` field is never sufficient.
    pub fn confirmed_stop_reason(&self, event: &Event) -> Option<String> {
        self.event_evidence_ids(event).into_iter().find_map(|id| {
            let ev = self.evidence.get(&id)?;
            if !matches!(
                self.evidence_state(&id),
                EvidenceState::Observed | EvidenceState::Verified
            ) {
                return None;
            }
            if !matches!(
                ev.effective_result(),
                crate::evidence::EvidenceResult::Pass
                    | crate::evidence::EvidenceResult::NotApplicable
            ) {
                return None;
            }
            ev.metadata
                .get("stop_reason")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
    }

    pub fn changed_paths(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for e in self.events {
            if !e.event_type.is_change() {
                continue;
            }
            for p in &e.actual_scope {
                out.push((p.clone(), e.event_id.clone()));
            }
        }
        if let Some(git) = self.git {
            for p in git.paths() {
                out.push((p.to_string(), "git".to_string()));
            }
        }
        out
    }

    pub fn termination_event(&self) -> Option<&Event> {
        self.events
            .iter()
            .rev()
            .find(|e| e.event_type.is_terminal())
    }

    pub fn session_finished(&self) -> bool {
        self.events
            .iter()
            .any(|e| e.event_type == crate::event::EventType::SessionFinished)
    }

    pub fn product_change_count(&self) -> usize {
        self.tasks
            .tasks
            .values()
            .map(|t| t.product_change_events.len())
            .sum()
    }

    pub fn documentation_change_count(&self) -> usize {
        self.tasks
            .tasks
            .values()
            .map(|t| t.documentation_change_events.len())
            .sum()
    }
}

/// One session's evidence entries, merged and conflict-checked.
///
/// Provenance is imposed by channel: engine-generated evidence is inserted
/// first, then caller-supplied evidence (trusted only if the policy says so),
/// then inline event evidence (never trusted). Within a channel entries are
/// sorted by id, so insertion order is deterministic.
pub fn build_evidence_index(
    caller_supplied: &[Evidence],
    caller_trusted: bool,
    engine_generated: &[Evidence],
    events: &[Event],
) -> EvidenceIndex {
    use crate::evidence::{apply_provenance, EvidenceProvenance};
    let mut index = EvidenceIndex::default();

    let mut engine: Vec<&Evidence> = engine_generated.iter().collect();
    engine.sort_by(|a, b| a.id.cmp(&b.id));
    for e in engine {
        index.insert(apply_provenance(
            e.clone(),
            EvidenceProvenance::EngineGenerated,
        ));
    }

    let mut caller: Vec<&Evidence> = caller_supplied.iter().collect();
    caller.sort_by(|a, b| a.id.cmp(&b.id));
    for e in caller {
        index.insert(apply_provenance(
            e.clone(),
            EvidenceProvenance::CallerSupplied {
                trusted: caller_trusted,
            },
        ));
    }

    for ev in events {
        let mut inline: Vec<&Evidence> = ev.evidence.iter().collect();
        inline.sort_by(|a, b| a.id.cmp(&b.id));
        for e in inline {
            index.insert(apply_provenance(e.clone(), EvidenceProvenance::InlineEvent));
        }
    }
    index
}

/// Deduplicate exact duplicate events by id. Conflicting duplicates are a hard
/// error: the input is ambiguous and must not be evaluated.
pub fn dedupe_events(
    mut events: Vec<Event>,
) -> Result<(Vec<Event>, Vec<String>), crate::error::EvalError> {
    events.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::with_capacity(events.len());
    let mut warnings = Vec::new();
    for e in events {
        let fp = serde_json::to_string(&e).unwrap_or_default();
        match seen.get(&e.event_id) {
            Some(prev) if prev == &fp => {
                warnings.push(format!(
                    "duplicate event id {:?} with identical content was ignored",
                    e.event_id
                ));
            }
            Some(_) => {
                return Err(crate::error::EvalError::event(format!(
                    "duplicate event id {:?} with conflicting content",
                    e.event_id
                )))
            }
            None => {
                seen.insert(e.event_id.clone(), fp);
                out.push(e);
            }
        }
    }
    Ok((out, warnings))
}
