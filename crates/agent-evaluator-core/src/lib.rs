//! # agent-evaluator-core
//!
//! Deterministic, evidence-based evaluation of autonomous AI development
//! agents. This is **not** a reinforcement-learning system: it never updates
//! model weights. It observes events and artifacts, checks hard constraints,
//! scores verifiable outcomes, and decides whether a task may terminate.
//!
//! Evaluation is split into independent axes:
//!
//! * hard constraints (`constraint`) - a FAIL cannot be offset by rewards,
//! * rewards (`reward`) - only for evidence-backed, deduplicated achievements,
//! * penalties (`penalty`) - only for observable, deterministically detectable
//!   behaviour; suspected findings do not silently deduct,
//! * termination (`termination`) - a high score alone never completes,
//! * evidence (`evidence`) - trust is tracked separately from score.
//!
//! All input is untrusted: readers are bounded, paths are rooted, SHAs are hex,
//! and git is invoked without a shell.
//!
//! ```
//! use agent_evaluator_core::policy::Policy;
//! use agent_evaluator_core::engine::Engine;
//! use agent_evaluator_core::context::SessionInput;
//!
//! let policy = Policy::from_toml_str(r#"
//! schema_version = 1
//! [mission]
//! id = "demo"
//! objective = "demo objective"
//! "#).unwrap();
//! let engine = Engine::new(policy).unwrap();
//! let evaluation = engine.evaluate(SessionInput::default()).unwrap();
//! assert_eq!(evaluation.mission_id, "demo");
//! assert!(!evaluation.termination.completion_allowed);
//! ```

pub mod analyzer;
pub mod constraint;
pub mod context;
pub mod digest;
pub mod engine;
pub mod error;
pub mod evaluation;
pub mod event;
pub mod evidence;
pub mod git;
pub mod input;
pub mod limits;
pub mod penalty;
pub mod policy;
pub mod recommendation;
pub mod report;
pub mod reward;
pub mod tasks;
pub mod termination;
pub mod validate;

pub use context::{GitContext, SessionInput};
pub use engine::{Engine, EvaluateOptions};
pub use error::{EvalError, Result};
pub use evaluation::Evaluation;
pub use policy::Policy;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
