//! End-to-end integration with a real analyzer-rs binary.
//!
//! The binary is external and optional. When it is not present the test
//! reports a skip (it does not pretend to have run). Set `ANALYZER_RS_BIN` to
//! point at another build.

use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agent-evaluator")
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn real_architecture_analyzer_output_is_ingested() {
    let analyzer = std::env::var("ANALYZER_RS_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(
                "/home/loach/src/architecture-analyzer-rs-r5c/target/release/cargo-architecture",
            )
        });
    if !analyzer.is_file() {
        eprintln!(
            "SKIP: no analyzer-rs binary at {} (set ANALYZER_RS_BIN)",
            analyzer.display()
        );
        return;
    }
    // target/release/<bin> -> repository root
    let repo = analyzer
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("analyzer path layout")
        .to_path_buf();

    let output = Command::new(&analyzer)
        .current_dir(&repo)
        .args(["check", "--format", "json"])
        .output()
        .expect("failed to run analyzer-rs");
    // The real analyzer exits 0 or 1 depending on findings; both are valid
    // reports. It must produce JSON on stdout.
    assert!(
        !output.stdout.is_empty(),
        "analyzer produced no JSON; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let dir = std::env::temp_dir().join(format!("agent-evaluator-analyzer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let report = dir.join("analyzer.json");
    let events = dir.join("events.jsonl");
    let evidence = dir.join("evidence.json");
    std::fs::write(&report, &output.stdout).unwrap();
    std::fs::write(&events, "").unwrap();
    std::fs::write(&evidence, "[]").unwrap();

    let out = Command::new(bin())
        .args([
            "evaluate",
            "--policy",
            root()
                .join("fixtures/scenarios/common-policy.toml")
                .to_str()
                .unwrap(),
            "--events",
            events.to_str().unwrap(),
            "--evidence",
            evidence.to_str().unwrap(),
            "--analyzer-report",
            report.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "agent-evaluator failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["evidence"]["by_kind"]["external_observation"], 1, "{v}");
    assert_eq!(v["mission_id"], "fixture-mission");
    std::fs::remove_dir_all(&dir).unwrap();
}
