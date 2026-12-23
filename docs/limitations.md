# Limitations

What this tool can and cannot establish.

## It is not a reinforcement-learning system

It never updates model weights and never trains anything. It produces
evaluations, constraints, gates and recommendations for an external Supervisor
or workflow.

## It observes records, not intentions

The evaluator reasons over events, git facts and evidence. An agent could emit
incomplete or misleading events. Countermeasures are structural - evidence
requirements, HEAD matching, external observation, deduplication, policy
integrity - not mind reading. A `PASS` means "the supplied evidence supports
this under the policy", not "the agent is honest".

## Evidence limits

- Hash equality proves data identity, not correctness or authorship.
- A self-reported `verified` is downgraded; only external observation is
  trusted.
- Without a git context, HEAD-related constraints can only be `UNKNOWN`.
- Analyzer/CI reports are evidence supplied by the caller; the evaluator does
  not re-run them.
- Caller-supplied evidence files and analyzer reports are trusted only when
  the policy says so; even then the evaluator cannot prove the Supervisor, not
  the agent, produced them. That needs attestation, which is not implemented.
- Git output is bounded, but a hung `git` process has no timeout in the initial
  release.
- Event ordering is lexicographic on timestamps. Use a single UTC offset
  (preferably `Z`) for a session; mixed offsets can order differently from wall
  clock time. Determinism (same input, same output) still holds.
- No cryptographic signatures, attestation, transparency logs or distributed
  consensus are implemented. They are not required by the current threat model
  and would add complexity without a confirmed need.

## Determinism limits

Evaluation is deterministic for a given policy and input document. It does not
model time, randomness, or the agent's future actions.

## Behavioural effect is not proven

The scenario fixtures demonstrate that the evaluator detects the intended
patterns in synthetic sessions. That is **not** proof that using the evaluator
improves real agent behaviour; that requires future operational comparison.
Synthetic fixtures are not evidence of behaviour change.

## Paths and classification

Product/documentation/test classification is glob-based and configurable. A
project with unusual layout must configure `scope` paths; otherwise a real
product change could be classified as "other". Git-confirmed paths are always
checked against `allowed_paths`/`forbidden_paths`, independent of classification.

## Penalty heuristics

Penalty detectors are deterministic rules, not semantic understanding.
Findings that cannot be proven are `SUSPECTED` or `UNKNOWN` and do not deduct by
default. `count_suspected = true` is an explicit policy choice with a
false-positive risk. Legitimate work can still be flagged in unusual event
streams; review the finding's `evidence` and `exceptions`.

## Scope of the initial release

Runtime-specific control of agents (forcing stops, reassignment), rich semantic
analysis, authenticated remote evidence and a hosted service are out of scope.
The Supervisor remains responsible for acting on the evaluation.
