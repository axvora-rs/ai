#![cfg(feature = "memory-privacy")]

use std::{error::Error, sync::Arc};

use async_trait::async_trait;
use axvora_ai::memory::{
    ClassifiedMemory, InMemoryBackend, MemoryBackend, MemoryPolicy, MemoryProvenance, MemoryScope,
    MemorySensitivity, MemoryService, MemoryWrite,
};
use axvora_audit::{
    AuditError, AuditEvent, AuditRecord, TenantAuditStore,
    privacy::{
        Classification, CollectionLimits, CollectionPolicy, FieldName, FieldRule, PurposeId,
    },
};
use axvora_tenancy::TenantId;
use serde_json::json;

struct UnavailableAudit;

#[async_trait]
impl TenantAuditStore for UnavailableAudit {
    async fn append_for_tenant(
        &self,
        _: &TenantId,
        _: AuditRecord,
    ) -> Result<AuditEvent, AuditError> {
        Err(AuditError::Storage {
            operation: "append audit event",
            source: Box::new(std::io::Error::other("provider-secret")),
        })
    }
    async fn events_page_for_tenant(
        &self,
        _: &TenantId,
        _: Option<u64>,
        _: usize,
    ) -> Result<Vec<AuditEvent>, AuditError> {
        Err(AuditError::ConcurrentModification)
    }
    async fn verify_tenant(&self, _: &TenantId) -> Result<(), AuditError> {
        Err(AuditError::ConcurrentModification)
    }
}

#[tokio::test]
async fn unavailable_audit_prevents_persistence_and_preserves_a_redacted_error_chain()
-> Result<(), Box<dyn Error>> {
    let tenant = TenantId::new("tenant-a")?;
    let purpose = PurposeId::new("delivery")?;
    let policy = CollectionPolicy::new(
        tenant,
        purpose.clone(),
        CollectionLimits::new(1, 1024)?,
        [(
            FieldName::new("address")?,
            FieldRule::new(Classification::Public, [purpose.clone()])?,
        )],
    )?;
    let backend = Arc::new(InMemoryBackend::default());
    let memory = ClassifiedMemory::new(
        MemoryService::new(backend.clone(), MemoryPolicy::default()),
        policy,
        Arc::new(UnavailableAudit),
    );
    let owner = MemoryScope::new(Some("tenant-a".into()), "user-a")?;
    let error = memory
        .write(
            &owner,
            &purpose,
            MemoryWrite::new(
                "id",
                json!({"address":"private-address"}),
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Public,
            ),
            100,
        )
        .await
        .err()
        .ok_or("audit must fail")?;
    let text = format!("{error} {error:?}");
    for private in ["provider-secret", "private-address", "tenant-a", "user-a"] {
        assert!(!text.contains(private));
    }
    let mut source: &(dyn Error + 'static) = &error;
    while let Some(next) = source.source() {
        source = next;
    }
    assert_eq!(source.to_string(), "provider-secret");
    assert!(backend.export(&owner, 101).await?.is_empty());
    Ok(())
}
