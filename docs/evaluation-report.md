# Evaluation report format

All evaluation commands emit the same `Evaluation` document (JSON with
`--format json`, a text rendering by default). The JSON schema version is `1`.

```json
{
  "schema_version": 1,
  "mission_id": "fixture-mission",
  "mission_objective": "exercise the evaluator deterministically",
  "session_id": "s1",
  "session_ids": ["s1"],
  "head_sha": "abc1234",
  "base_sha": null,
  "score": {
    "reward_total": 700,
    "penalty_total": 0,
    "net_score": 700,
    "rewards_awarded": 3,
    "rewards_suppressed": 0,
    "penalties_applied": 0
  },
  "rewards": [
    {"rule_id": "api-implemented", "event_id": "e3", "agent_id": "a1",
     "task_id": "t1", "achievement": "api-boot", "amount": 50}
  ],
  "reward_decisions": [
    {"rule_id": "stage6-passed", "event_id": "e6", "status": "awarded",
     "amount": 500, "achievement": "stage6", "reason": "matched event with acceptable evidence"}
  ],
  "penalties": [
    {"rule_id": "premature-exit", "kind": "premature_exit",
     "severity": "confirmed", "applied_amount": -200, "task_id": null,
     "event_ids": ["e8"], "rationale": "...", "evidence": [], "exceptions": []}
  ],
  "constraints": [
    {"id": "abi-safety-gate", "kind": "required_evidence", "required": true,
     "status": "PASS", "rationale": "...", "evidence_ids": ["review-1"],
     "violations": []}
  ],
  "termination": {
    "status": "COMPLETED",
    "completion_allowed": true,
    "partial_checkpoint": false,
    "rationale": "mission objective may be considered complete",
    "reasons": ["all required tasks are satisfied and constraints pass"],
    "blocking_task_ids": [],
    "owner_action_task_ids": [],
    "retry_recommended": false,
    "reassignment_recommended": false,
    "owner_action_required": false,
    "unresolved_tasks": [],
    "blocking_constraints": [],
    "missing_evidence": [],
    "next_actions": ["none"]
  },
  "recommendations": [],
  "tasks": {"total": 1, "required": 1, "completed": 1, "satisfied": 1,
            "blocked": 0, "runnable": [], "independent_runnable": 0},
  "evidence": {"total": 5, "by_state": {"observed": 5},
               "by_kind": {"runtime_result": 4, "git_diff": 1},
               "by_result": {"pass": 5}, "problems": []},
  "confidence": {"level": "MEDIUM", "basis": ["4 required constraint(s)", "..."]},
  "audit": {
    "evaluator_version": "agent-evaluator-core 0.1.0",
    "evaluator_build": "local",
    "policy_digest": "sha256:...",
    "input_digest": "sha256:...",
    "repository": null,
    "evaluated_head": "abc1234",
    "evidence_ids": ["git-head"]
  },
  "warnings": []
}
```

## The five axes stay separate

- `score` is a record of rewards and penalties. It is **not** a gate.
- `constraints[].status` is `PASS`, `FAIL`, `UNKNOWN` or `NOT_APPLICABLE`.
  Required `FAIL`/`UNKNOWN` block completion.
- `termination.status` is the decision: `CONTINUE`, `COMPLETED`, `BLOCKED`,
  `OWNER_ACTION_REQUIRED`, `EVIDENCE_REQUIRED`, `CONSTRAINT_VIOLATION`,
  `INVALID_EVALUATION`.
- `termination.completion_allowed` is true only for `COMPLETED`.
- `evidence` and `confidence` describe how well the result is supported,
  independently of the score.

A session can therefore have a high `net_score` and still be
`CONSTRAINT_VIOLATION` (see scenario 7), or a negative score and still be
`CONTINUE` with no completion.

## Reward decisions

| Status | Meaning |
| --- | --- |
| `awarded` | matched and claimed an achievement |
| `deduplicated` | the achievement was already claimed (same or another agent) |
| `missing_evidence` | required evidence absent or not acceptable at HEAD |
| `missing_achievement_id` | rule keys on an event achievement id that is absent |
| `max_awards_reached` | per-rule cap reached |

## Penalty findings

`severity` is `CONFIRMED`, `SUSPECTED` or `UNKNOWN`. `applied_amount` is 0 when
the finding did not deduct (unproven, capped, or `count_suspected = false`).
`exceptions` records why a finding was not applied or why a legitimate action
was exempted.

## Task-scoped views

`evaluate_task` / `--task ID` filters rewards, penalty findings and
recommendations to that task and recomputes the displayed score from them. A
warning states that hard constraints and termination remain session-wide,
because safety is not task-local.

## Audit metadata

`audit` records the evaluator version/build, policy digest, input digest,
repository identity, evaluated HEAD and evidence ids. It contains no wall-clock
time, so the evaluation stays deterministic; an operator can add timestamps
outside the evaluation document.

## Runner contract

`termination` also carries `retry_recommended`, `reassignment_recommended`,
`owner_action_required`, `unresolved_tasks`, `blocking_constraints`,
`missing_evidence` and `next_actions`. An external Runner can refuse completion
on `completion_allowed = false`; the evaluator itself never stops or reassigns
an agent.

## Determinism

The same policy and session inputs produce byte-identical JSON. Events are
sorted by `(timestamp, event_id)`, evidence by id, and all collections that
reach the output are sorted.
