# AI model providers

## Optional adapters

`axvora-ai` has no network provider in its default feature set. Enable adapters
at the application boundary:

```toml
axvora = { version = "0.0.1", features = ["ai-provider-openai"] }
# or: features = ["ai-provider-ollama"]
# or: features = ["ai-provider-unsloth"]
```

The OpenAI adapter uses the OpenAI Chat Completions protocol and accepts
OpenAI-compatible cloud endpoints. Ollama uses its native protocol; Unsloth
uses the same OpenAI-compatible adapter. Both local providers are selected at
the composition boundary from configuration, so callers retain the same AXVORA
model IDs while provider model IDs, endpoints and credentials vary. All adapters are backed by the pinned `genai` 0.7.7 client, compiled with
rustls and without its system-proxy default. The shared dependency does not make
either feature mandatory: each feature compiles separately, and default `ai`
does not enable a network adapter.

At the composition root, register `GenAiProvider` with explicit AXVORA model
IDs, provider-native model names, endpoints, protocol, and capability metadata. Supply cloud credentials through
`genai::resolver::AuthData::from_env` or a secret-manager-backed
`AuthData::from_single`; keep secret values out of TOML, `ApplicationConfig`,
logs, and model metadata. `AuthData` redacts its debug representation. Local
Local Ollama targets can use `AuthData::None`; Unsloth API keys are read from a
secret source when the endpoint requires them. Select backend, endpoint,
provider model ID, and credentials through configuration. Applications can
keep a stable logical model ID and map it to the provider-specific model ID at
their composition boundary.

`GenAiModelConfig::options` retains GenAI-native `ChatOptions`; request-level
`max_output_tokens` is applied on top. The adapter verifies its provider and
model identities and rejects capability claims it does not implement. It only
supports chat and streaming chat. Embeddings, reranking, vision, audio, image
generation, structured output, and tool calling are not advertised by this
adapter. Unsupported streaming must be rejected before provider dispatch.

Provider-neutral operation interfaces live in `capabilities`: completion,
reranking, vision, transcription, speech synthesis, and image generation each
have distinct typed request/response contracts; embeddings use the existing
`EmbeddingModel` contract. Implementations must check the corresponding
`ModelCapability`, honor request cancellation/deadlines, and return typed
`UnsupportedCapability` errors when the operation is not declared. No built-in
vendor adapter currently implements these additional operations.

## Request behavior

Use `PolicyModelGateway` for application calls. It resolves only registered
models, checks the advertised operation, and applies trusted classification,
provider, locality, region, health, cost, and latency policy on every call. Its
candidate metadata must match the registered model catalog. It propagates a
`CancellationToken` and enforces an optional monotonic Tokio deadline for
completion and stream consumption.
Dropping a cancelled/deadline-expired future drops the in-flight provider
request. Provider errors are normalized without returning raw response bodies,
URLs, or credential material. Raw provider registry access is private to the
AI crate. The adapter never retries automatically;
application retry policy must account for duplicate cost and provider side
effects.

Provider implementations receive an opaque `ProviderCallPermit` on model
resolution and execution. Only the policy gateway can create it, so application
code cannot invoke a provider model outside gateway policy. This is a deliberate
pre-1.0 API boundary change for custom `ModelProvider` and `ChatModel`
implementations.

Provider endpoints must use HTTPS. HTTP is accepted only for loopback hosts to
support local model servers and deterministic tests. URLs containing user info,
query strings, or fragments are rejected.

## Verification limits

`tests/provider_conformance.rs` uses a local OpenAI-compatible HTTP fixture and
synthetic data. It verifies request mapping, native max-token behavior,
credential header propagation, response normalization, and cancellation/deadline
enforcement; it does not prove compatibility with a live cloud account or an
Ollama installation. See the [provider compatibility matrix](compatibility-matrix.md)
and the [implementation status](../implementation-status.md).
