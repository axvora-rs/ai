//! Tenant- and principal-scoped AI memory contracts and persistence adapters.
//! The application maps its authenticated identity to [`MemoryScope`]. Stored
//! values never carry authorization or provider-selection policy.

/// Durable memory record and scoped-persistence compatibility version.
pub const AI_MEMORY_PROTOCOL_VERSION: u32 = 1;

mod error;
#[cfg(feature = "memory-privacy")]
#[doc = include_str!("../../docs/memory-privacy.md")]
pub mod privacy;
mod service;
mod types;

#[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
#[macro_use]
mod store;

#[cfg(feature = "memory-postgres")]
pub mod postgres;
#[cfg(feature = "memory-sqlite")]
pub mod sqlite;

pub use error::MemoryError;
#[cfg(feature = "memory-privacy")]
pub use privacy::{ClassifiedMemory, ClassifiedMemoryError, ClassifiedMemoryRecord};
pub use service::{InMemoryBackend, MemoryBackend, MemoryService};
pub use types::{
    MemoryPolicy, MemoryProvenance, MemoryRecord, MemoryScope, MemorySensitivity, MemoryWrite,
};

/// Default retention applied when a write does not request one.
const DEFAULT_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
/// Maximum serialized value size accepted by the policy facade.
const MAX_VALUE_BYTES: usize = 64 * 1024;
/// Maximum identifier length accepted for scopes, memory ids, and provenance.
const MAX_ID_BYTES: usize = 128;
/// Maximum records returned by a single owner-scoped export.
///
/// Exceeding it is an error rather than silent truncation.
pub const MAX_EXPORT_RECORDS: usize = 1_000;
/// Persisted schema version understood by the bundled adapters.
#[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
const SCHEMA_VERSION: i64 = 1;
