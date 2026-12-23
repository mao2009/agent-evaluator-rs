//! Adapter for machine-readable analyzer-rs (and generic CI) reports.
//!
//! The evaluator never re-implements an analyzer. It ingests the analyzer's
//! JSON as EVIDENCE, attributed to the producing tool. Free-form text from the
//! report is never copied into the evaluation output; only bounded codes and
//! counts are kept.

use serde_json::Value;

use crate::error::{EvalError, Result};
use crate::evidence::{Evidence, EvidenceKind};
use crate::limits::Limits;
use crate::validate::check_sha;

const MAX_CODES: usize = 20;
const MAX_CODE_LEN: usize = 64;

fn sanitize_slug(s: &str) -> String {
    let mut out: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if out.is_empty() {
        out = "analyzer".into();
    }
    out
}

fn bounded_code(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s,
        Value::Number(n) => return Some(n.to_string()),
        _ => return None,
    };
    let cleaned: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CODE_LEN)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn findings_array(report: &Value) -> Option<&Vec<Value>> {
    for key in ["findings", "violations", "diagnostics", "issues", "results"] {
        if let Some(Value::Array(a)) = report.get(key) {
            return Some(a);
        }
    }
    if let Some(Value::Object(results)) = report.get("results") {
        for key in ["findings", "violations", "diagnostics", "issues"] {
            if let Some(Value::Array(a)) = results.get(key) {
                return Some(a);
            }
        }
    }
    None
}

fn severity_of(item: &Value) -> &'static str {
    let raw = item
        .get("severity")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    match raw.as_str() {
        "error" | "critical" | "high" | "deny" | "fatal" => "error",
        "warning" | "warn" | "medium" | "low" => "warning",
        "info" | "note" | "hint" | "allow" => "info",
        _ => "unknown",
    }
}

/// Turn one analyzer/CI report into evidence. `index` keeps ids unique and
/// deterministic within the invocation.
pub fn ingest_analyzer_report(
    report: &Value,
    index: usize,
    limits: &Limits,
    trusted: bool,
) -> Result<Vec<Evidence>> {
    // Real analyzer-rs binaries emit a bare JSON array of findings.
    let wrapped;
    let report = match report {
        Value::Array(_) => {
            wrapped = serde_json::json!({"tool": "analyzer-rs", "findings": report});
            &wrapped
        }
        other => other,
    };
    let obj = report.as_object().ok_or_else(|| {
        EvalError::Analyzer("analyzer report must be a JSON object or array".into())
    })?;

    let tool = obj
        .get("tool")
        .or_else(|| obj.get("analyzer"))
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("analyzer-rs");
    let version = obj.get("version").and_then(Value::as_str);
    let head_sha = obj
        .get("head_sha")
        .or_else(|| obj.get("commit_sha"))
        .or_else(|| obj.get("commit"))
        .and_then(Value::as_str)
        .filter(|s| (7..=40).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_string);
    if let Some(sha) = &head_sha {
        check_sha("head_sha", sha)?;
    }

    let findings = findings_array(report);
    let (mut errors, mut warnings, mut infos, mut unknown) = (0usize, 0usize, 0usize, 0usize);
    let mut codes: Vec<String> = Vec::new();
    if let Some(items) = findings {
        for item in items {
            match severity_of(item) {
                "error" => errors += 1,
                "warning" => warnings += 1,
                "info" => infos += 1,
                _ => unknown += 1,
            }
            if codes.len() < MAX_CODES {
                let code = item
                    .get("code")
                    .or_else(|| item.get("rule_id"))
                    .or_else(|| item.get("rule"))
                    .or_else(|| item.get("id"))
                    .and_then(bounded_code);
                if let Some(code) = code {
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
        }
    }
    let total = findings.map(Vec::len).unwrap_or(0);
    let exit_code = obj.get("exit_code").and_then(Value::as_i64);

    let mut ev = Evidence::new(
        format!("analyzer-{index}-{}", sanitize_slug(tool)),
        EvidenceKind::ExternalObservation,
    );
    ev.source = Some(match version {
        Some(v) => format!("{} {}", sanitize_slug(tool), sanitize_slug(v)),
        None => sanitize_slug(tool),
    });
    ev.head_sha = head_sha;
    // The report is caller-supplied data: it is observed only if the Owner's
    // policy explicitly trusts the external-report channel.
    ev.observed = trusted;
    ev.summary = Some(format!(
        "{total} finding(s): {errors} error, {warnings} warning, {infos} info, {unknown} unknown"
    ));
    ev.metadata
        .insert("total".into(), Value::from(total as u64));
    ev.metadata
        .insert("errors".into(), Value::from(errors as u64));
    ev.metadata
        .insert("warnings".into(), Value::from(warnings as u64));
    ev.metadata
        .insert("infos".into(), Value::from(infos as u64));
    ev.metadata
        .insert("unknown".into(), Value::from(unknown as u64));
    if let Some(code) = exit_code {
        ev.metadata.insert("exit_code".into(), Value::from(code));
    }
    ev.result = Some(match exit_code {
        Some(0) => crate::evidence::EvidenceResult::Pass,
        Some(_) => crate::evidence::EvidenceResult::Fail,
        None => crate::evidence::EvidenceResult::Unknown,
    });
    if !codes.is_empty() {
        ev.metadata.insert(
            "codes".into(),
            Value::Array(codes.into_iter().map(Value::String).collect()),
        );
    }
    ev.validate(limits)?;
    Ok(vec![ev])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingests_generic_report() {
        let report: Value = serde_json::json!({
            "tool": "architecture-analyzer-rs",
            "version": "0.1.0",
            "exit_code": 1,
            "head_sha": "a1d3c97",
            "findings": [
                {"code": "AA-RS-001", "severity": "error", "message": "ignored free text"},
                {"code": "AA-RS-002", "severity": "warning"}
            ]
        });
        let ev = ingest_analyzer_report(&report, 0, &Limits::default(), true).unwrap();
        assert_eq!(ev.len(), 1);
        assert_eq!(
            ev[0].source.as_deref(),
            Some("architecture-analyzer-rs 0.1.0")
        );
        assert_eq!(ev[0].metadata["errors"], Value::from(1u64));
        assert_eq!(ev[0].metadata["warnings"], Value::from(1u64));
        assert!(!serde_json::to_string(&ev[0])
            .unwrap()
            .contains("ignored free text"));
    }

    #[test]
    fn accepts_a_real_analyzer_findings_array() {
        let report = serde_json::json!([
            {"rule_id":"AA-RS-008","severity":"warning","message":"incomplete","file":"src/x.rs","line":1}
        ]);
        let ev = ingest_analyzer_report(&report, 0, &Limits::default(), true).unwrap();
        assert_eq!(ev[0].source.as_deref(), Some("analyzer-rs"));
        assert_eq!(ev[0].metadata["warnings"], Value::from(1u64));
    }

    #[test]
    fn rejects_scalars() {
        let report = serde_json::json!("not a report");
        assert!(ingest_analyzer_report(&report, 0, &Limits::default(), true).is_err());
    }

    #[test]
    fn invalid_head_is_ignored_not_trusted() {
        let report =
            serde_json::json!({"tool": "x", "head_sha": "--upload-pack=evil", "findings": []});
        let ev = ingest_analyzer_report(&report, 0, &Limits::default(), true).unwrap();
        assert!(ev[0].head_sha.is_none());
    }
}
