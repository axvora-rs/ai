# Tenant-scoped AI memory

The optional `memory` feature provides a policy-enforcing `MemoryService` over a
replaceable `MemoryBackend`; `memory-sqlite` and `memory-postgres` add the
bundled adapters. The service takes a
`MemoryScope` created by trusted application code from the authenticated tenant
and principal; it is an authorization input, not a credential. Every read,
write, export, and user deletion is scoped to the exact tenant and principal.
Applications must authorize the identity before constructing the scope.

A missing tenant is modeled explicitly as `None`, never as an empty string or a
sentinel principal. Single-tenant deployments use `MemoryScope::new(None, ..)`;
tenant-less and tenant-scoped owners with the same principal id are distinct
owners, cannot read each other's records, and never share uniqueness. Empty,
oversized, or illegal identifiers are rejected when the scope is created.

`MemoryPolicy::default()` allows only public data, rejects personal, sensitive,
and secret classifications, limits records to 64 KiB, and expires records
after 30 days. Secret material is always rejected. Applications may explicitly
allow personal or sensitive records, then own the corresponding lawful basis,
consent, encryption, key management, backup, and access policy. Classification
is supplied by trusted application code; AXVORA does not infer that a prompt or
model output is safe. Values are omitted from `Debug` output and provider errors
do not include SQL or memory contents.

Each item carries provenance, creation time, and an expiry. Inferred memories
can retain source IDs and confidence; an absent confidence remains explicitly
uncertain. Memory fields are data only. They are never read as authorization,
tool permission, model routing, or provider-access policy. The application
chooses the backend and policy at composition time. An LLM cannot update them.

Reads and exports omit expired items. Call `purge_expired_all(now_unix)` from a
trusted scheduled retention job to physically remove expired records across
scopes; `purge_expired(scope, now_unix)` is the user-scoped alternative. User
exports include only unexpired records for that scope. User deletion is scoped;
global cleanup deletes only records whose configured expiry has passed. Apps
own the clock source and must run cleanup at the retention cadence they promise.

Exports are bounded by `MAX_EXPORT_RECORDS` (1,000). A larger owner-scoped
export returns `MemoryError::ExportTooLarge` instead of silently truncating, so
applications with large stores must paginate by domain id or reduce retention
rather than treat export as a bulk-dump API.

## Errors and retry behavior

`MemoryError` never implements `PartialEq`: provider failures keep their
`sqlx::Error` source so operators can classify and observe the real cause.
Match on variants with `matches!` in tests and call `is_retryable()` before
retrying a write or read.

| Variant | Meaning |
| --- | --- |
| `InvalidScope`, `InvalidPolicy`, `InvalidProvenance`, `DataNotAllowed`, `ValueTooLarge` | Caller-supplied input rejected before persistence. |
| `ExportTooLarge` | Owner export exceeded `MAX_EXPORT_RECORDS`. |
| `Provider { operation, source }` | Driver failure; `operation` is a bounded label, never SQL. Preserve and log the source, then decide on retry. |
| `CorruptData` | A stored row is undecodable or its embedded scope drifted from the requested owner. Never retry blindly; quarantine or delete the row. |
| `SchemaMismatch` | The persisted schema version is newer or unknown to this adapter. |
| `ProviderUnavailable` | In-memory lock poisoning only. |

## Provider decision and verification

| Provider | Status | Scope and evidence |
| --- | --- | --- |
| In-memory | Implemented | Volatile development/test adapter; integration privacy and export-bound tests. |
| SQLite | Implemented | Application-owned SQLx pool, versioned `migrate`, and real temporary-file integration tests covering tenant/principal/null-tenant isolation, bounded export, corrupt rows, deletion, and expiry. |
| PostgreSQL | Implemented, compile verified | Application-owned SQLx pool and the same versioned schema via a shared adapter; feature compilation passes. No live PostgreSQL server was available in this verification. |
| Redis/Valkey | Deferred | The repository has no AI-memory Redis contract. It remains an optional future adapter; it must use ACL-restricted credentials, tenant/principal key prefixes, TTL, bounded payloads, and real-server conformance tests before support is claimed. |

SQLite and PostgreSQL are generated from one shared adapter definition, so
statements, row shape, and validation cannot drift between them. They differ
only in placeholder syntax, null-safe equality (`IS NOT DISTINCT FROM` on
PostgreSQL, `IS` on SQLite), and the `expires_at` integer type.

Persistence rules:

- `migrate()` creates the versioned `axvora_ai_memory_schema` table, records
  version 1 idempotently, and refuses an unknown or newer version with
  `SchemaMismatch`. It never drops or rewrites existing rows and runs in one
  transaction. Adapters never create or start pools, and never issue runtime
  DDL outside `migrate()`.
- Owner identity is stored in `tenant_id` (nullable) plus `principal_id` and
  `memory_id`. Uniqueness uses partial indexes: one unique index for
  tenant-scoped rows and a principal-only unique index for `tenant_id IS NULL`.
- Records are stored as validated JSON `TEXT`, decoded into typed structs with
  `deny_unknown_fields`, and re-validated against the requested scope on read.
  Scope drift or undecodable rows surface as `CorruptData`, not as a provider
  outage.
- Writes are one transaction: `INSERT ... ON CONFLICT DO NOTHING` followed by a
  conditional `UPDATE` scoped by the null-safe owner predicate. Statements are
  parameterized, and all queries are owner-scoped and bounded.
- The schema version is `1` and this module has not been released. A database
  created by the earlier in-repository draft must recreate the memory table;
  deleting those pre-release rows is the intended outcome.

```sh
cargo nextest run -p axvora-ai --features memory --test memory_privacy
cargo nextest run -p axvora-ai --features memory-sqlite --test memory_isolation
cargo check -p axvora-ai --features memory-postgres
```
