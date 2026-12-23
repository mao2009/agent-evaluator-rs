//! Error types for the evaluation engine.

use std::path::PathBuf;

use thiserror::Error;

/// Top-level error type. Every variant is fail-closed: an error never turns
/// into a silent "pass".
#[derive(Debug, Error)]
pub enum EvalError {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("input {path} is not a regular file (symlinks and special files are rejected)")]
    UnsafeInput { path: PathBuf },

    #[error("input {path} exceeds the size limit of {limit} bytes")]
    InputTooLarge { path: PathBuf, limit: usize },

    #[error("JSON parse error in {path} at line {line}: {message}")]
    Json {
        path: PathBuf,
        line: usize,
        message: String,
    },

    #[error("TOML parse error in {path}: {message}")]
    Toml { path: PathBuf, message: String },

    #[error("policy invalid: {0}")]
    Policy(String),

    #[error("event input invalid: {0}")]
    Event(String),

    #[error("evidence input invalid: {0}")]
    Evidence(String),

    #[error("evaluation invalid: {0}")]
    Evaluation(String),

    #[error("git adapter error: {0}")]
    Git(String),

    #[error("analyzer report invalid: {0}")]
    Analyzer(String),

    #[error("arithmetic overflow while computing {0}")]
    Overflow(&'static str),
}

impl EvalError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn policy(message: impl Into<String>) -> Self {
        Self::Policy(message.into())
    }

    pub fn event(message: impl Into<String>) -> Self {
        Self::Event(message.into())
    }

    pub fn evidence(message: impl Into<String>) -> Self {
        Self::Evidence(message.into())
    }

    pub fn evaluation(message: impl Into<String>) -> Self {
        Self::Evaluation(message.into())
    }

    pub fn git(message: impl Into<String>) -> Self {
        Self::Git(message.into())
    }
}

pub type Result<T> = std::result::Result<T, EvalError>;
