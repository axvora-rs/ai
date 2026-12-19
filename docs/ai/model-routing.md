# Model routing

`axvora-ai` routes only among candidates supplied by trusted application
configuration. The router filters provider allowlists, explicit classification
approval, locality, optional region, declared capability, health, cost, and
latency before applying a replaceable deterministic ordering strategy. The
default order is estimated cost, latency, then model ID.

`Restricted` data defaults to local-only routing. Other classifications still
require a provider allowlist and an explicit provider approval. Classification
and locality are supplied by application code; model output cannot change them.
Health, region, cost, and latency are operator/runtime metadata and should be
refreshed from trusted sources.

Fallback plans are capped at three models. If any fallback may incur a charge,
the policy must provide an idempotency key and the caller must propagate that
same key to every provider attempt. Routing produces a plan only; it does not
retry provider calls or guarantee vendor-side idempotency. Callers must surface
provider idempotency limitations and avoid retrying when the provider cannot
honor the key.

`RoutingDecision` contains model IDs and the shared idempotency key needed by
the caller to execute billable fallbacks. Its `Debug` output redacts that key.
Persist `RoutingDecision::audit_record()` instead: the serializable projection
contains selected and fallback model IDs plus rejected-candidate count, and
omits the request key.

`PolicyModelGateway` enforces a fresh policy check for each selected completion
or stream and executes only that selected model; it does not automatically
execute fallback chains. Health, cost, locality, region, and approval metadata
remain trusted application configuration and must be authenticated and
refreshed by the host. The lower-level provider registry is private to the AI
crate so application code cannot bypass gateway policy through it.
