//! Stable process exit-code contract.

use agent_evaluator_core::error::EvalError;

pub const OK: i32 = 0;
pub const GENERAL_ERROR: i32 = 1;
pub const USAGE: i32 = 2;
pub const POLICY_INVALID: i32 = 3;
pub const INPUT_INVALID: i32 = 4;
pub const CONSTRAINT_VIOLATION: i32 = 5;
pub const EVIDENCE_REQUIRED: i32 = 6;
pub const OWNER_ACTION_REQUIRED: i32 = 7;
pub const BLOCKED: i32 = 8;
pub const CONTINUE: i32 = 9;
pub const INVALID_EVALUATION: i32 = 10;

#[derive(Debug)]
pub struct AppError {
    pub code: i32,
    pub message: String,
}

impl AppError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(USAGE, message)
    }

    pub fn policy(err: impl std::fmt::Display) -> Self {
        Self::new(POLICY_INVALID, err.to_string())
    }

    pub fn input(err: impl std::fmt::Display) -> Self {
        Self::new(INPUT_INVALID, err.to_string())
    }

    pub fn evaluation(err: impl std::fmt::Display) -> Self {
        Self::new(INVALID_EVALUATION, err.to_string())
    }

    pub fn general(err: impl std::fmt::Display) -> Self {
        Self::new(GENERAL_ERROR, err.to_string())
    }
}

impl From<EvalError> for AppError {
    fn from(e: EvalError) -> Self {
        match e {
            EvalError::Policy(_) | EvalError::Toml { .. } => AppError::policy(e),
            EvalError::Event(_)
            | EvalError::Evidence(_)
            | EvalError::Analyzer(_)
            | EvalError::Json { .. } => AppError::input(e),
            EvalError::Evaluation(_) | EvalError::Overflow(_) => AppError::evaluation(e),
            _ => AppError::general(e),
        }
    }
}

pub fn termination_exit(status: agent_evaluator_core::evaluation::TerminationStatus) -> i32 {
    use agent_evaluator_core::evaluation::TerminationStatus::*;
    match status {
        Completed => OK,
        ConstraintViolation => CONSTRAINT_VIOLATION,
        EvidenceRequired => EVIDENCE_REQUIRED,
        OwnerActionRequired => OWNER_ACTION_REQUIRED,
        Blocked => BLOCKED,
        Continue => CONTINUE,
        InvalidEvaluation => INVALID_EVALUATION,
    }
}
