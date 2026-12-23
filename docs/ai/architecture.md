# AXVORA AI architecture

AXVORA AI is an optional capability crate. The `axvora-ai` contracts can be
used directly; the `axvora` facade exports them only when its `ai` feature is
enabled. Provider SDKs, MCP transports, retrieval engines, and agent runtimes
must remain independently optional.

The first slice provides provider-neutral chat metadata, explicit capability
checks, a provider registry, and deterministic test fixtures. Deterministic
model routing now filters candidates by explicit provider allowlists, data
classification approval, locality, capability, health, region, cost, and
latency before ranking. Restricted input is local-only by default, and
billable fallback plans require a shared idempotency key. The optional
`provider-openai` and `provider-ollama` features add GenAI-backed chat adapters;
the AI gateway enforces cancellation and monotonic deadlines. These adapter
features are implemented but their conformance suite is not yet verified. See
[provider support](providers.md), the [compatibility matrix](compatibility-matrix.md),
[ADR 0010](https://github.com/axvora-rs/axvora/blob/master/docs/adr/0010-ai-capability-boundary.md) (unreleased, framework repository), and the
[implementation status](../implementation-status.md) for decisions and scope.

## Capability-specific model contracts

The provider-neutral crate separates single-prompt completion, embeddings,
reranking, image-conditioned analysis, audio transcription, speech synthesis,
and image generation. Chat remains a conversation contract. Each operation has
its own typed input and output and advertises a distinct `ModelCapability`;
unsupported operations return `ModelError::UnsupportedCapability`. Media input
uses bounded byte payloads and an allowlist of media types, never a provider-
selected URL. Requests carry cancellation and deadlines through
`RequestControl`. Provider adapters must propagate these controls and must
advertise only operations they can actually call. The current OpenAI-compatible
and Ollama adapters implement chat and streaming only; the remaining interfaces
are provider-neutral contracts without built-in vendor adapters.

## Boundary

```text
Application service
        |
        v
axvora-ai contracts and registry
        |
        v
provider adapters selected by the application composition root
```

The provider-neutral crate does not execute fallback calls, authorize tools,
persist prompts, or infer capabilities. Routing metadata is supplied by trusted
application configuration; tenant authorization, telemetry redaction, and
gateway-integrated fallback execution remain separate work. See [model
routing](model-routing.md) and [privacy policy](privacy.md).

Optional tool, MCP, and agent capabilities are separately feature-gated. The
tool registry enforces schemas and application authorization before invoking
service-owned handlers. MCP uses the official SDK and explicit tool exposure.
`PolicyModelGateway` applies explicit classification, provider, locality, and
region policy at each chat or streaming call; raw provider registry access is
kept inside the AI crate.
The single-agent runtime adds bounded model decisions, checkpointed approval,
and recovery that refuses to replay an ambiguous side effect. Checkpoint
access binds tenant and principal, while persistence and approval verification
remain host-provided contracts. Optional AI memory adds a policy-enforcing,
tenant-scoped provider contract with in-memory, SQLite, and PostgreSQL
adapters. See [tool registry](tools.md), [MCP](mcp.md), [agents](agents.md),
[AI memory](memory.md), and [AI security](security.md).
