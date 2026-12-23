//! Session continuation: a new session must not erase unfinished tasks or
//! penalties, and history duplicates must be de-duplicated.

use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::Engine;
use agent_evaluator_core::input::{parse_events_bytes, parse_evidence_bytes, parse_policy_str};
use agent_evaluator_core::limits::Limits;

const POLICY: &str = r#"
schema_version = 1
[mission]
id = "continuation"
objective = "finish across sessions"
[session]
allow_continuation = true
[evidence]
trust_evidence_file = true
[[rewards]]
id = "finished"
amount = 50
event_types = ["TASK_COMPLETED"]
required_evidence = ["test_result"]
achievement = "event"
[[penalties]]
id = "premature"
kind = "premature_exit"
amount = -100
[[tasks]]
id = "t1"
kind = "implementation"
"#;

const STRICT_POLICY: &str = r#"
schema_version = 1
[mission]
id = "continuation"
objective = "finish across sessions"
[[tasks]]
id = "t1"
kind = "implementation"
"#;

fn events(text: &str) -> Vec<agent_evaluator_core::event::Event> {
    parse_events_bytes(text.as_bytes(), &Limits::default(), "session-test").unwrap()
}

const HISTORY: &str = r#"{"schema_version":1,"event_id":"h1","session_id":"s1","agent_id":"a","timestamp":"2026-01-01T00:00:01Z","event_type":"TASK_ASSIGNED","task_id":"t1","task_kind":"implementation"}
{"schema_version":1,"event_id":"h2","session_id":"s1","agent_id":"a","timestamp":"2026-01-01T00:00:02Z","event_type":"TASK_STARTED","task_id":"t1"}
"#;

const CURRENT: &str = r#"{"schema_version":1,"event_id":"h2","session_id":"s1","agent_id":"a","timestamp":"2026-01-01T00:00:02Z","event_type":"TASK_STARTED","task_id":"t1"}
{"schema_version":1,"event_id":"c1","session_id":"s2","agent_id":"b","timestamp":"2026-01-01T00:00:03Z","event_type":"IMPLEMENTATION_CHANGED","task_id":"t1","actual_scope":["src/x.rs"]}
{"schema_version":1,"event_id":"c2","session_id":"s2","agent_id":"b","timestamp":"2026-01-01T00:00:04Z","event_type":"TASK_COMPLETED","task_id":"t1","achievement_id":"finish","evidence_refs":["test-1"]}
{"schema_version":1,"event_id":"c3","session_id":"s2","agent_id":"b","timestamp":"2026-01-01T00:00:05Z","event_type":"TERMINATION_REQUESTED","metadata":{"reason":"done"}}
"#;

const EVIDENCE: &str = r#"[{"id":"test-1","kind":"test_result","observed":true,"result":"pass","summary":"tests passed"}]"#;

#[test]
fn history_is_carried_into_the_new_session() {
    let policy = parse_policy_str(POLICY, "test").unwrap();
    let limits = policy.limits.clone();
    let mut all = events(HISTORY);
    all.extend(events(CURRENT));
    let evidence = parse_evidence_bytes(EVIDENCE.as_bytes(), &limits, "test").unwrap();
    let engine = Engine::new(policy).unwrap();
    let eval = engine
        .evaluate(SessionInput {
            events: all,
            evidence,
            git: None,
        })
        .unwrap();
    assert_eq!(eval.session_ids, vec!["s1".to_string(), "s2".to_string()]);
    assert_eq!(eval.session_id.as_deref(), Some("s2"));
    assert_eq!(eval.tasks.completed, 1);
    assert_eq!(eval.rewards.len(), 1);
    assert!(
        eval.warnings
            .iter()
            .any(|w| w.contains("duplicate event id")),
        "{:?}",
        eval.warnings
    );
    assert_eq!(
        eval.termination.status,
        agent_evaluator_core::evaluation::TerminationStatus::Completed
    );
}

#[test]
fn mixed_sessions_are_rejected_without_an_explicit_policy() {
    let policy = parse_policy_str(STRICT_POLICY, "test").unwrap();
    let mut all = events(HISTORY);
    all.extend(events(CURRENT));
    let engine = Engine::new(policy).unwrap();
    let err = engine
        .evaluate(SessionInput {
            events: all,
            evidence: Vec::new(),
            git: None,
        })
        .unwrap_err();
    assert!(err.to_string().contains("allow_continuation"), "{err}");
}
