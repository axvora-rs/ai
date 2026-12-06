//! PostgreSQL persistence adapter for AI memory.

use sqlx::{PgPool, Row};

use super::{MemoryBackend, MemoryError, MemoryRecord, MemoryScope};

/// PostgreSQL-backed memory adapter. The caller supplies and owns the pool lifecycle.
pub struct PostgresMemoryBackend {
    pool: PgPool,
}

impl PostgresMemoryBackend {
    /// Creates an adapter around an application-owned pool.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Creates the additive memory table and owner/expiry index when absent.
    pub async fn install_schema(&self) -> Result<(), MemoryError> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS axvora_ai_memory (\
                tenant_id TEXT NOT NULL,\
                principal_id TEXT NOT NULL,\
                memory_id TEXT NOT NULL,\
                record_json JSONB NOT NULL,\
                expires_at BIGINT NOT NULL,\
                PRIMARY KEY (tenant_id, principal_id, memory_id)\
            )",
        )
        .execute(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS axvora_ai_memory_expiry \
             ON axvora_ai_memory (tenant_id, principal_id, expires_at)",
        )
        .execute(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl MemoryBackend for PostgresMemoryBackend {
    async fn put(&self, record: MemoryRecord) -> Result<(), MemoryError> {
        let json = serde_json::to_value(&record).map_err(|_| MemoryError::ProviderUnavailable)?;
        sqlx::query(
            "INSERT INTO axvora_ai_memory \
             (tenant_id, principal_id, memory_id, record_json, expires_at) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (tenant_id, principal_id, memory_id) DO UPDATE SET \
             record_json = EXCLUDED.record_json, expires_at = EXCLUDED.expires_at",
        )
        .bind(record.scope.tenant_id().unwrap_or_default())
        .bind(record.scope.principal_id())
        .bind(record.id())
        .bind(json)
        .bind(record.expires_at_unix())
        .execute(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(())
    }

    async fn get(
        &self,
        scope: &MemoryScope,
        id: &str,
        now_unix: i64,
    ) -> Result<Option<MemoryRecord>, MemoryError> {
        let row = sqlx::query(
            "SELECT record_json FROM axvora_ai_memory \
             WHERE tenant_id = $1 AND principal_id = $2 AND memory_id = $3 AND expires_at > $4",
        )
        .bind(scope.tenant_id().unwrap_or_default())
        .bind(scope.principal_id())
        .bind(id)
        .bind(now_unix)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        row.map(|row| {
            let json: serde_json::Value = row
                .try_get("record_json")
                .map_err(|_| MemoryError::ProviderUnavailable)?;
            let record = super::decode_stored_record(&json.to_string())?;
            super::validate_loaded_record(record, scope, now_unix)
        })
        .transpose()
        .map(Option::flatten)
    }

    async fn export(
        &self,
        scope: &MemoryScope,
        now_unix: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        let rows = sqlx::query(
            "SELECT record_json FROM axvora_ai_memory \
             WHERE tenant_id = $1 AND principal_id = $2 AND expires_at > $3 ORDER BY memory_id",
        )
        .bind(scope.tenant_id().unwrap_or_default())
        .bind(scope.principal_id())
        .bind(now_unix)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        rows.into_iter()
            .map(|row| {
                let json: serde_json::Value = row
                    .try_get("record_json")
                    .map_err(|_| MemoryError::ProviderUnavailable)?;
                let record = super::decode_stored_record(&json.to_string())?;
                super::validate_loaded_record(record, scope, now_unix)?
                    .ok_or(MemoryError::ProviderUnavailable)
            })
            .collect()
    }

    async fn delete(&self, scope: &MemoryScope, id: &str) -> Result<bool, MemoryError> {
        let result = sqlx::query(
            "DELETE FROM axvora_ai_memory WHERE tenant_id = $1 AND principal_id = $2 AND memory_id = $3",
        )
        .bind(scope.tenant_id().unwrap_or_default())
        .bind(scope.principal_id())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(result.rows_affected() != 0)
    }

    async fn purge_expired(&self, scope: &MemoryScope, now_unix: i64) -> Result<u64, MemoryError> {
        let result = sqlx::query(
            "DELETE FROM axvora_ai_memory WHERE tenant_id = $1 AND principal_id = $2 AND expires_at <= $3",
        )
        .bind(scope.tenant_id().unwrap_or_default())
        .bind(scope.principal_id())
        .bind(now_unix)
        .execute(&self.pool)
        .await
        .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(result.rows_affected())
    }

    async fn purge_expired_all(&self, now_unix: i64) -> Result<u64, MemoryError> {
        let result = sqlx::query("DELETE FROM axvora_ai_memory WHERE expires_at <= $1")
            .bind(now_unix)
            .execute(&self.pool)
            .await
            .map_err(|_| MemoryError::ProviderUnavailable)?;
        Ok(result.rows_affected())
    }
}
