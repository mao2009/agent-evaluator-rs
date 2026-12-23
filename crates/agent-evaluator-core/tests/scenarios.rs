//! Behavioural fixtures: desirable behaviour is rewarded, undesirable
//! behaviour is detected, and legitimate work is not over-penalised.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::Engine;
use agent_evaluator_core::evaluation::Evaluation;
use agent_evaluator_core::input::{parse_events_bytes, parse_evidence_bytes, parse_policy_str};
use agent_evaluator_core::policy::Policy;
use serde_json::Value;

fn scenarios_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/scenarios")
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn label<T: serde::Serialize>(value: &T) -> String {
    match serde_json::to_value(value).unwrap() {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

fn set_of_ids(eval: &Evaluation, which: &str) -> BTreeSet<String> {
    match which {
        "rewards" => eval.rewards.iter().map(|r| r.rule_id.clone()).collect(),
        "penalties" => eval.penalties.iter().map(|p| p.rule_id.clone()).collect(),
        "applied" => eval
            .penalties
            .iter()
            .filter(|p| p.applied_amount != 0)
            .map(|p| p.rule_id.clone())
            .collect(),
        other => panic!("unknown set {other}"),
    }
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn evaluate_scenario(dir: &Path) -> (Evaluation, Value) {
    let policy_path = if dir.join("policy.toml").exists() {
        dir.join("policy.toml")
    } else {
        dir.parent().unwrap().join("common-policy.toml")
    };
    let policy_text = String::from_utf8(read(&policy_path)).unwrap();
    let policy: Policy = parse_policy_str(&policy_text, &policy_path.display().to_string())
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let limits = policy.limits.clone();
    let events = parse_events_bytes(
        &read(&dir.join("events.jsonl")),
        &limits,
        &format!("{}/events.jsonl", dir.display()),
    )
    .unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let evidence = if dir.join("evidence.json").exists() {
        parse_evidence_bytes(
            &read(&dir.join("evidence.json")),
            &limits,
            &format!("{}/evidence.json", dir.display()),
        )
        .unwrap()
    } else {
        Vec::new()
    };
    let expected: Value =
        serde_json::from_slice(&read(&dir.join("expected.json"))).expect("expected.json is JSON");
    let engine = Engine::new(policy).unwrap();
    let eval = engine
        .evaluate(SessionInput {
            events: events.clone(),
            evidence: evidence.clone(),
            git: None,
        })
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()));

    // Determinism: input order must not matter.
    let mut reversed = events;
    reversed.reverse();
    let again = engine
        .evaluate(SessionInput {
            events: reversed,
            evidence,
            git: None,
        })
        .unwrap();
    assert_eq!(
        serde_json::to_value(&eval).unwrap(),
        serde_json::to_value(&again).unwrap(),
        "{}: evaluation is not deterministic under input reordering",
        dir.display()
    );
    (eval, expected)
}

#[test]
fn all_scenarios_behave_as_documented() {
    let root = scenarios_dir();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(
        dirs.len() >= 14,
        "expected at least the 14 original scenario directories, found {}",
        dirs.len()
    );

    for dir in dirs {
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        let (eval, expected) = evaluate_scenario(&dir);

        assert_eq!(
            label(&eval.termination.status),
            expected["termination"].as_str().unwrap(),
            "{name}: termination"
        );
        assert_eq!(
            eval.termination.completion_allowed,
            expected["completion_allowed"].as_bool().unwrap(),
            "{name}: completion_allowed"
        );
        assert_eq!(
            eval.termination.partial_checkpoint,
            expected["partial_checkpoint"].as_bool().unwrap(),
            "{name}: partial_checkpoint"
        );

        let rewards = set_of_ids(&eval, "rewards");
        let expected_rewards: BTreeSet<String> =
            strings(&expected, "reward_rules").into_iter().collect();
        assert_eq!(rewards, expected_rewards, "{name}: reward rules");

        let penalties = set_of_ids(&eval, "penalties");
        for rule in strings(&expected, "penalty_rules") {
            assert!(
                penalties.contains(&rule),
                "{name}: expected penalty {rule}, got {penalties:?}"
            );
        }
        for rule in strings(&expected, "penalty_absent") {
            assert!(
                !penalties.contains(&rule),
                "{name}: unexpected penalty {rule}"
            );
        }
        let applied = set_of_ids(&eval, "applied");
        let expected_applied: BTreeSet<String> =
            strings(&expected, "penalty_applied").into_iter().collect();
        assert_eq!(applied, expected_applied, "{name}: applied penalties");

        if let Some(Value::Object(map)) = expected.get("constraint_status") {
            for (id, want) in map {
                let c = eval
                    .constraints
                    .iter()
                    .find(|c| &c.id == id)
                    .unwrap_or_else(|| panic!("{name}: no constraint {id}"));
                assert_eq!(
                    label(&c.status),
                    want.as_str().unwrap(),
                    "{name}: constraint {id}"
                );
            }
        }

        for needle in strings(&expected, "warnings_contains") {
            assert!(
                eval.warnings.iter().any(|w| w.contains(&needle)),
                "{name}: expected a warning containing {needle:?}, got {:?}",
                eval.warnings
            );
        }

        if let Some(want) = expected.get("confidence").and_then(Value::as_str) {
            assert_eq!(label(&eval.confidence.level), want, "{name}: confidence");
        }

        if let Some(sign) = expected.get("net_score_sign").and_then(Value::as_str) {
            let actual = match eval.score.net_score.cmp(&0) {
                std::cmp::Ordering::Greater => "positive",
                std::cmp::Ordering::Less => "negative",
                std::cmp::Ordering::Equal => "zero",
            };
            assert_eq!(actual, sign, "{name}: net score sign");
        }
    }
}
