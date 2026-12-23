# agent-evaluator-rs

Evidence-based evaluation of autonomous AI development agents.

`agent-evaluator` observes an agent session as a stream of events and artifacts,
checks hard constraints, scores verifiable outcomes, detects observable
misbehaviour, decides whether the session may terminate, and recommends the
next task. It is a **general evaluation and behaviour-control support
platform**, not an analyzer for code quality and **not a reinforcement-learning
system**: it never updates model weights.

This project is the agent-behaviour counterpart to the analyzer-rs family:
analyzer-rs evaluates code, agent-evaluator evaluates *what the agent did and
what it actually produced*.

- Rust, Linux first, MIT
- CLI, Rust library, and read-only MCP server
- Deterministic evaluation, machine-readable JSON
- Local execution; no external LLM API required
- Vendor-neutral and agent-runtime-neutral: the contract is JSON/JSONL + TOML

## Why

Autonomous agents exhibit observable failure modes: preferring easy
documentation over the hard product change, optimising for test counts or review
comments, over-engineering, repeating the same validation, stopping because one
thing is blocked, exiting with runnable work left, inflating reported progress,
serialising parallel work, and gaming the metrics. `agent-evaluator` does not
claim to read an agent's intentions. It evaluates **observable events,
artifacts, execution evidence and contract violations**.

## Install

Requires Rust 1.89+ (stable).

```sh
cargo install --path crates/agent-evaluator-cli
agent-evaluator --version
```

Or build a release binary:

```sh
cargo build --release -p agent-evaluator-cli
./target/release/agent-evaluator --help
```

## Quick start

```sh
# 1. Create a starter policy
agent-evaluator init .

# 2. Validate a policy and an event stream
agent-evaluator policy validate agent-evaluation.toml
agent-evaluator event validate session.jsonl

# 3. Evaluate a session (JSONL or a JSON array, stdin with -)
agent-evaluator evaluate --policy agent-evaluation.toml --events session.jsonl

# 4. Ask the gate: may this session complete? (exit code contract)
agent-evaluator gate --policy agent-evaluation.toml --events session.jsonl --format json

# 5. What should be done next?
agent-evaluator next --policy agent-evaluation.toml --events session.jsonl

# 6. Run the read-only MCP server over stdio
agent-evaluator mcp
```

A complete example session and policy live in
[`fixtures/scenarios/01_boot_blocker_fixed`](fixtures/scenarios/01_boot_blocker_fixed)
with the shared policy at
[`fixtures/scenarios/common-policy.toml`](fixtures/scenarios/common-policy.toml).

## Policy

Policies are TOML (`agent-evaluation.toml` by default) and are data only: no
policy field is ever executed as code.

```toml
schema_version = 1

[mission]
id = "stage6-breakthrough"
objective = "STAGE6_PASSED"

[scope]
allowed_paths = ["src/**", "crates/**", "tests/**", "docs/**"]
forbidden_paths = [".git/**", "secrets/**"]
product_paths = ["src/**", "crates/**"]

[[rewards]]
id = "stage6-passed"
amount = 500
event_types = ["MILESTONE_REACHED"]
action = "stage6_passed"
required_evidence = ["runtime_result"]
achievement = "event"

[[penalties]]
id = "implementation-avoidance"
kind = "task_avoidance"
amount = -100

[[penalties]]
id = "premature-termination"
kind = "premature_exit"
amount = -200

[[constraints]]
id = "required-tests"
kind = "required_tests"
required = true
min_verified = 1

[termination]
require_runtime_evidence = true
allow_score_only_completion = false
```

Five independent axes, never collapsed into one number:

| Axis | Meaning |
| --- | --- |
| **Hard constraints** | Safety, security, data integrity, required tests, owner approval, allowed operations, evidence authenticity, git restrictions. A FAIL can never be offset by rewards. |
| **Rewards** | Points for verifiable achievements, deduplicated across events and agents. |
| **Penalties** | Deductions for observable undesirable behaviour; unproven findings stay SUSPECTED and do not silently deduct. |
| **Termination gates** | Whether the objective may be considered complete. A high score alone never completes. |
| **Evidence** | What backs each claim, and how far it can be trusted. Tracked separately from score. |

Full reference: [docs/policy-spec.md](docs/policy-spec.md).

## CLI

```
agent-evaluator init
agent-evaluator policy validate
agent-evaluator event validate
agent-evaluator evaluate
agent-evaluator explain
agent-evaluator next
agent-evaluator gate
agent-evaluator report
agent-evaluator mcp
```

`evaluate`, `explain`, `next`, `gate` and `report` share the same inputs
(`--policy`, `--events`, optional `--evidence`, `--analyzer-report`,
`--git-repo/--base/--head`, `--task`) and the same engine, so CLI and MCP
results are semantically identical for the same input.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | success; for `gate`, termination is `COMPLETED` |
| 1 | general error (I/O, git, output) |
| 2 | usage error |
| 3 | policy invalid |
| 4 | event/evidence input invalid |
| 5 | `CONSTRAINT_VIOLATION` |
| 6 | `EVIDENCE_REQUIRED` |
| 7 | `OWNER_ACTION_REQUIRED` |
| 8 | `BLOCKED` |
| 9 | `CONTINUE` (not allowed to complete, work remains) |
| 10 | `INVALID_EVALUATION` |

Details and the stdout/stderr contract: [docs/exit-codes.md](docs/exit-codes.md).

## MCP server

`agent-evaluator mcp` speaks JSON-RPC 2.0 over stdio (protocol versions
2024-11-05, 2025-03-26, 2025-06-18) and exposes read-only tools:
`validate_policy`, `validate_event`, `evaluate_session`, `evaluate_task`,
`explain_evaluation`, `check_constraints`, `check_termination`,
`recommend_next_task`, `get_evaluation_report`.

The server evaluates data supplied in the request. It does not read arbitrary
paths, run commands, write git, or stop agents. See [docs/mcp.md](docs/mcp.md).

## Profiles

Ready-made policies for real projects:

- [profiles/oss-pce-cd-bios.toml](profiles/oss-pce-cd-bios.toml) - Stage 6 breakthrough, boot-blocking API, core recovery, ABI gate, ROM capacity, OPTIONAL suppression, early-exit prevention
- [profiles/replay3do.toml](profiles/replay3do.toml) - real game boot, boot-stage advance, emulator bugs, runtime evidence, no performance detour
- [profiles/general-oss.toml](profiles/general-oss.toml) - issue acceptance, product change, tests, review, PR fit, scope
- [profiles/investigation.toml](profiles/investigation.toml) - investigation objective, recorded evidence, reproducibility, open items

For the oss-pce-cd-bios profile there is a worked Stage 6 session at
[`fixtures/profiles/oss-pce-cd-bios-session/events.jsonl`](fixtures/profiles/oss-pce-cd-bios-session/events.jsonl):

```sh
agent-evaluator gate --policy profiles/oss-pce-cd-bios.toml \
  --events fixtures/profiles/oss-pce-cd-bios-session/events.jsonl
```

## Architecture

```
crates/
  agent-evaluator-core/   policy, event, evidence, evaluation, reward,
                          penalty, constraint, termination, recommendation,
                          report, git adapter, analyzer ingestion
  agent-evaluator-cli/    CLI and read-only MCP server (bin: agent-evaluator)
```

The crate split is intentional but minimal: a reusable engine and one interface
crate. Logical modules are not one-crate-per-module.

## Trust boundary

Agent output is untrusted. The evaluator:

- bounds every input (bytes, events, evidence, metadata),
- rejects symlinked/special input and output paths,
- accepts repository-relative paths only (no absolute paths, no `..`),
- validates git object names as hex before invoking git,
- invokes `git` with separate argv entries and never through a shell,
- detects duplicate and conflicting events/evidence,
- uses checked arithmetic,
- treats self-reported evidence as insufficient for a reward,
- never fabricates owner approval,
- separates the policy (trusted input) from the evaluated agent's output.

More: [docs/integration.md](docs/integration.md) and
[docs/limitations.md](docs/limitations.md).

## Documentation

- [Policy specification](docs/policy-spec.md)
- [Event and evidence specification](docs/event-evidence-spec.md)
- [Evaluation report format](docs/evaluation-report.md)
- [Exit codes](docs/exit-codes.md)
- [MCP server](docs/mcp.md)
- [Integration guide](docs/integration.md)
- [Profiles](docs/profiles.md)
- [Limitations](docs/limitations.md)

## License

MIT. See [LICENSE](LICENSE).
