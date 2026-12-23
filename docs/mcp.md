# MCP server

`agent-evaluator mcp [--policy FILE]` runs a read-only Model Context Protocol
server over stdio (JSON-RPC 2.0, one message per line).

Supported protocol versions: `2024-11-05`, `2025-03-26`, `2025-06-18`. The
server echoes the requested version when supported and otherwise answers
`2024-11-05`.

The server is **read-only**:

- It evaluates data supplied inline in the request.
- It does not read arbitrary filesystem paths, run commands, write git, open
  network connections, or stop/reassign agents.
- It never modifies a repository or a policy.

Optional `--policy` provides a default policy for tools that omit
`policy_toml`; the file is read once at startup by the trusted operator.
`--locked` (requires `--policy`) is the operational trust-boundary mode: any
per-request `policy_toml` is rejected, so an evaluated agent cannot substitute
its own policy. `--policy-lock sha256:...` additionally pins the startup policy
digest and implies `--locked`. Without `--locked` the server runs in development mode.

## Tools

| Tool | Arguments | Result |
| --- | --- | --- |
| `validate_policy` | `policy_toml` | `{valid, schema_version, mission_id, mission_objective, rewards, penalties, constraints}` |
| `validate_event` | `events` | `{valid, events, sessions}` |
| `evaluate_session` | `policy_toml`, `events`, `evidence_json?`, `analyzer_reports?` | full evaluation document |
| `evaluate_task` | as above + `task_id` | task-scoped evaluation document |
| `explain_evaluation` | as above + `rule_id?` | `{evaluation, explanation}` |
| `check_constraints` | session arguments | `{constraints, completion_blocked}` |
| `check_termination` | session arguments | termination object |
| `recommend_next_task` | session arguments | recommendation array |
| `get_evaluation_report` | session arguments | `{evaluation, report}` |

`events` accepts a JSON array or JSONL as a string. `evidence_json` is a JSON
array (or an object with an `evidence` array). `analyzer_reports` is an array of
analyzer/CI report objects.

Evidence trust follows the supplied policy: inline event evidence is always
self-reported; `evidence_json` and `analyzer_reports` are observed only with
`[evidence] trust_evidence_file = true` / `trust_external_reports = true`.
Unknown tool arguments are rejected.

The input schema is `additionalProperties: false` for every tool.

## Example

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"demo","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"check_termination","arguments":{"policy_toml":"schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"o\"\n","events":"{\"schema_version\":1,\"event_id\":\"e1\",\"session_id\":\"s\",\"agent_id\":\"a\",\"timestamp\":\"2026-01-01T00:00:00Z\",\"event_type\":\"SESSION_STARTED\"}"}}}
```

The server answers `id` 1, 2 and 3; the notification gets no response.

## Errors

- Malformed JSON: JSON-RPC error `-32700`.
- Invalid request object: `-32600`.
- Unknown method: `-32601`.
- Tool failure (bad policy, invalid events, unknown tool): a normal result with
  `isError: true` and a text explanation, per MCP conventions. The server keeps
  running.
- A line longer than 16 MiB terminates the server with an error rather than
  allocating without bound.

## Client configuration

Typical stdio MCP client configuration:

```json
{
  "mcpServers": {
    "agent-evaluator": {
      "command": "agent-evaluator",
      "args": ["mcp"]
    }
  }
}
```
