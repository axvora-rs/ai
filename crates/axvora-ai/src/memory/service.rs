use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::types::{
    MemoryPolicy, MemoryRecord, MemoryScope, MemoryWrite, valid_id, validate_provenance,
};
use super::{MAX_EXPORT_RECORDS, MAX_VALUE_BYTES, MemoryError};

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
    /// Exports unexpired records for one tenant and owner, bounded by the adapter.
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
        validate_now(now_unix)?;
        if !valid_id(id) {
            return Err(MemoryError::InvalidScope);
        }
        Ok(self
            .backend
            .get(scope, id, now_unix)
            .await?
            .filter(|record| &record.scope == scope && self.policy.allows(record.sensitivity())))
    }

    /// Exports all unexpired items in the caller's exact scope, bounded by the adapter.
    pub async fn export(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        validate_now(now_unix)?;
        let records: Vec<_> = self
            .backend
            .export(scope, now_unix)
            .await?
            .into_iter()
            .filter(|record| &record.scope == scope && self.policy.allows(record.sensitivity()))
            .collect();
        if records.len() > MAX_EXPORT_RECORDS {
            return Err(MemoryError::ExportTooLarge);
        }
        Ok(records)
    }

    /// Deletes one item only from the caller's exact scope.
    pub async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
        if !valid_id(id) {
            return Err(MemoryError::InvalidScope);
        }
        self.backend.delete(scope, id).await
    }

    /// Purges expired items only from the caller's exact scope.
    pub async fn purge_expired(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<u64, MemoryError> {
        validate_now(now_unix)?;
        self.backend.purge_expired(scope, now_unix).await
    }

    /// Runs provider-wide expiry cleanup; call only from trusted scheduled maintenance.
    pub async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
        validate_now(now_unix)?;
        self.backend.purge_expired_all(now_unix).await
    }

    pub(super) fn prepare(
        &self,
        scope: &MemoryScope,
        write: MemoryWrite,
        now_unix: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        validate_now(now_unix)?;
        if !valid_id(&write.id) {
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

pub(super) fn validate_now(now_unix: i64) -> Result<(), MemoryError> {
    if now_unix < 0 {
        return Err(MemoryError::InvalidPolicy);
    }
    Ok(())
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
        validate_now(now_unix)?;
        if !valid_id(id) {
            return Err(MemoryError::InvalidScope);
        }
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
        validate_now(now_unix)?;
        let records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let mut export: Vec<_> = records
            .iter()
            .filter(|((owner, _), record)| owner == scope && record.expires_at_unix > now_unix)
            .map(|(_, record)| record.clone())
            .take(MAX_EXPORT_RECORDS + 1)
            .collect();
        if export.len() > MAX_EXPORT_RECORDS {
            return Err(MemoryError::ExportTooLarge);
        }
        export.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(export)
    }

    async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
        if !valid_id(id) {
            return Err(MemoryError::InvalidScope);
        }
        Ok(self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?
            .remove(&(scope.clone(), id.to_owned()))
            .is_some())
    }

    async fn purge_expired(&self, scope: &MemoryScope, now_unix: i64) -> Result<u64, MemoryError> {
        validate_now(now_unix)?;
        let mut records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let before = records.len();
        records.retain(|(owner, _), record| owner != scope || record.expires_at_unix > now_unix);
        Ok(u64::try_from(before - records.len()).unwrap_or(u64::MAX))
    }

    async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
        validate_now(now_unix)?;
        let mut records = self
            .records
            .lock()
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        let before = records.len();
        records.retain(|_, record| record.expires_at_unix > now_unix);
        Ok(u64::try_from(before - records.len()).unwrap_or(u64::MAX))
    }
}
