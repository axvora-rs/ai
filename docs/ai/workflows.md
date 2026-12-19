# Durable AI workflows

`axvora-ai/workflows` composes bounded agent runs with `axvora-jobs` and
`axvora-workflow`. It provides a versioned queue envelope, a deterministic
state graph, a host-owned request resolver, progress reporting, and cooperative
cancellation. Enable the facade with `ai-workflows`.

## Data and identity boundaries

Queue payloads contain the workflow version, stable run ID, tenant and
principal IDs, an opaque request reference, an idempotency key equal to the run
ID, and a bounded retry count. They never contain prompt text. The application
must persist the actual request in an access-controlled store and implement
`AgentRequestResolver::resolve` so it checks current ownership and provenance.
The executor rejects any resolved request whose run ID, tenant, or principal
does not match the queue envelope.

The existing agent checkpoint store remains responsible for resumable model
and tool steps. The run ID binds queue retries to that checkpoint identity.
Before a model call, the agent persists `ModelCallInFlight`; a timeout,
cancellation, provider error, or persistence failure after dispatch leaves the
run in `RecoveryRequired` on retry. A successful response is durably stored as
`ModelResponseReady` and interpreted after restart without another provider
call. The current provider contract has no idempotency key, so ambiguous calls
require application reconciliation rather than an automatic second billable
call. External tool effects also need an
explicit idempotency strategy; ambiguous outcomes must not be replayed.

## State and cancellation

The workflow definition keeps transitions deterministic: queued runs start,
pause for exact-action approval, resume, retry after failure, or reach a
terminal completed/cancelled state. A model decision does not itself mutate
workflow state; the host applies the corresponding transition after validating
the result and authorization.

Job workers expose percentage progress and a cancellation token to handlers.
Queue cancellation is observed by polling the selected queue every 100 ms.
Cancellation is cooperative: it signals the handler and drops the in-flight
future. Applications must not treat a cancelled future as proof that a remote
provider or external side effect did no work.

## Persistence and limits

The workflow instance/history repository, request store, approval authentication,
and checkpoint persistence are application-owned. `axvora-jobs` supplies
memory and SQL queue adapters; use a durable SQL adapter for persisted jobs.
SQL feature compilation and local SQLite tests do not establish conformance to
a live PostgreSQL or MySQL server. The library does not claim that every job
retry is safe for billable model calls or non-idempotent tools.

See [AI agents](agents.md), [AI security](security.md), and the
[compatibility matrix](compatibility-matrix.md).
