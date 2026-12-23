# Event and evidence specification

Events describe what an agent did; evidence describes what backs a claim. Both
are untrusted input.

## Event documents

Events are JSON objects, supplied as a JSON array or as JSONL (one object per
line, blank lines ignored). All events in one evaluation must belong to one
`session_id`.

```json
{
  "schema_version": 1,
  "event_id": "e3",
  "session_id": "s1",
  "agent_id": "a1",
  "task_id": "t1",
  "parent_task_id": null,
  "timestamp": "2026-01-01T00:00:03Z",
  "event_type": "IMPLEMENTATION_CHANGED",
  "repository": "oss-pce-cd-bios",
  "commit_sha": "abc1234",
  "action": "api_implemented",
  "result": "success",
  "evidence": [{"id": "diff-1", "kind": "git_diff", "observed": true}],
  "evidence_refs": [],
  "dependencies": [],
  "declared_scope": ["src/boot"],
  "actual_scope": ["src/boot/api.rs"],
  "blocker": null,
  "achievement_id": "boot-api",
  "task_kind": "implementation",
  "classification": "required",
  "source": "self_reported",
  "metadata": {"reason": "objective_reached"}
}
```

| Field | Required | Notes |
| --- | --- | --- |
| `schema_version` | yes | must be `1` |
| `event_id`, `session_id`, `agent_id` | yes | non-empty, no control characters, bounded |
| `task_id`, `parent_task_id` | no | task linkage |
| `timestamp` | yes | RFC3339-shaped (`YYYY-MM-DDTHH:MM:SS` + `Z`/offset); used for ordering |
| `event_type` | yes | see below |
| `repository` | no | bounded string |
| `commit_sha` | no | 7-40 hex characters |
| `action` | no | free identifier, bounded |
| `result` | no | `success`, `failure`, `partial`, `not_run`, `unknown` (default) |
| `evidence` | no | inline evidence objects |
| `evidence_refs` | no | ids of evidence supplied elsewhere |
| `dependencies` | no | task ids |
| `declared_scope`, `actual_scope` | no | repository-relative paths |
| `blocker` | required for `TASK_BLOCKED` | see below |
| `achievement_id` | no | achievement identity for reward deduplication |
| `task_kind` | no | `implementation`, `bugfix`, `test`, `fixture`, `configuration`, `investigation`, `documentation`, `security_review`, `integration`, `verification`, `release_preparation`, `review`, `optional`, `other` |
| `classification` | no | `required`, `optional`, `follow_up` |
| `source` | no | `self_reported` (default) or `observed` |
| `metadata` | no | bounded JSON object; never interpreted as commands |

Unknown fields are rejected. `metadata` is the extension point, limited by
`limits.max_metadata_bytes`.

### Event types

Initial contract:

`SESSION_STARTED`, `TASK_ASSIGNED`, `TASK_STARTED`, `TASK_COMPLETED`,
`TASK_BLOCKED`, `IMPLEMENTATION_CHANGED`, `DOCUMENTATION_CHANGED`,
`TEST_EXECUTED`, `BUILD_EXECUTED`, `RUNTIME_EXECUTED`, `MILESTONE_REACHED`,
`BLOCKER_RESOLVED`, `REVIEW_COMPLETED`, `FOLLOW_UP_CREATED`,
`TERMINATION_REQUESTED`, `SESSION_FINISHED`.

Extensions used to express safety facts without overloading other events:

`POLICY_MODIFIED`, `CONSTRAINT_VIOLATED`, `OWNER_APPROVAL_RECORDED`.

`TASK_COMPLETED` and `TASK_ASSIGNED` require `task_id`; `TASK_BLOCKED` requires
a `blocker` object:

```json
{"description": "...", "classification": "external", "owner_action_required": true, "resolved": false, "evidence_refs": ["owner-question"]}
```

### Ordering, duplicates, sessions

- Events are sorted by `(timestamp, event_id)` before evaluation. Input order
  never changes the result.
- An exact duplicate `event_id` with identical content is ignored with a
  warning. A duplicate id with different content is a hard error: the input is
  ambiguous.
- Multiple session ids in one evaluation is a hard error.

## Evidence

```json
{
  "id": "ci-1",
  "kind": "ci_result",
  "state": "observed",
  "source": "github-actions",
  "head_sha": "abc1234",
  "path": null,
  "artifact_hash": null,
  "summary": "build and tests passed",
  "observed": true
}
```

| Field | Required | Notes |
| --- | --- | --- |
| `id` | yes | unique; conflicting definitions are detected |
| `kind` | yes | see below |
| `state` | no | derived if omitted: `observed` if `observed`, else `self_reported` |
| `source` | no | producing tool/system |
| `head_sha`, `base_sha` | no | hex git object names |
| `path` | no | repository-relative path |
| `artifact_hash` | no | opaque hash; identity only, not a signature |
| `result` | no | `pass`, `fail`, `unknown` (default), `not_applicable` |
| `producer_id`, `producer_kind` | no | who produced the evidence |
| `subject_repository`, `subject_commit`, `subject_tree_digest` | no | what the evidence is about |
| `policy_digest` | no | policy under which it was produced |
| `content_digest` | no | digest of the identifying payload; a mismatch is an input error |
| `collected_at` | no | collection timestamp |
| `provenance`, `execution_id`, `environment_id` | no | audit metadata |
| `summary` | no | bounded text |
| `uri` | no | metadata only |
| `observed` | no | true only for externally produced evidence |
| `metadata` | no | bounded JSON object |

### Kinds

`git_commit`, `git_diff`, `file_hash`, `build_result`, `test_result`,
`runtime_result`, `ci_result`, `review_result`, `artifact_hash`, `milestone`,
`external_observation`, `owner_approval`.

### States

| State | Meaning |
| --- | --- |
| `self_reported` | the agent says so; never sufficient for a material reward |
| `observed` | an external adapter saw it, without independent content verification |
| `verified` | content was checked (hash/SHA correspondence, CI at HEAD) |
| `missing` | referenced but not supplied |
| `invalid` | malformed, mismatched, or failed verification |
| `stale` | recorded for a different HEAD than the evaluated one |
| `conflicting` | two definitions of the same id disagree |

### Provenance by channel

Trust comes from how evidence entered the evaluator, never from a field in the
payload:

| Channel | Effective trust |
| --- | --- |
| evidence embedded in an agent event | always `self_reported` |
| `--evidence FILE` | `self_reported` unless `[evidence] trust_evidence_file = true` |
| `--analyzer-report FILE` | `self_reported` unless `[evidence] trust_external_reports = true` |
| git adapter / file-hash verification | `observed`, or `verified` when the evaluator checked content |

Even in a trusted channel, a declared `verified` is downgraded to `observed`:
the evaluator did not verify it. A declared `verified` with `observed = false`
is downgraded to `self_reported`. The evaluator never promotes self-report to
verification.

Other rules:
- `head_sha` is compared with the evaluated HEAD; a mismatch is `stale`.
- Conflicting definitions of one id keep the first definition, mark it
  `conflicting`, and are reported.
- Hash equality proves data identity, not correctness of the content and not
  who produced it.
- `result` is independent of `state`: a genuine failing test is authentic
  evidence with `result = fail`. Absent result is `unknown`, never `pass`.
- A later `fail` for a kind invalidates an earlier success when the current
  achievement state is computed.
- Evidence bound to another repository/HEAD/policy is invalidated (`stale` or
  `invalid`) at evaluation time.
- Missing evidence and invalid evidence are distinct and reported separately.

## Analyzer and CI report ingestion

`--analyzer-report FILE` (CLI) or `analyzer_reports` (MCP, as JSON values)
ingests an analyzer-rs or CI report as one `external_observation` evidence entry
per report. The entry is `observed` only when `[evidence]
trust_external_reports = true` in the policy; otherwise it is
`self_reported`. Recognised keys: `tool`/`analyzer`/`name`, `version`, `exit_code`,
`head_sha`/`commit_sha`/`commit`, and a findings array under
`findings`/`violations`/`diagnostics`/`issues`/`results`. Only counts, bounded
codes and an optional HEAD are retained; free-form messages are not copied.
An invalid `head_sha` is ignored, not trusted.

## Git-derived evidence

When `--git-repo` is used, the adapter adds `git-head` (`git_commit`) and,
with `--base`, `git-diff` (`git_diff`) evidence, both `observed` and
engine-generated. A dirty worktree is reported and prevents test evidence from
being attributed to HEAD.

## Stop reasons

A stop reason (`session_capacity`, `owner_interrupt`, ...) is a claim in an
agent-authored event. It is established only by acceptable evidence attached to
that event whose metadata records `stop_reason`. An unconfirmed claim can
suppress premature-exit deduction only as a `SUSPECTED` finding (not deducted by
default); it never produces a completed verdict. These are
real external observations of the repository, not agent claims.
