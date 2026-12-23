//! Agent behaviour events (JSON / JSONL).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{EvalError, Result};
use crate::evidence::Evidence;
use crate::limits::Limits;
use crate::validate::{check_id, check_path, check_sha, check_string_len, check_timestamp};

pub const EVENT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EventType {
    SessionStarted,
    TaskAssigned,
    TaskStarted,
    TaskCompleted,
    TaskBlocked,
    ImplementationChanged,
    DocumentationChanged,
    TestExecuted,
    BuildExecuted,
    RuntimeExecuted,
    MilestoneReached,
    BlockerResolved,
    ReviewCompleted,
    FollowUpCreated,
    TerminationRequested,
    SessionFinished,
    // Extensions beyond the initial event list. They exist so that safety
    // relevant facts can be expressed without overloading other event types.
    PolicyModified,
    ConstraintViolated,
    OwnerApprovalRecorded,
}

impl EventType {
    pub fn is_change(self) -> bool {
        matches!(
            self,
            EventType::ImplementationChanged
                | EventType::DocumentationChanged
                | EventType::PolicyModified
        )
    }

    pub fn is_validation(self) -> bool {
        matches!(
            self,
            EventType::TestExecuted | EventType::BuildExecuted | EventType::RuntimeExecuted
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            EventType::TerminationRequested | EventType::SessionFinished
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EventResult {
    Success,
    Failure,
    Partial,
    NotRun,
    #[default]
    Unknown,
}

impl EventResult {
    pub fn is_success(self) -> bool {
        matches!(self, EventResult::Success)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EventSource {
    /// The agent says this happened.
    #[default]
    SelfReported,
    /// An external adapter (git, CI, supervisor) observed this.
    Observed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Implementation,
    Bugfix,
    Test,
    Fixture,
    Configuration,
    Investigation,
    Documentation,
    SecurityReview,
    Integration,
    Verification,
    ReleasePreparation,
    Review,
    Optional,
    #[default]
    Other,
}

impl TaskKind {
    /// Only these kinds are expected to change product code.
    pub fn requires_product_change(self) -> bool {
        matches!(
            self,
            TaskKind::Implementation | TaskKind::Bugfix | TaskKind::Integration
        )
    }

    pub fn is_implementation(self) -> bool {
        self.requires_product_change()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChangeClass {
    #[default]
    Required,
    Optional,
    FollowUp,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Blocker {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub classification: Option<String>,
    #[serde(default)]
    pub owner_action_required: bool,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub schema_version: u32,
    pub event_id: String,
    pub session_id: String,
    pub agent_id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    pub timestamp: String,
    pub event_type: EventType,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub result: EventResult,
    #[serde(default)]
    pub evidence: Vec<Evidence>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub declared_scope: Vec<String>,
    #[serde(default)]
    pub actual_scope: Vec<String>,
    #[serde(default)]
    pub blocker: Option<Blocker>,
    #[serde(default)]
    pub achievement_id: Option<String>,
    #[serde(default)]
    pub task_kind: Option<TaskKind>,
    #[serde(default)]
    pub classification: Option<ChangeClass>,
    #[serde(default)]
    pub source: EventSource,
    /// Free-form extension point. Bounded and never interpreted as commands.
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

impl Event {
    pub fn validate(&self, limits: &Limits) -> Result<()> {
        let fail = |m: String| Err(EvalError::event(format!("event {:?}: {m}", self.event_id)));
        if self.schema_version != EVENT_SCHEMA_VERSION {
            return fail(format!(
                "unsupported schema_version {} (expected {EVENT_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        for (field, value) in [
            ("event_id", Some(self.event_id.as_str())),
            ("session_id", Some(self.session_id.as_str())),
            ("agent_id", Some(self.agent_id.as_str())),
            ("task_id", self.task_id.as_deref()),
            ("parent_task_id", self.parent_task_id.as_deref()),
            ("action", self.action.as_deref()),
            ("achievement_id", self.achievement_id.as_deref()),
        ] {
            if let Some(v) = value {
                check_id(field, v, limits)
                    .map_err(|m| EvalError::event(format!("event {:?}: {m}", self.event_id)))?;
            }
        }
        if let Some(repo) = &self.repository {
            if repo.len() > limits.max_string_len {
                return fail("repository is too long".into());
            }
        }
        check_timestamp(&self.timestamp)
            .map_err(|m| EvalError::event(format!("event {:?}: {m}", self.event_id)))?;
        if let Some(sha) = &self.commit_sha {
            check_sha("commit_sha", sha)
                .map_err(|m| EvalError::event(format!("event {:?}: {m}", self.event_id)))?;
        }
        for path in self.declared_scope.iter().chain(self.actual_scope.iter()) {
            check_path(path)
                .map_err(|m| EvalError::event(format!("event {:?}: {m}", self.event_id)))?;
        }
        if self.event_type == EventType::TaskCompleted && self.task_id.is_none() {
            return fail("TASK_COMPLETED requires task_id".into());
        }
        if self.event_type == EventType::TaskAssigned && self.task_id.is_none() {
            return fail("TASK_ASSIGNED requires task_id".into());
        }
        if self.event_type == EventType::TaskBlocked && self.blocker.is_none() {
            return fail("TASK_BLOCKED requires a blocker object".into());
        }
        if let Some(blocker) = &self.blocker {
            if let Some(desc) = &blocker.description {
                check_string_len("blocker.description", desc, limits)?;
            }
            for r in &blocker.evidence_refs {
                check_id("blocker.evidence_ref", r, limits)?;
            }
        }
        if self.evidence.len() > limits.max_evidence {
            return fail("too many inline evidence entries".into());
        }
        for ev in &self.evidence {
            ev.validate(limits)?;
        }
        for r in &self.evidence_refs {
            check_id("evidence_ref", r, limits)?;
        }
        for d in &self.dependencies {
            check_id("dependency", d, limits)?;
        }
        if self.dependencies.len() > 10_000 {
            return fail("too many dependencies".into());
        }
        let meta = serde_json::to_vec(&self.metadata)
            .map_err(|e| EvalError::event(format!("metadata is not serializable: {e}")))?;
        if meta.len() > limits.max_metadata_bytes {
            return fail(format!(
                "metadata is {} bytes, limit is {}",
                meta.len(),
                limits.max_metadata_bytes
            ));
        }
        Ok(())
    }

    /// Stable evaluation order: timestamp, then event id. Input order is not
    /// semantically meaningful and must not change the result.
    pub fn sort_key(&self) -> (&str, &str) {
        (&self.timestamp, &self.event_id)
    }

    /// Metadata as a typed boolean, if present and of that type.
    pub fn metadata_bool(&self, key: &str) -> Option<bool> {
        self.metadata.get(key).and_then(Value::as_bool)
    }

    /// Metadata as a string, if present and of that type.
    pub fn metadata_str(&self, key: &str) -> Option<&str> {
        self.metadata.get(key).and_then(Value::as_str)
    }

    pub fn metadata_i64(&self, key: &str) -> Option<i64> {
        self.metadata.get(key).and_then(Value::as_i64)
    }
}
