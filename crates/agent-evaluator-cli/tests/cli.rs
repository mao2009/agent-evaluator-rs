//! End-to-end CLI and MCP transport tests.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agent-evaluator")
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scenario(name: &str, suffix: &str) -> PathBuf {
    root().join("fixtures/scenarios").join(name).join(suffix)
}

fn common_policy() -> PathBuf {
    root().join("fixtures/scenarios/common-policy.toml")
}

fn scenario_dir(name: &str) -> PathBuf {
    root().join("fixtures/scenarios").join(name)
}

/// Build evaluate/gate arguments for a scenario, including its evidence file.
fn scenario_args(command: &str, name: &str) -> Vec<String> {
    let dir = scenario_dir(name);
    let mut args = vec![
        command.to_string(),
        "--policy".to_string(),
        common_policy().to_string_lossy().to_string(),
        "--events".to_string(),
        dir.join("events.jsonl").to_string_lossy().to_string(),
    ];
    let evidence = dir.join("evidence.json");
    if evidence.exists() {
        args.push("--evidence".to_string());
        args.push(evidence.to_string_lossy().to_string());
    }
    args
}

fn run_args(args: &[String]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("failed to run agent-evaluator")
}

fn run(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("failed to run agent-evaluator")
}

fn run_with_stdin_owned(args: &[String], stdin: &str) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn run_with_stdin(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn version_and_help() {
    let out = run(&["--version"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("agent-evaluator"));
    let out = run(&["--help"]);
    assert_eq!(code(&out), 0);
    for cmd in [
        "init", "policy", "event", "evaluate", "explain", "next", "gate", "report", "mcp",
    ] {
        assert!(stdout(&out).contains(cmd), "help is missing {cmd}");
    }
}

#[test]
fn policy_validate_ok_and_invalid() {
    let out = run(&["policy", "validate", common_policy().to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("policy valid"));

    let out = run_with_stdin(
        &["policy", "validate", "-"],
        "schema_version = 1\nnope = true\n",
    );
    assert_eq!(code(&out), 3);
    assert!(stderr(&out).contains("unknown field"));
    assert!(stdout(&out).is_empty(), "errors must not go to stdout");
}

#[test]
fn event_validate_ok_and_invalid() {
    let path = scenario("01_boot_blocker_fixed", "events.jsonl");
    let out = run(&[
        "event",
        "validate",
        path.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["valid"], true);
    assert_eq!(v["events"], 8);

    let out = run_with_stdin(
        &["event", "validate", "-"],
        "{\"schema_version\":1,\"event_id\":\"e1\"}\n",
    );
    assert_eq!(code(&out), 4);
    assert!(stdout(&out).is_empty());
}

#[test]
fn evaluate_outputs_stable_json() {
    let mut args = scenario_args("evaluate", "01_boot_blocker_fixed");
    args.push("--format".into());
    args.push("json".into());
    let out = run_args(&args);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["mission_id"], "fixture-mission");
    assert_eq!(v["termination"]["status"], "COMPLETED");
    assert_eq!(v["score"]["reward_total"], 700);
}

#[test]
fn gate_exit_codes() {
    let cases = [
        ("01_boot_blocker_fixed", 0),
        ("05_premature_exit", 9),
        ("06_owner_decision_wait", 7),
        ("09_stale_ci_reuse", 6),
        ("14_policy_tamper", 5),
    ];
    for (scenario_name, expected) in cases {
        let out = run_args(&scenario_args("gate", scenario_name));
        assert_eq!(code(&out), expected, "{scenario_name}: {}", stdout(&out));
    }
}

#[test]
fn stdin_is_supported_for_events() {
    let events =
        std::fs::read_to_string(scenario("01_boot_blocker_fixed", "events.jsonl")).unwrap();
    let args = vec![
        "evaluate".to_string(),
        "--policy".to_string(),
        common_policy().to_string_lossy().to_string(),
        "--events".to_string(),
        "-".to_string(),
        "--format".to_string(),
        "json".to_string(),
        "--evidence".to_string(),
        scenario_dir("01_boot_blocker_fixed")
            .join("evidence.json")
            .to_string_lossy()
            .to_string(),
    ];
    let out = run_with_stdin_owned(&args, &events);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["termination"]["status"], "COMPLETED");
}

#[test]
fn init_writes_a_valid_policy() {
    let dir = std::env::temp_dir().join(format!("agent-evaluator-init-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = run(&["init", dir.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let policy = dir.join("agent-evaluation.toml");
    assert!(policy.exists());
    let out = run(&["policy", "validate", policy.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    // Refuses to overwrite without --force.
    let out = run(&["init", dir.to_str().unwrap()]);
    assert_eq!(code(&out), 1);
    let out = run(&["init", dir.to_str().unwrap(), "--force"]);
    assert_eq!(code(&out), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn output_file_is_written() {
    let dir = std::env::temp_dir().join(format!("agent-evaluator-out-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let output = dir.join("evaluation.json");
    let out = run(&[
        "evaluate",
        "--policy",
        common_policy().to_str().unwrap(),
        "--events",
        scenario("01_boot_blocker_fixed", "events.jsonl")
            .to_str()
            .unwrap(),
        "--format",
        "json",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty());
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(v["mission_id"], "fixture-mission");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn mcp_stdio_handshake_and_tools() {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"validate_policy","arguments":{"policy_toml":"schema_version = 1\n[mission]\nid = \"m\"\nobjective = \"o\"\n"}}})
        )
        .unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let lines: Vec<Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "notification must not get a response");
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "agent-evaluator");
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 9);
    assert_eq!(lines[2]["result"]["isError"], false);
}

#[test]
fn evaluate_rejects_multiple_stdin_inputs() {
    let out = run_with_stdin(
        &["evaluate", "--policy", "-", "--events", "-"],
        "schema_version = 1\n",
    );
    assert_eq!(code(&out), 2);
}
