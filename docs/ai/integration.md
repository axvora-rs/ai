# AI enterprise reference integration

`example-contracts` keeps its default binary independent of AI providers. Run
the core service-contract demonstration with:

```sh
cargo run -p example-contracts
```

The opt-in `ai-reference` feature runs seven synthetic workflows: contract
assistance, authorized document Q&A and semantic search, classification,
structured extraction, report generation, and summarization. It also executes
one tenant- and permission-checked tool that is explicitly exposed through the
registry's MCP tool catalog. The default fixture provider is deterministic,
uses no network, and is suitable for tests:

```sh
cargo run -p example-contracts --features ai-reference
```

The same reference can use the optional local Ollama adapter:

```sh
AXVORA_AI_PROVIDER=ollama cargo run -p example-contracts --features ai-reference-ollama
```

Or switch to an Unsloth OpenAI-compatible local endpoint:

```sh
AXVORA_AI_PROVIDER=unsloth cargo run -p example-contracts --features ai-reference-unsloth
```

The caller workflow is unchanged; provider selection, endpoint and native model
ID are configuration. The Unsloth target must support the configured model and
the chat operation advertised by this example.

The local adapter accepts only loopback endpoints. Remote Ollama hosting is
not treated as local inference by this example.

The optional OpenAI-compatible adapter can be selected explicitly. It reads
the API key from the named environment variable and never prints it. A live
cloud request may incur provider charges:

```sh
AXVORA_AI_PROVIDER=openai \
AXVORA_OPENAI_API_KEY="$OPENAI_API_KEY" \
AXVORA_OPENAI_ESTIMATED_COST_MICROS_PER_1K_TOKENS=1000 \
cargo run -p example-contracts --features ai-reference-openai
```

OpenAI-compatible targets require an explicit positive estimate for routing
metadata. Set it in micro-USD per 1,000 tokens using the provider's current
pricing for the configured model; the reference does not infer a live price.

`AXVORA_OPENAI_ENDPOINT`, `AXVORA_OPENAI_MODEL`, `AXVORA_OLLAMA_ENDPOINT`,
`AXVORA_OLLAMA_MODEL`, `AXVORA_UNSLOTH_ENDPOINT`, and
`AXVORA_UNSLOTH_MODEL` can override adapter targets. Requests are limited to
public synthetic sample data. Provider selection is explicit; an unavailable
optional provider leaves the core contract demonstration intact. The reference
does not claim to validate live provider behavior; see the provider conformance
gate and [compatibility matrix](compatibility-matrix.md).
