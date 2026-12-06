# AI data privacy and provider selection

Assign `DataClassification` in trusted application code before sending data to
the AI layer. Provider output, prompt text, and caller-controlled metadata must
not set or weaken this value.

Each `RouteCandidate` carries a `ProviderApproval` that lists the classifications
it may receive and whether it is restricted to local operation. `RoutingPolicy`
also requires an explicit provider allowlist; an empty list denies all
candidates. Restricted input is local-only by default. Region, health, cost,
latency, and capability constraints are applied before a routing strategy can
rank candidates.

The routing module does not log prompts or call providers. Persist the
`RoutingDecision::audit_record()` projection and other bounded, non-sensitive
metadata; never serialize or log the execution decision's idempotency key.
Keep provider credentials in the selected adapter's secret source. Locality and
classification approvals are configuration assertions and must be reviewed
against the actual deployment boundary.

`PolicyModelGateway` enforces the route policy for each model call. Tool
permissions are enforced separately by `ToolRegistry` and host-provided
`ToolSecurity`; retrieval checks tenant/resource authorization before loading
content; memory applies tenant/principal scope, retention, and sensitivity
policy. These boundaries do not automatically configure the application's
checkpoint, logging, export, or external-service retention policies.

The optional [AI memory service](memory.md) adds explicit tenant/principal
scopes, short default retention, and deny-by-default personal and sensitive
storage. Applications supply trusted classifications and scopes. Agent
checkpoints remain application-owned and require an explicit persistence
provider; they may contain prompts and tool results.
