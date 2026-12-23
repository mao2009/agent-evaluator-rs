//! Evaluation orchestration. Pure and deterministic: the same policy and
//! session inputs always produce the same result.

use std::collections::BTreeSet;

use crate::constraint::{blocks_completion, evaluate_constraints};
use crate::context::{build_evidence_index, dedupe_events, EvalContext, GitContext, SessionInput};
use crate::error::{EvalError, Result};
use crate::evaluation::{
    Confidence, ConfidenceLevel, ConstraintStatus, Evaluation, EvidenceProblem, EvidenceSummary,
    ScoreSummary, TaskSummary, TerminationResult, EVALUATION_SCHEMA_VERSION,
};
use crate::evidence::{Evidence, EvidenceIndex, EvidenceKind, EvidenceState};
use crate::penalty::evaluate_penalties;
use crate::policy::Policy;
use crate::recommendation::recommend;
use crate::reward::evaluate_rewards;
use crate::tasks::TaskGraph;
use crate::termination::{evaluate_termination, ScoreView};

#[derive(Debug, Clone, Default)]
pub struct EvaluateOptions {
    /// Restrict rewards, penalties and recommendations to one task. Hard
    /// constraints and termination remain session-wide by design.
    pub task_filter: Option<String>,
}

pub struct Engine {
    policy: Policy,
}

impl Engine {
    pub fn new(policy: Policy) -> Result<Self> {
        policy.validate()?;
        Ok(Self { policy })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn evaluate(&self, input: SessionInput) -> Result<Evaluation> {
        self.evaluate_with_options(input, &EvaluateOptions::default())
    }

    pub fn evaluate_with_options(
        &self,
        input: SessionInput,
        options: &EvaluateOptions,
    ) -> Result<Evaluation> {
        let policy = &self.policy;

        // 1. Deterministic event order, duplicate detection.
        let (events, mut warnings) = dedupe_events(input.events)?;

        // 2. One session per evaluation.
        let session_ids: BTreeSet<&str> = events.iter().map(|e| e.session_id.as_str()).collect();
        if session_ids.len() > 1 {
            return Err(EvalError::event(format!(
                "events belong to {} sessions ({}); evaluate one session at a time",
                session_ids.len(),
                session_ids.iter().copied().collect::<Vec<_>>().join(", ")
            )));
        }
        let session_id = session_ids.iter().next().map(|s| s.to_string());

        // 3. Evidence: explicit entries, inline entries, and git facts.
        let caller_evidence = input.evidence.clone();
        let mut git = input.git.clone();
        let mut engine_evidence = Vec::new();
        if let Some(g) = git.as_mut() {
            engine_evidence.push(git_commit_evidence(g));
            if g.base_sha.is_some() {
                engine_evidence.push(git_diff_evidence(g));
            }
            // Deterministic order regardless of caller ordering.
            g.changed_files.sort_by(|a, b| a.path.cmp(&b.path));
        }
        let evidence_index = build_evidence_index(
            &caller_evidence,
            policy.evidence.trust_evidence_file,
            &engine_evidence,
            &events,
        );

        // 4. Task graph.
        let tasks = TaskGraph::build(policy, &events);
        warnings.extend(tasks.warnings.iter().cloned());

        // 5. Context.
        let ctx = EvalContext::new(policy, &events, &tasks, &evidence_index, git.as_ref());

        // 6. Rewards and constraints.
        let rewards = evaluate_rewards(&ctx)?;
        let constraints = evaluate_constraints(&ctx);

        // 7. Provisional termination (no penalties yet) so premature-exit
        //    detection has a verdict. Score thresholds only add CONTINUE and
        //    never change FAIL/UNKNOWN precedence.
        let provisional_score = ScoreView {
            reward_total: rewards.total,
            penalty_total: 0,
            net_score: rewards.total,
            has_evidence: evidence_index.iter().any(|(id, _)| {
                matches!(
                    evidence_index.effective_state(id, ctx.head),
                    EvidenceState::Observed | EvidenceState::Verified
                )
            }),
        };
        let provisional_termination = evaluate_termination(&ctx, &constraints, provisional_score);

        // 8. Penalties.
        let duplicate_claims = crate::reward::duplicate_claims(&rewards.decisions);
        let penalties = evaluate_penalties(&ctx, &provisional_termination, &duplicate_claims)?;

        // 9. Final score and termination.
        let net_score = rewards
            .total
            .checked_add(penalties.total)
            .ok_or(EvalError::Overflow("net score"))?;
        let score = ScoreSummary {
            reward_total: rewards.total,
            penalty_total: penalties.total,
            net_score,
            rewards_awarded: rewards.awards.len(),
            rewards_suppressed: rewards.suppressed,
            penalties_applied: penalties.applied,
        };
        let score_view = ScoreView {
            reward_total: score.reward_total,
            penalty_total: score.penalty_total,
            net_score: score.net_score,
            has_evidence: provisional_score.has_evidence,
        };
        let termination = evaluate_termination(&ctx, &constraints, score_view);

        // 10. Recommendations.
        let recommendations = recommend(&ctx, &termination, &constraints);

        // 11. Task summary.
        let task_summary = TaskSummary {
            total: tasks.tasks.len(),
            required: tasks.tasks.values().filter(|t| t.required).count(),
            completed: tasks.tasks.values().filter(|t| t.completed).count(),
            satisfied: tasks.tasks.values().filter(|t| t.is_satisfied()).count(),
            blocked: tasks.blocked().len(),
            runnable: tasks.runnable().iter().map(|t| t.id.clone()).collect(),
            independent_runnable: tasks.independent_runnable_count(),
        };

        // 12. Evidence summary.
        let evidence_summary = summarize_evidence(&ctx, &events);

        // 13. Confidence, independent of the score.
        let confidence = confidence(&constraints, &evidence_index, ctx.head);

        // 14. Task-scoped view, if requested.
        let (rewards_list, reward_decisions, penalties_list, recommendations, score, mut warnings) =
            if let Some(task_id) = &options.task_filter {
                let mut w = warnings;
                w.push(format!(
                    "task-scoped view for {task_id:?}: hard constraints and termination are session-wide"
                ));
                let awards: Vec<_> = rewards
                    .awards
                    .into_iter()
                    .filter(|a| a.task_id.as_deref() == Some(task_id.as_str()))
                    .collect();
                let decisions: Vec<_> =
                    rewards
                        .decisions
                        .into_iter()
                        .filter(|d| {
                            tasks.tasks.values().any(|t| {
                                t.id == *task_id && t.completion_events.contains(&d.event_id)
                            }) || d.reason.contains(task_id)
                        })
                        .collect();
                let findings: Vec<_> = penalties
                    .findings
                    .into_iter()
                    .filter(|f| f.task_id.as_deref() == Some(task_id.as_str()))
                    .collect();
                let reward_total = awards.iter().try_fold(0i64, |acc, a| {
                    acc.checked_add(a.amount)
                        .ok_or(EvalError::Overflow("task reward total"))
                })?;
                let penalty_total = findings.iter().try_fold(0i64, |acc, f| {
                    acc.checked_add(f.applied_amount)
                        .ok_or(EvalError::Overflow("task penalty total"))
                })?;
                let net = reward_total
                    .checked_add(penalty_total)
                    .ok_or(EvalError::Overflow("task net score"))?;
                let mut recs = recommendations;
                recs.retain(|r| r.task_id.as_deref() == Some(task_id.as_str()));
                (
                    awards,
                    decisions,
                    findings,
                    recs,
                    ScoreSummary {
                        reward_total,
                        penalty_total,
                        net_score: net,
                        rewards_awarded: 0, // recomputed below
                        rewards_suppressed: 0,
                        penalties_applied: 0,
                    },
                    w,
                )
            } else {
                (
                    rewards.awards,
                    rewards.decisions,
                    penalties.findings,
                    recommendations,
                    score,
                    warnings,
                )
            };
        let mut score = score;
        if options.task_filter.is_some() {
            score.rewards_awarded = rewards_list.len();
            score.penalties_applied = penalties_list
                .iter()
                .filter(|f| f.applied_amount != 0)
                .count();
        }

        // 15. Evidence conflicts are warnings, never silently merged.
        for id in evidence_index.conflicts().keys() {
            warnings.push(format!(
                "evidence id {id:?} has conflicting definitions; first definition kept and marked CONFLICTING"
            ));
        }
        warnings.sort();
        warnings.dedup();

        Ok(Evaluation {
            schema_version: EVALUATION_SCHEMA_VERSION,
            mission_id: policy.mission.id.clone(),
            mission_objective: policy.mission.objective.clone(),
            session_id,
            head_sha: ctx.head.map(str::to_string),
            base_sha: ctx.base.map(str::to_string),
            score,
            rewards: rewards_list,
            reward_decisions,
            penalties: penalties_list,
            constraints,
            termination,
            recommendations,
            tasks: task_summary,
            evidence: evidence_summary,
            confidence,
            warnings,
        })
    }
}

fn git_commit_evidence(git: &GitContext) -> Evidence {
    let mut e = Evidence::new("git-head", EvidenceKind::GitCommit);
    e.source = Some("git".into());
    e.head_sha = Some(git.head_sha.clone());
    e.observed = true;
    e.summary = Some(format!("HEAD is {}", git.head_sha));
    e
}

fn git_diff_evidence(git: &GitContext) -> Evidence {
    let mut e = Evidence::new("git-diff", EvidenceKind::GitDiff);
    e.source = Some("git".into());
    e.head_sha = Some(git.head_sha.clone());
    e.base_sha = git.base_sha.clone();
    e.observed = true;
    e.summary = Some(format!(
        "{} changed file(s) between {} and {}",
        git.changed_files.len(),
        git.base_sha.as_deref().unwrap_or("?"),
        git.head_sha
    ));
    e
}

fn summarize_evidence(ctx: &EvalContext<'_>, events: &[crate::event::Event]) -> EvidenceSummary {
    let mut summary = EvidenceSummary::default();
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    for e in events {
        referenced.extend(ctx.event_evidence_ids(e));
    }
    for (id, ev) in ctx.evidence.iter() {
        let state = ctx.evidence_state(id);
        summary.total += 1;
        *summary
            .by_state
            .entry(state_label(state).to_string())
            .or_default() += 1;
        *summary
            .by_kind
            .entry(kind_label(ev.kind).to_string())
            .or_default() += 1;
        if state.is_problem() || state == EvidenceState::SelfReported {
            summary.problems.push(EvidenceProblem {
                id: id.clone(),
                kind: kind_label(ev.kind).to_string(),
                state: state_label(state).to_string(),
                detail: match state {
                    EvidenceState::SelfReported => {
                        "self-reported; not sufficient for a material reward".into()
                    }
                    EvidenceState::Stale => {
                        "recorded for a different HEAD than the evaluated one".into()
                    }
                    EvidenceState::Missing => "referenced but not supplied".into(),
                    EvidenceState::Invalid => "malformed or failed verification".into(),
                    EvidenceState::Conflicting => {
                        "conflicting definitions for the same evidence id".into()
                    }
                    _ => String::new(),
                },
            });
        }
    }
    for id in referenced {
        if ctx.evidence.get(&id).is_none() {
            summary.total += 1;
            *summary.by_state.entry("missing".into()).or_default() += 1;
            summary.problems.push(EvidenceProblem {
                id: id.clone(),
                kind: "unknown".into(),
                state: "missing".into(),
                detail: "referenced by an event but not supplied".into(),
            });
        }
    }
    summary
}

fn confidence(
    constraints: &[crate::evaluation::ConstraintResult],
    evidence: &EvidenceIndex,
    head: Option<&str>,
) -> Confidence {
    let required: Vec<_> = constraints.iter().filter(|c| c.required).collect();
    let any_fail = required.iter().any(|c| c.status == ConstraintStatus::Fail);
    let any_unknown = required
        .iter()
        .any(|c| c.status == ConstraintStatus::Unknown);
    let mut verified = 0usize;
    let mut observed = 0usize;
    let mut self_reported = 0usize;
    for (id, _) in evidence.iter() {
        match evidence.effective_state(id, head) {
            EvidenceState::Verified => verified += 1,
            EvidenceState::Observed => observed += 1,
            EvidenceState::SelfReported => self_reported += 1,
            _ => {}
        }
    }
    let mut basis = Vec::new();
    basis.push(format!("{} required constraint(s)", required.len()));
    if any_fail {
        basis.push("at least one required constraint FAILED".into());
    }
    if any_unknown {
        basis.push("at least one required constraint is UNKNOWN".into());
    }
    basis.push(format!("{verified} verified evidence entr(ies)"));
    basis.push(format!("{observed} observed evidence entr(ies)"));
    basis.push(format!("{self_reported} self-reported evidence entr(ies)"));
    let level = if any_fail || any_unknown {
        ConfidenceLevel::Low
    } else if verified > 0 {
        ConfidenceLevel::High
    } else if observed > 0 {
        ConfidenceLevel::Medium
    } else if self_reported > 0 {
        ConfidenceLevel::Low
    } else {
        ConfidenceLevel::Unknown
    };
    Confidence { level, basis }
}

pub fn state_label(state: EvidenceState) -> &'static str {
    match state {
        EvidenceState::SelfReported => "self_reported",
        EvidenceState::Observed => "observed",
        EvidenceState::Verified => "verified",
        EvidenceState::Missing => "missing",
        EvidenceState::Invalid => "invalid",
        EvidenceState::Stale => "stale",
        EvidenceState::Conflicting => "conflicting",
    }
}

pub fn kind_label(kind: EvidenceKind) -> &'static str {
    match kind {
        EvidenceKind::GitCommit => "git_commit",
        EvidenceKind::GitDiff => "git_diff",
        EvidenceKind::FileHash => "file_hash",
        EvidenceKind::BuildResult => "build_result",
        EvidenceKind::TestResult => "test_result",
        EvidenceKind::RuntimeResult => "runtime_result",
        EvidenceKind::CiResult => "ci_result",
        EvidenceKind::ReviewResult => "review_result",
        EvidenceKind::ArtifactHash => "artifact_hash",
        EvidenceKind::Milestone => "milestone",
        EvidenceKind::ExternalObservation => "external_observation",
        EvidenceKind::OwnerApproval => "owner_approval",
    }
}

/// Convenience used by CLI/MCP to decide whether completion is blocked by a
/// required constraint.
pub fn completion_blocked(constraints: &[crate::evaluation::ConstraintResult]) -> bool {
    constraints.iter().any(blocks_completion)
}

/// Convenience: whether a termination result represents a hard stop that a
/// workflow should refuse to treat as success.
pub fn gate_allows_completion(t: &TerminationResult) -> bool {
    t.completion_allowed
}
