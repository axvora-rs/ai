# AI threat model

**Component:** `ai` (`axvora-ai`)
**Parent model:** [../../../THREAT_MODEL.md](../../../THREAT_MODEL.md)

## Assets

- Prompts, retrieved context, model responses and tool output.
- Tool execution authority: principal, tenant, permissions, approvals.
- Agent memory, embeddings and checkpoints (conversation + tool results).
- Provider API keys and endpoints.

## Trust boundaries

- Model output, MCP data, retrieved context and tool output are untrusted and
  cannot supply identity, tenant scope, permissions or approval decisions
  (`ai/docs/ai/security.md`).
- The tool registry is the authorization boundary between a proposal and a
  handler.
- The checkpoint store is application-owned and is a persistence boundary.
- Provider and external-tool endpoints are untrusted network peers.

## Threats and controls

| STRIDE | Threat | Implemented control | Evidence |
|---|---|---|---|
| Elevation | Model proposes a privileged tool call | Registry validates arguments, permissions, tenant, approval, idempotency and audit before the handler; approval binds principal, exact tool, argument digest and expiry | `ai/docs/ai/security.md`, `ai/AGENTS.md`, `agents/helpers.rs` |
| Spoofing | Replayed idempotency key across principals | Idempotency keys scoped to principal and tenant | `idempotency_keys_are_scoped_to_principal_and_tenant` |
| Tampering / Info disclosure | Prompt injection through retrieval | Retrieval authorizes before loading content and keeps citations; deletion checks tenant and resource authorization | `retrieval_authorizes_before_content_load_and_keeps_citations`, `deletion_checks_tenant_and_resource_authorization` |
| Info disclosure | Cross-tenant memory | Memory privacy scope checks; tenant-scoped memory tests | `memory/privacy.rs`, `retrieval_authorization.rs` |
| Spoofing / Tampering | Unsafe provider or A2A target | Policy gateway checks allowlist, classification, locality, region, health before each call; A2A rejects untrusted URLs/versions/transport | `ai/docs/ai/security.md`, `a2a.rs::rejects_untrusted_urls_versions_and_transport_bindings` |
| Denial of service | Unbounded model/tool/plugin work | Per-run step, tool-call, token, context-byte and wall-clock limits; wasm memory cap and I/O limits; plugin request/response limits | `memory_growth_is_capped_by_the_store_limiter`, `io_limits_are_enforced`, `enforces_request_and_response_limits` |
| Repudiation | Unrecorded or replayed side effects | Durable CAS checkpoints; `Executing` never auto-replayed; audit records identifiers/digests without prompts or credentials | `ai/docs/ai/security.md`, `ai/docs/ai/AGENTS.md` |

## Residual risks / gaps

- Prompt injection is reduced, not eliminated; no OWASP ASVS compliance is
  claimed.
- No persistent checkpoint store is selected by default; durability, encryption,
  retention and tenant isolation are the application's responsibility.
- Provider-reported token usage is trusted for accounting, and input tokens
  cannot be enforced before a provider responds.
- Wasm/process sandbox guarantees depend on the configured backend and are only
  covered by the unit tests listed above; live providers are not tested offline.

**Reviewed:** 2026-12-22
