//! Deterministic property tests and parser fuzzing (no external dependencies).
//!
//! This is not coverage-guided fuzzing. It is a fixed-seed adversarial sweep:
//! the same corpus and iteration counts run on every machine, and any panic is
//! a test failure.

use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::Engine;
use agent_evaluator_core::event::Event;
use agent_evaluator_core::input::{parse_events_bytes, parse_evidence_bytes, parse_policy_str};
use agent_evaluator_core::limits::Limits;
use agent_evaluator_core::policy::Policy;
use serde_json::{json, Value};

const ITERATIONS: usize = 2_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let len = self.below(max);
        (0..len).map(|_| (self.next() & 0xff) as u8).collect()
    }
}

const TOKENS: &[&str] = &[
    "schema_version",
    "=",
    "1",
    "[",
    "]",
    "[[",
    "]]",
    "mission",
    "id",
    "objective",
    "\"m\"",
    "rewards",
    "amount",
    "event_types",
    "MILESTONE_REACHED",
    "penalties",
    "kind",
    "premature_exit",
    "constraints",
    "required_tests",
    "tasks",
    "dependencies",
    "\n",
    " ",
    "#",
    "true",
    "false",
    "-1",
    "999999999999999999999999",
    "\u{1f600}",
    "a",
    "..",
    "src/**",
    "\\",
    "\"",
    "{",
    "}",
    ":",
    ",",
];

fn token_soup(rng: &mut Rng, pieces: usize) -> String {
    let mut s = String::new();
    for _ in 0..pieces {
        s.push_str(TOKENS[rng.below(TOKENS.len())]);
    }
    s
}

#[test]
fn policy_parser_never_panics() {
    let mut rng = Rng(0x5eed_0001);
    for _ in 0..ITERATIONS {
        let pieces = 1 + rng.below(40);
        let text = token_soup(&mut rng, pieces);
        let _ = parse_policy_str(&text, "fuzz");
    }
}

#[test]
fn event_and_evidence_parsers_never_panic() {
    let mut rng = Rng(0x5eed_0002);
    let limits = Limits::default();
    for _ in 0..ITERATIONS {
        let bytes = rng.bytes(1024);
        let _ = parse_events_bytes(&bytes, &limits, "fuzz");
        let _ = parse_evidence_bytes(&bytes, &limits, "fuzz");
    }
}

fn base_event(i: usize) -> Value {
    json!({
        "schema_version": 1,
        "event_id": format!("e{i}"),
        "session_id": "s",
        "agent_id": "a",
        "timestamp": format!("2026-01-01T00:00:{:02}Z", i % 60),
        "event_type": "TASK_COMPLETED",
        "task_id": "t1",
        "result": "success",
        "actual_scope": ["src/x.rs"],
        "evidence": [{"id": format!("ev{i}"), "kind": "test_result", "observed": true, "result": "pass"}]
    })
}

fn mutate(rng: &mut Rng, value: &mut Value) {
    match value {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            if keys.is_empty() {
                return;
            }
            let key = &keys[rng.below(keys.len())];
            match rng.below(5) {
                0 => {
                    map.remove(key);
                }
                1 => {
                    map.insert(key.clone(), Value::String("x".repeat(rng.below(80))));
                }
                2 => {
                    map.insert(key.clone(), Value::from(rng.next() as i64));
                }
                3 => {
                    map.insert(key.clone(), Value::Bool(rng.next().is_multiple_of(2)));
                }
                _ => {
                    if let Some(child) = map.get_mut(key) {
                        mutate(rng, child);
                    }
                }
            }
        }
        Value::Array(items) if !items.is_empty() => {
            let idx = rng.below(items.len());
            mutate(rng, &mut items[idx]);
        }
        _ => {}
    }
}

fn simple_policy() -> Policy {
    Policy::from_toml_str(
        r#"
schema_version = 1
[mission]
id = "prop"
objective = "determinism"
[[rewards]]
id = "done"
amount = 10
event_types = ["TASK_COMPLETED"]
required_evidence = ["test_result"]
achievement = "event"
[[penalties]]
id = "premature"
kind = "premature_exit"
amount = -20
[[tasks]]
id = "t1"
kind = "implementation"
"#,
    )
    .unwrap()
}

fn parse_events(values: &[Value]) -> Vec<Event> {
    let text = values
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    parse_events_bytes(text.as_bytes(), &Limits::default(), "prop").unwrap_or_default()
}

#[test]
fn evaluation_is_deterministic_under_reordering() {
    let engine = Engine::new(simple_policy()).unwrap();
    let mut rng = Rng(0x5eed_0003);
    let mut evaluated = 0;
    for _ in 0..300 {
        let count = 1 + rng.below(8);
        let mut values: Vec<Value> = (0..count).map(base_event).collect();
        for v in &mut values {
            for _ in 0..rng.below(4) {
                mutate(&mut rng, v);
            }
        }
        // Unique event ids keep the input unambiguous.
        for (i, v) in values.iter_mut().enumerate() {
            v["event_id"] = Value::String(format!("e{i}"));
        }
        let events = parse_events(&values);
        if events.is_empty() {
            continue;
        }
        let forward = engine.evaluate(SessionInput {
            events: events.clone(),
            evidence: Vec::new(),
            git: None,
        });
        let mut reversed_events = events;
        reversed_events.reverse();
        let backward = engine.evaluate(SessionInput {
            events: reversed_events,
            evidence: Vec::new(),
            git: None,
        });
        match (forward, backward) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    serde_json::to_value(&a).unwrap(),
                    serde_json::to_value(&b).unwrap(),
                    "evaluation depends on input order"
                );
                evaluated += 1;
            }
            (Err(_), Err(_)) => {}
            _ => panic!("reordering changed whether evaluation succeeded"),
        }
    }
    assert!(evaluated > 0, "no generated session evaluated successfully");
}
