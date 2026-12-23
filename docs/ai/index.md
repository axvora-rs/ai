# AI documentation (`docs/ai/`)

## Purpose and scope

This section describes the `axvora-ai` capability: its contracts, adapters,
protocols, agent runtime, memory, retrieval, configuration, and verification
limits. It is the L2 discovery index for the AI domain.

## Authority

These documents are authoritative for how this repository implements and
constrains the AI capability. They do not replace the source under
`crates/axvora-ai/src/` or the tests under `crates/axvora-ai/tests/`. The
crate-local [`memory-privacy.md`](../../crates/axvora-ai/docs/memory-privacy.md)
is authoritative within its declared `memory-privacy` scope (see
[`../index.md`](../index.md)).

## Documents by reader need

**Architecture and boundaries** - start here to understand the crate shape.

- [`architecture.md`](architecture.md) - capability split, gateway boundary,
  and optional feature composition.
- [`model-routing.md`](model-routing.md) - deterministic candidate filtering,
  classification/locality policy, and fallback metadata.

**Providers and models** - how calls reach a model.

- [`providers.md`](providers.md) - GenAI-backed OpenAI-compatible, Ollama, and
  Unsloth adapters, request behavior, and verification limits.
- [`compatibility-matrix.md`](compatibility-matrix.md) - implemented vs.
  unsupported operations per adapter/transport, and dependency evaluation.
- [`configuration.md`](configuration.md) - the `[ai]` configuration table,
  defaults, validation, and overrides.
- [`cli.md`](cli.md) - the read-only `ai status` diagnostic.

**Agents, tools, MCP, A2A** - the agent and protocol surfaces.

- [`agents.md`](agents.md) - bounded single-agent runtime and the multi-agent
  DAG scheduler.
- [`tools.md`](tools.md) - the tool registry, authorization checks, and MCP tool
  exposure.
- [`mcp.md`](mcp.md) - MCP client/server, pinned protocol revisions, and
  transports.
- [`a2a.md`](a2a.md) - Agent2Agent protocol types, client/server, and endpoint
  policy.
- [`agent-interop-benchmark.md`](agent-interop-benchmark.md) - V-DX-11
  conformance evidence and the deterministic interop benchmark.

**Memory and RAG** - state and retrieval.

- [`memory.md`](memory.md) - tenant/principal-scoped memory service, policy, and
  in-memory/SQLite/PostgreSQL adapters.
- [`rag.md`](rag.md) - retrieval service, authorization-before-content, and
  citation handling.
- [`embeddings.md`](embeddings.md) - embedding spaces and vector storage.

**Prompts, structured output, workflows** - request shaping and orchestration.

- [`prompts.md`](prompts.md) - immutable, localized, role-separated prompt
  templates.
- [`structured-output.md`](structured-output.md) - provider-native structured
  output contract and bounded correction loop.
- [`workflows.md`](workflows.md) - durable AI workflows over the job queue.

**Evaluation, observability, privacy, security, integration**

- [`evaluation.md`](evaluation.md) - deterministic, versioned evaluation.
- [`observability.md`](observability.md) - telemetry signals and cost
  provenance.
- [`privacy.md`](privacy.md) - data classification and provider selection.
- [`security.md`](security.md) - implemented security boundaries and their
  limits.
- [`integration.md`](integration.md) - the `example-contracts` reference
  integration and provider selection.

## Recommended reading order

1. [`architecture.md`](architecture.md) for the boundary.
2. The area you are changing - providers, agents, memory, or prompts.
3. [`compatibility-matrix.md`](compatibility-matrix.md) and
   [`../implementation-status.md`](../implementation-status.md) before making a
   support claim.

## Related domains and sibling sections

- Security: [`../security/index.md`](../security/index.md) and the
  [AI threat model](../security/threat-model.md).
- Repository discovery: [`../index.md`](../index.md).
- Framework-level AI contracts: [axvora `docs/`](https://github.com/axvora-rs/axvora)
  (**unreleased**).

## Implementation sources

`crates/axvora-ai/src/` - `gateway/`, `routing.rs`, `providers/`, `tools/`,
`agents/`, `orchestration/`, `memory/`, `retrieval.rs`, `vector.rs`,
`embeddings.rs`, `prompts.rs`, `structured.rs`, `workflows.rs`, `evaluation.rs`,
`telemetry/`, `a2a.rs`, `mcp.rs`, `security.rs`.

## Verification sources

- Integration tests in `crates/axvora-ai/tests/` (declared under `[[test]]` in
  `crates/axvora-ai/Cargo.toml`).
- Repository gates in [`../../README.md`](../../README.md):
  `cargo fmt --all -- --check`,
  `cargo check --workspace --all-targets --all-features`,
  `cargo clippy --workspace --all-targets --all-features -- -D warnings`,
  `cargo test --workspace --all-features`, `cargo doc --workspace --no-deps`.
- Docs validation: `python3 tools/docs-check/check_docs.py ai`.

## Known limitations and open items

- No live vendor inference is verified; see [`providers.md`](providers.md) and
  [`compatibility-matrix.md`](compatibility-matrix.md).
- Some documents describe contracts without a built-in vendor adapter
  (structured output, embeddings, reranking, vision, audio, image generation).
- This index does not split the domain into subdirectories yet; that is deferred
  until navigation actually needs it (DA-S1).
