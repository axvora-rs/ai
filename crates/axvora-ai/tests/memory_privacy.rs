use std::sync::Arc;

use axvora_ai::memory::{
    InMemoryBackend, MemoryError, MemoryPolicy, MemoryProvenance, MemoryScope, MemorySensitivity,
    MemoryService, MemoryWrite,
};

fn scope(tenant: &str, user: &str) -> MemoryScope {
    MemoryScope::new(Some(tenant.to_owned()), user)
        .unwrap_or_else(|error| panic!("scope is valid: {error}"))
}

#[test]
fn ai_memory_protocol_version_is_public_and_current() {
    assert_eq!(axvora_ai::memory::AI_MEMORY_PROTOCOL_VERSION, 1);
}

#[tokio::test]
async fn sensitive_inputs_are_denied_by_default_and_secrets_are_always_denied() {
    let service = MemoryService::new(
        Arc::new(InMemoryBackend::default()),
        MemoryPolicy::default(),
    );
    let scope = scope("tenant-a", "user-a");

    for sensitivity in [
        MemorySensitivity::Personal,
        MemorySensitivity::Sensitive,
        MemorySensitivity::Secret,
    ] {
        let result = service
            .write(
                &scope,
                MemoryWrite::new(
                    "memory-1",
                    serde_json::json!({"value": "do not persist"}),
                    MemoryProvenance::ExplicitUser,
                    sensitivity,
                ),
                100,
            )
            .await;
        assert!(
            matches!(result, Err(MemoryError::DataNotAllowed)),
            "personal memory must be rejected: {result:?}"
        );
    }
}

#[tokio::test]
async fn inferred_memory_keeps_uncertain_provenance_and_expiry() {
    let service = MemoryService::new(
        Arc::new(InMemoryBackend::default()),
        MemoryPolicy::new(30, 60, false, false)
            .unwrap_or_else(|error| panic!("valid retention: {error}")),
    );
    let owner = scope("tenant-a", "user-a");
    let provenance = MemoryProvenance::Inferred {
        source_memory_ids: vec!["source-1".to_owned()],
        confidence: None,
    };

    service
        .write(
            &owner,
            MemoryWrite::new(
                "inference-1",
                serde_json::json!({"preference": "tea"}),
                provenance.clone(),
                MemorySensitivity::Public,
            ),
            100,
        )
        .await
        .unwrap_or_else(|error| panic!("memory writes: {error}"));

    let record = service
        .read(&owner, "inference-1", 129)
        .await
        .unwrap_or_else(|error| panic!("memory reads: {error}"))
        .unwrap_or_else(|| panic!("record exists before expiry"));
    assert_eq!(record.provenance(), &provenance);
    assert!(record.provenance().is_uncertain());
    assert_eq!(record.expires_at_unix(), 130);
    assert!(
        service
            .read(&owner, "inference-1", 130)
            .await
            .is_ok_and(|value| value.is_none())
    );
    assert!(!format!("{record:?}").contains("tea"));
}

#[tokio::test]
async fn retention_overrides_are_bounded_and_memory_cannot_set_policy() {
    let service = MemoryService::new(
        Arc::new(InMemoryBackend::default()),
        MemoryPolicy::new(30, 60, true, true)
            .unwrap_or_else(|error| panic!("valid retention: {error}")),
    );
    let owner = scope("tenant-a", "user-a");
    let result = service
        .write(
            &owner,
            MemoryWrite::new(
                "memory-1",
                serde_json::json!({"permission": "admin", "provider": "cloud"}),
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Sensitive,
            )
            .with_retention_seconds(61),
            100,
        )
        .await;
    assert!(
        matches!(result, Err(MemoryError::InvalidPolicy)),
        "retention above the policy maximum must be rejected: {result:?}"
    );
    assert!(
        service
            .export(&owner, 100)
            .await
            .is_ok_and(|records| records.is_empty())
    );
}

#[tokio::test]
async fn tightening_policy_hides_existing_personal_records_from_reads_and_exports() {
    let backend = Arc::new(InMemoryBackend::default());
    let permissive = MemoryService::new(
        backend.clone(),
        MemoryPolicy::new(30, 60, true, false)
            .unwrap_or_else(|error| panic!("valid retention: {error}")),
    );
    let owner = scope("tenant-a", "user-a");
    permissive
        .write(
            &owner,
            MemoryWrite::new(
                "personal-1",
                serde_json::json!({"preference": "private"}),
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Personal,
            ),
            100,
        )
        .await
        .unwrap_or_else(|error| {
            panic!("permissive policy accepts explicit personal memory: {error}")
        });

    let restricted = MemoryService::new(backend, MemoryPolicy::default());
    assert!(
        restricted
            .read(&owner, "personal-1", 101)
            .await
            .is_ok_and(|value| value.is_none())
    );
    assert!(
        restricted
            .export(&owner, 101)
            .await
            .is_ok_and(|records| records.is_empty())
    );
    assert!(
        restricted
            .delete(&owner, "personal-1")
            .await
            .is_ok_and(|deleted| deleted)
    );
}
