# AI provider compatibility matrix

The matrix records the adapter surface in this repository. A compiled adapter
is not evidence of live service availability or vendor conformance.

| Adapter / transport | Feature | Implemented operations | Explicitly unsupported | Verification |
|---|---|---|---|---|
| OpenAI Chat Completions; compatible cloud endpoints | `provider-openai` / facade `ai-provider-openai` | Chat completion, streaming chat, token usage when returned, native `ChatOptions`, request token limit | Embeddings, reranking, vision, audio, image generation, structured output, tool calling | Four provider-conformance tests pass in the workspace; default and all-feature workspace gates pass; live provider not verified |
| Ollama native protocol | `provider-ollama` / facade `ai-provider-ollama` | Chat completion, streaming chat, native `ChatOptions`, request token limit | Embeddings, reranking, vision, audio, image generation, structured output, tool calling | Feature compile is required; Ollama service not available or verified |
| Model Context Protocol | `mcp`, `mcp-stdio`, `mcp-streamable-http` / facade `ai-mcp*` | Official RMCP client/server contracts; pinned protocol revisions 2025-11-25 and 2026-07-28; independently gated stdio and Streamable HTTP transports | OAuth, enterprise-managed auth, legacy HTTP+SSE, and experimental extensions are not enabled | SDK-to-SDK negotiation and tool calls tested over child-process stdio and loopback HTTP; third-party interoperability, auth and TLS unverified |
| Agent2Agent Protocol | `a2a`, `a2a-client`, `a2a-server` / facade `ai-a2a*` | Official A2A v1.0 types, async JSON-RPC/HTTP+JSON client, server contracts, and allowlisted endpoint policy | gRPC, SLIMRPC, push callbacks, and automatic discovery are not enabled | Local Agent Card and endpoint-policy fixtures pass; client/server features compile; no external agent or credential flow verified |
| AI memory | `memory`, `memory-sqlite`, `memory-postgres` / facade `ai-memory*` | Tenant/principal-scoped read, write, export, delete, provenance, deny-by-default classification, retention and expiry cleanup | Redis/Valkey, vector retrieval, and built-in durable agent-checkpoint stores | Real-file SQLite isolation tests pass; PostgreSQL features compile but have no live-server conformance run; no Redis/Valkey memory adapter |
| Embedding and vector contracts | `embeddings`, `vector`, `retrieval` / facade `ai-embeddings`, `ai-vector`, `ai-retrieval` | Validated model/version/dimension spaces; pluggable embedding and vector ports; exact cosine in-memory adapter; SHA-256 source/chunk provenance, deduplicated ingest, explicit replace/reindex and delete; tenant and resource authorization before content load | No vendor embedding or durable vector database adapter; in-memory index is volatile and exact linear scan | Deterministic fixtures cover authorization-before-load, tenant isolation, source replacement/dedup/delete and vector-space mismatch; no external provider conformance or persistent vector backend verified |
| Capability-specific model contracts | Base `axvora-ai` module and facade `ai` feature | Separate completion, embedding, reranking, vision, transcription, speech synthesis, and image-generation request/response interfaces; bounded media inputs; explicit capability errors; request cancellation/deadline fields | No built-in vendor adapters for completion, reranking, vision, audio, image generation, or embeddings | Capability contract tests cover operation metadata, typed request construction, bounds, and unsupported-operation errors |
| Prompt and structured output contracts | `prompts`, `structured-output` / facade `ai-prompts`, `ai-structured-output` | Immutable localized prompt versions with explicit activation/rollback; role-separated trusted instructions and untrusted inputs; classification bounds; provider-native structured model contract; JSON Schema, Rust type, and application invariant validation; up to three correction calls | No native structured-output vendor adapter; integrations must implement the native trait and truthfully advertise capability | Deterministic tests cover prompt role/trust boundaries, classification rejection, version rollback, capability gating, schema/type/business validation, output limits, and bounded corrections |
| Durable agent workflow adapter | `workflows` / facade `ai-workflows` | Versioned queue envelope with tenant, principal, opaque request reference and run idempotency; secure host resolver; existing agent checkpoint integration; deterministic approval/retry/cancel states; progress and cooperative job cancellation | Workflow instance/history and request persistence are application-owned; queue/provider durability depends on selected `axvora-jobs` backend; no guarantee to replay ambiguous external effects | Local tests cover envelope privacy, identity binding, graph transitions, handler validation and cancellation; `axvora-jobs` memory cancellation tests pass; SQL adapters compile, with live servers unverified |
| AI telemetry | `telemetry` / facade `ai-telemetry` | OpenTelemetry API metrics and spans for policy-approved chat/stream calls plus opt-in routing, tool, retrieval, and workflow counts, durations, and outcomes; fixed low-cardinality operation/outcome labels; caller-supplied cost provenance | No SDK/exporter or automatic provider billing source is bundled; routing candidate IDs and policy details are intentionally omitted | Combined-feature privacy gate covers telemetry with tool, retrieval, workflow, and agent call paths; collector export is application-owned |
| Deterministic AI evaluation | `evaluation` / facade `ai-evaluation` | Captured-input hash and result hash; deterministic retrieval/citation precision and recall; separate optional latency, estimated-cost, and provider-billing totals | No model judge, report persistence, or synthetic claims about live quality | Golden fixture and deterministic contract/auth/tenant/workflow suites; external model runs remain separate |

Both adapters use GenAI 0.7.7 with rustls and no default system-proxy feature.
The API is pinned because provider and runtime behavior must be reviewed before
upgrading. Requests are not automatically retried. Credentials are supplied as
secret sources at composition time; ordinary AXVORA configuration contains at
most a secret reference, never a secret value.

## Dependency evaluation (2026-12-06)

- **GenAI:** selected as an optional provider adapter behind
  `provider-openai`/`provider-ollama`; `default-features = false` and only
  `rustls-tls` are enabled. The lockfile and provider-conformance fixture gate
  are the compatibility evidence. The SDK supports more providers, but AXVORA
  advertises only the OpenAI-compatible and Ollama chat adapters. `0.7.7` is
  the current stable crates.io release checked on this date; its release notes
  cover fixes and catalog refreshes outside AXVORA's enabled adapters, and the
  fixture suite verifies the pinned API used here. It is MIT OR Apache-2.0
  licensed and exposes no declared MSRV in its crate metadata.
- **Rig:** evaluated as an application agent framework, not selected as an
  AXVORA provider layer. The current `rig-core` 0.47.2 requires Rust 1.97.1,
  above AXVORA's declared 1.94 MSRV. AXVORA also owns provider-neutral model
  contracts, policy routing, tool authorization, memory and checkpoint
  boundaries; adopting Rig would duplicate those framework contracts. It
  remains an application-level integration option rather than a mandatory or
  transitive dependency.
- **MCP:** official `rmcp` is pinned to 3.12.1, Apache-2.0, Rust 1.88 MSRV;
  the workspace pins its own higher MSRV and tests protocol versions
  `2025-11-25` and `2026-07-28` plus independently gated transports. See the
  [upstream release](https://github.com/modelcontextprotocol/rust-sdk/releases/tag/rmcp-v3.12.1).
- **A2A:** official `a2a-rs` packages are pinned individually to the tested
  v1.0 line (types 0.4.3, client 0.3.0, server 0.6.0), Apache-2.0; the SDK
  workspace declares Rust 1.85. Only JSON-RPC/HTTP+JSON are enabled and local
  conformance plus endpoint-policy tests are the compatibility evidence.
  See the [official Rust SDK](https://github.com/a2aproject/a2a-rs).

The provider, protocol, and adapter versions above were checked against
`Cargo.toml`, `Cargo.lock`, the current upstream release metadata, and the
workspace's passing provider/protocol feature gates. No live vendor or remote
agent session is implied. GenAI 0.7.7's release notes are available from the
[upstream project](https://github.com/maruel/genai/releases/tag/v0.7.7); Rig's
declared compatibility is documented by [rig-core 0.47.2](https://docs.rs/crate/rig-core/0.47.2).

| Capability | Provider-neutral contract | Current adapter support |
|---|---|---|
| Chat | Yes | OpenAI-compatible and Ollama |
| Streaming | Yes | OpenAI-compatible and Ollama |
| Structured output | Native provider trait and versioned validation contracts available behind `structured-output` | No built-in vendor adapter |
| Tool calling | Metadata only | None |
| Embeddings / reranking | Embedding port is available behind `embeddings` | No vendor adapter; reranking not implemented |
| Vision / audio / image generation | Capability metadata only | None |
| Local/cloud fallback policy | Deterministic `ModelRouter` and `PolicyModelGateway` | Candidate selection enforces capability, locality, provider/region allowlists, health, classification approval, bounded fallback metadata, and shared idempotency for billable fallback plans; automatic fallback execution remains application-owned |

Update this matrix only after the relevant feature gates and conformance tests
pass. Server-backed vendor tests should be separately identified from local
wire fixtures.

## MCP SDK and protocol

The optional adapter pins the official `rmcp` Rust SDK to 3.12.1, with default
features disabled and only client/server contracts, schema support, and
explicitly selected transport features enabled. The SDK requires Rust 1.88,
below AXVORA's Rust 1.94 MSRV, and is Apache-2.0 licensed. Protocol support is
limited here to `2025-11-25` and `2026-07-28`; other versions known to the SDK
are intentionally not promised by this adapter. See [MCP implementation and
limits](mcp.md).
