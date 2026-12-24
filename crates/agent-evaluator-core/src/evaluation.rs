//! Evaluation result model. This is the stable machine-readable contract
//! shared by the CLI, MCP and reports.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::policy::{ConstraintKind, PenaltyKind};

pub const EVALUATION_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConstraintStatus {
    Pass,
    Fail,
    Unknown,
    NotApplicable,
}

impl ConstraintStatus {
    pub fn blocks_completion(self) -> bool {
        matches!(self, ConstraintStatus::Fail | ConstraintStatus::Unknown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TerminationStatus {
    #[default]
    Continue,
    Completed,
    Blocked,
    OwnerActionRequired,
    EvidenceRequired,
    ConstraintViolation,
    InvalidEvaluation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FindingSeverity {
    /// Proven from the recorded facts.
    Confirmed,
    /// Indicated, but the evidence is incomplete.
    Suspected,
    /// Cannot be decided from the available evidence.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RewardStatus {
    Awarded,
    Deduplicated,
    MissingEvidence,
    EvidenceFailed,
    MissingAchievementId,
    MaxAwardsReached,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RewardAward {
    pub rule_id: String,
    pub event_id: String,
    pub agent_id: String,
    pub task_id: Option<String>,
    pub achievement: String,
    pub amount: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RewardDecision {
    pub rule_id: String,
    pub event_id: String,
    pub status: RewardStatus,
    pub amount: i64,
    pub achievement: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PenaltyFinding {
    pub rule_id: String,
    pub kind: PenaltyKind,
    pub severity: FindingSeverity,
    pub applied_amount: i64,
    pub task_id: Option<String>,
    pub event_ids: Vec<String>,
    pub rationale: String,
    pub evidence: Vec<String>,
    pub exceptions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstraintResult {
    pub id: String,
    pub kind: ConstraintKind,
    pub required: bool,
    pub status: ConstraintStatus,
    pub rationale: String,
    pub evidence_ids: Vec<String>,
    pub violations: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TerminationResult {
    pub status: TerminationStatus,
    pub completion_allowed: bool,
    pub partial_checkpoint: bool,
    pub rationale: String,
    pub reasons: Vec<String>,
    pub blocking_task_ids: Vec<String>,
    pub owner_action_task_ids: Vec<String>,
    // Integration contract for an external Supervisor/Runner.
    pub retry_recommended: bool,
    pub reassignment_recommended: bool,
    pub owner_action_required: bool,
    pub unresolved_tasks: Vec<String>,
    pub blocking_constraints: Vec<String>,
    pub missing_evidence: Vec<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationKind {
    Task,
    OwnerDecision,
    ResolveConstraint,
    ProvideEvidence,
    ChangeApproach,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub kind: RecommendationKind,
    pub rank: usize,
    pub task_id: Option<String>,
    pub reasons: Vec<String>,
    /// Only present when the policy states it. Never estimated.
    pub expected_reward: Option<i64>,
    /// Only present when the policy states it. Never estimated.
    pub estimated_cost: Option<i64>,
    /// Only present when the policy states it. Never estimated.
    pub success_probability: Option<f64>,
    pub critical_depth: Option<usize>,
    pub blocked: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScoreSummary {
    pub reward_total: i64,
    pub penalty_total: i64,
    pub net_score: i64,
    pub rewards_awarded: usize,
    pub rewards_suppressed: usize,
    pub penalties_applied: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceProblem {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvidenceSummary {
    pub total: usize,
    pub by_state: BTreeMap<String, usize>,
    pub by_kind: BTreeMap<String, usize>,
    pub by_result: BTreeMap<String, usize>,
    pub problems: Vec<EvidenceProblem>,
}

/// Reproducibility metadata. It contains no wall-clock time, so it does not
/// make the evaluation non-deterministic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditInfo {
    pub evaluator_version: String,
    pub evaluator_build: String,
    pub policy_digest: String,
    pub input_digest: String,
    pub repository: Option<String>,
    pub evaluated_head: Option<String>,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfidenceLevel {
    High,
    Medium,
    Low,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Confidence {
    pub level: ConfidenceLevel,
    pub basis: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskSummary {
    pub total: usize,
    pub required: usize,
    pub completed: usize,
    pub satisfied: usize,
    pub blocked: usize,
    pub runnable: Vec<String>,
    pub independent_runnable: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evaluation {
    pub schema_version: u32,
    pub mission_id: String,
    pub mission_objective: String,
    pub session_id: Option<String>,
    pub session_ids: Vec<String>,
    pub head_sha: Option<String>,
    pub base_sha: Option<String>,
    pub score: ScoreSummary,
    pub rewards: Vec<RewardAward>,
    pub reward_decisions: Vec<RewardDecision>,
    pub penalties: Vec<PenaltyFinding>,
    pub constraints: Vec<ConstraintResult>,
    pub termination: TerminationResult,
    pub recommendations: Vec<Recommendation>,
    pub tasks: TaskSummary,
    pub evidence: EvidenceSummary,
    pub confidence: Confidence,
    pub audit: AuditInfo,
    pub warnings: Vec<String>,
}
