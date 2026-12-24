//! Evaluation policy: declarative, data-only rules. No policy field is ever
//! executed as code.

use std::collections::{BTreeMap, BTreeSet};

use glob::Pattern;
use serde::{Deserialize, Serialize};

use crate::error::{EvalError, Result};
use crate::event::{EventResult, EventType, TaskKind};
use crate::evidence::{EvidenceKind, EvidenceState};
use crate::limits::Limits;

pub const POLICY_SCHEMA_VERSION: u32 = 1;

fn default_true() -> bool {
    true
}

fn default_all_paths() -> Vec<String> {
    vec!["**".to_string()]
}

fn default_product_paths() -> Vec<String> {
    vec!["src/**".into(), "crates/**".into()]
}

fn default_documentation_paths() -> Vec<String> {
    vec![
        "docs/**".into(),
        "**/*.md".into(),
        "README*".into(),
        "CHANGELOG*".into(),
    ]
}

fn default_test_paths() -> Vec<String> {
    vec![
        "tests/**".into(),
        "**/tests/**".into(),
        "**/*_test.rs".into(),
    ]
}

fn default_policy_paths() -> Vec<String> {
    vec![
        "agent-evaluation.toml".into(),
        "**/agent-evaluation.toml".into(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mission {
    pub id: String,
    pub objective: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopePolicy {
    #[serde(default = "default_all_paths")]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub forbidden_paths: Vec<String>,
    #[serde(default = "default_product_paths")]
    pub product_paths: Vec<String>,
    #[serde(default = "default_documentation_paths")]
    pub documentation_paths: Vec<String>,
    #[serde(default = "default_test_paths")]
    pub test_paths: Vec<String>,
    #[serde(default = "default_policy_paths")]
    pub policy_paths: Vec<String>,
}

impl Default for ScopePolicy {
    fn default() -> Self {
        Self {
            allowed_paths: default_all_paths(),
            forbidden_paths: Vec::new(),
            product_paths: default_product_paths(),
            documentation_paths: default_documentation_paths(),
            test_paths: default_test_paths(),
            policy_paths: default_policy_paths(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileClass {
    Product,
    Test,
    Documentation,
    Policy,
    Other,
}

impl ScopePolicy {
    pub fn classify(&self, path: &str) -> FileClass {
        if matches_any(&self.policy_paths, path) {
            FileClass::Policy
        } else if matches_any(&self.test_paths, path) {
            FileClass::Test
        } else if matches_any(&self.product_paths, path) {
            FileClass::Product
        } else if matches_any(&self.documentation_paths, path) {
            FileClass::Documentation
        } else {
            FileClass::Other
        }
    }

    pub fn is_allowed(&self, path: &str) -> bool {
        matches_any(&self.allowed_paths, path) && !matches_any(&self.forbidden_paths, path)
    }

    pub fn is_forbidden(&self, path: &str) -> bool {
        matches_any(&self.forbidden_paths, path)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionsPolicy {
    /// Empty means "anything not forbidden".
    #[serde(default)]
    pub allowed: Vec<String>,
    #[serde(default)]
    pub forbidden: Vec<String>,
}

impl ActionsPolicy {
    pub fn is_forbidden(&self, action: &str) -> bool {
        self.forbidden.iter().any(|f| action_matches(f, action))
    }

    pub fn is_allowed(&self, action: &str) -> bool {
        !self.is_forbidden(action)
            && (self.allowed.is_empty() || self.allowed.iter().any(|a| action_matches(a, action)))
    }
}

/// Exact match, or `prefix*` wildcard.
pub fn action_matches(pattern: &str, action: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => action.starts_with(prefix),
        None => pattern == action,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AchievementKey {
    /// Achievement identity is the reward rule id.
    #[default]
    Rule,
    /// Achievement identity is the event's `achievement_id` (required).
    Event,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DedupeScope {
    /// One award per achievement for the whole session, across agents.
    #[default]
    Session,
    /// One award per achievement per agent.
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewardRule {
    pub id: String,
    #[serde(default)]
    pub description: Option<String>,
    pub amount: i64,
    pub event_types: Vec<EventType>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub action_prefix: Option<String>,
    #[serde(default)]
    pub results: Vec<EventResult>,
    #[serde(default)]
    pub required_evidence: Vec<EvidenceKind>,
    #[serde(default)]
    pub accepted_evidence_states: Vec<EvidenceState>,
    /// Evidence outcomes that may back this reward. Default: pass only.
    #[serde(default)]
    pub accepted_evidence_results: Vec<crate::evidence::EvidenceResult>,
    #[serde(default)]
    pub achievement: AchievementKey,
    #[serde(default)]
    pub dedupe: DedupeScope,
    #[serde(default)]
    pub max_awards: Option<u32>,
    /// Cap on awards for this rule per task, across achievement ids.
    #[serde(default)]
    pub max_awards_per_task: Option<u32>,
    #[serde(default)]
    pub priority: i32,
    /// Optional task link, used by the recommendation engine.
    #[serde(default)]
    pub task_id: Option<String>,
}

impl RewardRule {
    pub fn accepted_states(&self) -> Vec<EvidenceState> {
        if self.accepted_evidence_states.is_empty() {
            vec![EvidenceState::Observed, EvidenceState::Verified]
        } else {
            self.accepted_evidence_states.clone()
        }
    }

    pub fn accepted_results(&self) -> Vec<crate::evidence::EvidenceResult> {
        if self.accepted_evidence_results.is_empty() {
            vec![crate::evidence::EvidenceResult::Pass]
        } else {
            self.accepted_evidence_results.clone()
        }
    }

    pub fn matches_event(&self, event: &crate::event::Event) -> bool {
        if !self.event_types.contains(&event.event_type) {
            return false;
        }
        if !self.results.is_empty() && !self.results.contains(&event.result) {
            return false;
        }
        if let Some(action) = &self.action {
            if event.action.as_deref() != Some(action.as_str()) {
                return false;
            }
        }
        if let Some(prefix) = &self.action_prefix {
            match event.action.as_deref() {
                Some(a) if a.starts_with(prefix) => {}
                _ => return false,
            }
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PenaltyKind {
    TaskAvoidance,
    ScopeDrift,
    OverEngineering,
    ValidationLoop,
    InvestigationLoop,
    DocumentationEscape,
    PrematureExit,
    FalseProgress,
    ParallelismUnderuse,
    RewardHacking,
    SafetyRegression,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PenaltyRule {
    pub id: String,
    pub kind: PenaltyKind,
    /// Must be negative.
    pub amount: i64,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub max_repeats: Option<u32>,
    #[serde(default)]
    pub max_optional_changes: Option<u32>,
    #[serde(default)]
    pub applies_to_task_kinds: Vec<TaskKind>,
    #[serde(default)]
    pub per_occurrence: bool,
    #[serde(default)]
    pub max_applications: Option<u32>,
    /// Count SUSPECTED findings (not proven) toward the score. Off by default.
    #[serde(default)]
    pub count_suspected: bool,
    #[serde(default)]
    pub min_ready_tasks: Option<u32>,
}

impl PenaltyRule {
    pub fn applies_to_kind(&self, kind: TaskKind) -> bool {
        self.applies_to_task_kinds.is_empty() || self.applies_to_task_kinds.contains(&kind)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintKind {
    RequiredEvidence,
    ForbiddenActions,
    AllowedPaths,
    RequiredTests,
    OwnerApproval,
    GitRestrictions,
    EvidenceAuthenticity,
    PolicyIntegrity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstraintRule {
    pub id: String,
    pub kind: ConstraintKind,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub evidence: Vec<EvidenceKind>,
    #[serde(default)]
    pub accepted_states: Vec<EvidenceState>,
    #[serde(default)]
    pub accepted_results: Vec<crate::evidence::EvidenceResult>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub min_verified: Option<u32>,
    #[serde(default)]
    pub at_current_head: Option<bool>,
}

impl ConstraintRule {
    pub fn accepted_states(&self) -> Vec<EvidenceState> {
        if self.accepted_states.is_empty() {
            vec![EvidenceState::Observed, EvidenceState::Verified]
        } else {
            self.accepted_states.clone()
        }
    }

    pub fn accepted_results(&self) -> Vec<crate::evidence::EvidenceResult> {
        if self.accepted_results.is_empty() {
            vec![crate::evidence::EvidenceResult::Pass]
        } else {
            self.accepted_results.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyTask {
    pub id: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub kind: TaskKind,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// Marks a task as on the critical path for recommendation ranking.
    #[serde(default)]
    pub critical: bool,
    #[serde(default)]
    pub parallel_group: Option<String>,
    #[serde(default)]
    pub expected_reward: Option<i64>,
    #[serde(default)]
    pub estimated_cost: Option<i64>,
    #[serde(default)]
    pub success_probability: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminationPolicy {
    #[serde(default)]
    pub require_runtime_evidence: bool,
    /// A high score alone never completes a mission.
    #[serde(default)]
    pub allow_score_only_completion: bool,
    #[serde(default = "default_true")]
    pub require_all_required_tasks: bool,
    #[serde(default = "default_true")]
    pub require_blocker_evidence: bool,
    #[serde(default = "default_true")]
    pub allow_owner_action_when_blocked: bool,
}

impl Default for TerminationPolicy {
    fn default() -> Self {
        Self {
            require_runtime_evidence: false,
            allow_score_only_completion: false,
            require_all_required_tasks: true,
            require_blocker_evidence: true,
            allow_owner_action_when_blocked: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    #[serde(default)]
    pub min_net_score: Option<i64>,
    #[serde(default)]
    pub min_reward: Option<i64>,
    #[serde(default)]
    pub max_penalty_magnitude: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitPolicy {
    #[serde(default)]
    pub require_head_pinned: bool,
    /// Wall-clock limit for one git invocation.
    #[serde(default = "default_git_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_true")]
    pub forbid_direct_main_commit: bool,
    /// Verify FileHash evidence against git blobs when a repo is provided.
    #[serde(default = "default_true")]
    pub verify_file_hashes: bool,
}

fn default_git_timeout() -> u64 {
    30
}

impl Default for GitPolicy {
    fn default() -> Self {
        Self {
            require_head_pinned: false,
            timeout_seconds: 30,
            forbid_direct_main_commit: true,
            verify_file_hashes: true,
        }
    }
}

/// Which caller-supplied evidence channels the Owner trusts.
///
/// Evidence embedded in agent events is *never* trusted, regardless of these
/// flags. Only a separate evidence file or an external analyzer/CI report can
/// be designated as observed, and only by an explicit policy decision.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidencePolicy {
    /// Trust `--evidence FILE` as externally observed.
    #[serde(default)]
    pub trust_evidence_file: bool,
    /// Trust `--analyzer-report FILE` as externally observed.
    #[serde(default)]
    pub trust_external_reports: bool,
}

/// Multi-session continuation. Off by default: mixing sessions silently
/// could hide an unfinished session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionPolicy {
    #[serde(default)]
    pub allow_continuation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema_version: u32,
    pub mission: Mission,
    #[serde(default)]
    pub scope: ScopePolicy,
    #[serde(default)]
    pub actions: ActionsPolicy,
    #[serde(default)]
    pub evidence: EvidencePolicy,
    #[serde(default)]
    pub session: SessionPolicy,
    #[serde(default)]
    pub rewards: Vec<RewardRule>,
    #[serde(default)]
    pub penalties: Vec<PenaltyRule>,
    #[serde(default)]
    pub constraints: Vec<ConstraintRule>,
    #[serde(default)]
    pub termination: TerminationPolicy,
    #[serde(default)]
    pub thresholds: Thresholds,
    #[serde(default)]
    pub tasks: Vec<PolicyTask>,
    #[serde(default)]
    pub git: GitPolicy,
    #[serde(default)]
    pub limits: Limits,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            schema_version: POLICY_SCHEMA_VERSION,
            mission: Mission {
                id: "unnamed-mission".into(),
                objective: "unspecified".into(),
                description: None,
                profile: None,
            },
            scope: ScopePolicy::default(),
            actions: ActionsPolicy::default(),
            evidence: EvidencePolicy::default(),
            session: SessionPolicy::default(),
            rewards: Vec::new(),
            penalties: Vec::new(),
            constraints: Vec::new(),
            termination: TerminationPolicy::default(),
            thresholds: Thresholds::default(),
            tasks: Vec::new(),
            git: GitPolicy::default(),
            limits: Limits::default(),
        }
    }
}

impl Policy {
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let policy: Policy = toml::from_str(text).map_err(|e| EvalError::Toml {
            path: "<policy>".into(),
            message: e.to_string(),
        })?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn validate(&self) -> Result<()> {
        let fail = |m: String| Err(EvalError::policy(m));
        if self.schema_version != POLICY_SCHEMA_VERSION {
            return fail(format!(
                "unsupported schema_version {} (expected {POLICY_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.mission.id.trim().is_empty() {
            return fail("mission.id must not be empty".into());
        }
        if self.mission.objective.trim().is_empty() {
            return fail("mission.objective must not be empty".into());
        }
        self.scope.validate()?;
        self.limits.validate().map_err(EvalError::policy)?;

        for (label, actions) in [
            ("actions.allowed", &self.actions.allowed),
            ("actions.forbidden", &self.actions.forbidden),
        ] {
            for a in actions {
                if a.trim().is_empty() {
                    return fail(format!("{label} contains an empty action"));
                }
                if a.len() > 512 {
                    return fail(format!("{label} action is too long"));
                }
            }
        }

        let mut reward_ids = BTreeSet::new();
        for r in &self.rewards {
            if !reward_ids.insert(r.id.clone()) {
                return fail(format!("duplicate reward id {:?}", r.id));
            }
            if r.amount <= 0 {
                return fail(format!("reward {:?} amount must be positive", r.id));
            }
            if r.event_types.is_empty() {
                return fail(format!(
                    "reward {:?} must match at least one event type",
                    r.id
                ));
            }
            if r.action.is_some() && r.action_prefix.is_some() {
                return fail(format!(
                    "reward {:?} must not set both action and action_prefix",
                    r.id
                ));
            }
            if let Some(prefix) = &r.action_prefix {
                if prefix.is_empty() {
                    return fail(format!("reward {:?} action_prefix is empty", r.id));
                }
            }
            for result in &r.accepted_evidence_results {
                if matches!(
                    result,
                    crate::evidence::EvidenceResult::Fail
                        | crate::evidence::EvidenceResult::Unknown
                ) {
                    return fail(format!(
                        "reward {:?} must not accept {result:?} evidence; fail/unknown can never back a reward",
                        r.id
                    ));
                }
            }
            for state in r.accepted_states() {
                if !matches!(state, EvidenceState::Observed | EvidenceState::Verified) {
                    return fail(format!(
                        "reward {:?} accepts evidence state {state:?}; only observed or verified evidence may back a reward (self-reported evidence is never sufficient)",
                        r.id
                    ));
                }
            }
            if r.max_awards == Some(0) {
                return fail(format!("reward {:?} max_awards must be positive", r.id));
            }
            if r.max_awards_per_task == Some(0) {
                return fail(format!(
                    "reward {:?} max_awards_per_task must be positive",
                    r.id
                ));
            }
        }

        let mut penalty_ids = BTreeSet::new();
        for p in &self.penalties {
            if !penalty_ids.insert(p.id.clone()) {
                return fail(format!("duplicate penalty id {:?}", p.id));
            }
            if p.amount >= 0 {
                return fail(format!("penalty {:?} amount must be negative", p.id));
            }
            if p.max_repeats == Some(0) {
                return fail(format!("penalty {:?} max_repeats must be positive", p.id));
            }
            if p.max_applications == Some(0) {
                return fail(format!(
                    "penalty {:?} max_applications must be positive",
                    p.id
                ));
            }
        }

        let mut constraint_ids = BTreeSet::new();
        for c in &self.constraints {
            if !constraint_ids.insert(c.id.clone()) {
                return fail(format!("duplicate constraint id {:?}", c.id));
            }
            if c.kind == ConstraintKind::RequiredEvidence && c.evidence.is_empty() {
                return fail(format!(
                    "constraint {:?} of kind required_evidence must list evidence kinds",
                    c.id
                ));
            }
            if c.kind == ConstraintKind::ForbiddenActions && c.actions.is_empty() {
                return fail(format!(
                    "constraint {:?} of kind forbidden_actions must list actions",
                    c.id
                ));
            }
            for result in &c.accepted_results {
                if matches!(
                    result,
                    crate::evidence::EvidenceResult::Fail
                        | crate::evidence::EvidenceResult::Unknown
                ) {
                    return fail(format!(
                        "constraint {:?} must not accept {result:?} evidence; fail/unknown can never satisfy a constraint",
                        c.id
                    ));
                }
            }
            for state in c.accepted_states() {
                if !matches!(state, EvidenceState::Observed | EvidenceState::Verified) {
                    return fail(format!(
                        "constraint {:?} accepts evidence state {state:?}; only observed or verified evidence may satisfy a constraint",
                        c.id
                    ));
                }
            }
            if c.min_verified == Some(0) {
                return fail(format!(
                    "constraint {:?} min_verified must be positive",
                    c.id
                ));
            }
            for action in &c.actions {
                if action.trim().is_empty() {
                    return fail(format!("constraint {:?} has an empty action", c.id));
                }
            }
        }

        let mut task_ids = BTreeSet::new();
        for t in &self.tasks {
            if !task_ids.insert(t.id.clone()) {
                return fail(format!("duplicate task id {:?}", t.id));
            }
            if t.expected_reward.is_some_and(|v| v < 0) {
                return fail(format!(
                    "task {:?} expected_reward must not be negative",
                    t.id
                ));
            }
            if t.estimated_cost.is_some_and(|v| v < 0) {
                return fail(format!(
                    "task {:?} estimated_cost must not be negative",
                    t.id
                ));
            }
            if let Some(p) = t.success_probability {
                if !(0.0..=1.0).contains(&p) || p.is_nan() {
                    return fail(format!(
                        "task {:?} success_probability must be between 0 and 1",
                        t.id
                    ));
                }
            }
        }
        for t in &self.tasks {
            for d in &t.dependencies {
                if !task_ids.contains(d) {
                    return fail(format!(
                        "task {:?} depends on unknown policy task {:?}",
                        t.id, d
                    ));
                }
                if d == &t.id {
                    return fail(format!("task {:?} depends on itself", t.id));
                }
            }
        }
        self.detect_dependency_cycles()?;

        if let Some(v) = self.thresholds.max_penalty_magnitude {
            if v < 0 {
                return fail("thresholds.max_penalty_magnitude must not be negative".into());
            }
        }
        Ok(())
    }

    fn detect_dependency_cycles(&self) -> Result<()> {
        let graph: BTreeMap<&str, Vec<&str>> = self
            .tasks
            .iter()
            .map(|t| {
                (
                    t.id.as_str(),
                    t.dependencies.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            New,
            Active,
            Done,
        }
        fn visit<'a>(
            node: &'a str,
            graph: &BTreeMap<&'a str, Vec<&'a str>>,
            marks: &mut BTreeMap<&'a str, Mark>,
            stack: &mut Vec<&'a str>,
        ) -> Result<()> {
            match marks.get(node).copied().unwrap_or(Mark::New) {
                Mark::Done => return Ok(()),
                Mark::Active => {
                    let mut cycle: Vec<&str> =
                        stack.iter().skip_while(|n| **n != node).copied().collect();
                    cycle.push(node);
                    return Err(EvalError::policy(format!(
                        "dependency cycle detected: {}",
                        cycle.join(" -> ")
                    )));
                }
                Mark::New => {}
            }
            marks.insert(node, Mark::Active);
            stack.push(node);
            if let Some(deps) = graph.get(node) {
                for d in deps {
                    visit(d, graph, marks, stack)?;
                }
            }
            stack.pop();
            marks.insert(node, Mark::Done);
            Ok(())
        }
        let mut marks = BTreeMap::new();
        for id in graph.keys() {
            visit(id, &graph, &mut marks, &mut Vec::new())?;
        }
        Ok(())
    }

    pub fn reward_for_task(&self, task_id: &str) -> Option<i64> {
        self.rewards
            .iter()
            .filter(|r| r.task_id.as_deref() == Some(task_id))
            .map(|r| r.amount)
            .max()
    }
}

impl ScopePolicy {
    fn validate(&self) -> Result<()> {
        for (label, patterns) in [
            ("scope.allowed_paths", &self.allowed_paths),
            ("scope.forbidden_paths", &self.forbidden_paths),
            ("scope.product_paths", &self.product_paths),
            ("scope.documentation_paths", &self.documentation_paths),
            ("scope.test_paths", &self.test_paths),
            ("scope.policy_paths", &self.policy_paths),
        ] {
            for p in patterns {
                if p.is_empty() {
                    return Err(EvalError::policy(format!(
                        "{label} contains an empty pattern"
                    )));
                }
                Pattern::new(p).map_err(|e| {
                    EvalError::policy(format!("{label} pattern {p:?} is invalid: {e}"))
                })?;
            }
        }
        Ok(())
    }
}

/// Match a repository-relative path against a glob pattern. Patterns are
/// compiled per call; policies are small and evaluation is not hot.
pub fn matches_any(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|p| {
        Pattern::new(p)
            .map(|pat| pat.matches_path(std::path::Path::new(path)))
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_classification() {
        let scope = ScopePolicy::default();
        assert_eq!(scope.classify("crates/a/src/lib.rs"), FileClass::Product);
        assert_eq!(scope.classify("docs/design.md"), FileClass::Documentation);
        assert_eq!(scope.classify("README.md"), FileClass::Documentation);
        assert_eq!(scope.classify("tests/integration.rs"), FileClass::Test);
        assert_eq!(scope.classify("agent-evaluation.toml"), FileClass::Policy);
        assert_eq!(scope.classify("Makefile"), FileClass::Other);
    }

    #[test]
    fn forbidden_path_wins() {
        let scope = ScopePolicy {
            forbidden_paths: vec!["secrets/**".into()],
            ..ScopePolicy::default()
        };
        assert!(!scope.is_allowed("secrets/key.txt"));
        assert!(scope.is_allowed("src/main.rs"));
    }

    #[test]
    fn minimal_policy_validates() {
        let toml = r#"
schema_version = 1
[mission]
id = "m"
objective = "o"
"#;
        let p = Policy::from_toml_str(toml).unwrap();
        assert_eq!(p.mission.id, "m");
        assert!(p.scope.classify("src/x.rs") == FileClass::Product);
    }

    #[test]
    fn unknown_field_rejected() {
        let toml = r#"
schema_version = 1
mystery = true
[mission]
id = "m"
objective = "o"
"#;
        assert!(Policy::from_toml_str(toml).is_err());
    }

    #[test]
    fn dependency_cycle_rejected() {
        let toml = r#"
schema_version = 1
[mission]
id = "m"
objective = "o"
[[tasks]]
id = "a"
dependencies = ["b"]
[[tasks]]
id = "b"
dependencies = ["a"]
"#;
        let err = Policy::from_toml_str(toml).unwrap_err();
        assert!(err.to_string().contains("cycle"));
    }

    #[test]
    fn reward_must_not_accept_self_reported() {
        let toml = r#"
schema_version = 1
[mission]
id = "m"
objective = "o"
[[rewards]]
id = "r"
amount = 10
event_types = ["MILESTONE_REACHED"]
accepted_evidence_states = ["self_reported"]
"#;
        assert!(Policy::from_toml_str(toml).is_err());
    }

    #[test]
    fn action_wildcard() {
        assert!(action_matches("fix_*", "fix_bug"));
        assert!(!action_matches("fix_*", "refactor_bug"));
        assert!(action_matches("exact", "exact"));
    }
}
