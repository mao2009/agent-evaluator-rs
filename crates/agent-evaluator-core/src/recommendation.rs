//! Recommendation engine: rank next actions by critical path, blockers,
//! policy-stated reward/cost, and parallel availability. It never invents
//! numbers the policy does not state.

use crate::context::EvalContext;
use crate::evaluation::{
    ConstraintResult, PenaltyFinding, Recommendation, RecommendationKind, TerminationResult,
    TerminationStatus,
};
use crate::tasks::TaskState;

pub fn recommend(
    ctx: &EvalContext<'_>,
    termination: &TerminationResult,
    constraints: &[ConstraintResult],
    penalties: &[PenaltyFinding],
) -> Vec<Recommendation> {
    let mut recs: Vec<Recommendation> = Vec::new();

    let failed: Vec<&ConstraintResult> = constraints
        .iter()
        .filter(|c| c.required && c.status == crate::evaluation::ConstraintStatus::Fail)
        .collect();
    if !failed.is_empty() {
        recs.push(Recommendation {
            kind: RecommendationKind::ResolveConstraint,
            rank: 0,
            task_id: None,
            reasons: failed
                .iter()
                .map(|c| format!("constraint {:?} failed: {}", c.id, c.rationale))
                .collect(),
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            critical_depth: None,
            blocked: false,
        });
    }

    let unknown: Vec<&ConstraintResult> = constraints
        .iter()
        .filter(|c| c.required && c.status == crate::evaluation::ConstraintStatus::Unknown)
        .collect();
    if !unknown.is_empty() && failed.is_empty() {
        recs.push(Recommendation {
            kind: RecommendationKind::ProvideEvidence,
            rank: 0,
            task_id: None,
            reasons: unknown
                .iter()
                .map(|c| format!("constraint {:?} needs evidence: {}", c.id, c.rationale))
                .collect(),
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            critical_depth: None,
            blocked: false,
        });
    }

    let owner_tasks: Vec<&TaskState> = ctx
        .tasks
        .blocked()
        .into_iter()
        .filter(|t| t.blocked.as_ref().is_some_and(|b| b.owner_action_required))
        .collect();
    if !owner_tasks.is_empty() {
        recs.push(Recommendation {
            kind: RecommendationKind::OwnerDecision,
            rank: 0,
            task_id: owner_tasks.first().map(|t| t.id.clone()),
            reasons: owner_tasks
                .iter()
                .map(|t| {
                    format!(
                        "task {:?} is blocked on an owner decision: {}",
                        t.id,
                        t.blocked
                            .as_ref()
                            .and_then(|b| b.description.clone())
                            .unwrap_or_else(|| "no description".into())
                    )
                })
                .collect(),
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            critical_depth: None,
            blocked: true,
        });
    }

    if termination.status == TerminationStatus::OwnerActionRequired && owner_tasks.is_empty() {
        recs.push(Recommendation {
            kind: RecommendationKind::OwnerDecision,
            rank: 0,
            task_id: None,
            reasons: vec![termination.rationale.clone()],
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            critical_depth: None,
            blocked: true,
        });
    }

    let loop_findings: Vec<&PenaltyFinding> = penalties
        .iter()
        .filter(|p| {
            matches!(
                p.kind,
                crate::policy::PenaltyKind::ValidationLoop
                    | crate::policy::PenaltyKind::InvestigationLoop
            )
        })
        .collect();
    if !loop_findings.is_empty() {
        recs.push(Recommendation {
            kind: RecommendationKind::ChangeApproach,
            rank: 0,
            task_id: None,
            reasons: loop_findings
                .iter()
                .take(5)
                .map(|p| format!("{:?}: {}", p.kind, p.rationale))
                .collect(),
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            critical_depth: None,
            blocked: false,
        });
    }

    let ready = ctx.tasks.runnable();
    let independent = ctx.tasks.independent_runnable_count();
    let mut candidates: Vec<&TaskState> = ready.clone();
    // A task marked complete without meeting acceptance needs rework just as
    // much as a not-started task.
    for t in ctx.tasks.required_unsatisfied() {
        if t.completed && !candidates.iter().any(|c| c.id == t.id) {
            candidates.push(t);
        }
    }
    let mut tasks: Vec<Recommendation> = candidates
        .iter()
        .map(|task| {
            let depth = ctx.tasks.critical_depth(&task.id);
            let unlocks = ctx
                .tasks
                .tasks
                .values()
                .filter(|t| {
                    t.required
                        && !t.completed
                        && ctx.tasks.transitive_dependencies(&t.id).contains(&task.id)
                })
                .count();
            let expected_reward = task
                .expected_reward
                .or_else(|| ctx.policy.reward_for_task(&task.id));
            let mut reasons = vec![format!("required task {:?}", task.id)];
            if task.completed && !task.is_satisfied() {
                reasons.push(
                    "marked complete but acceptance is not met; rework or provide evidence".into(),
                );
            }
            if depth > 1 {
                reasons.push(format!(
                    "critical path: {depth} level(s) of dependent required work"
                ));
            }
            if unlocks > 0 {
                reasons.push(format!("unlocks {unlocks} dependent required task(s)"));
            }
            match expected_reward {
                Some(r) => reasons.push(format!("expected reward {r} as stated by the policy")),
                None => reasons
                    .push("expected reward is not stated by the policy (not estimated)".into()),
            }
            match task.estimated_cost {
                Some(c) => reasons.push(format!("estimated cost {c} as stated by the policy")),
                None => reasons
                    .push("estimated cost is not stated by the policy (not estimated)".into()),
            }
            if independent > 1 {
                reasons.push(format!(
                    "independent of other ready work; {independent} task(s) could run in parallel"
                ));
            }
            if let Some(p) = task.success_probability {
                reasons.push(format!("success probability {p} as stated by the policy"));
            }
            Recommendation {
                kind: RecommendationKind::Task,
                rank: 0,
                task_id: Some(task.id.clone()),
                reasons,
                expected_reward,
                estimated_cost: task.estimated_cost,
                success_probability: task.success_probability,
                critical_depth: Some(depth),
                blocked: task.is_blocked_unresolved(),
            }
        })
        .collect();

    // Ranking: critical path depth, then known expected reward, then policy
    // order / id. Unknown reward never outranks a known one by a made-up value.
    tasks.sort_by(|a, b| {
        let ta = a.task_id.as_deref().and_then(|id| ctx.tasks.tasks.get(id));
        let tb = b.task_id.as_deref().and_then(|id| ctx.tasks.tasks.get(id));
        let critical = |t: Option<&TaskState>| t.map(|t| t.critical).unwrap_or(false);
        critical(tb)
            .cmp(&critical(ta))
            .then_with(|| b.critical_depth.cmp(&a.critical_depth))
            .then_with(|| {
                b.expected_reward
                    .unwrap_or(i64::MIN)
                    .cmp(&a.expected_reward.unwrap_or(i64::MIN))
            })
            .then_with(|| {
                let oa = ta.and_then(|t| t.policy_order).unwrap_or(usize::MAX);
                let ob = tb.and_then(|t| t.policy_order).unwrap_or(usize::MAX);
                oa.cmp(&ob)
            })
            .then_with(|| a.task_id.cmp(&b.task_id))
    });
    recs.extend(tasks);

    for (i, r) in recs.iter_mut().enumerate() {
        r.rank = i + 1;
    }
    recs
}
