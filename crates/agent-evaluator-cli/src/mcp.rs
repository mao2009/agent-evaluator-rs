//! Read-only MCP server over stdio.
//!
//! The server only evaluates data supplied in the request. It never reads
//! arbitrary paths, never executes commands, and never writes to git or to the
//! repository. Tool arguments are validated with the same parsers as the CLI.

use std::io::{BufRead, Write};

use agent_evaluator_core::analyzer::ingest_analyzer_report;
use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::{Engine, EvaluateOptions};
use agent_evaluator_core::input::{parse_events_bytes, parse_evidence_bytes, parse_policy_str};
use agent_evaluator_core::limits::Limits;
use agent_evaluator_core::policy::Policy;
use agent_evaluator_core::report;
use serde_json::{json, Value};

const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const SUPPORTED_PROTOCOLS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

pub fn run(default_policy: Option<Policy>, locked: bool) -> Result<i32, String> {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    loop {
        let line = match read_line_bounded(&mut reader, MAX_LINE_BYTES) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(e) => return Err(format!("cannot read stdin: {e}")),
        };
        let text = match std::str::from_utf8(&line) {
            Ok(t) => t.trim(),
            Err(_) => {
                write_message(
                    &mut writer,
                    &error_response(Value::Null, -32700, "request is not UTF-8"),
                )?;
                continue;
            }
        };
        if text.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                write_message(
                    &mut writer,
                    &error_response(Value::Null, -32700, &format!("parse error: {e}")),
                )?;
                continue;
            }
        };
        if let Some(response) = handle(request, default_policy.as_ref(), locked) {
            write_message(&mut writer, &response)?;
        }
    }
    Ok(0)
}

fn write_message(w: &mut impl Write, value: &Value) -> Result<(), String> {
    serde_json::to_writer(&mut *w, value).map_err(|e| format!("cannot serialize: {e}"))?;
    w.write_all(b"\n")
        .and_then(|_| w.flush())
        .map_err(|e| format!("cannot write stdout: {e}"))
}

/// Bounded line reader: rejects a line longer than `max` instead of allocating
/// without limit.
fn read_line_bounded(reader: &mut impl BufRead, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(if out.is_empty() { None } else { Some(out) });
        }
        if let Some(pos) = available.iter().position(|b| *b == b'\n') {
            if out.len() + pos > max {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "JSON-RPC line exceeds the size limit",
                ));
            }
            out.extend_from_slice(&available[..=pos]);
            reader.consume(pos + 1);
            return Ok(Some(out));
        }
        let len = available.len();
        if out.len() + len > max {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "JSON-RPC line exceeds the size limit",
            ));
        }
        out.extend_from_slice(available);
        reader.consume(len);
    }
}

fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn handle(request: Value, default_policy: Option<&Policy>, locked: bool) -> Option<Value> {
    let Some(obj) = request.as_object() else {
        return Some(error_response(
            Value::Null,
            -32600,
            "invalid request: expected a JSON object",
        ));
    };
    let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let id = obj.get("id").cloned();
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    // Notifications never get a response.
    let id = id?;

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let version = if SUPPORTED_PROTOCOLS.contains(&requested) {
                requested
            } else {
                "2024-11-05"
            };
            Some(response(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "agent-evaluator", "version": crate::version()},
                    "instructions": "Read-only evaluation tools. Supply policy_toml and events (JSON or JSONL) inline. No filesystem, shell, git or network access is available through this server."
                }),
            ))
        }
        "ping" => Some(response(id, json!({}))),
        "tools/list" => Some(response(id, json!({"tools": tool_definitions()}))),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            let result = match dispatch_tool(name, &arguments, default_policy, locked) {
                Ok(value) => tool_ok(&value),
                Err(message) => tool_err(&message),
            };
            Some(response(id, result))
        }
        _ => Some(error_response(
            id,
            -32601,
            &format!("method not found: {method}"),
        )),
    }
}

fn tool_ok(value: &Value) -> Value {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into());
    json!({"content": [{"type": "text", "text": text}], "isError": false})
}

fn tool_err(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn tool_definitions() -> Vec<Value> {
    let session_props = json!({
        "policy_toml": {"type": "string", "description": "Policy document (TOML). Required unless the server was started with --policy."},
        "events": {"type": "string", "description": "Events as a JSON array or JSONL."},
        "evidence_json": {"type": "string", "description": "Optional evidence JSON array, or object with an evidence array."},
        "analyzer_reports": {"type": "array", "items": {"type": "object"}, "description": "Optional analyzer/CI report objects to ingest as evidence."}
    });
    let mut session_required = vec!["events"];
    session_required.push("policy_toml");
    let mut task_props = session_props.clone();
    task_props["task_id"] = json!({"type": "string", "description": "Task to scope the view to."});
    let mut explain_props = task_props.clone();
    explain_props["rule_id"] =
        json!({"type": "string", "description": "Optional rule/constraint id to explain."});
    vec![
        json!({
            "name": "validate_policy",
            "description": "Validate a policy document without evaluating anything.",
            "inputSchema": schema(json!({"policy_toml": {"type": "string"}}), &["policy_toml"])
        }),
        json!({
            "name": "validate_event",
            "description": "Validate events (JSON array or JSONL) against the event schema and limits.",
            "inputSchema": schema(json!({"events": {"type": "string"}}), &["events"])
        }),
        json!({
            "name": "evaluate_session",
            "description": "Evaluate a whole session: rewards, penalties, constraints and termination.",
            "inputSchema": schema(session_props.clone(), &session_required)
        }),
        json!({
            "name": "evaluate_task",
            "description": "Evaluate a session and return a task-scoped view (hard constraints and termination remain session-wide).",
            "inputSchema": schema(task_props, &["policy_toml", "events", "task_id"])
        }),
        json!({
            "name": "explain_evaluation",
            "description": "Evaluate and return the evaluation plus a human-readable explanation.",
            "inputSchema": schema(explain_props, &["policy_toml", "events"])
        }),
        json!({
            "name": "check_constraints",
            "description": "Evaluate and return hard-constraint results only.",
            "inputSchema": schema(session_props.clone(), &session_required)
        }),
        json!({
            "name": "check_termination",
            "description": "Evaluate and return the termination gate only.",
            "inputSchema": schema(session_props.clone(), &session_required)
        }),
        json!({
            "name": "recommend_next_task",
            "description": "Evaluate and return ranked next-task recommendations with reasons.",
            "inputSchema": schema(session_props.clone(), &session_required)
        }),
        json!({
            "name": "get_evaluation_report",
            "description": "Evaluate and return the machine-readable evaluation plus a full text report.",
            "inputSchema": schema(session_props.clone(), &session_required)
        }),
    ]
}

fn dispatch_tool(
    name: &str,
    args: &Value,
    default_policy: Option<&Policy>,
    locked: bool,
) -> Result<Value, String> {
    let common: Vec<&str> = vec!["policy_toml", "events", "evidence_json", "analyzer_reports"];
    let allowed: Vec<&str> = match name {
        "validate_policy" => vec!["policy_toml"],
        "validate_event" => vec!["events"],
        "evaluate_task" => [common.as_slice(), &["task_id"]].concat(),
        "explain_evaluation" => [common.as_slice(), &["task_id", "rule_id"]].concat(),
        "evaluate_session"
        | "check_constraints"
        | "check_termination"
        | "recommend_next_task"
        | "get_evaluation_report" => common,
        _ => Vec::new(),
    };
    if name != "unknown" && !allowed.is_empty() {
        let obj = args
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in obj.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(format!("unknown argument {key:?} for tool {name:?}"));
            }
        }
    }
    match name {
        "validate_policy" => {
            let policy = parse_policy_arg(args, default_policy, locked)?;
            Ok(json!({
                "valid": true,
                "schema_version": policy.schema_version,
                "mission_id": policy.mission.id,
                "mission_objective": policy.mission.objective,
                "rewards": policy.rewards.len(),
                "penalties": policy.penalties.len(),
                "constraints": policy.constraints.len(),
            }))
        }
        "validate_event" => {
            let text = arg_str(args, "events")?;
            let limits = Limits::default();
            if text.len() > limits.max_input_bytes {
                return Err("events input exceeds the size limit".into());
            }
            let events = parse_events_bytes(text.as_bytes(), &limits, "mcp:events")
                .map_err(|e| e.to_string())?;
            let sessions: std::collections::BTreeSet<&str> =
                events.iter().map(|e| e.session_id.as_str()).collect();
            Ok(json!({"valid": true, "events": events.len(), "sessions": sessions}))
        }
        "evaluate_session"
        | "evaluate_task"
        | "explain_evaluation"
        | "check_constraints"
        | "check_termination"
        | "recommend_next_task"
        | "get_evaluation_report" => {
            let policy = parse_policy_arg(args, default_policy, locked)?;
            let input = session_arg(args, &policy)?;
            let task_filter = args
                .get("task_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let engine = Engine::new(policy).map_err(|e| e.to_string())?;
            let eval = engine
                .evaluate_with_options(
                    input,
                    &EvaluateOptions {
                        task_filter: task_filter.clone(),
                    },
                )
                .map_err(|e| e.to_string())?;
            Ok(match name {
                "evaluate_session" => to_value(&eval)?,
                "evaluate_task" => {
                    if task_filter.is_none() {
                        return Err("task_id is required".into());
                    }
                    to_value(&eval)?
                }
                "explain_evaluation" => {
                    let rule = args.get("rule_id").and_then(Value::as_str);
                    json!({
                        "evaluation": to_value(&eval)?,
                        "explanation": report::explain(&eval, rule),
                    })
                }
                "check_constraints" => json!({
                    "constraints": eval.constraints,
                    "completion_blocked": agent_evaluator_core::engine::completion_blocked(&eval.constraints),
                }),
                "check_termination" => to_value(&eval.termination)?,
                "recommend_next_task" => to_value(&eval.recommendations)?,
                "get_evaluation_report" => json!({
                    "evaluation": to_value(&eval)?,
                    "report": report::full_report(&eval),
                }),
                _ => unreachable!(),
            })
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn to_value<T: serde::Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| format!("cannot serialize result: {e}"))
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} is required and must be a string"))
}

fn parse_policy_arg(
    args: &Value,
    default_policy: Option<&Policy>,
    locked: bool,
) -> Result<Policy, String> {
    if locked && args.get("policy_toml").is_some() {
        return Err("policy is locked by the server operator; policy_toml is not accepted".into());
    }
    match args.get("policy_toml").and_then(Value::as_str) {
        Some(text) => {
            if text.len() > Limits::default().max_input_bytes {
                return Err("policy_toml exceeds the size limit".into());
            }
            parse_policy_str(text, "mcp:policy").map_err(|e| e.to_string())
        }
        None => default_policy.cloned().ok_or_else(|| {
            "policy_toml is required (the server has no default policy)".to_string()
        }),
    }
}

fn session_arg(args: &Value, policy: &Policy) -> Result<SessionInput, String> {
    let events_text = arg_str(args, "events")?;
    if events_text.len() > policy.limits.max_input_bytes {
        return Err("events input exceeds the size limit".into());
    }
    let events = parse_events_bytes(events_text.as_bytes(), &policy.limits, "mcp:events")
        .map_err(|e| e.to_string())?;
    let evidence = match args.get("evidence_json").and_then(Value::as_str) {
        Some(text) => {
            if text.len() > policy.limits.max_input_bytes {
                return Err("evidence_json exceeds the size limit".into());
            }
            parse_evidence_bytes(text.as_bytes(), &policy.limits, "mcp:evidence")
                .map_err(|e| e.to_string())?
        }
        None => Vec::new(),
    };
    let mut evidence = evidence;
    if let Some(Value::Array(reports)) = args.get("analyzer_reports") {
        for (i, report) in reports.iter().enumerate() {
            let ingested = ingest_analyzer_report(
                report,
                i,
                &policy.limits,
                policy.evidence.trust_external_reports,
            )
            .map_err(|e| e.to_string())?;
            evidence.extend(ingested);
        }
    }
    Ok(SessionInput {
        events,
        evidence,
        git: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_negotiates_protocol() {
        let req = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}});
        let resp = handle(req, None, false).unwrap();
        assert_eq!(resp["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(resp["result"]["serverInfo"]["name"], "agent-evaluator");
    }

    #[test]
    fn notification_has_no_response() {
        let req = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert!(handle(req, None, false).is_none());
    }

    #[test]
    fn unknown_method_is_an_error() {
        let req = json!({"jsonrpc":"2.0","id":"x","method":"nope"});
        let resp = handle(req, None, false).unwrap();
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[test]
    fn tools_are_listed() {
        let req = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        let resp = handle(req, None, false).unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 9);
    }

    #[test]
    fn evaluate_tool_returns_json() {
        let req = json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"evaluate_session","arguments":{
                "policy_toml":"schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"o\"\n",
                "events":"{\"schema_version\":1,\"event_id\":\"e1\",\"session_id\":\"s\",\"agent_id\":\"a\",\"timestamp\":\"2026-01-01T00:00:00Z\",\"event_type\":\"SESSION_STARTED\"}"
            }}
        });
        let resp = handle(req, None, false).unwrap();
        assert_eq!(resp["result"]["isError"], false, "{resp}");
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["mission_id"], "m");
        assert_eq!(parsed["termination"]["status"], "CONTINUE");
    }

    #[test]
    fn locked_policy_cannot_be_overridden_by_request() {
        let policy = Policy::from_toml_str(
            "schema_version = 1\n[mission]\nid = \"locked\"\nobjective = \"o\"\n",
        )
        .unwrap();
        let req = json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"validate_policy","arguments":{
                "policy_toml":"schema_version = 1\n[mission]\nid = \"other\"\nobjective = \"o\"\n"
            }}
        });
        let resp = handle(req, Some(&policy), true).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        let req = json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"validate_policy","arguments":{}}
        });
        let resp = handle(req, Some(&policy), true).unwrap();
        assert_eq!(resp["result"]["isError"], false);
    }

    #[test]
    fn tool_errors_are_flagged_not_crashing() {
        let req = json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"evaluate_session","arguments":{"policy_toml":"not toml","events":""}}
        });
        let resp = handle(req, None, false).unwrap();
        assert_eq!(resp["result"]["isError"], true);
    }
}
