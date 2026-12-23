#![cfg(feature = "memory-privacy")]

mod classified_memory_support;

use std::sync::Arc;

use axvora_ai::memory::{
    InMemoryBackend, MemoryBackend, MemoryPolicy, MemoryProvenance, MemoryScope, MemorySensitivity,
    MemoryService, MemoryWrite,
};
use axvora_audit::{
    MemoryTenantAuditStore, TenantAuditStore,
    privacy::{Classification, PurposeId},
};
use axvora_tenancy::TenantId;
use classified_memory_support::*;
use serde_json::json;

#[tokio::test]
async fn invalid_input_fails_before_audit_and_persistence() -> TestResult {
    let backend = Arc::new(InMemoryBackend::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let memory = adapter(
        backend.clone(),
        audit.clone(),
        "delivery",
        Classification::Public,
        MemoryPolicy::default(),
    )?;
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    for bad in [
        write(json!(["not-an-object"])),
        write(json!({"unclassified":"secret"})),
        write(json!({"address":{"nested":"secret"}})),
        write(json!({"tracking":["nested even if removed"]})),
        write(json!({"address":"x".repeat(65536)})),
        write(input()).with_retention_seconds(0),
        MemoryWrite::new(
            "x".repeat(128),
            input(),
            MemoryProvenance::ExplicitUser,
            MemorySensitivity::Public,
        ),
        MemoryWrite::new(
            "id",
            input(),
            MemoryProvenance::ExplicitUser,
            MemorySensitivity::Secret,
        ),
        MemoryWrite::new(
            "id",
            input(),
            MemoryProvenance::Application {
                source: "invalid source".into(),
            },
            MemorySensitivity::Public,
        ),
    ] {
        assert!(memory.write(&owner, &purpose, bad, 100).await.is_err());
    }
    for scope in [
        scope("tenant-b", "user-a")?,
        MemoryScope::new(None, "user-a")?,
    ] {
        assert!(
            memory
                .write(&scope, &purpose, write(input()), 100)
                .await
                .is_err()
        );
    }
    assert!(
        memory
            .write(&owner, &PurposeId::new("support")?, write(input()), 100)
            .await
            .is_err()
    );
    assert!(
        memory
            .write(&owner, &purpose, write(input()), -1)
            .await
            .is_err()
    );
    assert!(backend.export(&owner, 101).await?.is_empty());
    assert!(
        audit
            .events_page_for_tenant(&TenantId::new("tenant-a")?, None, 10)
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn declared_or_derived_sensitive_data_is_denied_before_audit() -> TestResult {
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    for class in [
        Classification::Public,
        Classification::Internal,
        Classification::Personal,
        Classification::Sensitive,
    ] {
        let backend = Arc::new(InMemoryBackend::default());
        let audit = Arc::new(MemoryTenantAuditStore::new());
        let memory = adapter(
            backend.clone(),
            audit.clone(),
            "delivery",
            class,
            MemoryPolicy::default(),
        )?;
        let declared = if class == Classification::Public {
            MemorySensitivity::Sensitive
        } else {
            MemorySensitivity::Public
        };
        assert!(
            memory
                .write(
                    &owner,
                    &purpose,
                    MemoryWrite::new("id", input(), MemoryProvenance::ExplicitUser, declared),
                    100
                )
                .await
                .is_err()
        );
        assert!(backend.export(&owner, 101).await?.is_empty());
        assert!(
            audit
                .events_page_for_tenant(&TenantId::new("tenant-a")?, None, 10)
                .await?
                .is_empty()
        );
    }
    Ok(())
}

#[tokio::test]
async fn unclassified_or_corrupt_persisted_envelopes_fail_closed() -> TestResult {
    let backend = Arc::new(InMemoryBackend::default());
    let raw = MemoryService::new(backend.clone(), MemoryPolicy::default());
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let memory = adapter(
        backend,
        audit,
        "delivery",
        Classification::Public,
        MemoryPolicy::default(),
    )?;
    let owner = scope("tenant-a", "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    for envelope in [
        input(),
        json!({"privacy_version":2,"purpose":"delivery","fields":{"address":"x"}}),
        json!({"privacy_version":1,"purpose":"support","fields":{"address":"x"}}),
        json!({"privacy_version":1,"purpose":"delivery","fields":{},"unexpected":"secret"}),
        json!({"privacy_version":1,"purpose":"delivery","fields":{"unclassified":"x"}}),
    ] {
        raw.write(
            &owner,
            MemoryWrite::new(
                "privacy-v1:8:delivery:same-id",
                envelope,
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Public,
            ),
            100,
        )
        .await?;
        assert!(memory.read(&owner, &purpose, "same-id", 101).await.is_err());
    }
    Ok(())
}
