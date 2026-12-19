# AI configuration

AI settings live in the authoritative `ApplicationConfig` under `[ai]` and are
available through `axvora-host/ai-config` (enabled by the facade's `ai`
feature). The feature is optional; applications without it do not compile the
AI configuration parser or its URL dependency. Configuration validation is
separate from provider registration and runtime activation.

```toml
[ai]
enabled = true

[ai.providers.local]
kind = "ollama"
enabled = true
local = true
endpoint = "http://127.0.0.1:11434"
# Change only kind and endpoint to use Unsloth's compatible local API:
# kind = "unsloth"
# endpoint = "http://127.0.0.1:30000/v1"

[ai.models.assistant]
provider = "local"
capabilities = ["chat", "streaming"]
max_context_tokens = 8192
max_output_tokens = 1024

[ai.routing]
allowed_providers = ["local"]
local_only = true
max_fallbacks = 0

[ai.agents]
enabled = false
max_steps = 8
max_tool_calls = 12
max_delegation_depth = 1
timeout_seconds = 60
```

Provider endpoints may use `${ENV_NAME}` references. Remote endpoints require
HTTPS; HTTP is accepted only for loopback hosts. URLs with user information,
queries, or fragments are rejected. Credentials are represented by an opaque
`credential_ref`, such as `env:PROVIDER_API_KEY`; parsing never resolves that
reference to a secret value. Never put credential values in TOML.

Unknown fields are rejected. Provider and model identifiers, model capability
names, routing allowlists, MCP tool names and resource limits are validated
before application activation. Profiles deep-merge the `ai` table using the
same deterministic profile precedence as the rest of `ApplicationConfig`.
Only the documented `AXVORA_AI_*` overrides are accepted; malformed values
fail configuration loading. Defaults keep AI disabled, local-only, without
external access or prompt logging.

The host configuration describes eligible providers and application policy; it
does not construct providers or start MCP, agent, retrieval, or memory runtimes.
Runtime composition must still enforce provider registration, model
capabilities, authorization, privacy, and budgets at the execution boundary.
