use std::{error::Error, sync::Arc};

use axvora_ai::memory::{
    ClassifiedMemory, InMemoryBackend, MemoryPolicy, MemoryProvenance, MemoryScope,
    MemorySensitivity, MemoryService, MemoryWrite,
};
use axvora_audit::{
    MemoryTenantAuditStore,
    privacy::{
        Classification, CollectionLimits, CollectionPolicy, FieldName, FieldRule, PurposeId,
    },
};
use axvora_tenancy::TenantId;
use serde_json::{Value, json};

pub type TestResult = Result<(), Box<dyn Error>>;

pub fn scope(tenant: &str, user: &str) -> Result<MemoryScope, Box<dyn Error>> {
    Ok(MemoryScope::new(Some(tenant.into()), user)?)
}

pub fn policy(purpose: &str, class: Classification) -> Result<CollectionPolicy, Box<dyn Error>> {
    Ok(CollectionPolicy::new(
        TenantId::new("tenant-a")?,
        PurposeId::new(purpose)?,
        CollectionLimits::new(2, 128 * 1024)?,
        [
            (
                FieldName::new("address")?,
                FieldRule::new(class, [PurposeId::new(purpose)?])?,
            ),
            (
                FieldName::new("tracking")?,
                FieldRule::new(Classification::Sensitive, [PurposeId::new("ads")?])?,
            ),
        ],
    )?)
}

pub fn adapter(
    backend: Arc<InMemoryBackend>,
    audit: Arc<MemoryTenantAuditStore>,
    purpose: &str,
    class: Classification,
    memory: MemoryPolicy,
) -> Result<ClassifiedMemory, Box<dyn Error>> {
    Ok(ClassifiedMemory::new(
        MemoryService::new(backend, memory),
        policy(purpose, class)?,
        audit,
    ))
}

pub fn write(value: Value) -> MemoryWrite {
    MemoryWrite::new(
        "same-id",
        value,
        MemoryProvenance::ExplicitUser,
        MemorySensitivity::Public,
    )
    .with_retention_seconds(30)
}

pub fn input() -> Value {
    json!({"address": "private-address", "tracking": "discard-secret"})
}
