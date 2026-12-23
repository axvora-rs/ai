The optional `memory-privacy` feature composes `ClassifiedMemory` with the
application's `MemoryService`, tenant-bound `axvora_audit::privacy::CollectionPolicy`,
and `TenantAuditStore`. Pass an authenticated `MemoryScope` and a configured
`PurposeId`; model output cannot choose these policies.

Writes accept flat JSON objects. Unknown fields, nested values, missing tenant
scope, purpose mismatches, and invalid retention/provenance fail before auditing
or persistence. The collection policy removes fields unnecessary for the purpose.
Only the minimized fields enter a versioned envelope. The full envelope must fit
the existing 64 KiB memory bound. Its sensitivity is the greater of the caller's
declaration and retained field classifications: Public maps to Public, Internal
and Personal conservatively map to Personal, and Sensitive maps to Sensitive.
Secret declarations are always denied. The underlying memory policy must permit
the effective sensitivity.

Physical keys use `privacy-v1:<purpose-byte-length>:<purpose>:<logical-id>`.
Purpose-separated keys prevent writes for one purpose from replacing another
purpose's memory. The complete key must fit the existing 128-byte identifier
bound; identifiers are never truncated. Reads validate the closed envelope,
reapply the current collection policy, and check the effective classification
against the current memory policy. Owner scope and expiry remain enforced by
`MemoryService` and its backend.

After all write validation succeeds, a metadata-only collection receipt must be
acknowledged before memory persistence starts. Receipt failure prevents that
write. The receipt proves policy evaluation, not successful memory persistence:
the stores have no shared transaction, and subsequent memory failure or task
cancellation can leave an evaluation receipt. Retries can append another receipt.
Use the application's durable audit backend when durable receipts are required.
Reads do not append collection receipts. Debug output excludes payloads, scope,
purpose, identifiers, and provider error details; explicit error source traversal
is for trusted diagnostics.

This feature is opt-in. Existing direct `MemoryService` callers remain responsible
for adopting it. It does not impose governance on every AI/data API. During local
ecosystem development it needs the coordinator's declared enterprise patches;
the currently pinned enterprise revision predates the new privacy API. Standalone
release requires an authorized enterprise commit/publication followed by an exact
dependency revision update and isolated verification.
