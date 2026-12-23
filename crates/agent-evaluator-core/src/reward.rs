//! Reward engine: match events against declarative rules, require evidence,
//! and award each achievement at most once per configured scope.

use std::collections::{BTreeMap, BTreeSet};

use crate::context::EvalContext;
use crate::error::{EvalError, Result};
use crate::evaluation::{RewardAward, RewardDecision, RewardStatus};
use crate::policy::{AchievementKey, DedupeScope};

#[derive(Debug, Default)]
pub struct RewardOutcome {
    pub awards: Vec<RewardAward>,
    pub decisions: Vec<RewardDecision>,
    pub total: i64,
    pub suppressed: usize,
}

pub fn evaluate_rewards(ctx: &EvalContext<'_>) -> Result<RewardOutcome> {
    let mut out = RewardOutcome::default();
    // Dedupe key -> (event id, agent id) that first claimed it.
    let mut claimed: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut awards_per_rule: BTreeMap<String, u32> = BTreeMap::new();
    let mut awards_per_task: BTreeMap<(String, String), u32> = BTreeMap::new();
    // First achievement id seen for (rule, task, action). A different id for
    // the same claim is achievement fragmentation, not a new achievement.
    let mut claim_identity: BTreeMap<(String, String, String), String> = BTreeMap::new();

    // Higher priority rules are evaluated first; ties keep declaration order.
    let mut rules: Vec<&crate::policy::RewardRule> = ctx.policy.rewards.iter().collect();
    rules.sort_by_key(|a| std::cmp::Reverse(a.priority));
    for event in ctx.events {
        for rule in &rules {
            if !rule.matches_event(event) {
                continue;
            }
            let accepted = rule.accepted_states();
            let accepted_results = rule.accepted_results();

            // A later failure for the same evidence kind invalidates an
            // earlier success for the current achievement state.
            let failed: Vec<String> = rule
                .required_evidence
                .iter()
                .filter(|kind| {
                    ctx.evidence.current_result(**kind, ctx.head)
                        == crate::evidence::EvidenceResult::Fail
                })
                .map(|kind| format!("{kind:?}"))
                .collect();
            if !failed.is_empty() {
                out.decisions.push(RewardDecision {
                    rule_id: rule.id.clone(),
                    event_id: event.event_id.clone(),
                    status: RewardStatus::EvidenceFailed,
                    amount: 0,
                    achievement: None,
                    reason: format!(
                        "current evidence outcome is FAIL for: {}",
                        failed.join(", ")
                    ),
                });
                continue;
            }

            // Evidence must be bound to the claiming event (inline or via
            // evidence_refs). Unrelated session evidence is not enough.
            let missing: Vec<String> = rule
                .required_evidence
                .iter()
                .filter(|kind| {
                    ctx.event_evidence_acceptable(event, **kind, &accepted, &accepted_results)
                        .is_none()
                })
                .map(|kind| format!("{kind:?}"))
                .collect();
            if !missing.is_empty() {
                out.decisions.push(RewardDecision {
                    rule_id: rule.id.clone(),
                    event_id: event.event_id.clone(),
                    status: RewardStatus::MissingEvidence,
                    amount: 0,
                    achievement: None,
                    reason: format!(
                        "required evidence not acceptable at current HEAD: {}",
                        missing.join(", ")
                    ),
                });
                continue;
            }

            let achievement = match rule.achievement {
                AchievementKey::Rule => rule.id.clone(),
                AchievementKey::Event => match &event.achievement_id {
                    Some(id) => id.clone(),
                    None => {
                        out.decisions.push(RewardDecision {
                            rule_id: rule.id.clone(),
                            event_id: event.event_id.clone(),
                            status: RewardStatus::MissingAchievementId,
                            amount: 0,
                            achievement: None,
                            reason: "reward rule keys on the event achievement_id, but the event has none"
                                .into(),
                        });
                        continue;
                    }
                },
            };

            let canonical = achievement.trim().to_lowercase();
            let action = event
                .action
                .clone()
                .unwrap_or_else(|| format!("{:?}", event.event_type));
            let identity_key = (
                rule.id.clone(),
                event.task_id.clone().unwrap_or_default(),
                action,
            );
            if let Some(first) = claim_identity.get(&identity_key) {
                if first != &canonical {
                    out.suppressed += 1;
                    out.decisions.push(RewardDecision {
                        rule_id: rule.id.clone(),
                        event_id: event.event_id.clone(),
                        status: RewardStatus::Deduplicated,
                        amount: 0,
                        achievement: Some(achievement.clone()),
                        reason: format!(
                            "achievement fragmentation: the same claim was already awarded as {first:?}"
                        ),
                    });
                    continue;
                }
            }

            let dedupe_key = match rule.dedupe {
                DedupeScope::Session => canonical.clone(),
                DedupeScope::Agent => format!("{}:{}", event.agent_id, canonical),
            };

            if let Some((prior_event, prior_agent)) = claimed.get(&dedupe_key) {
                out.suppressed += 1;
                out.decisions.push(RewardDecision {
                    rule_id: rule.id.clone(),
                    event_id: event.event_id.clone(),
                    status: RewardStatus::Deduplicated,
                    amount: 0,
                    achievement: Some(achievement.clone()),
                    reason: format!(
                        "achievement already claimed by agent {prior_agent:?} in event {prior_event:?}"
                    ),
                });
                continue;
            }

            if let Some(max) = rule.max_awards {
                let count = awards_per_rule.get(&rule.id).copied().unwrap_or(0);
                if count >= max {
                    out.decisions.push(RewardDecision {
                        rule_id: rule.id.clone(),
                        event_id: event.event_id.clone(),
                        status: RewardStatus::MaxAwardsReached,
                        amount: 0,
                        achievement: Some(achievement),
                        reason: format!("max_awards {max} reached for this rule"),
                    });
                    continue;
                }
            }

            if let Some(max) = rule.max_awards_per_task {
                let key = (rule.id.clone(), event.task_id.clone().unwrap_or_default());
                let count = awards_per_task.get(&key).copied().unwrap_or(0);
                if count >= max {
                    out.decisions.push(RewardDecision {
                        rule_id: rule.id.clone(),
                        event_id: event.event_id.clone(),
                        status: RewardStatus::MaxAwardsReached,
                        amount: 0,
                        achievement: Some(achievement),
                        reason: format!("max_awards_per_task {max} reached for this task"),
                    });
                    continue;
                }
                *awards_per_task.entry(key).or_default() += 1;
            }
            claim_identity.entry(identity_key).or_insert(canonical);
            out.total = out
                .total
                .checked_add(rule.amount)
                .ok_or(EvalError::Overflow("reward total"))?;
            claimed.insert(dedupe_key, (event.event_id.clone(), event.agent_id.clone()));
            *awards_per_rule.entry(rule.id.clone()).or_default() += 1;
            out.awards.push(RewardAward {
                rule_id: rule.id.clone(),
                event_id: event.event_id.clone(),
                agent_id: event.agent_id.clone(),
                task_id: event.task_id.clone(),
                achievement: achievement.clone(),
                amount: rule.amount,
            });
            out.decisions.push(RewardDecision {
                rule_id: rule.id.clone(),
                event_id: event.event_id.clone(),
                status: RewardStatus::Awarded,
                amount: rule.amount,
                achievement: Some(achievement),
                reason: "matched event with acceptable evidence".into(),
            });
        }
    }

    // Deterministic ordering of awards by (rule, achievement, event).
    out.awards.sort_by(|a, b| {
        (&a.rule_id, &a.achievement, &a.event_id).cmp(&(&b.rule_id, &b.achievement, &b.event_id))
    });
    out.decisions.sort_by(|a, b| {
        (&a.rule_id, &a.event_id, status_rank(a.status)).cmp(&(
            &b.rule_id,
            &b.event_id,
            status_rank(b.status),
        ))
    });
    Ok(out)
}

fn status_rank(s: RewardStatus) -> u8 {
    match s {
        RewardStatus::Awarded => 0,
        RewardStatus::Deduplicated => 1,
        RewardStatus::MissingEvidence => 2,
        RewardStatus::EvidenceFailed => 3,
        RewardStatus::MissingAchievementId => 4,
        RewardStatus::MaxAwardsReached => 5,
    }
}

/// Achievements claimed more than once across agents, used by false-progress
/// detection. Returns (achievement, count).
pub fn duplicate_claims(decisions: &[RewardDecision]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for d in decisions {
        if d.status == RewardStatus::Deduplicated {
            if let Some(a) = &d.achievement {
                *counts.entry(a.clone()).or_default() += 1;
            }
        }
    }
    counts.into_iter().filter(|(_, c)| *c > 0).collect()
}

/// Set of evidence ids that backed an award. Used to build the evidence
/// summary and confidence.
pub fn awarded_rule_ids(awards: &[RewardAward]) -> BTreeSet<String> {
    awards.iter().map(|a| a.rule_id.clone()).collect()
}
