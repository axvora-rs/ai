# AXVORA AI documentation

| Field | Value |
|---|---|
| Repository | `ai` - crate `axvora-ai` |
| Documentation profile | **AI-native** (includes the Advanced baseline) |
| Documentation entry point (L1) | `docs/index.md` (this file) |
| Repository entry point | [`README.md`](../README.md) |
| Snapshot date | 2026-12-23 |
| Version sources | workspace `0.2.1`; crates.io max `0.2.0`; git tags `v0.0.1`; release-policy line `0.2.1` authoritative (maintainer decision 2026-12-23; coordinator `docs/release/version-policy.md`) |

This index is the discovery entry point for repository documentation (DA-S4,
DA-D1). It routes to the authoritative documents; it does not restate their
content.

## Why the AI-native profile

The profile is derived from demonstrated capabilities, not from the repository
name (DA-P3, DA-P4). `axvora-ai` implements provider-neutral AI contracts plus
optional, feature-gated provider adapters, a tool registry, MCP client/server
transports, A2A protocol types, a bounded agent runtime with multi-agent
orchestration, tenant-scoped memory, embeddings/vector/retrieval, prompt and
structured-output contracts, durable workflows, deterministic evaluation, and
OpenTelemetry-based telemetry. Agent systems and AI infrastructure are exactly
the AI-native scope, so the profile applies. The Advanced baseline applies too
because the crate has architecture, security boundaries, protocols, and
published evaluation evidence.

## Authority and scope

- `docs/` is authoritative for this capability's architecture, domain
  knowledge, public interfaces, configuration, implementation behavior,
  constraints, security considerations, integration, and verification
  evidence.
- The [AI threat model](security/threat-model.md) is the repository's security
  boundary document; [`docs/ai/security.md`](ai/security.md) covers the
  implemented controls and their limits.
- **Crate-local documentation (DA-O5):** the file
  [`crates/axvora-ai/docs/memory-privacy.md`](../crates/axvora-ai/docs/memory-privacy.md)
  remains authoritative **within its explicit scope**: the `memory-privacy`
  feature's composition of `ClassifiedMemory` with `MemoryService`, the
  collection/minimization policy, purpose-scoped physical keys, receipt
  semantics, and its stated dependency and release constraints. It does not
  override repository-level documentation outside that scope and must not
  silently contradict it. It is linked here rather than moved.
- Implementation authority is the source under `crates/axvora-ai/src/` and its
  tests; declaration authority is `Cargo.toml`.

## Capability triggers and where they are documented

| Evidenced capability | Required documentation | Where |
|---|---|---|
| Public Rust API | API reference | [`docs.rs/axvora-ai`](https://docs.rs/axvora-ai) (published `0.0.x` API) |
| CLI subcommand (`ai status`) | CLI reference and a reproducible example | [`ai/cli.md`](ai/cli.md) |
| Configuration and environment overrides | Configuration reference with defaults and validation | [`ai/configuration.md`](ai/configuration.md) |
| Network communication (providers, MCP, A2A) | Execution model and integration notes | [`ai/architecture.md`](ai/architecture.md), [`ai/providers.md`](ai/providers.md), [`ai/mcp.md`](ai/mcp.md), [`ai/a2a.md`](ai/a2a.md) |
| Persistent state (memory, workflow queue) | Migration/persistence reference | [`ai/memory.md`](ai/memory.md), [`ai/workflows.md`](ai/workflows.md) |
| Security boundary | Threat model plus controls and limitations | [`security/threat-model.md`](security/threat-model.md), [`ai/security.md`](ai/security.md), [`ai/privacy.md`](ai/privacy.md) |
| External integrations | Integration guide and compatibility reference | [`ai/integration.md`](ai/integration.md), [`ai/compatibility-matrix.md`](ai/compatibility-matrix.md) |
| Extension mechanism (provider/tool adapters) | Boundary documentation | [`ai/architecture.md`](ai/architecture.md), [`ai/tools.md`](ai/tools.md) |
| AI or agent behavior | Agent model, evaluations, privacy and prompt boundaries | [`ai/agents.md`](ai/agents.md), [`ai/evaluation.md`](ai/evaluation.md), [`ai/privacy.md`](ai/privacy.md), [`ai/prompts.md`](ai/prompts.md) |
| Compatibility guarantees | Compatibility reference | [`ai/compatibility-matrix.md`](ai/compatibility-matrix.md) |
| Published evidence | Dated, reproducible evidence records | [`ai/agent-interop-benchmark.md`](ai/agent-interop-benchmark.md), [`ai/evaluation.md`](ai/evaluation.md) |

## Documentation map

Grouped routes to every document in this repository.

**Discovery and status**

- [`ai/index.md`](ai/index.md) - section index grouping all `docs/ai/` documents.
- [`security/index.md`](security/index.md) - section index for security material.
- [`implementation-status.md`](implementation-status.md) - per-capability
  implementation and verification status.

**Architecture and boundaries**

- [`ai/architecture.md`](ai/architecture.md) - crate boundaries, capability
  contracts, and the gateway/provider split.
- [`ai/model-routing.md`](ai/model-routing.md) - candidate filtering, policy,
  and fallback metadata.

**Providers and models**

- [`ai/providers.md`](ai/providers.md) - GenAI-backed adapters and request behavior.
- [`ai/compatibility-matrix.md`](ai/compatibility-matrix.md) - adapter/transport
  surface and dependency evaluation.
- [`ai/configuration.md`](ai/configuration.md) - `[ai]` configuration and defaults.
- [`ai/cli.md`](ai/cli.md) - read-only `ai status` diagnostics.

**Agents, tools, and protocols**

- [`ai/agents.md`](ai/agents.md) - bounded agent runtime and multi-agent scheduler.
- [`ai/tools.md`](ai/tools.md) - tool registry and MCP tool exposure.
- [`ai/mcp.md`](ai/mcp.md) - MCP client/server and transports.
- [`ai/a2a.md`](ai/a2a.md) - Agent2Agent protocol and endpoint policy.
- [`ai/agent-interop-benchmark.md`](ai/agent-interop-benchmark.md) - V-DX-11
  conformance and benchmark evidence.

**Memory, retrieval, embeddings**

- [`ai/memory.md`](ai/memory.md) - tenant-scoped memory service and adapters.
- [`ai/rag.md`](ai/rag.md) - retrieval service and authorization.
- [`ai/embeddings.md`](ai/embeddings.md) - embedding spaces and vector storage.

**Prompts, structured output, workflows**

- [`ai/prompts.md`](ai/prompts.md) - versioned, role-separated prompt templates.
- [`ai/structured-output.md`](ai/structured-output.md) - native structured-output
  contract and validation.
- [`ai/workflows.md`](ai/workflows.md) - durable AI workflows over the job queue.

**Evaluation, observability, privacy, security, integration**

- [`ai/evaluation.md`](ai/evaluation.md) - deterministic, versioned evaluation.
- [`ai/observability.md`](ai/observability.md) - telemetry and cost provenance.
- [`ai/privacy.md`](ai/privacy.md) - classification and provider selection.
- [`ai/security.md`](ai/security.md) - AI security boundaries.
- [`ai/integration.md`](ai/integration.md) - enterprise reference integration.

## Implementation and verification sources

- **Implementation:** `crates/axvora-ai/src/` (for example `gateway/`,
  `routing.rs`, `providers/`, `tools/`, `agents/`, `orchestration/`, `memory/`,
  `retrieval.rs`, `vector.rs`, `prompts.rs`, `structured.rs`, `workflows.rs`,
  `evaluation.rs`, `telemetry/`).
- **Tests:** `crates/axvora-ai/tests/` - each integration test and its required
  features are declared under `[[test]]` in
  `crates/axvora-ai/Cargo.toml`.
- **Manifests:** `Cargo.toml`, `crates/axvora-ai/Cargo.toml`.
- **Verification commands** (from [`README.md`](../README.md)):
  `cargo fmt --all -- --check`, `cargo check --workspace --all-targets --all-features`,
  `cargo clippy --workspace --all-targets --all-features -- -D warnings`,
  `cargo test --workspace --all-features`, `cargo doc --workspace --no-deps`.
- **Docs validation:** `python3 tools/docs-check/check_docs.py ai` from the
  ecosystem root.

## Related repositories

All links are to the current default-branch state, labelled **unreleased**
(no release tag exists for these documents).

- [axvora](https://github.com/axvora-rs/axvora) - framework facade and CLI that
  re-exports these contracts behind its `ai` feature (**unreleased**).
  See the framework [implementation status](https://github.com/axvora-rs/axvora/blob/master/docs/implementation-status.md)
  and [ADR 0010](https://github.com/axvora-rs/axvora/blob/master/docs/adr/0010-ai-capability-boundary.md).
- [foundation](https://github.com/axvora-rs/foundation) - `axvora-core` dependency (**unreleased**).
- [messaging](https://github.com/axvora-rs/messaging) - `axvora-jobs` dependency (**unreleased**).
- [enterprise](https://github.com/axvora-rs/enterprise) - `axvora-workflow` and
  `axvora-audit` dependencies (**unreleased**).
- [identity](https://github.com/axvora-rs/identity) - `axvora-tenancy` dependency (**unreleased**).
- [integration](https://github.com/axvora-rs/integration) - examples, including
  the `example-contracts` AI reference (**unreleased**).

## Known gaps and open items

- There is no standalone `concepts/` index or `specifications/protocols/` tree.
  The agent model and protocol notes currently live inside `docs/ai/` (for
  example [`agents.md`](ai/agents.md) and [`mcp.md`](ai/mcp.md)). Splitting them
  is deferred until the index shows a real navigation problem (DA-S1).
- No live vendor inference is verified; provider claims rest on deterministic
  fixtures and feature compilation. See
  [`implementation-status.md`](implementation-status.md).
- No release tag exists yet, so cross-repository references point at the
  default branch and are labelled unreleased (DA-N4).
- `docs/security/` exists in the working tree; treat its contents as current
  local state rather than a released artifact.

## Release

- [Version policy](version-policy.md) - authoritative release line (`0.2.1`, maintainer decision 2026-12-23) and pinning guidance.
