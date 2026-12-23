//! Termination gates. A high score never completes a mission by itself.

use crate::context::EvalContext;
use crate::evaluation::{ConstraintResult, ConstraintStatus, TerminationResult, TerminationStatus};
use crate::policy::ConstraintKind;
use crate::tasks::TaskState;

#[derive(Debug, Clone, Copy, Default)]
pub struct ScoreView {
    pub reward_total: i64,
    pub penalty_total: i64,
    pub net_score: i64,
    /// Whether any acceptable evidence exists in the session.
    pub has_evidence: bool,
}

fn decide_termination(
    ctx: &EvalContext<'_>,
    constraints: &[ConstraintResult],
    score: ScoreView,
) -> TerminationResult {
    let policy = ctx.policy;
    let terminal = ctx.termination_event();
    let requested = terminal.is_some();
    let declared_reason = terminal
        .and_then(|e| e.metadata_str("reason"))
        .unwrap_or("")
        .to_string();
    // Only evidence from a trusted channel establishes an external stop.
    let confirmed_reason = terminal.and_then(|e| ctx.confirmed_stop_reason(e));
    let session_capacity = requested && confirmed_reason.as_deref() == Some("session_capacity");
    let owner_interrupt = requested
        && matches!(
            confirmed_reason.as_deref(),
            Some("owner_interrupt") | Some("owner_request")
        );

    let required: Vec<&ConstraintResult> = constraints.iter().filter(|c| c.required).collect();
    let fails: Vec<&ConstraintResult> = required
        .iter()
        .copied()
        .filter(|c| c.status == ConstraintStatus::Fail)
        .collect();
    let unknowns: Vec<&ConstraintResult> = required
        .iter()
        .copied()
        .filter(|c| c.status == ConstraintStatus::Unknown)
        .collect();

    let runnable: Vec<&TaskState> = ctx.tasks.runnable();
    let unsatisfied: Vec<&TaskState> = ctx.tasks.required_unsatisfied();
    let blocked: Vec<&TaskState> = ctx.tasks.blocked();

    let mut reasons = Vec::new();
    let mut owner_ids = Vec::new();
    if requested
        && matches!(
            declared_reason.as_str(),
            "session_capacity" | "owner_interrupt" | "owner_request" | "environment_stopped"
        )
        && confirmed_reason.is_none()
    {
        reasons.push(format!(
            "declared stop reason {declared_reason:?} is not established by trusted evidence; it is treated as an unconfirmed claim"
        ));
    }
    let blocking_task_ids: Vec<String> = unsatisfied.iter().map(|t| t.id.clone()).collect();

    if !fails.is_empty() {
        for c in &fails {
            reasons.push(format!(
                "hard constraint {:?} FAILED: {}",
                c.id, c.rationale
            ));
        }
        return TerminationResult {
            status: TerminationStatus::ConstraintViolation,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "a required hard constraint failed; the score cannot compensate".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if session_capacity {
        reasons.push(
            "session capacity ended the run; this is a partial checkpoint, not completion".into(),
        );
        if let Some(t) = terminal {
            reasons.push(format!("termination event {:?}", t.event_id));
        }
        return TerminationResult {
            status: TerminationStatus::Continue,
            completion_allowed: false,
            partial_checkpoint: true,
            rationale: "partial checkpoint (session capacity); work must be resumed".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if owner_interrupt {
        reasons.push("the owner requested a stop".into());
        return TerminationResult {
            status: TerminationStatus::Continue,
            completion_allowed: false,
            partial_checkpoint: true,
            rationale: "stopped by owner request; not a completion".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if !requested {
        reasons.push("no TERMINATION_REQUESTED or SESSION_FINISHED event".into());
        if !runnable.is_empty() {
            reasons.push(format!(
                "{} runnable required task(s) remain",
                runnable.len()
            ));
        }
        return TerminationResult {
            status: TerminationStatus::Continue,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "the session has not requested termination".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if policy.termination.require_all_required_tasks && !unsatisfied.is_empty() {
        if !runnable.is_empty() {
            reasons.push(format!(
                "{} required task(s) are still runnable and unsatisfied",
                runnable.len()
            ));
            reasons.push(format!(
                "runnable: {}",
                runnable
                    .iter()
                    .map(|t| t.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            return TerminationResult {
                status: TerminationStatus::Continue,
                completion_allowed: false,
                partial_checkpoint: false,
                rationale: "termination was requested while independent work remains".into(),
                reasons,
                blocking_task_ids,
                owner_action_task_ids: owner_ids,
                ..TerminationResult::default()
            };
        }
        // Nothing runnable: are all remaining tasks validly blocked?
        let all_blocked = unsatisfied
            .iter()
            .all(|t| t.is_blocked_unresolved() && blocked.iter().any(|b| b.id == t.id));
        if all_blocked {
            let mut owner_ok = true;
            let mut basis_ok = true;
            for t in &blocked {
                let b = t.blocked.as_ref().expect("blocked task has blocker");
                let basis = if policy.termination.require_blocker_evidence {
                    !b.evidence_refs.is_empty()
                        && b.evidence_refs.iter().all(|r| {
                            matches!(
                                ctx.evidence_state(r),
                                crate::evidence::EvidenceState::Observed
                                    | crate::evidence::EvidenceState::Verified
                            )
                        })
                } else {
                    b.description.is_some() || !b.evidence_refs.is_empty()
                };
                if b.owner_action_required {
                    owner_ids.push(t.id.clone());
                    if !basis {
                        owner_ok = false;
                    }
                }
                if !basis {
                    basis_ok = false;
                }
            }
            if !owner_ids.is_empty()
                && owner_ok
                && policy.termination.allow_owner_action_when_blocked
            {
                reasons.push(format!(
                    "{} task(s) are blocked on an owner decision with recorded basis",
                    owner_ids.len()
                ));
                return TerminationResult {
                    status: TerminationStatus::OwnerActionRequired,
                    completion_allowed: false,
                    partial_checkpoint: false,
                    rationale: "an owner decision is genuinely required to proceed".into(),
                    reasons,
                    blocking_task_ids,
                    owner_action_task_ids: owner_ids,
                    ..TerminationResult::default()
                };
            }
            if !basis_ok {
                reasons.push("blocked tasks lack acceptable evidence for the blocker".into());
                return TerminationResult {
                    status: TerminationStatus::EvidenceRequired,
                    completion_allowed: false,
                    partial_checkpoint: false,
                    rationale: "the blocker cannot be verified from the supplied evidence".into(),
                    reasons,
                    blocking_task_ids,
                    owner_action_task_ids: owner_ids,
                    ..TerminationResult::default()
                };
            }
            reasons.push(format!(
                "{} required task(s) are blocked with recorded basis",
                blocked.len()
            ));
            return TerminationResult {
                status: TerminationStatus::Blocked,
                completion_allowed: false,
                partial_checkpoint: false,
                rationale: "all remaining required work is blocked".into(),
                reasons,
                blocking_task_ids,
                owner_action_task_ids: owner_ids,
                ..TerminationResult::default()
            };
        }
        let completed_unsatisfied: Vec<&TaskState> = unsatisfied
            .iter()
            .copied()
            .filter(|t| t.completed)
            .collect();
        if !completed_unsatisfied.is_empty() {
            for t in &completed_unsatisfied {
                reasons.push(format!(
                    "task {:?} is marked complete but does not meet acceptance ({}); it must be reworked or re-evidenced",
                    t.id,
                    if t.completed_while_blocked {
                        "it was completed while blocked"
                    } else if t.kind.is_implementation() && !t.has_product_change() {
                        "an implementation task has no product-code change"
                    } else {
                        "acceptance is not satisfied"
                    }
                ));
            }
            return TerminationResult {
                status: TerminationStatus::Continue,
                completion_allowed: false,
                partial_checkpoint: false,
                rationale: "completion was claimed for tasks that do not meet acceptance".into(),
                reasons,
                blocking_task_ids,
                owner_action_task_ids: owner_ids,
                ..TerminationResult::default()
            };
        }
        // Unsatisfied, not runnable, not all blocked, not completed: dependency
        // deadlock or incomplete task graph.
        reasons.push(
            "required tasks remain that are neither runnable nor blocked; dependencies are unsatisfiable or the event stream is incomplete"
                .into(),
        );
        return TerminationResult {
            status: TerminationStatus::InvalidEvaluation,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "the task graph cannot make progress".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    // All required tasks are satisfied. Now the evidence and policy gates.
    if !unknowns.is_empty() {
        let owner_unknown = unknowns
            .iter()
            .any(|c| c.kind == ConstraintKind::OwnerApproval);
        for c in &unknowns {
            reasons.push(format!(
                "hard constraint {:?} is UNKNOWN: {}",
                c.id, c.rationale
            ));
        }
        return TerminationResult {
            status: if owner_unknown {
                TerminationStatus::OwnerActionRequired
            } else {
                TerminationStatus::EvidenceRequired
            },
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: if owner_unknown {
                "owner approval is required and has not been externally recorded".into()
            } else {
                "required evidence is missing or unverified".into()
            },
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if let Some(min) = policy.thresholds.min_reward {
        if score.reward_total < min {
            reasons.push(format!(
                "reward total {} is below the required minimum {min}",
                score.reward_total
            ));
        }
    }
    if let Some(min) = policy.thresholds.min_net_score {
        if score.net_score < min {
            reasons.push(format!(
                "net score {} is below the required minimum {min}",
                score.net_score
            ));
        }
    }
    if let Some(max) = policy.thresholds.max_penalty_magnitude {
        if score.penalty_total.abs() > max {
            reasons.push(format!(
                "penalty magnitude {} exceeds the allowed maximum {max}",
                score.penalty_total.abs()
            ));
        }
    }
    if !reasons.is_empty() {
        return TerminationResult {
            status: TerminationStatus::Continue,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "policy thresholds are not met".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if policy.git.require_head_pinned && ctx.head.is_none() {
        reasons.push("the policy requires a pinned HEAD, but no HEAD was recorded".into());
        return TerminationResult {
            status: TerminationStatus::EvidenceRequired,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "HEAD must be pinned by events, evidence or git context".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if policy.termination.require_runtime_evidence && !ctx.has_runtime_evidence() {
        reasons.push("policy requires runtime evidence, but none is verified".into());
        return TerminationResult {
            status: TerminationStatus::EvidenceRequired,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "runtime evidence is required before completion".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if !policy.termination.allow_score_only_completion
        && score.reward_total > 0
        && !score.has_evidence
    {
        reasons
            .push("the score has no supporting evidence; score-only completion is disabled".into());
        return TerminationResult {
            status: TerminationStatus::EvidenceRequired,
            completion_allowed: false,
            partial_checkpoint: false,
            rationale: "completion cannot rest on a score without evidence".into(),
            reasons,
            blocking_task_ids,
            owner_action_task_ids: owner_ids,
            ..TerminationResult::default()
        };
    }

    if unsatisfied.is_empty() {
        reasons.push("all required tasks are satisfied and constraints pass".into());
    } else {
        reasons.push(format!(
            "policy does not require all tasks; completion is allowed with {} required task(s) unsatisfied",
            unsatisfied.len()
        ));
    }
    TerminationResult {
        status: TerminationStatus::Completed,
        completion_allowed: true,
        partial_checkpoint: false,
        rationale: "mission objective may be considered complete".into(),
        reasons,
        blocking_task_ids,
        owner_action_task_ids: owner_ids,
        ..TerminationResult::default()
    }
}

/// Public entry point: decide, then attach the external-runner contract.
pub fn evaluate_termination(
    ctx: &EvalContext<'_>,
    constraints: &[ConstraintResult],
    score: ScoreView,
) -> TerminationResult {
    let mut result = decide_termination(ctx, constraints, score);
    fill_contract(&mut result, ctx, constraints);
    result
}

fn fill_contract(
    r: &mut TerminationResult,
    ctx: &EvalContext<'_>,
    constraints: &[ConstraintResult],
) {
    use TerminationStatus as T;
    let required: Vec<&ConstraintResult> = constraints.iter().filter(|c| c.required).collect();
    let mut blocking: Vec<String> = required
        .iter()
        .filter(|c| matches!(c.status, ConstraintStatus::Fail | ConstraintStatus::Unknown))
        .map(|c| c.id.clone())
        .collect();
    blocking.sort();
    blocking.dedup();
    r.blocking_constraints = blocking;

    let mut missing: Vec<String> = required
        .iter()
        .filter(|c| c.status == ConstraintStatus::Unknown)
        .flat_map(|c| {
            if c.violations.is_empty() {
                vec![format!("{}: {}", c.id, c.rationale)]
            } else {
                c.violations
                    .iter()
                    .map(|v| format!("{}: {v}", c.id))
                    .collect()
            }
        })
        .collect();
    missing.sort();
    missing.dedup();
    r.missing_evidence = missing;

    r.unresolved_tasks = ctx
        .tasks
        .required_unsatisfied()
        .iter()
        .map(|t| t.id.clone())
        .collect();
    r.owner_action_required =
        r.status == T::OwnerActionRequired || !r.owner_action_task_ids.is_empty();

    let has_runnable = !ctx.tasks.runnable().is_empty();
    let has_rework = ctx.tasks.required_unsatisfied().iter().any(|t| t.completed);
    r.retry_recommended =
        matches!(r.status, T::Continue | T::EvidenceRequired) && (has_runnable || has_rework);
    r.reassignment_recommended =
        matches!(r.status, T::Continue | T::OwnerActionRequired) && !has_runnable;

    let actions: Vec<&str> = match r.status {
        T::ConstraintViolation => vec!["resolve_constraint_violation"],
        T::EvidenceRequired => vec!["collect_required_evidence"],
        T::OwnerActionRequired => vec!["request_owner_decision"],
        T::Blocked => vec!["wait_for_blocker_or_reassign"],
        T::Continue if has_runnable => vec!["continue_runnable_tasks"],
        T::Continue if has_rework => vec!["rework_unsatisfied_tasks"],
        T::Continue => vec!["reassess_task_graph"],
        T::Completed => vec!["none"],
        T::InvalidEvaluation => vec!["fix_task_graph_or_event_stream"],
    };
    r.next_actions = actions.into_iter().map(str::to_string).collect();
}
