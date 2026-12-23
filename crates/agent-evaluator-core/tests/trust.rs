//! Trust-boundary regression tests: provenance comes from the ingestion
//! channel, never from a boolean inside the untrusted payload; reward evidence
//! must be bound to the claiming event.

use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::Engine;
use agent_evaluator_core::evaluation::Evaluation;
use agent_evaluator_core::evidence::Evidence;
use agent_evaluator_core::input::{parse_events_bytes, parse_policy_str};
use agent_evaluator_core::limits::Limits;
use serde_json::Value;

const BASE_POLICY: &str = r#"
schema_version = 1

[mission]
id = "trust"
objective = "trust boundary"

[[rewards]]
id = "stage6"
amount = 100
event_types = ["MILESTONE_REACHED"]
action = "stage6_passed"
required_evidence = ["runtime_result"]
achievement = "event"

[[constraints]]
id = "runtime"
kind = "required_evidence"
required = true
evidence = ["runtime_result"]
"#;

const TRUSTED_POLICY: &str = r#"
schema_version = 1

[mission]
id = "trust"
objective = "trust boundary"

[evidence]
trust_evidence_file = true

[[rewards]]
id = "stage6"
amount = 100
event_types = ["MILESTONE_REACHED"]
action = "stage6_passed"
required_evidence = ["runtime_result"]
achievement = "event"

[[constraints]]
id = "runtime"
kind = "required_evidence"
required = true
evidence = ["runtime_result"]
"#;

fn events(extra_evidence: &str, evidence_refs: &str) -> Vec<agent_evaluator_core::event::Event> {
    let text = format!(
        r#"{{"schema_version":1,"event_id":"e1","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:01Z","event_type":"MILESTONE_REACHED","action":"stage6_passed","achievement_id":"x","evidence":[{extra_evidence}],"evidence_refs":[{evidence_refs}]}}
{{"schema_version":1,"event_id":"e2","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:02Z","event_type":"TERMINATION_REQUESTED"}}"#
    );
    parse_events_bytes(text.as_bytes(), &Limits::default(), "trust-test").unwrap()
}

fn runtime_evidence() -> Evidence {
    serde_json::from_value(serde_json::json!({
        "id": "rt-1",
        "kind": "runtime_result",
        "observed": true,
        "state": "verified",
        "result": "pass",
        "summary": "declared by the payload"
    }))
    .unwrap()
}

fn evaluate(policy: &str, input: SessionInput) -> Evaluation {
    Engine::new(parse_policy_str(policy, "test").unwrap())
        .unwrap()
        .evaluate(input)
        .unwrap()
}

fn state_count(eval: &Evaluation, state: &str) -> usize {
    eval.evidence
        .by_state
        .get(state)
        .copied()
        .unwrap_or_default()
}

#[test]
fn forged_inline_observed_evidence_is_downgraded() {
    let eval = evaluate(
        BASE_POLICY,
        SessionInput {
            events: events(
                r#"{"id":"rt-1","kind":"runtime_result","observed":true,"state":"verified"}"#,
                "",
            ),
            evidence: Vec::new(),
            git: None,
        },
    );
    assert!(eval.rewards.is_empty(), "{:?}", eval.rewards);
    assert_eq!(state_count(&eval, "self_reported"), 1);
    assert_eq!(state_count(&eval, "observed"), 0);
    assert_ne!(
        serde_json::to_value(eval.termination.status).unwrap(),
        Value::String("COMPLETED".into())
    );
}

#[test]
fn caller_evidence_requires_an_explicit_policy_trust_decision() {
    let untrusted = evaluate(
        BASE_POLICY,
        SessionInput {
            events: events("", r#""rt-1""#),
            evidence: vec![runtime_evidence()],
            git: None,
        },
    );
    assert!(untrusted.rewards.is_empty());
    assert_eq!(state_count(&untrusted, "self_reported"), 1);

    let trusted = evaluate(
        TRUSTED_POLICY,
        SessionInput {
            events: events("", r#""rt-1""#),
            evidence: vec![runtime_evidence()],
            git: None,
        },
    );
    assert_eq!(trusted.rewards.len(), 1);
    // A payload-declared "verified" is at most observed: the evaluator did not
    // verify the content.
    assert_eq!(state_count(&trusted, "observed"), 1);
    assert_eq!(state_count(&trusted, "verified"), 0);
}

#[test]
fn reward_evidence_must_be_bound_to_the_claiming_event() {
    let unbound = evaluate(
        TRUSTED_POLICY,
        SessionInput {
            events: events("", ""),
            evidence: vec![runtime_evidence()],
            git: None,
        },
    );
    assert!(unbound.rewards.is_empty());

    let bound = evaluate(
        TRUSTED_POLICY,
        SessionInput {
            events: events("", r#""rt-1""#),
            evidence: vec![runtime_evidence()],
            git: None,
        },
    );
    assert_eq!(bound.rewards.len(), 1);
}

fn evaluate_text(policy: &str, events_text: &str) -> Evaluation {
    let events = parse_events_bytes(events_text.as_bytes(), &Limits::default(), "test").unwrap();
    evaluate(
        policy,
        SessionInput {
            events,
            evidence: Vec::new(),
            git: None,
        },
    )
}

#[test]
fn empty_scope_is_not_a_product_change() {
    let policy = r#"
schema_version = 1
[mission]
id = "m"
objective = "o"
[[tasks]]
id = "t1"
kind = "implementation"
"#;
    let events = r#"{"schema_version":1,"event_id":"e1","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:01Z","event_type":"TASK_ASSIGNED","task_id":"t1","task_kind":"implementation"}
{"schema_version":1,"event_id":"e2","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:02Z","event_type":"IMPLEMENTATION_CHANGED","task_id":"t1"}
{"schema_version":1,"event_id":"e3","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:03Z","event_type":"TASK_COMPLETED","task_id":"t1"}
{"schema_version":1,"event_id":"e4","session_id":"s","agent_id":"a","timestamp":"2026-01-01T00:00:04Z","event_type":"TERMINATION_REQUESTED"}"#;
    let eval = evaluate_text(policy, events);
    assert_eq!(eval.tasks.completed, 1);
    assert_eq!(eval.tasks.satisfied, 0);
    assert_ne!(
        serde_json::to_value(eval.termination.status).unwrap(),
        Value::String("COMPLETED".into())
    );
}

#[test]
fn policy_cannot_accept_failed_evidence() {
    let toml = r#"
schema_version = 1
[mission]
id = "m"
objective = "o"
[[rewards]]
id = "r"
amount = 10
event_types = ["MILESTONE_REACHED"]
accepted_evidence_results = ["fail"]
"#;
    let err = parse_policy_str(toml, "test").unwrap_err();
    assert!(err.to_string().contains("must not accept"), "{err}");
}

#[test]
fn current_result_is_fail_closed_without_ordering() {
    use agent_evaluator_core::evidence::{Evidence, EvidenceIndex, EvidenceKind, EvidenceResult};
    let mut idx = EvidenceIndex::default();
    let mut pass = Evidence::new("z-pass", EvidenceKind::TestResult);
    pass.result = Some(EvidenceResult::Pass);
    pass.collected_at = Some("2026-01-01T00:00:01Z".into());
    pass.observed = true;
    let mut fail = Evidence::new("a-fail", EvidenceKind::TestResult);
    fail.result = Some(EvidenceResult::Fail);
    fail.observed = true;
    idx.insert(pass);
    idx.insert(fail);
    assert_eq!(
        idx.current_result(EvidenceKind::TestResult, None),
        EvidenceResult::Fail
    );
}

#[test]
fn declared_subject_repository_requires_a_session_identity() {
    use agent_evaluator_core::evidence::{Evidence, EvidenceIndex, EvidenceKind};
    let mut idx = EvidenceIndex::default();
    let mut ev = Evidence::new("e1", EvidenceKind::RuntimeResult);
    ev.subject_repository = Some("other/repo".into());
    ev.observed = true;
    idx.insert(ev);
    idx.bind_subjects(None, None, "sha256:x");
    assert_eq!(
        idx.effective_state("e1", None),
        agent_evaluator_core::evidence::EvidenceState::Invalid
    );
}
