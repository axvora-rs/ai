//! SQLite persistence adapter for AI memory.
//!
//! Tenant identifiers are nullable: a `NULL` tenant is a valid, distinct owner
//! class for single-tenant deployments, never an empty string.

use sqlx::SqlitePool;

sql_memory_backend! {
    backend = SqliteMemoryBackend,
    dialect = super::store::Dialect::Sqlite,
    pool = SqlitePool,
}
