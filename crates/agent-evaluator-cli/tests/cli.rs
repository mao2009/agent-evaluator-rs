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

fn mcp_responses(input: &str, args: &[&str]) -> (std::process::ExitStatus, Vec<Value>, String) {
    let mut child = Command::new(bin())
        .arg("mcp")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .ok();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    let lines = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    (
        out.status,
        lines,
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn policy_lock_refuses_a_different_policy() {
    let out = run(&[
        "policy",
        "validate",
        common_policy().to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(code(&out), 0);
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    let digest = v["policy_digest"].as_str().unwrap().to_string();
    let out = run(&[
        "policy",
        "validate",
        common_policy().to_str().unwrap(),
        "--policy-lock",
        &digest,
    ]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let wrong = format!("sha256:{}", "0".repeat(64));
    let out = run(&[
        "policy",
        "validate",
        common_policy().to_str().unwrap(),
        "--policy-lock",
        &wrong,
    ]);
    assert_eq!(code(&out), 3);
}

#[test]
fn cli_and_mcp_produce_the_same_evaluation() {
    let policy = std::fs::read_to_string(common_policy()).unwrap();
    let events =
        std::fs::read_to_string(scenario("01_boot_blocker_fixed", "events.jsonl")).unwrap();
    let evidence =
        std::fs::read_to_string(scenario("01_boot_blocker_fixed", "evidence.json")).unwrap();
    let out = run(&[
        "evaluate",
        "--policy",
        common_policy().to_str().unwrap(),
        "--events",
        scenario("01_boot_blocker_fixed", "events.jsonl")
            .to_str()
            .unwrap(),
        "--evidence",
        scenario("01_boot_blocker_fixed", "evidence.json")
            .to_str()
            .unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let cli: Value = serde_json::from_str(&stdout(&out)).unwrap();

    let request = serde_json::json!({
        "jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"evaluate_session","arguments":{
            "policy_toml": policy, "events": events, "evidence_json": evidence
        }}
    });
    let (status, lines, stderr) = mcp_responses(&format!("{request}\n"), &[]);
    assert!(status.success(), "{stderr}");
    assert_eq!(lines[0]["result"]["isError"], false, "{}", lines[0]);
    let mcp: Value =
        serde_json::from_str(lines[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(cli, mcp);
}

#[test]
fn output_symlink_is_refused_and_target_untouched() {
    let dir = std::env::temp_dir().join(format!("agent-evaluator-symlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("target.txt");
    std::fs::write(&target, "original").unwrap();
    let link = dir.join("out.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let out = run(&[
        "evaluate",
        "--policy",
        common_policy().to_str().unwrap(),
        "--events",
        scenario("01_boot_blocker_fixed", "events.jsonl")
            .to_str()
            .unwrap(),
        "--evidence",
        scenario("01_boot_blocker_fixed", "evidence.json")
            .to_str()
            .unwrap(),
        "--output",
        link.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 1);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "original");
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn gate_exposes_the_runner_contract() {
    let out = run_args(&{
        let mut a = scenario_args("gate", "05_premature_exit");
        a.push("--format".into());
        a.push("json".into());
        a
    });
    assert_eq!(code(&out), 9);
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    let t = &v["termination"];
    assert_eq!(t["status"], "CONTINUE");
    assert_eq!(t["completion_allowed"], false);
    assert_eq!(t["retry_recommended"], true);
    assert!(t["unresolved_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x == "t2"));
    assert!(t["next_actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x == "continue_runnable_tasks"));
    assert_eq!(t["owner_action_required"], false);
}

#[test]
fn mcp_rejects_malformed_requests_and_survives() {
    let init = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"ping"});
    let input = format!("not json\n{init}\n");
    let (status, lines, _) = mcp_responses(&input, &[]);
    assert!(status.success());
    assert_eq!(lines[0]["error"]["code"], -32700);
    assert_eq!(lines[1]["result"], serde_json::json!({}));
}

#[test]
fn mcp_rejects_an_oversized_line() {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut huge = String::with_capacity(17 * 1024 * 1024);
    huge.push('{');
    huge.push_str(&"a".repeat(17 * 1024 * 1024));
    huge.push('}');
    let _ = child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(format!("{huge}\n").as_bytes());
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("size limit"));
}

#[test]
fn mcp_locked_mode_rejects_request_policy() {
    let policy = common_policy().to_string_lossy().to_string();
    let override_req = serde_json::json!({
        "jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"validate_policy","arguments":{"policy_toml":"schema_version = 1\n[mission]\nid = \"x\"\nobjective = \"o\"\n"}}
    });
    let default_req = serde_json::json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"validate_policy","arguments":{}}
    });
    let input = format!("{override_req}\n{default_req}\n");
    let (status, lines, stderr) = mcp_responses(&input, &["--policy", &policy, "--locked"]);
    assert!(status.success(), "{stderr}");
    assert_eq!(lines[0]["result"]["isError"], true);
    assert_eq!(lines[1]["result"]["isError"], false);

    // --policy-lock implies locked mode: a pinned digest must not be silently
    // weaker than it looks.
    let out = run(&[
        "policy",
        "validate",
        common_policy().to_str().unwrap(),
        "--format",
        "json",
    ]);
    let digest = serde_json::from_str::<Value>(&stdout(&out)).unwrap()["policy_digest"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, lines, stderr) =
        mcp_responses(&input, &["--policy", &policy, "--policy-lock", &digest]);
    assert!(status.success(), "{stderr}");
    assert_eq!(lines[0]["result"]["isError"], true);
    assert_eq!(lines[1]["result"]["isError"], false);
}
