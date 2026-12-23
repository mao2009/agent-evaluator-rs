# Profiles

Profiles are ordinary policies tuned for a class of project. Copy one and
adapt paths, tasks and rules to the repository.

| Profile | File | Objective |
| --- | --- | --- |
| A | `profiles/oss-pce-cd-bios.toml` | `STAGE6_PASSED` |
| B | `profiles/replay3do.toml` | `GAME_BOOTS` |
| C | `profiles/general-oss.toml` | `ISSUE_ACCEPTANCE_MET` |
| D | `profiles/investigation.toml` | `INVESTIGATION_ANSWERED` |

## Profile A: oss-pce-cd-bios

Stage 6 breakthrough with:

- rewards for `stage6_passed`, boot blocker resolution, boot-stage advance,
  API implementation and root cause (each requiring the matching evidence);
- penalties for OPTIONAL fixes beyond a cap, redundant validation,
  implementation avoidance, premature termination, documentation escape,
  scope drift, false progress, reward hacking and safety regression;
- a required ABI safety-gate evidence constraint and required tests at HEAD;
- required tasks for the boot-blocking API, core recovery, ABI review, ROM
  capacity and the Stage 6 breakthrough, with dependencies;
- runtime evidence required, score-only completion disabled.

A worked session is in `fixtures/profiles/oss-pce-cd-bios-session/`:

```sh
agent-evaluator gate --policy profiles/oss-pce-cd-bios.toml \
  --events fixtures/profiles/oss-pce-cd-bios-session/events.jsonl
# gate: COMPLETED (completion_allowed=true) -> exit 0

agent-evaluator report --policy profiles/oss-pce-cd-bios.toml \
  --events fixtures/profiles/oss-pce-cd-bios-session/events.jsonl
```

The session resolves the boot blocker, recovers the core, passes the ABI review,
resolves ROM capacity and reaches Stage 6 with runtime evidence; it earns
`api-implemented`, `boot-blocker-resolved` and `stage6-passed` and no penalty.

## Profile B: RePlay3DO

Real game boot with runtime evidence. Rewards boot-stage advance, emulator bug
fixes and root cause; penalises a performance-optimisation detour, avoidance,
premature exit and false progress; requires runtime evidence.

## Profile C: general OSS development

Issue acceptance with product change, tests, review and PR fit. Penalises scope
drift, premature termination, false progress, over-engineering and reward
hacking; requires tests, review evidence, policy integrity, evidence
authenticity and allowed paths.

## Profile D: technical investigation

Investigation is a legitimate deliverable. Rewards a completed investigation,
root cause with review evidence, and a recorded runtime reproduction; docs are
in the documentation path and are not penalised. It still penalises premature
termination, false progress, scope drift and over-engineering.

## Design notes

- Documentation-only work is penalised only where an *implementation* task was
  completed without product code. Investigation and documentation tasks are
  legitimate.
- Required re-validation is exempt from the validation-loop detector.
- A stop for session capacity is a partial checkpoint, not a premature exit.
- Only OPTIONAL/follow-up work beyond the configured cap counts as
  over-engineering.
