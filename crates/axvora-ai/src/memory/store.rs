//! Shared SQL adapter plumbing for the bundled memory providers.
//!
//! Both adapters share one schema, one row shape, and one set of statements.
//! Only placeholder syntax, the null-safe equality operator, and the integer
//! width differ, so the provider modules are generated from a single macro.

use super::MemoryError;

/// SQL syntax differences between the supported relational providers.
#[derive(Clone, Copy)]
pub(super) enum Dialect {
    #[cfg_attr(not(feature = "memory-sqlite"), allow(dead_code))]
    Sqlite,
    #[cfg_attr(not(feature = "memory-postgres"), allow(dead_code))]
    Postgres,
}

impl Dialect {
    pub(super) fn placeholder(self, index: usize) -> String {
        match self {
            Self::Postgres => format!("${index}"),
            Self::Sqlite => "?".to_owned(),
        }
    }

    pub(super) fn placeholders(self, count: usize) -> String {
        (1..=count)
            .map(|index| self.placeholder(index))
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn null_safe_eq(self) -> &'static str {
        match self {
            Self::Postgres => "IS NOT DISTINCT FROM",
            Self::Sqlite => "IS",
        }
    }

    pub(super) fn integer_type(self) -> &'static str {
        match self {
            Self::Postgres => "BIGINT",
            Self::Sqlite => "INTEGER",
        }
    }
}

pub(super) fn store_failure<T>(
    operation: &'static str,
    result: Result<T, sqlx::Error>,
) -> Result<T, MemoryError> {
    result.map_err(|source| MemoryError::Provider { operation, source })
}

/// Generates one provider adapter sharing the portable memory schema.
macro_rules! sql_memory_backend {
    (backend = $backend:ident, dialect = $dialect:expr, pool = $pool:ident $(,)?) => {
        use super::store::{Dialect, store_failure};
        use super::types::{decode_stored_record, valid_id};
        use super::{
            MAX_EXPORT_RECORDS, MemoryBackend, MemoryError, MemoryRecord, MemoryScope,
            SCHEMA_VERSION,
        };
        use async_trait::async_trait;
        use sqlx::{AssertSqlSafe, Row};

        const DIALECT: Dialect = $dialect;

        /// Provider adapter over an application-owned connection pool.
        pub struct $backend {
            pool: $pool,
        }

        impl $backend {
            /// Creates an adapter around an application-owned pool.
            pub fn new(pool: $pool) -> Self {
                Self { pool }
            }

            /// Creates or validates the portable memory schema.
            ///
            /// The schema is versioned and additive: existing tables and rows are
            /// never dropped or rewritten. A newer or unknown version is refused.
            pub async fn migrate(&self) -> Result<(), MemoryError> {
                let mut transaction =
                    store_failure("begin memory migration", self.pool.begin().await)?;
                let schema_table_exists: bool = match DIALECT {
                    Dialect::Postgres => store_failure(
                        "inspect memory schema",
                        sqlx::query_scalar(
                            "SELECT to_regclass('axvora_ai_memory_schema') IS NOT NULL",
                        )
                        .fetch_one(&mut *transaction)
                        .await,
                    )?,
                    Dialect::Sqlite => store_failure(
                        "inspect memory schema",
                        sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM sqlite_master \
                             WHERE type = 'table' AND name = 'axvora_ai_memory_schema')",
                        )
                        .fetch_one(&mut *transaction)
                        .await,
                    )?,
                };
                let memory_table_exists: bool = match DIALECT {
                    Dialect::Postgres => store_failure(
                        "inspect memory table",
                        sqlx::query_scalar("SELECT to_regclass('axvora_ai_memory') IS NOT NULL")
                            .fetch_one(&mut *transaction)
                            .await,
                    )?,
                    Dialect::Sqlite => store_failure(
                        "inspect memory table",
                        sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM sqlite_master \
                             WHERE type = 'table' AND name = 'axvora_ai_memory')",
                        )
                        .fetch_one(&mut *transaction)
                        .await,
                    )?,
                };
                if memory_table_exists && !schema_table_exists {
                    return Err(MemoryError::SchemaMismatch);
                }
                store_failure(
                    "create memory schema table",
                    sqlx::query(
                        "CREATE TABLE IF NOT EXISTS axvora_ai_memory_schema (\
                            version INTEGER PRIMARY KEY CHECK (version = 1)\
                        )",
                    )
                    .execute(&mut *transaction)
                    .await,
                )?;
                store_failure(
                    "record memory schema version",
                    sqlx::query(
                        "INSERT INTO axvora_ai_memory_schema (version) VALUES (1) \
                         ON CONFLICT DO NOTHING",
                    )
                    .execute(&mut *transaction)
                    .await,
                )?;
                let version: i64 = store_failure(
                    "read memory schema version",
                    sqlx::query_scalar(
                        "SELECT CAST(MAX(version) AS BIGINT) FROM axvora_ai_memory_schema",
                    )
                    .fetch_one(&mut *transaction)
                    .await,
                )?;
                if version != SCHEMA_VERSION {
                    return Err(MemoryError::SchemaMismatch);
                }
                let table = format!(
                    "CREATE TABLE IF NOT EXISTS axvora_ai_memory (\
                        tenant_id TEXT,\
                        principal_id TEXT NOT NULL,\
                        memory_id TEXT NOT NULL,\
                        record_json TEXT NOT NULL,\
                        expires_at {} NOT NULL\
                    )",
                    DIALECT.integer_type()
                );
                store_failure(
                    "create memory table",
                    sqlx::query(AssertSqlSafe(table))
                        .execute(&mut *transaction)
                        .await,
                )?;
                for statement in [
                    "CREATE UNIQUE INDEX IF NOT EXISTS axvora_ai_memory_tenant_owner \
                     ON axvora_ai_memory (tenant_id, principal_id, memory_id) \
                     WHERE tenant_id IS NOT NULL",
                    "CREATE UNIQUE INDEX IF NOT EXISTS axvora_ai_memory_principal_owner \
                     ON axvora_ai_memory (principal_id, memory_id) \
                     WHERE tenant_id IS NULL",
                    "CREATE INDEX IF NOT EXISTS axvora_ai_memory_owner_expiry \
                     ON axvora_ai_memory (tenant_id, principal_id, expires_at)",
                    "CREATE INDEX IF NOT EXISTS axvora_ai_memory_expiry \
                     ON axvora_ai_memory (expires_at)",
                ] {
                    store_failure(
                        "create memory index",
                        sqlx::query(statement).execute(&mut *transaction).await,
                    )?;
                }
                store_failure("commit memory migration", transaction.commit().await)
            }
        }

        #[async_trait]
        impl MemoryBackend for $backend {
            async fn put(&self, record: MemoryRecord) -> Result<(), MemoryError> {
                let json =
                    serde_json::to_string(&record).map_err(|_| MemoryError::ValueTooLarge)?;
                let tenant = record.scope.tenant_id();
                let insert = format!(
                    "INSERT INTO axvora_ai_memory \
                     (tenant_id, principal_id, memory_id, record_json, expires_at) \
                     VALUES ({}) ON CONFLICT DO NOTHING",
                    DIALECT.placeholders(5)
                );
                let update = format!(
                    "UPDATE axvora_ai_memory SET record_json = {}, expires_at = {} \
                     WHERE tenant_id {} {} AND principal_id = {} AND memory_id = {}",
                    DIALECT.placeholder(1),
                    DIALECT.placeholder(2),
                    DIALECT.null_safe_eq(),
                    DIALECT.placeholder(3),
                    DIALECT.placeholder(4),
                    DIALECT.placeholder(5)
                );
                let mut transaction = store_failure("begin memory write", self.pool.begin().await)?;
                store_failure(
                    "insert memory record",
                    sqlx::query(AssertSqlSafe(insert))
                        .bind(tenant)
                        .bind(record.scope.principal_id())
                        .bind(record.id())
                        .bind(json.as_str())
                        .bind(record.expires_at_unix())
                        .execute(&mut *transaction)
                        .await,
                )?;
                store_failure(
                    "update memory record",
                    sqlx::query(AssertSqlSafe(update))
                        .bind(json.as_str())
                        .bind(record.expires_at_unix())
                        .bind(tenant)
                        .bind(record.scope.principal_id())
                        .bind(record.id())
                        .execute(&mut *transaction)
                        .await,
                )?;
                store_failure("commit memory write", transaction.commit().await)
            }

            async fn get(
                &self,
                scope: &MemoryScope,
                id: &str,
                now_unix: i64,
            ) -> Result<Option<MemoryRecord>, MemoryError> {
                super::service::validate_now(now_unix)?;
                if !valid_id(id) {
                    return Err(MemoryError::InvalidScope);
                }
                let sql = format!(
                    "SELECT record_json FROM axvora_ai_memory \
                     WHERE tenant_id {} {} AND principal_id = {} AND memory_id = {} \
                     AND expires_at > {}",
                    DIALECT.null_safe_eq(),
                    DIALECT.placeholder(1),
                    DIALECT.placeholder(2),
                    DIALECT.placeholder(3),
                    DIALECT.placeholder(4)
                );
                let row = store_failure(
                    "read memory record",
                    sqlx::query(AssertSqlSafe(sql))
                        .bind(scope.tenant_id())
                        .bind(scope.principal_id())
                        .bind(id)
                        .bind(now_unix)
                        .fetch_optional(&self.pool)
                        .await,
                )?;
                let Some(row) = row else {
                    return Ok(None);
                };
                let json: String = row
                    .try_get("record_json")
                    .map_err(|_| MemoryError::CorruptData)?;
                decode_stored_record(&json)?.validated_for(scope, now_unix)
            }

            async fn export(
                &self,
                scope: &MemoryScope,
                now_unix: i64,
            ) -> Result<Vec<MemoryRecord>, MemoryError> {
                super::service::validate_now(now_unix)?;
                let sql = format!(
                    "SELECT record_json FROM axvora_ai_memory \
                     WHERE tenant_id {} {} AND principal_id = {} AND expires_at > {} \
                     ORDER BY memory_id LIMIT {}",
                    DIALECT.null_safe_eq(),
                    DIALECT.placeholder(1),
                    DIALECT.placeholder(2),
                    DIALECT.placeholder(3),
                    DIALECT.placeholder(4)
                );
                let limit = i64::try_from(MAX_EXPORT_RECORDS + 1).unwrap_or(i64::MAX);
                let rows = store_failure(
                    "export memory records",
                    sqlx::query(AssertSqlSafe(sql))
                        .bind(scope.tenant_id())
                        .bind(scope.principal_id())
                        .bind(now_unix)
                        .bind(limit)
                        .fetch_all(&self.pool)
                        .await,
                )?;
                if rows.len() > MAX_EXPORT_RECORDS {
                    return Err(MemoryError::ExportTooLarge);
                }
                rows.into_iter()
                    .map(|row| {
                        let json: String = row
                            .try_get("record_json")
                            .map_err(|_| MemoryError::CorruptData)?;
                        decode_stored_record(&json)?
                            .validated_for(scope, now_unix)?
                            .ok_or(MemoryError::CorruptData)
                    })
                    .collect()
            }

            async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
                if !valid_id(id) {
                    return Err(MemoryError::InvalidScope);
                }
                let sql = format!(
                    "DELETE FROM axvora_ai_memory \
                     WHERE tenant_id {} {} AND principal_id = {} AND memory_id = {}",
                    DIALECT.null_safe_eq(),
                    DIALECT.placeholder(1),
                    DIALECT.placeholder(2),
                    DIALECT.placeholder(3)
                );
                let result = store_failure(
                    "delete memory record",
                    sqlx::query(AssertSqlSafe(sql))
                        .bind(scope.tenant_id())
                        .bind(scope.principal_id())
                        .bind(id)
                        .execute(&self.pool)
                        .await,
                )?;
                Ok(result.rows_affected() != 0)
            }

            async fn purge_expired(
                &self,
                scope: &MemoryScope,
                now_unix: i64,
            ) -> Result<u64, MemoryError> {
                super::service::validate_now(now_unix)?;
                let sql = format!(
                    "DELETE FROM axvora_ai_memory \
                     WHERE tenant_id {} {} AND principal_id = {} AND expires_at <= {}",
                    DIALECT.null_safe_eq(),
                    DIALECT.placeholder(1),
                    DIALECT.placeholder(2),
                    DIALECT.placeholder(3)
                );
                let result = store_failure(
                    "purge expired memory records",
                    sqlx::query(AssertSqlSafe(sql))
                        .bind(scope.tenant_id())
                        .bind(scope.principal_id())
                        .bind(now_unix)
                        .execute(&self.pool)
                        .await,
                )?;
                Ok(result.rows_affected())
            }

            async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
                super::service::validate_now(now_unix)?;
                let sql = format!(
                    "DELETE FROM axvora_ai_memory WHERE expires_at <= {}",
                    DIALECT.placeholder(1)
                );
                let result = store_failure(
                    "purge expired memory records",
                    sqlx::query(AssertSqlSafe(sql))
                        .bind(now_unix)
                        .execute(&self.pool)
                        .await,
                )?;
                Ok(result.rows_affected())
            }
        }
    };
}
