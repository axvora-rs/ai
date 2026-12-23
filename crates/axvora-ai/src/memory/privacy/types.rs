use std::fmt;

use axvora_audit::privacy::{CollectedData, PrivacyError, PurposeId};
use serde_json::{Map, Value};

use super::super::{MemoryError, MemorySensitivity};

/// Immutable memory result minimized under the currently configured purpose.
#[derive(Clone)]
pub struct ClassifiedMemoryRecord {
    id: String,
    collected: CollectedData,
    sensitivity: MemorySensitivity,
    expires_at_unix: i64,
}

impl ClassifiedMemoryRecord {
    pub(super) fn new(
        id: String,
        collected: CollectedData,
        sensitivity: MemorySensitivity,
        expires_at_unix: i64,
    ) -> Self {
        Self {
            id,
            collected,
            sensitivity,
            expires_at_unix,
        }
    }

    /// Returns the caller's logical memory identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the processing purpose under which fields were minimized.
    pub fn purpose(&self) -> &PurposeId {
        self.collected.purpose()
    }

    /// Returns only fields allowed by the current collection policy.
    pub fn fields(&self) -> &Map<String, Value> {
        self.collected.fields()
    }

    /// Returns the greater of declared and retained field sensitivity.
    pub fn sensitivity(&self) -> MemorySensitivity {
        self.sensitivity
    }

    /// Returns the original expiry without extending retention on read.
    pub fn expires_at_unix(&self) -> i64 {
        self.expires_at_unix
    }
}

impl fmt::Debug for ClassifiedMemoryRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ClassifiedMemoryRecord([REDACTED])")
    }
}

/// Redacted adapter failures retain underlying causes for trusted inspection.
#[derive(thiserror::Error)]
pub enum ClassifiedMemoryError {
    /// The authenticated tenant or requested purpose differs from configuration.
    #[error("classified memory scope does not match policy")]
    ScopeMismatch,
    /// Logical or namespaced identity exceeds the memory identifier contract.
    #[error("classified memory identity is invalid")]
    InvalidIdentifier,
    /// Collection requires a flat object governed by trusted field rules.
    #[error("classified memory requires an object")]
    ObjectRequired,
    /// The stored envelope is malformed or belongs to a different purpose.
    #[error("classified memory envelope is invalid")]
    InvalidEnvelope,
    /// Memory policy or provider rejected the operation.
    #[error("classified memory operation failed")]
    Memory {
        /// Original memory error; not included in Display or Debug output.
        #[from]
        source: MemoryError,
    },
    /// Collection policy or audit provider rejected the operation.
    #[error("classified memory collection failed")]
    Privacy {
        /// Original privacy error; not included in Display or Debug output.
        #[from]
        source: PrivacyError,
    },
}

impl fmt::Debug for ClassifiedMemoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "ClassifiedMemoryError({self})")
    }
}
