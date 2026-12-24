//! CLI entry point for agent-evaluator.

mod exit;
mod mcp;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use agent_evaluator_core::analyzer::ingest_analyzer_report;
use agent_evaluator_core::context::SessionInput;
use agent_evaluator_core::engine::{Engine, EvaluateOptions};
use agent_evaluator_core::evaluation::Evaluation;
use agent_evaluator_core::git::{collect as collect_git, verify_file_hash_evidence_limited};
use agent_evaluator_core::input::{
    parse_events_bytes, parse_evidence_bytes, parse_policy_str, read_file_limited,
    read_stdin_limited,
};
use agent_evaluator_core::limits::Limits;
use agent_evaluator_core::policy::Policy;
use agent_evaluator_core::report;
use agent_evaluator_core::VERSION;
use clap::{Args, Parser, Subcommand, ValueEnum};

use exit::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Parser)]
#[command(
    name = "agent-evaluator",
    version,
    about = "Evidence-based evaluation of autonomous AI development agents",
    long_about = "Evaluates agent sessions against a declarative TOML policy: hard constraints, \
                  evidence-checked rewards, deterministic penalties, termination gates and next-task \
                  recommendations. It never updates model weights and never executes arbitrary code."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write a starter agent-evaluation.toml
    Init {
        /// Directory to write into
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Overwrite an existing policy
        #[arg(long)]
        force: bool,
    },
    /// Policy utilities
    Policy {
        #[command(subcommand)]
        command: PolicyCommand,
    },
    /// Event utilities
    Event {
        #[command(subcommand)]
        command: EventCommand,
    },
    /// Evaluate a session and print a summary
    Evaluate(EvalArgs),
    /// Explain reward, penalty and constraint decisions
    Explain(ExplainArgs),
    /// Recommend the next task
    Next(EvalArgs),
    /// Termination gate with workflow exit codes
    Gate(EvalArgs),
    /// Full evaluation report
    Report(EvalArgs),
    /// Run the read-only MCP server over stdio
    Mcp(McpArgs),
}

#[derive(Subcommand)]
enum PolicyCommand {
    /// Validate a policy file
    Validate {
        /// Policy file, or - for stdin
        file: Option<PathBuf>,
        /// Expected policy digest (sha256:...); fails if the policy differs
        #[arg(long)]
        policy_lock: Option<String>,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
}

#[derive(Subcommand)]
enum EventCommand {
    /// Validate JSON/JSONL event files
    Validate {
        /// Event files, or - for stdin (default: stdin)
        files: Vec<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
}

#[derive(Args, Clone)]
struct EvalArgs {
    /// Policy file
    #[arg(short, long, default_value = "agent-evaluation.toml")]
    policy: PathBuf,
    /// Events file (JSON array or JSONL), or - for stdin
    #[arg(short, long, default_value = "-")]
    events: PathBuf,
    /// Evidence JSON file (array, or object with an "evidence" array); repeatable
    #[arg(long)]
    evidence: Vec<PathBuf>,
    /// Prior session events for continuation (JSON/JSONL); repeatable
    #[arg(long)]
    history: Vec<PathBuf>,
    /// Expected policy digest (sha256:...); refuses to evaluate a different policy
    #[arg(long)]
    policy_lock: Option<String>,
    /// analyzer-rs / CI JSON report to ingest as evidence (repeatable)
    #[arg(long = "analyzer-report")]
    analyzer_reports: Vec<PathBuf>,
    /// Repository for read-only git evidence
    #[arg(long)]
    git_repo: Option<PathBuf>,
    /// Base git object name (requires --git-repo)
    #[arg(long)]
    base: Option<String>,
    /// Head git object name or HEAD (requires --git-repo)
    #[arg(long)]
    head: Option<String>,
    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
    /// Write output to a file instead of stdout
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Restrict rewards/penalties/recommendations to one task
    #[arg(long)]
    task: Option<String>,
}

#[derive(Args)]
struct ExplainArgs {
    #[command(flatten)]
    eval: EvalArgs,
    /// Show only one rule/constraint id
    #[arg(long)]
    rule: Option<String>,
}

#[derive(Args)]
struct McpArgs {
    /// Default policy for tools that omit policy_toml
    #[arg(long)]
    policy: Option<PathBuf>,
    /// Operational mode: reject per-request policy_toml (requires --policy)
    #[arg(long)]
    locked: bool,
    /// Expected policy digest for the startup policy
    #[arg(long)]
    policy_lock: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(e) => {
            eprintln!("agent-evaluator: {}", e.message);
            ExitCode::from(u8::try_from(e.code).unwrap_or(1))
        }
    }
}

fn run(cli: Cli) -> Result<i32, AppError> {
    match cli.command {
        Command::Init { dir, force } => cmd_init(&dir, force),
        Command::Policy { command } => match command {
            PolicyCommand::Validate {
                file,
                policy_lock,
                format,
            } => cmd_policy_validate(file.as_deref(), policy_lock.as_deref(), format),
        },
        Command::Event { command } => match command {
            EventCommand::Validate { files, format } => cmd_event_validate(&files, format),
        },
        Command::Evaluate(args) => cmd_evaluate(args, OutputMode::Summary),
        Command::Explain(args) => {
            let eval = build_evaluation(&args.eval)?;
            let text = match args.eval.format {
                Format::Text => report::explain(&eval, args.rule.as_deref()),
                Format::Json => to_json(&eval)?,
            };
            emit(&text, &args.eval.output)?;
            Ok(exit::OK)
        }
        Command::Next(args) => cmd_evaluate(args, OutputMode::Next),
        Command::Gate(args) => cmd_gate(args),
        Command::Report(args) => cmd_evaluate(args, OutputMode::Report),
        Command::Mcp(args) => cmd_mcp(args),
    }
}

fn cmd_mcp(args: McpArgs) -> Result<i32, AppError> {
    // A pinned digest without locked mode would be silently weaker than it
    // looks, so --policy-lock implies locked mode.
    let locked = args.locked || args.policy_lock.is_some();
    if locked && args.policy.is_none() {
        return Err(AppError::usage("--locked/--policy-lock requires --policy"));
    }
    let policy = match args.policy {
        Some(path) => {
            let policy = load_policy(&path)?;
            check_policy_lock(&policy, args.policy_lock.as_deref())?;
            Some(policy)
        }
        None => None,
    };
    mcp::run(policy, locked).map_err(AppError::general)
}

const STARTER_POLICY: &str = r#"# agent-evaluation.toml - starter policy
# See docs/policy-spec.md for every field.
schema_version = 1

[mission]
id = "replace-me"
objective = "Replace with the mission objective"
description = "What success means for this session."

[scope]
allowed_paths = ["**"]
forbidden_paths = [".git/**"]

# Reward only evidence-backed milestones.
[[rewards]]
id = "milestone"
amount = 100
event_types = ["MILESTONE_REACHED"]
required_evidence = ["test_result"]

[[penalties]]
id = "premature-exit"
kind = "premature_exit"
amount = -200

[[constraints]]
id = "required-tests"
kind = "required_tests"
required = true
min_verified = 1
"#;

fn cmd_init(dir: &Path, force: bool) -> Result<i32, AppError> {
    if !dir.is_dir() {
        return Err(AppError::usage(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    let path = dir.join("agent-evaluation.toml");
    if path.exists() && !force {
        return Err(AppError::general(format!(
            "{} already exists; use --force to overwrite",
            path.display()
        )));
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(AppError::general(format!(
                "refusing to write through symlink {}",
                path.display()
            )));
        }
    }
    std::fs::write(&path, STARTER_POLICY)
        .map_err(|e| AppError::general(format!("cannot write {}: {e}", path.display())))?;
    println!("wrote {}", path.display());
    Ok(exit::OK)
}

fn load_policy(path: &Path) -> Result<Policy, AppError> {
    let bytes = read_input(path, Limits::default().max_input_bytes).map_err(AppError::policy)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| AppError::policy(format!("policy is not UTF-8: {e}")))?;
    parse_policy_str(text, &path.display().to_string()).map_err(AppError::policy)
}

fn read_input(path: &Path, limit: usize) -> Result<Vec<u8>, agent_evaluator_core::EvalError> {
    if path == Path::new("-") {
        read_stdin_limited(limit)
    } else {
        read_file_limited(path, limit)
    }
}

fn check_policy_lock(policy: &Policy, lock: Option<&str>) -> Result<(), AppError> {
    let Some(lock) = lock else { return Ok(()) };
    let expected = agent_evaluator_core::digest::normalize_digest(lock)
        .ok_or_else(|| AppError::usage("--policy-lock must be sha256:<64 hex> (or 64 hex)"))?;
    let actual = agent_evaluator_core::digest::policy_digest(policy);
    if actual != expected {
        return Err(AppError::policy(format!(
            "policy digest mismatch: locked {expected}, actual {actual}"
        )));
    }
    Ok(())
}

fn cmd_policy_validate(
    file: Option<&Path>,
    policy_lock: Option<&str>,
    format: Format,
) -> Result<i32, AppError> {
    let policy = load_policy(file.unwrap_or(Path::new("-")))?;
    check_policy_lock(&policy, policy_lock)?;
    let digest = agent_evaluator_core::digest::policy_digest(&policy);
    match format {
        Format::Text => println!(
            "policy valid: mission {:?} ({}), schema_version {}, digest {}",
            policy.mission.id, policy.mission.objective, policy.schema_version, digest
        ),
        Format::Json => println!(
            "{}",
            serde_json::json!({
                "valid": true,
                "schema_version": policy.schema_version,
                "mission_id": policy.mission.id,
                "mission_objective": policy.mission.objective,
                "policy_digest": digest,
            })
        ),
    }
    Ok(exit::OK)
}

fn cmd_event_validate(files: &[PathBuf], format: Format) -> Result<i32, AppError> {
    if files
        .iter()
        .filter(|f| f.as_path() == Path::new("-"))
        .count()
        > 1
    {
        return Err(AppError::usage("stdin may be used for only one input"));
    }
    let files: Vec<PathBuf> = if files.is_empty() {
        vec![PathBuf::from("-")]
    } else {
        files.to_vec()
    };
    let limits = Limits::default();
    let mut total = 0usize;
    let mut sessions = std::collections::BTreeSet::new();
    for file in &files {
        let bytes = read_input(file, limits.max_input_bytes).map_err(AppError::input)?;
        let events = parse_events_bytes(&bytes, &limits, &file.display().to_string())
            .map_err(AppError::input)?;
        total += events.len();
        sessions.extend(events.iter().map(|e| e.session_id.clone()));
    }
    match format {
        Format::Text => println!(
            "events valid: {total} event(s) across {} session(s)",
            sessions.len()
        ),
        Format::Json => println!(
            "{}",
            serde_json::json!({
                "valid": true,
                "events": total,
                "sessions": sessions,
                "files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
            })
        ),
    }
    Ok(exit::OK)
}

#[derive(Clone, Copy)]
enum OutputMode {
    Summary,
    Next,
    Report,
}

fn cmd_evaluate(args: EvalArgs, mode: OutputMode) -> Result<i32, AppError> {
    let eval = build_evaluation(&args)?;
    let text = match (mode, args.format) {
        (_, Format::Json) => to_json(&eval)?,
        (OutputMode::Summary, Format::Text) => report::summary(&eval),
        (OutputMode::Next, Format::Text) => report::next(&eval),
        (OutputMode::Report, Format::Text) => report::full_report(&eval),
    };
    emit(&text, &args.output)?;
    Ok(exit::OK)
}

fn cmd_gate(args: EvalArgs) -> Result<i32, AppError> {
    let eval = build_evaluation(&args)?;
    let text = match args.format {
        Format::Text => report::gate(&eval),
        Format::Json => to_json(&eval)?,
    };
    emit(&text, &args.output)?;
    Ok(exit::termination_exit(eval.termination.status))
}

fn build_evaluation(args: &EvalArgs) -> Result<Evaluation, AppError> {
    let paths: Vec<&Path> = std::iter::once(args.policy.as_path())
        .chain(std::iter::once(args.events.as_path()))
        .chain(args.evidence.iter().map(|p| p.as_path()))
        .chain(args.history.iter().map(|p| p.as_path()))
        .chain(args.analyzer_reports.iter().map(|p| p.as_path()))
        .collect();
    if paths.iter().filter(|p| **p == Path::new("-")).count() > 1 {
        return Err(AppError::usage("stdin may be used for only one input"));
    }
    if (args.base.is_some() || args.head.is_some()) && args.git_repo.is_none() {
        return Err(AppError::usage("--base/--head require --git-repo"));
    }
    if let Some(base) = &args.base {
        if !(7..=40).contains(&base.len()) || !base.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(AppError::usage(
                "--base must be a 7-40 character hexadecimal git object name",
            ));
        }
    }
    if let Some(head) = &args.head {
        if head != "HEAD"
            && (!(7..=40).contains(&head.len()) || !head.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(AppError::usage(
                "--head must be HEAD or a 7-40 character hexadecimal git object name",
            ));
        }
    }

    let policy = load_policy(&args.policy)?;
    check_policy_lock(&policy, args.policy_lock.as_deref())?;
    let limits = policy.limits.clone();

    // History is prepended; the engine re-sorts and de-duplicates. A new
    // session cannot erase prior penalties or unfinished tasks.
    let mut events = Vec::new();
    for path in &args.history {
        let bytes = read_input(path, limits.max_input_bytes).map_err(AppError::input)?;
        events.extend(
            parse_events_bytes(&bytes, &limits, &path.display().to_string())
                .map_err(AppError::input)?,
        );
    }
    let events_bytes = read_input(&args.events, limits.max_input_bytes).map_err(AppError::input)?;
    events.extend(
        parse_events_bytes(&events_bytes, &limits, &args.events.display().to_string())
            .map_err(AppError::input)?,
    );

    let mut evidence = Vec::new();
    for path in &args.evidence {
        let bytes = read_input(path, limits.max_input_bytes).map_err(AppError::input)?;
        evidence.extend(
            parse_evidence_bytes(&bytes, &limits, &path.display().to_string())
                .map_err(AppError::input)?,
        );
    }

    for (i, path) in args.analyzer_reports.iter().enumerate() {
        let bytes = read_input(path, limits.max_input_bytes).map_err(AppError::input)?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::input(format!("{}: invalid JSON: {e}", path.display())))?;
        let ev = ingest_analyzer_report(&value, i, &limits, policy.evidence.trust_external_reports)
            .map_err(AppError::input)?;
        evidence.extend(ev);
    }

    let git = match &args.git_repo {
        Some(repo) => Some(
            collect_git(
                repo,
                args.base.as_deref(),
                args.head.as_deref(),
                &limits,
                policy.git.timeout_seconds,
            )
            .map_err(AppError::general)?,
        ),
        None => None,
    };

    if let (Some(git), Some(repo)) = (&git, &args.git_repo) {
        if policy.git.verify_file_hashes {
            let timeout = std::time::Duration::from_secs(policy.git.timeout_seconds.max(1));
            let limit = limits.max_input_bytes;
            for ev in &mut evidence {
                verify_file_hash_evidence_limited(
                    repo,
                    &git.head_sha,
                    std::slice::from_mut(ev),
                    limit,
                    timeout,
                )
                .map_err(AppError::general)?;
            }
            for event in &mut events {
                for ev in &mut event.evidence {
                    verify_file_hash_evidence_limited(
                        repo,
                        &git.head_sha,
                        std::slice::from_mut(ev),
                        limit,
                        timeout,
                    )
                    .map_err(AppError::general)?;
                }
            }
        }
    }

    let engine = Engine::new(policy).map_err(AppError::policy)?;
    let options = EvaluateOptions {
        task_filter: args.task.clone(),
    };
    engine
        .evaluate_with_options(
            SessionInput {
                events,
                evidence,
                git,
            },
            &options,
        )
        .map_err(AppError::from)
}

fn to_json(eval: &Evaluation) -> Result<String, AppError> {
    let mut s = serde_json::to_string_pretty(eval)
        .map_err(|e| AppError::general(format!("cannot serialize evaluation: {e}")))?;
    s.push('\n');
    Ok(s)
}

fn emit(text: &str, output: &Option<PathBuf>) -> Result<(), AppError> {
    match output {
        Some(path) => write_atomic(path, text),
        None => {
            print!("{text}");
            std::io::stdout()
                .flush()
                .map_err(|e| AppError::general(format!("cannot write stdout: {e}")))
        }
    }
}

/// Write through an exclusively created temporary file in the (canonical)
/// parent directory and rename it into place. The target is never followed:
/// a symlink at the destination is replaced, not written through, and is
/// refused up front. No partially written result is left at the target path.
fn write_atomic(path: &Path, text: &str) -> Result<(), AppError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent).map_err(|e| {
        AppError::general(format!(
            "cannot resolve output directory {}: {e}",
            parent.display()
        ))
    })?;
    if !parent.is_dir() {
        return Err(AppError::general(format!(
            "output parent {} is not a directory",
            parent.display()
        )));
    }
    let name = path
        .file_name()
        .ok_or_else(|| AppError::usage("output path has no file name"))?;
    let target = parent.join(name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(AppError::general(format!(
                "refusing to write through symlink {}",
                target.display()
            )));
        }
        if meta.is_dir() {
            return Err(AppError::general(format!(
                "{} is a directory",
                target.display()
            )));
        }
    }
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &target)?;
        if let Ok(dir) = std::fs::File::open(&parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AppError::general(format!("cannot write {}: {e}", target.display()))
    })
}

/// Version string shared with the MCP server info.
pub fn version() -> &'static str {
    VERSION
}
