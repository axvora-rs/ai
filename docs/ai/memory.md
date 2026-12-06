# Tenant-scoped AI memory

The optional `memory` feature provides a policy-enforcing `MemoryService` over a
replaceable `MemoryBackend`. Facade features are `ai-memory`,
`ai-memory-sqlite`, and `ai-memory-postgres`. The service takes a
`MemoryScope` created by trusted application code from the authenticated tenant
and principal; it is an authorization input, not a credential. Every read,
write, export, and user deletion is scoped to the exact tenant and principal.
Applications must authorize the identity before constructing the scope.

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

## Provider decision and verification

| Provider | Status | Scope and evidence |
| --- | --- | --- |
| In-memory | Implemented | Volatile development/test adapter; integration privacy tests. |
| SQLite | Implemented | Application-owned SQLx pool and additive `install_schema`; real temporary-file integration tests cover isolation, export, deletion, and expiry. |
| PostgreSQL | Implemented, compile verified | Application-owned SQLx pool and additive schema; feature compilation passes. No live PostgreSQL server was available in this verification. |
| Redis/Valkey | Deferred | The repository has no AI-memory Redis contract. It remains an optional future adapter; it must use ACL-restricted credentials, tenant/principal key prefixes, TTL, bounded payloads, and real-server conformance tests before support is claimed. |

SQLite and PostgreSQL use parameterized statements and composite owner keys.
The provider schema is additive and is installed only when the application
explicitly calls `install_schema`; these adapters do not create or start pools.
PostgreSQL support has not been exercised against a live server and is not
claimed as provider-conformance verified.

Agent checkpoints use a separate replaceable `AgentCheckpointStore`. Its load
and compare-and-set operations now receive the trusted principal, and each
checkpoint binds both principal and tenant before the runtime accepts it. The
agent runtime has no default store: installing a persistent checkpoint store
is an explicit application choice. Checkpoints contain prompts and tool data,
so applications using durable stores need their own classification, retention,
encryption, and deletion policy. A storage provider does not make sensitive
prompt persistence safe by itself.

```sh
cargo nextest run -p axvora-ai --features memory --test memory_privacy
cargo nextest run -p axvora-ai --features memory-sqlite --test memory_isolation
cargo check -p axvora-ai --features memory-postgres
```
