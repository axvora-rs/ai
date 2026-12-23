//! Opt-in classified memory composed from collection and persistence policies.
//!
//! Keys use `privacy-v1:<purpose-byte-length>:<purpose>:<logical-id>` within the
//! existing tenant/principal scope. Overlong keys fail rather than being shortened.
//! Collection receipts describe evaluation, not successful persistence; the audit
//! append and memory write are not atomic or idempotent as a combined operation.

use std::{fmt, sync::Arc};

use axvora_audit::{
    TenantAuditStore,
    privacy::{Classification, CollectedData, CollectionPolicy, PurposeId},
};
use serde_json::{Map, Value};

use super::{
    MemoryError, MemoryScope, MemorySensitivity, MemoryService, MemoryWrite, types::valid_id,
};

mod types;
pub use types::{ClassifiedMemoryError, ClassifiedMemoryRecord};

/// Purpose-bound memory enforcing trusted field classifications before storage.
pub struct ClassifiedMemory {
    service: MemoryService,
    policy: CollectionPolicy,
    audit: Arc<dyn TenantAuditStore>,
}

impl ClassifiedMemory {
    /// Composes independently configured memory, collection, and audit policies.
    pub fn new(
        service: MemoryService,
        policy: CollectionPolicy,
        audit: Arc<dyn TenantAuditStore>,
    ) -> Self {
        Self {
            service,
            policy,
            audit,
        }
    }

    /// Validates and minimizes an object, appends its receipt, then persists it.
    ///
    /// All collection and memory policy checks precede the receipt. Persistence
    /// may still fail after that receipt; callers must handle retries explicitly.
    pub async fn write(
        &self,
        scope: &MemoryScope,
        purpose: &PurposeId,
        write: MemoryWrite,
        now_unix: i64,
    ) -> Result<(), ClassifiedMemoryError> {
        self.check_scope(scope, purpose)?;
        let physical_id = physical_id(purpose, &write.id)?;
        if write.sensitivity == MemorySensitivity::Secret {
            return Err(MemoryError::DataNotAllowed.into());
        }
        let Value::Object(fields) = write.value else {
            return Err(ClassifiedMemoryError::ObjectRequired);
        };
        let collected = self.policy.collect(self.policy.tenant(), purpose, fields)?;
        let prepared = self.service.prepare(
            scope,
            MemoryWrite {
                id: physical_id,
                value: envelope(&collected),
                provenance: write.provenance,
                sensitivity: effective_sensitivity(write.sensitivity, &collected),
                retention_seconds: write.retention_seconds,
            },
            now_unix,
        )?;
        collected.record_collection(self.audit.as_ref()).await?;
        self.service
            .write(
                scope,
                MemoryWrite {
                    id: prepared.id,
                    value: prepared.value,
                    provenance: prepared.provenance,
                    sensitivity: prepared.sensitivity,
                    retention_seconds: write.retention_seconds,
                },
                now_unix,
            )
            .await?;
        Ok(())
    }

    /// Reads only this purpose's namespace and reapplies the current policies.
    ///
    /// Reclassification can reject a formerly allowed record. Reads never append
    /// a collection receipt and never extend the stored expiry.
    pub async fn read(
        &self,
        scope: &MemoryScope,
        purpose: &PurposeId,
        id: &str,
        now_unix: i64,
    ) -> Result<Option<ClassifiedMemoryRecord>, ClassifiedMemoryError> {
        self.check_scope(scope, purpose)?;
        let physical_id = physical_id(purpose, id)?;
        let Some(record) = self.service.read(scope, &physical_id, now_unix).await? else {
            return Ok(None);
        };
        if record.id != physical_id {
            return Err(ClassifiedMemoryError::InvalidEnvelope);
        }
        let fields = decode_envelope(record.value, purpose)?;
        let collected = self.policy.collect(self.policy.tenant(), purpose, fields)?;
        let sensitivity = effective_sensitivity(record.sensitivity, &collected);
        let remaining = record
            .expires_at_unix
            .checked_sub(now_unix)
            .filter(|seconds| *seconds > 0)
            .ok_or(ClassifiedMemoryError::InvalidEnvelope)?;
        self.service.prepare(
            scope,
            MemoryWrite {
                id: physical_id,
                value: envelope(&collected),
                provenance: record.provenance,
                sensitivity,
                retention_seconds: Some(remaining as u64),
            },
            now_unix,
        )?;
        Ok(Some(ClassifiedMemoryRecord::new(
            id.to_owned(),
            collected,
            sensitivity,
            record.expires_at_unix,
        )))
    }

    fn check_scope(
        &self,
        scope: &MemoryScope,
        purpose: &PurposeId,
    ) -> Result<(), ClassifiedMemoryError> {
        if scope.tenant_id() != Some(self.policy.tenant().as_str())
            || purpose != self.policy.purpose()
        {
            return Err(ClassifiedMemoryError::ScopeMismatch);
        }
        Ok(())
    }
}

impl fmt::Debug for ClassifiedMemory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ClassifiedMemory([REDACTED])")
    }
}

fn physical_id(purpose: &PurposeId, id: &str) -> Result<String, ClassifiedMemoryError> {
    if !valid_id(id) {
        return Err(ClassifiedMemoryError::InvalidIdentifier);
    }
    let physical = format!(
        "privacy-v1:{}:{}:{id}",
        purpose.as_str().len(),
        purpose.as_str()
    );
    if !valid_id(&physical) {
        return Err(ClassifiedMemoryError::InvalidIdentifier);
    }
    Ok(physical)
}

fn effective_sensitivity(
    declared: MemorySensitivity,
    collected: &CollectedData,
) -> MemorySensitivity {
    collected
        .classifications()
        .values()
        .fold(declared, |current, classification| {
            match (current, classification) {
                (MemorySensitivity::Secret, _) => MemorySensitivity::Secret,
                (MemorySensitivity::Sensitive, _) | (_, Classification::Sensitive) => {
                    MemorySensitivity::Sensitive
                }
                (MemorySensitivity::Personal, _)
                | (_, Classification::Internal | Classification::Personal) => {
                    MemorySensitivity::Personal
                }
                _ => MemorySensitivity::Public,
            }
        })
}

fn envelope(collected: &CollectedData) -> Value {
    let mut envelope = Map::new();
    envelope.insert("privacy_version".into(), Value::from(1));
    envelope.insert("purpose".into(), Value::from(collected.purpose().as_str()));
    envelope.insert("fields".into(), Value::Object(collected.fields().clone()));
    Value::Object(envelope)
}

fn decode_envelope(
    value: Value,
    purpose: &PurposeId,
) -> Result<Map<String, Value>, ClassifiedMemoryError> {
    let Value::Object(mut envelope) = value else {
        return Err(ClassifiedMemoryError::InvalidEnvelope);
    };
    if envelope.len() != 3
        || envelope.get("privacy_version").and_then(Value::as_u64) != Some(1)
        || envelope.get("purpose").and_then(Value::as_str) != Some(purpose.as_str())
    {
        return Err(ClassifiedMemoryError::InvalidEnvelope);
    }
    match envelope.remove("fields") {
        Some(Value::Object(fields)) => Ok(fields),
        _ => Err(ClassifiedMemoryError::InvalidEnvelope),
    }
}
