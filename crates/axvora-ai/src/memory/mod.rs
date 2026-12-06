//! Tenant- and principal-scoped AI memory contracts and the development store.
//!
//! The application maps its authenticated identity to [`MemoryScope`]. Stored
//! values never carry authorization or provider-selection policy.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

#[cfg(feature = "memory-postgres")]
pub mod postgres;
#[cfg(feature = "memory-sqlite")]
pub mod sqlite;

const DEFAULT_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_ID_BYTES: usize = 128;

/// Authorization scope supplied by trusted application code.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct MemoryScope {
    tenant_id: Option<String>,
    principal_id: String,
}

impl MemoryScope {
    /// Validates and creates a scope from authenticated identity fields.
    pub fn new(
        tenant_id: Option<String>,
        principal_id: impl Into<String>,
    ) -> Result<Self, MemoryError> {
        let principal_id = principal_id.into();
        if tenant_id.as_ref().is_some_and(|id| !valid_id(id)) || !valid_id(&principal_id) {
            return Err(MemoryError::InvalidScope);
        }
        Ok(Self {
            tenant_id,
            principal_id,
        })
    }

    /// Returns the tenant identifier, when the application is multi-tenant.
    pub fn tenant_id(&self) -> Option<&str> {
        self.tenant_id.as_deref()
    }

    /// Returns the authenticated owner identifier.
    pub fn principal_id(&self) -> &str {
        &self.principal_id
    }
}

/// Data classification used when a memory is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum MemorySensitivity {
    /// Non-personal application data.
    Public,
    /// User-associated data, rejected unless the application explicitly opts in.
    Personal,
    /// Sensitive data, rejected unless the application explicitly opts in.
    Sensitive,
    /// Credentials and secrets, always rejected.
    Secret,
}

/// Provenance retained with each memory item.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum MemoryProvenance {
    /// The user directly asked the application to remember this fact.
    ExplicitUser,
    /// Trusted application code supplied the fact.
    Application {
        /// Stable identifier for the trusted application source.
        source: String,
    },
    /// The fact was inferred and remains unverified unless reviewed elsewhere.
    Inferred {
        /// Memory identifiers used as evidence for this inference.
        source_memory_ids: Vec<String>,
        /// Optional model confidence; `None` preserves explicit uncertainty.
        confidence: Option<f64>,
    },
}

impl MemoryProvenance {
    /// Whether this provenance explicitly carries uncertainty.
    pub fn is_uncertain(&self) -> bool {
        matches!(
            self,
            Self::Inferred {
                confidence: None,
                ..
            }
        )
    }
}

/// Retention and sensitive-data policy for one application boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryPolicy {
    default_retention_seconds: u64,
    max_retention_seconds: u64,
    allow_personal_data: bool,
    allow_sensitive_data: bool,
}

impl Default for MemoryPolicy {
    fn default() -> Self {
        Self {
            default_retention_seconds: DEFAULT_RETENTION_SECONDS,
            max_retention_seconds: 365 * 24 * 60 * 60,
            allow_personal_data: false,
            allow_sensitive_data: false,
        }
    }
}

impl MemoryPolicy {
    /// Creates a policy with a default and maximum retention window.
    pub fn new(
        default_retention_seconds: u64,
        max_retention_seconds: u64,
        allow_personal_data: bool,
        allow_sensitive_data: bool,
    ) -> Result<Self, MemoryError> {
        if default_retention_seconds == 0
            || max_retention_seconds < default_retention_seconds
            || max_retention_seconds > i64::MAX as u64
        {
            return Err(MemoryError::InvalidPolicy);
        }
        Ok(Self {
            default_retention_seconds,
            max_retention_seconds,
            allow_personal_data,
            allow_sensitive_data,
        })
    }

    fn allows(&self, sensitivity: MemorySensitivity) -> bool {
        match sensitivity {
            MemorySensitivity::Public => true,
            MemorySensitivity::Personal => self.allow_personal_data,
            MemorySensitivity::Sensitive => self.allow_sensitive_data,
            MemorySensitivity::Secret => false,
        }
    }
}

/// A request to persist one memory; scope and retention are applied by the service.
#[derive(Clone, PartialEq)]
pub struct MemoryWrite {
    id: String,
    value: Value,
    provenance: MemoryProvenance,
    sensitivity: MemorySensitivity,
    retention_seconds: Option<u64>,
}

impl fmt::Debug for MemoryWrite {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryWrite")
            .field("id", &self.id)
            .field("value", &"[REDACTED]")
            .field("provenance", &self.provenance)
            .field("sensitivity", &self.sensitivity)
            .field("retention_seconds", &self.retention_seconds)
            .finish()
    }
}

impl MemoryWrite {
    /// Creates a write request; values are validated against [`MemoryPolicy`] on write.
    pub fn new(
        id: impl Into<String>,
        value: Value,
        provenance: MemoryProvenance,
        sensitivity: MemorySensitivity,
    ) -> Self {
        Self {
            id: id.into(),
            value,
            provenance,
            sensitivity,
            retention_seconds: None,
        }
    }

    /// Overrides the default retention, subject to the configured maximum.
    pub fn with_retention_seconds(mut self, retention_seconds: u64) -> Self {
        self.retention_seconds = Some(retention_seconds);
        self
    }
}

/// Persisted memory with immutable owner, provenance, and expiry metadata.
#[derive(Clone, PartialEq, Serialize)]
pub struct MemoryRecord {
    scope: MemoryScope,
    id: String,
    value: Value,
    provenance: MemoryProvenance,
    sensitivity: MemorySensitivity,
    created_at_unix: i64,
    expires_at_unix: i64,
}

impl fmt::Debug for MemoryRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryRecord")
            .field("scope", &self.scope)
            .field("id", &self.id)
            .field("value", &"[REDACTED]")
            .field("provenance", &self.provenance)
            .field("sensitivity", &self.sensitivity)
            .field("created_at_unix", &self.created_at_unix)
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

impl MemoryRecord {
    /// Returns the owner scope of this record.
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    /// Returns the stable application-selected memory identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the stored value to authorized application code.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Returns the retained origin and confidence information.
    pub fn provenance(&self) -> &MemoryProvenance {
        &self.provenance
    }

    /// Returns the recorded data classification.
    pub fn sensitivity(&self) -> MemorySensitivity {
        self.sensitivity
    }

    /// Returns the Unix timestamp at which this memory expires.
    pub fn expires_at_unix(&self) -> i64 {
        self.expires_at_unix
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMemoryRecord {
    scope: StoredMemoryScope,
    id: String,
    value: Value,
    provenance: StoredMemoryProvenance,
    sensitivity: StoredMemorySensitivity,
    created_at_unix: i64,
    expires_at_unix: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMemoryScope {
    tenant_id: Option<String>,
    principal_id: String,
}

#[derive(Deserialize)]
enum StoredMemorySensitivity {
    Public,
    Personal,
    Sensitive,
    Secret,
}

impl From<StoredMemorySensitivity> for MemorySensitivity {
    fn from(sensitivity: StoredMemorySensitivity) -> Self {
        match sensitivity {
            StoredMemorySensitivity::Public => Self::Public,
            StoredMemorySensitivity::Personal => Self::Personal,
            StoredMemorySensitivity::Sensitive => Self::Sensitive,
            StoredMemorySensitivity::Secret => Self::Secret,
        }
    }
}

#[derive(Deserialize)]
enum StoredMemoryProvenance {
    ExplicitUser,
    Application {
        source: String,
    },
    Inferred {
        source_memory_ids: Vec<String>,
        confidence: Option<f64>,
    },
}

impl From<StoredMemoryProvenance> for MemoryProvenance {
    fn from(provenance: StoredMemoryProvenance) -> Self {
        match provenance {
            StoredMemoryProvenance::ExplicitUser => Self::ExplicitUser,
            StoredMemoryProvenance::Application { source } => Self::Application { source },
            StoredMemoryProvenance::Inferred {
                source_memory_ids,
                confidence,
            } => Self::Inferred {
                source_memory_ids,
                confidence,
            },
        }
    }
}

impl From<StoredMemoryRecord> for MemoryRecord {
    fn from(record: StoredMemoryRecord) -> Self {
        Self {
            scope: MemoryScope {
                tenant_id: record.scope.tenant_id,
                principal_id: record.scope.principal_id,
            },
            id: record.id,
            value: record.value,
            provenance: record.provenance.into(),
            sensitivity: record.sensitivity.into(),
            created_at_unix: record.created_at_unix,
            expires_at_unix: record.expires_at_unix,
        }
    }
}

#[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
fn decode_stored_record(json: &str) -> Result<MemoryRecord, MemoryError> {
    serde_json::from_str::<StoredMemoryRecord>(json)
        .map(MemoryRecord::from)
        .map_err(|_| MemoryError::ProviderUnavailable)
}

/// Failures use non-sensitive messages and never include memory contents.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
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
    /// The backing provider failed; provider details are intentionally redacted.
    #[error("memory provider is unavailable")]
    ProviderUnavailable,
}

/// Replaceable persistence contract. Every access is scoped to one owner.
#[async_trait]
pub trait MemoryBackend: Send + Sync {
    /// Stores or replaces a record in its immutable scope.
    async fn put(&self, record: MemoryRecord) -> Result<(), MemoryError>;
    /// Reads an unexpired record only within the requested tenant and owner.
    async fn get(
        &self,
        scope: &MemoryScope,
        id: &str,
        now_unix: i64,
    ) -> Result<Option<MemoryRecord>, MemoryError>;
    /// Exports unexpired records for one tenant and owner.
    async fn export(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError>;
    /// Deletes one record only within the requested tenant and owner.
    async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError>;
    /// Deletes expired records only within the requested tenant and owner.
    async fn purge_expired(&self, scope: &MemoryScope, now_unix: i64) -> Result<u64, MemoryError>;
    /// Removes only expired records across all scopes for a trusted retention job.
    async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError>;
}

/// Policy-enforcing AI memory facade shared by all persistence providers.
pub struct MemoryService {
    backend: Arc<dyn MemoryBackend>,
    policy: MemoryPolicy,
}

impl MemoryService {
    /// Composes an application-selected backend with a non-model-configurable policy.
    pub fn new(backend: Arc<dyn MemoryBackend>, policy: MemoryPolicy) -> Self {
        Self { backend, policy }
    }

    /// Validates classification, payload size, provenance, and retention before persistence.
    pub async fn write(
        &self,
        scope: &MemoryScope,
        write: MemoryWrite,
        now_unix: i64,
    ) -> Result<(), MemoryError> {
        let record = self.prepare(scope, write, now_unix)?;
        self.backend.put(record).await
    }

    /// Reads an unexpired item only from the caller's exact tenant and principal scope.
    pub async fn read(
        &self,
        scope: &MemoryScope,
        id: &str,
        now_unix: i64,
    ) -> Result<Option<MemoryRecord>, MemoryError> {
        Ok(self
            .backend
            .get(scope, id, now_unix)
            .await?
            .filter(|record| self.policy.allows(record.sensitivity)))
    }

    /// Exports all unexpired items in the caller's exact scope.
    pub async fn export(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        Ok(self
            .backend
            .export(scope, now_unix)
            .await?
            .into_iter()
            .filter(|record| self.policy.allows(record.sensitivity))
            .collect())
    }

    /// Deletes one item only from the caller's exact scope.
    pub async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
        self.backend.delete(scope, id).await
    }

    /// Purges expired items only from the caller's exact scope.
    pub async fn purge_expired(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<u64, MemoryError> {
        self.backend.purge_expired(scope, now_unix).await
    }

    /// Runs provider-wide expiry cleanup; call only from trusted scheduled maintenance.
    pub async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
        self.backend.purge_expired_all(now_unix).await
    }

    fn prepare(
        &self,
        scope: &MemoryScope,
        write: MemoryWrite,
        now_unix: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        if now_unix < 0 || !valid_id(&write.id) {
            return Err(MemoryError::InvalidScope);
        }
        if !self.policy.allows(write.sensitivity) {
            return Err(MemoryError::DataNotAllowed);
        }
        let size = serde_json::to_vec(&write.value)
            .map_err(|_| MemoryError::ValueTooLarge)?
            .len();
        if size > MAX_VALUE_BYTES {
            return Err(MemoryError::ValueTooLarge);
        }
        validate_provenance(&write.provenance)?;
        let retention = write
            .retention_seconds
            .unwrap_or(self.policy.default_retention_seconds);
        if retention == 0 || retention > self.policy.max_retention_seconds {
            return Err(MemoryError::InvalidPolicy);
        }
        let expires_at_unix = now_unix
            .checked_add(i64::try_from(retention).map_err(|_| MemoryError::InvalidPolicy)?)
            .ok_or(MemoryError::InvalidPolicy)?;
        Ok(MemoryRecord {
            scope: scope.clone(),
            id: write.id,
            value: write.value,
            provenance: write.provenance,
            sensitivity: write.sensitivity,
            created_at_unix: now_unix,
            expires_at_unix,
        })
    }
}

/// Development and test-only in-memory provider. Data is process-local and volatile.
#[derive(Default)]
pub struct InMemoryBackend {
    records: Mutex<HashMap<(MemoryScope, String), MemoryRecord>>,
}

#[async_trait]
impl MemoryBackend for InMemoryBackend {
    async fn put(&self, record: MemoryRecord) -> Result<(), MemoryError> {
        self.records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?
            .insert((record.scope.clone(), record.id.clone()), record);
        Ok(())
    }

    async fn get(
        &self,
        scope: &MemoryScope,
        id: &str,
        now_unix: i64,
    ) -> Result<Option<MemoryRecord>, MemoryError> {
        let records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(records
            .get(&(scope.clone(), id.to_owned()))
            .filter(|record| record.expires_at_unix > now_unix)
            .cloned())
    }

    async fn export(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        let records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let mut export: Vec<_> = records
            .iter()
            .filter(|((owner, _), record)| owner == scope && record.expires_at_unix > now_unix)
            .map(|(_, record)| record.clone())
            .collect();
        export.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(export)
    }

    async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
        Ok(self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?
            .remove(&(scope.clone(), id.to_owned()))
            .is_some())
    }

    async fn purge_expired(&self, scope: &MemoryScope, now_unix: i64) -> Result<u64, MemoryError> {
        let mut records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let before = records.len();
        records.retain(|(owner, _), record| owner != scope || record.expires_at_unix > now_unix);
        Ok(u64::try_from(before - records.len()).unwrap_or(u64::MAX))
    }

    async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
        let mut records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let before = records.len();
        records.retain(|_, record| record.expires_at_unix > now_unix);
        Ok(u64::try_from(before - records.len()).unwrap_or(u64::MAX))
    }
}

fn validate_provenance(provenance: &MemoryProvenance) -> Result<(), MemoryError> {
    match provenance {
        MemoryProvenance::ExplicitUser => Ok(()),
        MemoryProvenance::Application { source } => {
            if valid_id(source) {
                Ok(())
            } else {
                Err(MemoryError::InvalidProvenance)
            }
        }
        MemoryProvenance::Inferred {
            source_memory_ids,
            confidence,
        } => {
            if source_memory_ids.len() > 32
                || source_memory_ids.iter().any(|id| !valid_id(id))
                || confidence
                    .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
            {
                Err(MemoryError::InvalidProvenance)
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(any(feature = "memory-sqlite", feature = "memory-postgres"))]
fn validate_loaded_record(
    record: MemoryRecord,
    scope: &MemoryScope,
    now_unix: i64,
) -> Result<Option<MemoryRecord>, MemoryError> {
    if record.scope != *scope {
        return Err(MemoryError::ProviderUnavailable);
    }
    Ok((record.expires_at_unix > now_unix).then_some(record))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}
