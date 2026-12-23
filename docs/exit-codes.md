# Exit codes

The CLI uses a stable contract so CI and supervisors can act mechanically.

| Code | Name | Meaning |
| --- | --- | --- |
| 0 | OK | command succeeded; for `gate`, termination is `COMPLETED` |
| 1 | GENERAL_ERROR | I/O, git adapter, output or other environment error |
| 2 | USAGE | invalid arguments or argument combination |
| 3 | POLICY_INVALID | policy missing, unparsable, or failed validation |
| 4 | INPUT_INVALID | event or evidence input missing, unparsable, or invalid |
| 5 | CONSTRAINT_VIOLATION | a required hard constraint failed |
| 6 | EVIDENCE_REQUIRED | required evidence is missing or unverified |
| 7 | OWNER_ACTION_REQUIRED | a genuine owner decision is needed |
| 8 | BLOCKED | all remaining required work is validly blocked |
| 9 | CONTINUE | not allowed to complete; runnable or reworkable work remains |
| 10 | INVALID_EVALUATION | the evaluation itself is inconsistent |

Codes 5-10 are produced only by `gate`, mapped from the termination status.
`evaluate`, `explain`, `next` and `report` exit 0 when an evaluation was
produced, whatever the verdict: use `gate` (or inspect `termination.status`) to
enforce it. `mcp` exits 0 on clean EOF and 1 on a transport error.

## Gate mapping

| Termination status | Exit |
| --- | --- |
| `COMPLETED` | 0 |
| `CONSTRAINT_VIOLATION` | 5 |
| `EVIDENCE_REQUIRED` | 6 |
| `OWNER_ACTION_REQUIRED` | 7 |
| `BLOCKED` | 8 |
| `CONTINUE` | 9 |
| `INVALID_EVALUATION` | 10 |

A workflow that must refuse to merge/close on an incomplete session can simply
require `agent-evaluator gate ...` to exit 0.

## stdout / stderr

- Machine and human results go to **stdout**.
- Diagnostics and errors go to **stderr**, prefixed with `agent-evaluator:`.
- On error, stdout is left empty so a pipeline never parses a partial result.
- `--output FILE` writes the result to the file instead of stdout.
