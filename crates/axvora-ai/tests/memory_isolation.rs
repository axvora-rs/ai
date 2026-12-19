use std::str::FromStr;
use std::sync::Arc;

use axvora_ai::memory::{
    MemoryError, MemoryPolicy, MemoryProvenance, MemoryScope, MemorySensitivity, MemoryService,
    MemoryWrite, sqlite::SqliteMemoryBackend,
};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};

fn scope(tenant: &str, user: &str) -> MemoryScope {
    MemoryScope::new(Some(tenant.to_owned()), user)
        .unwrap_or_else(|error| panic!("scope is valid: {error}"))
}

fn tenantless_scope(user: &str) -> MemoryScope {
    MemoryScope::new(None, user).unwrap_or_else(|error| panic!("scope is valid: {error}"))
}

async fn backend_for(
    options: sqlx::sqlite::SqliteConnectOptions,
) -> (SqlitePool, SqliteMemoryBackend) {
    let pool: SqlitePool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap_or_else(|error| panic!("open test database: {error}"));
    let backend = SqliteMemoryBackend::new(pool.clone());
    backend
        .migrate()
        .await
        .unwrap_or_else(|error| panic!("migrate memory schema: {error}"));
    (pool, backend)
}

async fn service() -> (tempfile::TempDir, MemoryService, SqlitePool) {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("create test dir: {error}"));
    let database = directory.path().join("ai-memory.sqlite");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(true);
    let (pool, backend) = backend_for(options).await;
    (
        directory,
        MemoryService::new(Arc::new(backend), MemoryPolicy::default()),
        pool,
    )
}

async fn volatile_service() -> MemoryService {
    let options = sqlx::sqlite::SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap_or_else(|error| panic!("valid in-memory url: {error}"));
    let (_, backend) = backend_for(options).await;
    MemoryService::new(Arc::new(backend), MemoryPolicy::default())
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
    let (_directory, service, _pool) = service().await;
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
            .unwrap_or_else(|error| panic!("export owned memory: {error}"))
            .len(),
        1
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
async fn sqlite_null_tenant_owner_is_distinct_from_named_tenants() {
    let (_directory, service, _pool) = service().await;
    let tenantless = tenantless_scope("user-a");
    let named = scope("tenant-a", "user-a");
    write(&service, &tenantless, "single tenant").await;
    write(&service, &named, "named tenant").await;

    let tenantless_record = service
        .read(&tenantless, "shared-id", 101)
        .await
        .unwrap_or_else(|error| panic!("read tenantless memory: {error}"))
        .unwrap_or_else(|| panic!("tenantless memory is stored separately"));
    assert_eq!(tenantless_record.value()["value"], "single tenant");
    assert_eq!(tenantless_record.scope().tenant_id(), None);
    assert_eq!(
        service
            .export(&named, 101)
            .await
            .unwrap_or_else(|error| panic!("export named tenant memory: {error}"))
            .len(),
        1
    );

    assert!(
        service
            .delete(&tenantless, "shared-id")
            .await
            .unwrap_or_else(|error| panic!("delete tenantless memory: {error}"))
    );
    assert!(
        service
            .read(&named, "shared-id", 101)
            .await
            .unwrap_or_else(|error| panic!("named tenant row survives: {error}"))
            .is_some()
    );
}

#[tokio::test]
async fn sqlite_foreign_scope_cannot_read_delete_or_purge_another_tenant() {
    let (_directory, service, _pool) = service().await;
    let owner = scope("tenant-a", "user-a");
    let foreign_tenant = scope("tenant-b", "user-a");
    let foreign_user = scope("tenant-a", "user-b");
    let tenantless = tenantless_scope("user-a");
    write(&service, &owner, "owned").await;

    for intruder in [&foreign_tenant, &foreign_user, &tenantless] {
        assert!(
            service
                .read(intruder, "shared-id", 101)
                .await
                .is_ok_and(|record| record.is_none())
        );
        assert!(
            !service
                .delete(intruder, "shared-id")
                .await
                .unwrap_or_else(|error| panic!("delete from foreign scope: {error}"))
        );
        assert_eq!(
            service
                .purge_expired(intruder, i64::MAX / 2)
                .await
                .unwrap_or_else(|error| panic!("purge foreign scope: {error}")),
            0
        );
        assert!(
            service
                .export(intruder, 101)
                .await
                .is_ok_and(|records| records.is_empty())
        );
    }
    assert!(
        service
            .read(&owner, "shared-id", 101)
            .await
            .is_ok_and(|record| record.is_some())
    );
}

#[tokio::test]
async fn sqlite_export_is_bounded_and_reports_the_limit() {
    let service = volatile_service().await;
    let owner = scope("tenant-a", "user-a");
    for index in 0..=axvora_ai::memory::MAX_EXPORT_RECORDS {
        service
            .write(
                &owner,
                MemoryWrite::new(
                    format!("memory-{index}"),
                    serde_json::json!({"index": index}),
                    MemoryProvenance::ExplicitUser,
                    MemorySensitivity::Public,
                ),
                100,
            )
            .await
            .unwrap_or_else(|error| panic!("persist bounded export fixture: {error}"));
    }

    assert!(
        matches!(
            service.export(&owner, 101).await,
            Err(MemoryError::ExportTooLarge)
        ),
        "export above the bound must fail instead of truncating silently"
    );
}

#[tokio::test]
async fn sqlite_corrupt_or_out_of_scope_rows_are_reported_as_corrupt_data() {
    let (_directory, service, pool) = service().await;
    let owner = scope("tenant-a", "user-a");
    let foreign = scope("tenant-b", "user-a");
    write(&service, &owner, "owned").await;
    write(&service, &foreign, "foreign").await;

    sqlx::query(
        "UPDATE axvora_ai_memory SET record_json = 'not-json' WHERE tenant_id = 'tenant-a'",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|error| panic!("corrupt the stored row: {error}"));
    assert!(
        matches!(
            service.read(&owner, "shared-id", 101).await,
            Err(MemoryError::CorruptData)
        ),
        "undecodable rows must not be reported as provider outages"
    );

    let foreign_json: String =
        sqlx::query_scalar("SELECT record_json FROM axvora_ai_memory WHERE tenant_id = 'tenant-b'")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|error| panic!("read foreign row: {error}"));
    sqlx::query("UPDATE axvora_ai_memory SET record_json = ? WHERE tenant_id = 'tenant-a'")
        .bind(foreign_json)
        .execute(&pool)
        .await
        .unwrap_or_else(|error| panic!("swap the stored scope: {error}"));
    assert!(
        matches!(
            service.read(&owner, "shared-id", 101).await,
            Err(MemoryError::CorruptData)
        ),
        "rows whose embedded scope drifted must be rejected"
    );
}

#[tokio::test]
async fn sqlite_export_and_expiry_cleanup_are_owner_scoped() {
    let (_directory, service, _pool) = service().await;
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
