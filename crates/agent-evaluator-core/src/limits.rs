//! Hard input limits. Agent-generated input is untrusted, so every reader is
//! bounded before it allocates or parses.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Maximum bytes read from a single input file.
    pub max_input_bytes: usize,
    /// Maximum number of events in one session.
    pub max_events: usize,
    /// Maximum number of evidence entries in one session.
    pub max_evidence: usize,
    /// Maximum serialized size of one event's `metadata` object.
    pub max_metadata_bytes: usize,
    /// Maximum length of any single identifier or free-form string.
    pub max_string_len: usize,
    /// Maximum number of changed files accepted from git.
    pub max_changed_files: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: 16 * 1024 * 1024,
            max_events: 100_000,
            max_evidence: 100_000,
            max_metadata_bytes: 8 * 1024,
            max_string_len: 4096,
            max_changed_files: 100_000,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_input_bytes == 0 || self.max_input_bytes > 1024 * 1024 * 1024 {
            return Err("max_input_bytes must be between 1 and 1 GiB".into());
        }
        if self.max_events == 0 || self.max_events > 10_000_000 {
            return Err("max_events must be between 1 and 10,000,000".into());
        }
        if self.max_evidence == 0 || self.max_evidence > 10_000_000 {
            return Err("max_evidence must be between 1 and 10,000,000".into());
        }
        if self.max_metadata_bytes == 0 || self.max_metadata_bytes > 1024 * 1024 {
            return Err("max_metadata_bytes must be between 1 and 1 MiB".into());
        }
        if self.max_string_len == 0 || self.max_string_len > 1024 * 1024 {
            return Err("max_string_len must be between 1 and 1 MiB".into());
        }
        if self.max_changed_files == 0 {
            return Err("max_changed_files must be greater than zero".into());
        }
        Ok(())
    }
}
