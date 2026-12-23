# AI implementation status

| Field | Value |
|---|---|
| Scope | `ai` repository - crate `axvora-ai` |
| Snapshot date | 2026-12-23 |
| Version sources | workspace `0.2.1`; crates.io max `0.2.0`; git tags `v0.0.1`; release-policy line `0.2.1` authoritative (maintainer decision 2026-12-23; coordinator `docs/release/version-policy.md`) |
| Authority | Source under `crates/axvora-ai/src/`, tests under `crates/axvora-ai/tests/`, and `Cargo.toml`. Where a document disagrees with source, source wins and the discrepancy is reported (DA-K4) |

Status dimensions follow DA-K2. This is a documentation-only snapshot: `cargo`
was **not** run, so no row is marked `verified`.

- **Implementation** - `planned`, `partial`, `implemented`, `deprecated`, `removed`.
- **Verification** - `unverified`, `partially verified`, `verified`.
  `partially verified` means an exact test path or name exists but was not
  re-executed here; `verified` is reserved for tests executed in this session.

## Capabilities

| Capability | Implementation | Verification | Evidence | Source |
|---|---|---|---|---|
| Provider-neutral model contracts and capability-specific interfaces (completion, reranking, vision, audio, speech synthesis, image generation, embedding port) | implemented | partially verified | `crates/axvora-ai/tests/capabilities.rs`; no built-in vendor adapter for most operations per `docs/ai/architecture.md` | `crates/axvora-ai/src/capabilities.rs`, `src/model.rs` |
| Policy model gateway and deterministic routing | implemented | partially verified | `tests/provider_conformance.rs` (`gateway_enforces_cancellation_and_deadline_before_dispatch`); `src/routing_tests.rs` | `src/gateway/`, `src/routing.rs`, `docs/ai/model-routing.md` |
| OpenAI-compatible provider adapter | implemented | partially verified | `tests/provider_conformance.rs` (`openai_compatible_adapter_sends_expected_request_and_maps_response`, `openai_compatible_stream_maps_text_and_finish_reason`); live provider not verified | `src/providers/`, `docs/ai/providers.md`, `Cargo.toml` (`provider-openai`) |
| Ollama provider adapter | implemented | unverified | `docs/ai/compatibility-matrix.md` states the Ollama service was not available or verified; feature compile is the only evidence | `src/providers/`, `Cargo.toml` (`provider-ollama`) |
| Unsloth adapter (OpenAI-compatible) | implemented | unverified | `docs/ai/providers.md`, `docs/ai/integration.md`; no dedicated test declared | `Cargo.toml` (`provider-unsloth`) |
| MCP client/server and transports | implemented | partially verified | `tests/mcp_conformance.rs`, `tests/mcp_stdio.rs`, `tests/mcp_streamable_http.rs`; third-party interoperability, auth and TLS unverified | `src/mcp.rs`, `docs/ai/mcp.md` |
| Tool registry and MCP tool exposure | implemented | partially verified | `tests/tool_authorization.rs`, `tests/external_agent_conformance.rs` | `src/tools/`, `docs/ai/tools.md` |
| Bounded agent runtime | implemented | partially verified | `tests/agent_budgets.rs` | `src/agents/`, `docs/ai/agents.md` |
| Multi-agent orchestration | implemented | partially verified | `tests/multi_agent.rs` | `src/orchestration/`, `docs/ai/agents.md` |
| A2A protocol types, client/server, endpoint policy | implemented | partially verified | `tests/protocol_conformance.rs`; no external A2A server or credential flow exercised | `src/a2a.rs`, `docs/ai/a2a.md` |
| Tenant-scoped memory service (in-memory, SQLite, PostgreSQL) | implemented | partially verified | `tests/memory_privacy.rs`, `tests/memory_isolation.rs`; PostgreSQL is compile-checked only, no live server | `src/memory/`, `docs/ai/memory.md` |
| Memory privacy integration (`memory-privacy`) | implemented | partially verified | `tests/classified_memory*.rs`; crate-local doc notes it needs the coordinator enterprise patch during local development | `src/memory/privacy.rs`, `crates/axvora-ai/docs/memory-privacy.md` |
| Embeddings, vector store, retrieval | implemented | partially verified | `tests/retrieval_authorization.rs`; in-memory vector store only, no durable backend | `src/embeddings.rs`, `src/vector.rs`, `src/retrieval.rs`, `docs/ai/rag.md` |
| Prompt catalog | implemented | partially verified | `tests/structured_output.rs` (declared with `required-features = ["structured-output", "prompts"]`) | `src/prompts.rs`, `docs/ai/prompts.md` |
| Structured-output contract | implemented | partially verified | `tests/structured_output.rs`; no vendor adapter implements the native trait | `src/structured.rs`, `docs/ai/structured-output.md` |
| Durable workflows | implemented | partially verified | `tests/ai_workflows.rs`; live PostgreSQL/MySQL servers unverified | `src/workflows.rs`, `docs/ai/workflows.md` |
| Deterministic evaluation | implemented | partially verified | `tests/deterministic_evaluation.rs` | `src/evaluation.rs`, `docs/ai/evaluation.md` |
| Telemetry | implemented | partially verified | Combined-feature privacy gate described in `docs/ai/compatibility-matrix.md`; exporter is application-owned | `src/telemetry/`, `docs/ai/observability.md` |
| AI configuration parsing and `ai status` CLI | implemented | unverified | `docs/ai/configuration.md`, `docs/ai/cli.md`; no test path recorded in this snapshot | `axvora-host/ai-config` (in the `axvora` framework), `docs/ai/cli.md` |
| Plugin process / wasm sandbox | implemented | partially verified | Unit tests named in `docs/security/threat-model.md`: `memory_growth_is_capped_by_the_store_limiter`, `io_limits_are_enforced`, `enforces_request_and_response_limits` | `src/plugin_process.rs`, `src/wasm_plugin.rs` |

## Notes and unverified items

- Provider conformance uses a local OpenAI-compatible HTTP fixture and synthetic
  data; it does not prove compatibility with a live cloud account or an Ollama
  installation (`docs/ai/providers.md`).
- The MCP and A2A rows are SDK-to-SDK / local-fixture evidence, not third-party
  interoperability.
- No release tag exists; the crate is on the `0.0.x` line.
- `docs/security/` is present in the working tree but is not part of a release
  artifact yet.
