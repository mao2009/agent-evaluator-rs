# Integration guide

## Git

The git adapter is read-only and only runs a fixed set of commands:

```sh
git -C REPO rev-parse --verify <rev>^{commit}
git -C REPO rev-parse --abbrev-ref HEAD
git -C REPO diff --name-status -z <base> <head> --
git -C REPO ls-tree -z <head> -- <path>
```

- Object names are validated as 7-40 hex characters before use; `HEAD` is
  accepted for `--head` only.
- Arguments are separate argv entries; no shell is involved.
- Paths from git output are validated as repository-relative.
- The adapter never writes: no checkout, fetch, commit, reset or push.

```sh
agent-evaluator evaluate --policy agent-evaluation.toml \
  --events session.jsonl \
  --git-repo . --base a1d3c97 --head HEAD
```

With `--git-repo`, the adapter adds `git-head` and (with `--base`) `git-diff`
evidence, checks evidence staleness against the real HEAD, checks changed paths
against policy scope, and verifies `file_hash` evidence against git blob ids
when `git.verify_file_hashes` is true (default). Product/documentation
classification uses the policy's `product_paths` / `documentation_paths`, so it
is configurable per project.

## analyzer-rs series

The evaluator does not re-implement analyzers. Feed their machine-readable
output as evidence:

```sh
agent-evaluator evaluate --policy agent-evaluation.toml --events session.jsonl \
  --analyzer-report architecture.json \
  --analyzer-report quality-scope.json
```

Each report becomes one `external_observation` evidence entry attributed to the
producing tool, carrying counts and bounded codes. A report's `head_sha` (if
valid hex) is preserved, so a report for an old HEAD is treated as stale rather
than as current success. Free-form messages are not copied into the evaluation.

## CI

CI results are ordinary evidence (`ci_result` / `test_result` / `build_result`).
Prefer the JSON output of your CI system or analyzer, pinned to the evaluated
HEAD:

```sh
agent-evaluator gate --policy agent-evaluation.toml --events session.jsonl \
  --analyzer-report ci-report.json --format json
```

A GitHub API dependency is not required. If a workflow wants to refuse to close
a task, it only needs `gate` to exit 0.

## Agent environments

The stable contract is generic JSONL events plus MCP. Orca, Codex and other
runtimes can emit the event schema directly, or a small adapter can translate
their logs. Runtime-specific control implementations are intentionally not part
of the initial release: the evaluator recommends and gates, it does not force
agents to stop or reassign them. A Supervisor consumes `termination` and
`recommendations` and performs any action.

## Policy locking

`--policy-lock sha256:<64 hex>` on CLI evaluation (and `policy validate`) makes
the run fail with exit 3 if the policy differs. For MCP, start with
`mcp --policy FILE --locked --policy-lock DIGEST`; request-supplied policies are
then rejected. The expected digest must come from the Owner/Supervisor, not from
the evaluated session.

## Session continuation

`--history FILE` (repeatable) prepends earlier events. Sessions may be mixed
only when the policy sets `[session] allow_continuation = true`; the evaluation
then reports all `session_ids`. Identical duplicate events are ignored with a
warning, conflicting duplicates are fatal, and old penalties/tasks remain in
force.

## Trust and security

Agent-generated events, logs, diffs and external reports are untrusted data,
never instructions.

Implemented protections:

- bounded input: bytes, event count, evidence count, metadata bytes, string length, changed files;
- input/output paths must be regular files (symlinks and special files rejected);
- repository-relative path validation (no absolute paths, `..`, NUL, backslash, control characters);
- hex-only git object names and no shell invocation;
- duplicate event detection (identical duplicates ignored; conflicting duplicates are fatal);
- conflicting evidence definitions detected, never merged;
- checked integer arithmetic for every score accumulation;
- evidence provenance comes from the ingestion channel: inline event evidence is always self-reported, caller-supplied evidence files/reports are trusted only by an explicit `[evidence]` policy decision, and only adapters inside the evaluator can produce observed/verified evidence; declared "verified" without verification is downgraded;
- owner approval is never generated or inferred;
- policy and evaluated output are separated; policy tampering is a hard constraint failure;
- free-form report text is not copied into output;
- fail-closed errors: no error path yields a silent pass.

Not implemented (deliberately): cryptographic signatures, remote attestation,
distributed consensus, sandboxing of the evaluated agent. See
[limitations.md](limitations.md).

## Distribution

- `cargo install --path crates/agent-evaluator-cli`
- `cargo build --release -p agent-evaluator-cli` (Linux binary at
  `target/release/agent-evaluator`)
- The library is `agent-evaluator-core`.

No network service, database or external LLM API is required.
