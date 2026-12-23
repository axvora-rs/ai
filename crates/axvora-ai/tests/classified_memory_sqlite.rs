#![cfg(all(feature = "memory-privacy", feature = "memory-sqlite"))]

use std::{error::Error, sync::Arc};

use axvora_ai::memory::{
    ClassifiedMemory, MemoryPolicy, MemoryProvenance, MemoryScope, MemorySensitivity,
    MemoryService, MemoryWrite, sqlite::SqliteMemoryBackend,
};
use axvora_audit::{
    MemoryTenantAuditStore, TenantAuditStore,
    privacy::{
        Classification, CollectionLimits, CollectionPolicy, FieldName, FieldRule, PurposeId,
    },
};
use axvora_tenancy::TenantId;
use serde_json::json;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

type TestResult = Result<(), Box<dyn Error>>;

fn adapter(
    pool: SqlitePool,
    audit: Arc<MemoryTenantAuditStore>,
) -> Result<ClassifiedMemory, Box<dyn Error>> {
    let purpose = PurposeId::new("delivery")?;
    let policy = CollectionPolicy::new(
        TenantId::new("tenant-a")?,
        purpose.clone(),
        CollectionLimits::new(2, 1024)?,
        [
            (
                FieldName::new("address")?,
                FieldRule::new(Classification::Personal, [purpose.clone()])?,
            ),
            (
                FieldName::new("tracking")?,
                FieldRule::new(Classification::Sensitive, [PurposeId::new("ads")?])?,
            ),
        ],
    )?;
    Ok(ClassifiedMemory::new(
        MemoryService::new(
            Arc::new(SqliteMemoryBackend::new(pool)),
            MemoryPolicy::new(30, 60, true, true)?,
        ),
        policy,
        audit,
    ))
}

async fn pool(options: SqliteConnectOptions) -> Result<SqlitePool, Box<dyn Error>> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    SqliteMemoryBackend::new(pool.clone()).migrate().await?;
    Ok(pool)
}

#[tokio::test]
async fn minimized_classified_memory_survives_database_reopen() -> TestResult {
    let dir = tempfile::tempdir()?;
    let options = SqliteConnectOptions::new()
        .filename(dir.path().join("memory.sqlite"))
        .create_if_missing(true);
    let original = pool(options.clone()).await?;
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let memory = adapter(original.clone(), audit.clone())?;
    let owner = MemoryScope::new(Some("tenant-a".into()), "user-a")?;
    let purpose = PurposeId::new("delivery")?;
    memory
        .write(
            &owner,
            &purpose,
            MemoryWrite::new(
                "id",
                json!({"address":"private-address","tracking":"discard-secret"}),
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Public,
            )
            .with_retention_seconds(30),
            100,
        )
        .await?;
    drop(memory);
    original.close().await;
    let reopened = pool(options).await?;
    let memory = adapter(reopened.clone(), audit.clone())?;
    let record = memory
        .read(&owner, &purpose, "id", 101)
        .await?
        .ok_or("durable record missing")?;
    assert_eq!(record.fields().len(), 1);
    assert_eq!(record.fields()["address"], "private-address");
    assert_eq!(record.sensitivity(), MemorySensitivity::Personal);
    assert_eq!(record.expires_at_unix(), 130);
    assert!(
        memory
            .read(
                &MemoryScope::new(Some("tenant-a".into()), "user-b")?,
                &purpose,
                "id",
                101
            )
            .await?
            .is_none()
    );
    assert!(memory.read(&owner, &purpose, "id", 130).await?.is_none());
    assert_eq!(
        audit
            .events_page_for_tenant(&TenantId::new("tenant-a")?, None, 10)
            .await?
            .len(),
        1
    );
    reopened.close().await;
    Ok(())
}

#[tokio::test]
async fn persistence_failure_can_leave_only_an_evaluation_receipt() -> TestResult {
    let database = pool(SqliteConnectOptions::new().in_memory(true)).await?;
    let audit = Arc::new(MemoryTenantAuditStore::new());
    let memory = adapter(database.clone(), audit.clone())?;
    database.close().await;
    let owner = MemoryScope::new(Some("tenant-a".into()), "user-a")?;
    let error = memory
        .write(
            &owner,
            &PurposeId::new("delivery")?,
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
        .ok_or("closed provider must fail")?;
    assert!(error.source().is_some());
    assert!(!format!("{error} {error:?}").contains("private-address"));
    assert_eq!(
        audit
            .events_page_for_tenant(&TenantId::new("tenant-a")?, None, 10)
            .await?
            .len(),
        1
    );
    Ok(())
}
