//! Human-readable rendering. Machine output is the serde JSON of
//! [`crate::evaluation::Evaluation`]; this module is presentation only.

use crate::evaluation::{ConstraintStatus, Evaluation, RecommendationKind, RewardStatus};

fn head(e: &Evaluation) -> String {
    format!(
        "mission: {} (objective: {})\nsession: {}\nHEAD: {}  base: {}",
        e.mission_id,
        e.mission_objective,
        e.session_id.as_deref().unwrap_or("-"),
        e.head_sha.as_deref().unwrap_or("unknown"),
        e.base_sha.as_deref().unwrap_or("unknown"),
    )
}

pub fn summary(e: &Evaluation) -> String {
    let mut s = String::new();
    s.push_str(&head(e));
    s.push('\n');
    s.push_str(&format!(
        "termination: {:?}  completion_allowed={}  partial_checkpoint={}\n",
        e.termination.status, e.termination.completion_allowed, e.termination.partial_checkpoint
    ));
    s.push_str(&format!("  {}\n", e.termination.rationale));
    for r in &e.termination.reasons {
        s.push_str(&format!("  - {r}\n"));
    }
    s.push_str(&format!(
        "score: reward {}  penalty {}  net {}\n",
        e.score.reward_total, e.score.penalty_total, e.score.net_score
    ));
    s.push_str(&format!(
        "tasks: {} total / {} required / {} completed / {} satisfied / {} blocked / {} runnable (independent {})\n",
        e.tasks.total,
        e.tasks.required,
        e.tasks.completed,
        e.tasks.satisfied,
        e.tasks.blocked,
        e.tasks.runnable.len(),
        e.tasks.independent_runnable
    ));
    s.push_str(&format!(
        "constraints: {} pass, {} fail, {} unknown, {} n/a\n",
        count(e, ConstraintStatus::Pass),
        count(e, ConstraintStatus::Fail),
        count(e, ConstraintStatus::Unknown),
        count(e, ConstraintStatus::NotApplicable)
    ));
    s.push_str(&format!("confidence: {:?}\n", e.confidence.level));
    if !e.warnings.is_empty() {
        s.push_str("warnings:\n");
        for w in &e.warnings {
            s.push_str(&format!("  - {w}\n"));
        }
    }
    s
}

fn count(e: &Evaluation, status: ConstraintStatus) -> usize {
    e.constraints.iter().filter(|c| c.status == status).count()
}

pub fn explain(e: &Evaluation, rule: Option<&str>) -> String {
    let mut s = summary(e);
    s.push_str("\nrewards:\n");
    if e.rewards.is_empty() {
        s.push_str("  (none)\n");
    }
    for a in &e.rewards {
        s.push_str(&format!(
            "  +{}  rule={} achievement={} agent={} event={}\n",
            a.amount, a.rule_id, a.achievement, a.agent_id, a.event_id
        ));
    }
    s.push_str("\nreward decisions:\n");
    let mut shown = 0;
    for d in &e.reward_decisions {
        if let Some(rule) = rule {
            if d.rule_id != rule {
                continue;
            }
        }
        if d.status == RewardStatus::Awarded {
            continue;
        }
        shown += 1;
        s.push_str(&format!(
            "  {}  rule={} event={} amount={} achievement={} reason={}\n",
            status_label(d.status),
            d.rule_id,
            d.event_id,
            d.amount,
            d.achievement.as_deref().unwrap_or("-"),
            d.reason
        ));
    }
    if shown == 0 {
        s.push_str("  (no suppressed or rejected claims)\n");
    }
    s.push_str("\npenalties:\n");
    if e.penalties.is_empty() {
        s.push_str("  (none)\n");
    }
    for p in &e.penalties {
        if let Some(rule) = rule {
            if p.rule_id != rule {
                continue;
            }
        }
        s.push_str(&format!(
            "  {:+}  rule={} severity={:?} task={} events={} :: {}\n",
            p.applied_amount,
            p.rule_id,
            p.severity,
            p.task_id.as_deref().unwrap_or("-"),
            if p.event_ids.is_empty() {
                "-".to_string()
            } else {
                p.event_ids.join(",")
            },
            p.rationale
        ));
        for x in &p.exceptions {
            s.push_str(&format!("      exception: {x}\n"));
        }
    }
    s.push_str("\nconstraints:\n");
    for c in &e.constraints {
        if let Some(rule) = rule {
            if c.id != rule {
                continue;
            }
        }
        s.push_str(&format!(
            "  {:?}  id={} required={} :: {}\n",
            c.status, c.id, c.required, c.rationale
        ));
        for v in &c.violations {
            s.push_str(&format!("      - {v}\n"));
        }
    }
    s
}

fn status_label(s: RewardStatus) -> &'static str {
    match s {
        RewardStatus::Awarded => "AWARDED",
        RewardStatus::Deduplicated => "DEDUPLICATED",
        RewardStatus::MissingEvidence => "MISSING_EVIDENCE",
        RewardStatus::EvidenceFailed => "EVIDENCE_FAILED",
        RewardStatus::MissingAchievementId => "MISSING_ACHIEVEMENT_ID",
        RewardStatus::MaxAwardsReached => "MAX_AWARDS_REACHED",
    }
}

pub fn next(e: &Evaluation) -> String {
    let mut s = String::new();
    s.push_str(&format!("termination: {:?}\n", e.termination.status));
    if e.recommendations.is_empty() {
        s.push_str("no recommendation: no runnable work and no pending decision\n");
        return s;
    }
    for r in &e.recommendations {
        let kind = match r.kind {
            RecommendationKind::Task => "task",
            RecommendationKind::OwnerDecision => "owner_decision",
            RecommendationKind::ResolveConstraint => "resolve_constraint",
            RecommendationKind::ProvideEvidence => "provide_evidence",
            RecommendationKind::ChangeApproach => "change_approach",
        };
        s.push_str(&format!(
            "{}. [{}] {}{}\n",
            r.rank,
            kind,
            r.task_id.as_deref().unwrap_or("-"),
            if r.blocked { " (blocked)" } else { "" }
        ));
        for reason in &r.reasons {
            s.push_str(&format!("   - {reason}\n"));
        }
        let mut stated = Vec::new();
        if let Some(v) = r.expected_reward {
            stated.push(format!("expected_reward={v}"));
        }
        if let Some(v) = r.estimated_cost {
            stated.push(format!("estimated_cost={v}"));
        }
        if let Some(v) = r.success_probability {
            stated.push(format!("success_probability={v}"));
        }
        if !stated.is_empty() {
            s.push_str(&format!("   policy-stated: {}\n", stated.join(" ")));
        }
    }
    s
}

pub fn gate(e: &Evaluation) -> String {
    format!(
        "gate: {:?} (completion_allowed={})\n{}\n",
        e.termination.status, e.termination.completion_allowed, e.termination.rationale
    )
}

pub fn full_report(e: &Evaluation) -> String {
    let mut s = explain(e, None);
    s.push_str("\nrecommendations:\n");
    if e.recommendations.is_empty() {
        s.push_str("  (none)\n");
    }
    for r in &e.recommendations {
        s.push_str(&format!(
            "  {}. {:?} task={} reasons={}\n",
            r.rank,
            r.kind,
            r.task_id.as_deref().unwrap_or("-"),
            r.reasons.join("; ")
        ));
    }
    s.push_str("\nevidence:\n");
    s.push_str(&format!(
        "  total={}  by_state={:?}  by_kind={:?}\n",
        e.evidence.total, e.evidence.by_state, e.evidence.by_kind
    ));
    for p in &e.evidence.problems {
        s.push_str(&format!(
            "  problem: {} ({}) state={} :: {}\n",
            p.id, p.kind, p.state, p.detail
        ));
    }
    s.push_str(&format!("\nconfidence: {:?}\n", e.confidence.level));
    for b in &e.confidence.basis {
        s.push_str(&format!("  - {b}\n"));
    }
    s
}
