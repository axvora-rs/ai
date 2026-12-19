use thiserror::Error;

/// Failures use non-sensitive messages and never include memory contents.
///
/// This type deliberately does not implement [`PartialEq`]: provider failures
/// retain their [`sqlx::Error`] source so callers can classify retryability and
/// observe the real cause instead of a redacted sentinel.
#[derive(Debug, Error)]
pub enum MemoryError {
    /// Scope or identifier is empty, oversized, or contains unsupported characters.
    #[error("memory identity is invalid")]
    InvalidScope,
    /// Retention configuration or requested retention is invalid.
    #[error("memory retention policy is invalid")]
    InvalidPolicy,
    /// Input classification is not allowed by the active policy.
    #[error("memory data classification is not allowed")]
    DataNotAllowed,
    /// Memory value exceeds the bounded serialized payload size.
    #[error("memory value exceeds the configured size limit")]
    ValueTooLarge,
    /// Provenance metadata is invalid.
    #[error("memory provenance is invalid")]
    InvalidProvenance,
    /// An owner-scoped export would exceed the bounded record limit.
    #[error("memory export exceeds the configured record limit")]
    ExportTooLarge,
    /// The backing provider failed; `operation` is a bounded label, never SQL.
    #[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
    #[error("memory operation `{operation}` failed")]
    Provider {
        /// Stable operation label for diagnostics and metrics.
        operation: &'static str,
        /// Original driver error, preserved for retry classification and tracing.
        #[source]
        source: sqlx::Error,
    },
    /// A stored row could not be decoded or does not belong to the requested scope.
    #[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
    #[error("stored memory record is corrupt or out of scope")]
    CorruptData,
    /// The persisted schema version is not understood by this adapter.
    #[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
    #[error("stored memory schema version is not supported")]
    SchemaMismatch,
    /// The in-process provider is unavailable; provider details are redacted.
    #[error("memory provider is unavailable")]
    ProviderUnavailable,
}

impl MemoryError {
    /// Whether retrying the same operation may succeed without changing input.
    ///
    /// Only connection-pool and transport failures are retryable. Constraint,
    /// decoding, and policy errors require a different request or repair.
    #[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Provider { source, .. } => matches!(
                source,
                sqlx::Error::PoolTimedOut
                    | sqlx::Error::PoolClosed
                    | sqlx::Error::WorkerCrashed
                    | sqlx::Error::Io(_)
            ),
            _ => false,
        }
    }
}
