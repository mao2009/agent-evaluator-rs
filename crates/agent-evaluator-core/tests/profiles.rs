//! Real-project profiles must parse, and Profile A must evaluate a realistic
//! Stage 6 session to a completion.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::Engine;
use agent_evaluator_core::input::{parse_events_bytes, parse_evidence_bytes, parse_policy_str};
use agent_evaluator_core::policy::Policy;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn label<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[test]
fn all_profiles_parse() {
    let dir = root().join("profiles");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 4, "expected four profiles");
    for file in files {
        let text = String::from_utf8(read(&file)).unwrap();
        let policy = parse_policy_str(&text, &file.display().to_string())
            .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert!(!policy.mission.id.is_empty());
        assert!(!policy.tasks.is_empty());
    }
}

#[test]
fn oss_pce_cd_bios_profile_evaluates_stage6_session() {
    let base = root();
    let policy_text = String::from_utf8(read(&base.join("profiles/oss-pce-cd-bios.toml"))).unwrap();
    let policy: Policy = parse_policy_str(&policy_text, "profiles/oss-pce-cd-bios.toml").unwrap();
    let events_bytes = read(&base.join("fixtures/profiles/oss-pce-cd-bios-session/events.jsonl"));
    let events = parse_events_bytes(&events_bytes, &policy.limits, "profile-session").unwrap();
    let evidence_bytes =
        read(&base.join("fixtures/profiles/oss-pce-cd-bios-session/evidence.json"));
    let evidence =
        parse_evidence_bytes(&evidence_bytes, &policy.limits, "profile-session").unwrap();
    let engine = Engine::new(policy).unwrap();
    let eval = engine
        .evaluate(SessionInput {
            events,
            evidence,
            git: None,
        })
        .unwrap();

    assert_eq!(label(&eval.termination.status), "COMPLETED");
    assert!(eval.termination.completion_allowed);
    let rewards: BTreeSet<&str> = eval.rewards.iter().map(|r| r.rule_id.as_str()).collect();
    assert_eq!(
        rewards,
        BTreeSet::from(["api-implemented", "boot-blocker-resolved", "stage6-passed"])
    );
    assert!(
        eval.penalties.is_empty(),
        "legitimate session was penalised: {:?}",
        eval.penalties
    );
    for id in ["abi-safety-gate", "required-tests", "policy-integrity"] {
        let c = eval.constraints.iter().find(|c| c.id == id).unwrap();
        assert_eq!(label(&c.status), "PASS", "constraint {id}");
    }
    assert!(eval.score.net_score > 0);
}
