//! PostgreSQL persistence adapter for AI memory.
//!
//! Tenant identifiers are nullable: a `NULL` tenant is a valid, distinct owner
//! class for single-tenant deployments, never an empty string.

use sqlx::PgPool;

sql_memory_backend! {
    backend = PostgresMemoryBackend,
    dialect = super::store::Dialect::Postgres,
    pool = PgPool,
}
