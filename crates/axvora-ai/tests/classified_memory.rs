#![cfg(feature = "memory-privacy")]

mod classified_memory_support;

use std::sync::Arc;

use axvora_ai::memory::{
    InMemoryBackend, MemoryBackend, MemoryPolicy, MemoryScope, MemorySensitivity,
};
use axvora_audit::{
    MemoryTenantAuditStore, TenantAuditStore,
    privacy::{Classification, PurposeId},
};
use axvora_tenancy::TenantId;
use classified_memory_support::*;
use serde_json::json;

#[tokio::test]
async fn persisted_fields_are_minimized_classified_scoped_and_expiring() -> TestResult {
    let backend = Arc::new(InMemoryBackend::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let memory = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Personal,
        MemoryPolicy::new(30, 60, true, true)?,
    )?;
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    memory.write(&owner, &purpose, write(input()), 100).await?;
    let raw = backend.export(&owner, 101).await?;
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].sensitivity(), MemorySensitivity::Personal);
    assert_eq!(
        raw[0].value(),
        &json!({"privacy_version":1,"purpose":"delivery","fields":{"address":"private-address"}})
    );
    let record = memory
        .read(&owner, &purpose, "same-id", 129)
        .await?
        .ok_or("missing record")?;
    assert_eq!(record.id(), "same-id");
    assert_eq!(record.purpose(), &purpose);
    assert_eq!(
        record.fields().get("address"),
        Some(&json!("private-address"))
    );
    assert_eq!(record.fields().len(), 1);
    assert_eq!(record.sensitivity(), MemorySensitivity::Personal);
    assert_eq!(record.expires_at_unix(), 130);
    let debug = format!("{memory:?} {record:?}");
    for private in [
        "private-address",
        "discard-secret",
        "tenant-a",
        "user-a",
        "delivery",
    ] {
        assert!(!debug.contains(private));
    }
    assert!(
        memory
            .read(&owner, &purpose, "same-id", 130)
            .await?
            .is_none()
    );
    assert!(
        memory
            .read(&scope("tenant-a", "user-b")?, &purpose, "same-id", 101)
            .await?
            .is_none()
    );
    assert!(
        memory
            .read(&scope("tenant-b", "user-a")?, &purpose, "same-id", 101)
            .await
            .is_err()
    );
    assert!(
        memory
            .read(&MemoryScope::new(None, "user-a")?, &purpose, "same-id", 101)
            .await
            .is_err()
    );
    let events = audit
        .events_page_for_tenant(&TenantId::new("tenant-a")?, None, 10)
        .await?;
    assert_eq!(events.len(), 1, "reads do not claim new collections");
    let event = serde_json::to_string(&events[0])?;
    assert!(!event.contains("private-address"));
    assert!(!event.contains("discard-secret"));
    Ok(())
}

#[tokio::test]
async fn purposes_have_independent_physical_keys_for_the_same_logical_id() -> TestResult {
    let backend = Arc::new(InMemoryBackend::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let owner = scope("tenant-a", "user-a")?;
    for purpose in ["delivery", "support"] {
        let memory = adapter(
            backend.clone(),
            audit.clone(),
            purpose,
            Classification::Public,
            MemoryPolicy::default(),
        )?;
        let purpose_id = PurposeId::new(purpose)?;
        memory
            .write(&owner, &purpose_id, write(json!({"address":purpose})), 100)
            .await?;
    }
    assert_eq!(backend.export(&owner, 101).await?.len(), 2);
    for purpose in ["delivery", "support"] {
        let memory = adapter(
            backend.clone(),
            audit.clone(),
            purpose,
            Classification::Public,
            MemoryPolicy::default(),
        )?;
        let record = memory
            .read(&owner, &PurposeId::new(purpose)?, "same-id", 101)
            .await?
            .ok_or("missing purpose")?;
        assert_eq!(record.fields()["address"], purpose);
    }
    Ok(())
}

#[tokio::test]
async fn current_classification_cannot_bypass_a_tightened_memory_policy() -> TestResult {
    let backend = Arc::new(InMemoryBackend::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    let public = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Public,
        MemoryPolicy::default(),
    )?;
    public.write(&owner, &purpose, write(input()), 100).await?;
    let restricted = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Sensitive,
        MemoryPolicy::default(),
    )?;
    assert!(
        restricted
            .read(&owner, &purpose, "same-id", 101)
            .await
            .is_err()
    );
    let allowed = adapter(
        backend,
        audit,
        "delivery",
        Classification::Sensitive,
        MemoryPolicy::new(30, 60, true, true)?,
    )?;
    let record = allowed
        .read(&owner, &purpose, "same-id", 101)
        .await?
        .ok_or("missing record")?;
    assert_eq!(record.sensitivity(), MemorySensitivity::Sensitive);
    Ok(())
}

#[tokio::test]
async fn current_purpose_rules_and_retention_are_enforced_on_existing_records() -> TestResult {
    use axvora_ai::memory::{ClassifiedMemory, MemoryService};
    use axvora_audit::privacy::{CollectionLimits, CollectionPolicy, FieldName, FieldRule};

    let backend = Arc::new(InMemoryBackend::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    let initial = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Public,
        MemoryPolicy::default(),
    )?;
    initial.write(&owner, &purpose, write(input()), 100).await?;
    let shorter = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Public,
        MemoryPolicy::new(10, 10, true, true)?,
    )?;
    assert!(
        shorter
            .read(&owner, &purpose, "same-id", 101)
            .await
            .is_err()
    );
    let revised = CollectionPolicy::new(
        TenantId::new("tenant-a")?,
        purpose.clone(),
        CollectionLimits::new(2, 1024)?,
        [(
            FieldName::new("address")?,
            FieldRule::new(Classification::Personal, [PurposeId::new("support")?])?,
        )],
    )?;
    let minimized = ClassifiedMemory::new(
        MemoryService::new(backend, MemoryPolicy::default()),
        revised,
        audit,
    );
    let record = minimized
        .read(&owner, &purpose, "same-id", 101)
        .await?
        .ok_or("record should still exist")?;
    assert!(
        record.fields().is_empty(),
        "new purpose rules remove the former field"
    );
    assert_eq!(record.expires_at_unix(), 130);
    Ok(())
}
