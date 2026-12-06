# AI observability

AI telemetry is optional at both compile time and runtime. Enable the
`axvora-ai/telemetry` Cargo feature and call
`PolicyModelGateway::enable_telemetry()` after registering reviewed models.
The gateway records GenAI request counts, call duration, streaming
time-to-first-token, provider-reported token usage, and success or failure
spans through the application's global OpenTelemetry providers. Obtain its
`operation_telemetry()` handle and pass clones to `ModelRouter`,
`ToolRegistry`, `RetrievalService`, and `AgentBackedWorkflowExecutor` with their
`with_telemetry()` builders to record routing, tool, retrieval, and workflow
counts, durations, and outcomes. Applications that need only these operation
signals can construct `AiOperationTelemetry::new()` directly. Exporters and
provider shutdown remain application responsibilities.

Model-call telemetry attributes contain only configured provider and model
identifiers, fixed operation names, fixed outcome values, and token counts.
Operation telemetry uses only closed operation and outcome names, with no
provider-supplied or caller-supplied dimensions. The gateway
rejects telemetry configuration with more than 128 models, bounding model
label cardinality across all telemetry-enabled gateways in the process. Model
dimensions are retained for the process lifetime, so later reconfiguration
cannot exceed the same budget. Prompts, completions, tool arguments, user/tenant/message
identifiers, retrieval text, and credentials are never passed to telemetry.
Telemetry is started only after the routing policy allows a model call.

Pricing data is provider- and application-specific. `record_cost` accepts
integer micro-US-dollar observations for a configured model and labels each
value as `estimated` or `provider_reported`; AXVORA does not infer a price or
treat token usage as a bill. This canonical unit prevents incompatible
currencies or scales from aggregating together. Calls can proceed unchanged
when the feature is absent or telemetry has not been enabled. Routing
telemetry records bounded allow/deny outcomes, not candidate IDs or routing
policy details. Cost remains caller-supplied; provider billing signals are not
collected automatically.
