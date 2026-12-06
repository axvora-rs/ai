use std::sync::Arc;

use axvora_ai::memory::{
    MemoryPolicy, MemoryProvenance, MemoryScope, MemorySensitivity, MemoryService, MemoryWrite,
    sqlite::SqliteMemoryBackend,
};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};

fn scope(tenant: &str, user: &str) -> MemoryScope {
    MemoryScope::new(Some(tenant.to_owned()), user)
        .unwrap_or_else(|error| panic!("scope is valid: {error}"))
}

async fn service() -> (tempfile::TempDir, MemoryService) {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("create test dir: {error}"));
    let database = directory.path().join("ai-memory.sqlite");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(true);
    let pool: SqlitePool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap_or_else(|error| panic!("open test database: {error}"));
    let backend = Arc::new(SqliteMemoryBackend::new(pool));
    backend
        .install_schema()
        .await
        .unwrap_or_else(|error| panic!("install additive memory schema: {error}"));
    (
        directory,
        MemoryService::new(backend, MemoryPolicy::default()),
    )
}

async fn write(service: &MemoryService, owner: &MemoryScope, value: &str) {
    service
        .write(
            owner,
            MemoryWrite::new(
                "shared-id",
                serde_json::json!({"value": value}),
                MemoryProvenance::ExplicitUser,
                MemorySensitivity::Public,
            ),
            100,
        )
        .await
        .unwrap_or_else(|error| panic!("persist memory: {error}"));
}

#[tokio::test]
async fn sqlite_storage_scopes_read_write_export_and_delete_by_tenant_and_principal() {
    let (_directory, service) = service().await;
    let tenant_a_user = scope("tenant-a", "user-a");
    let tenant_a_other_user = scope("tenant-a", "user-b");
    let tenant_b_user = scope("tenant-b", "user-a");
    write(&service, &tenant_a_user, "tenant-a user-a").await;
    write(&service, &tenant_a_other_user, "tenant-a user-b").await;
    write(&service, &tenant_b_user, "tenant-b user-a").await;

    let owned = service
        .read(&tenant_a_user, "shared-id", 101)
        .await
        .unwrap_or_else(|error| panic!("read owned memory: {error}"))
        .unwrap_or_else(|| panic!("owner memory exists"));
    assert_eq!(owned.value()["value"], "tenant-a user-a");
    assert!(
        service
            .read(&tenant_a_user, "missing", 101)
            .await
            .is_ok_and(|value| value.is_none())
    );
    assert_eq!(
        service
            .export(&tenant_a_user, 101)
            .await
            .map(|records| records.len()),
        Ok(1)
    );

    assert!(
        !service
            .delete(&scope("tenant-a", "user-c"), "shared-id")
            .await
            .unwrap_or_else(|error| panic!("delete foreign memory: {error}"))
    );
    assert!(
        service
            .read(&tenant_a_other_user, "shared-id", 101)
            .await
            .unwrap_or_else(|error| panic!("other user memory remains: {error}"))
            .is_some()
    );
    assert!(
        service
            .delete(&tenant_a_user, "shared-id")
            .await
            .unwrap_or_else(|error| panic!("delete owned memory: {error}"))
    );
    assert!(
        service
            .read(&tenant_a_user, "shared-id", 101)
            .await
            .unwrap_or_else(|error| panic!("owned memory deleted: {error}"))
            .is_none()
    );
    assert!(
        service
            .read(&tenant_b_user, "shared-id", 101)
            .await
            .unwrap_or_else(|error| panic!("other tenant memory remains: {error}"))
            .is_some()
    );
}

#[tokio::test]
async fn sqlite_export_and_expiry_cleanup_are_owner_scoped() {
    let (_directory, service) = service().await;
    let owner = scope("tenant-a", "user-a");
    let other = scope("tenant-a", "user-b");
    write(&service, &owner, "owner").await;
    write(&service, &other, "other").await;

    assert_eq!(
        service
            .export(&owner, 100 + 31 * 24 * 60 * 60)
            .await
            .unwrap_or_else(|error| panic!("expired memory is excluded: {error}"))
            .len(),
        0
    );
    assert_eq!(
        service
            .purge_expired(&owner, 100 + 31 * 24 * 60 * 60)
            .await
            .unwrap_or_else(|error| panic!("purge owner expired memories: {error}")),
        1
    );
    assert!(
        service
            .read(&other, "shared-id", 101)
            .await
            .is_ok_and(|record| record.is_some())
    );
    assert_eq!(
        service
            .purge_expired_all(100 + 31 * 24 * 60 * 60)
            .await
            .unwrap_or_else(|error| panic!("retention job removes expired rows: {error}")),
        1
    );
    assert!(
        service
            .read(&other, "shared-id", 101)
            .await
            .is_ok_and(|record| record.is_none())
    );
}
