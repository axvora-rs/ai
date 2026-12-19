# Bounded AI agent runtime

The optional agents crate feature (facade: ai-agents) composes the existing
policy-enforcing model gateway, the explicit tool registry, caller identity, and an
application-owned checkpoint store. Model calls pass through the public
`PolicyModelGateway`; agent code does not become a mandatory runtime dependency.

An agent has trusted instructions, a selected ModelId, a final JSON Schema,
and explicit limits for model steps, tool calls, output tokens, context bytes,
and wall-clock duration. Model output must be a strict JSON decision, either
{"kind":"final","output":{"answer":"..."}} or
{"kind":"tool","tool_id":"service:action/v1","arguments":{}}.

The model's tool proposal is untrusted. The registry validates its arguments,
permissions, tenant, approval, idempotency and audit policy before a handler
runs. Mutating tools must require approval and idempotency. The run pauses with
the exact proposed tool and arguments; resuming requires the same principal,
model, input and context plus an approval artifact verified by the application's
ToolSecurity implementation. The runtime generates a deterministic
run/action idempotency key so the application handler can deduplicate retries.

The application must provide an AgentCheckpointStore whose compare-and-set
is atomic and durable for production use. Loads and writes are scoped by the
authenticated principal and tenant, and the checkpoint binds both identities.
Before a tool is invoked, the runtime persists an Executing state. Before each
provider call, it persists a ModelCallInFlight state. A timeout, cancellation,
provider error, or checkpoint failure after dispatch may still follow a
billable provider operation, so automatic resume returns RecoveryRequired
until the application reconciles the call; the current provider contract has
no idempotency key. A successful response is saved as ModelResponseReady, then
interpreted from that checkpoint after restart without another provider call.
It returns to Ready only after a tool result is stored or the run completes.
If tool execution or checkpointing fails after the
Executing state, automatic resume also refuses to replay the side effect;
operators must reconcile its outcome. Completed runs return their stored
result on duplicate requests. Checkpoints contain conversation and tool-result
data. No persistent
checkpoint store is selected by default; applications that opt into a durable
provider must enforce classification, encryption, tenant isolation, retention,
export and deletion.

Applications may attach an AgentContextProvider to assemble authorized
retrieval or deterministic context. Its output is serialized as untrusted
context and bounded before being sent to a model. AXVORA does not provide a
retrieval backend here; RAG integration remains a separate capability slice.
Provider-reported usage is used when available; when usage is absent, the
requested output-token ceiling is charged. Provider token reports are trusted
for accounting, and input token counts cannot be enforced before a provider
responds.

Run the deterministic authorization, approval, budget, cancellation and
recovery integration tests with:

    cargo nextest run -p axvora-ai --features agents --test agent_budgets

## Bounded multi-agent orchestration

The optional `multi-agent` feature (facade: `ai-multi-agent`) provides one
deterministic DAG scheduler for sequential, parallel, supervisor/worker,
specialist, handoff, evaluator, and application-defined graph plans. Each node
gets only completed dependency outputs and the originating principal with
permissions intersected against the node's requested grant. The scheduler
enforces a total deadline, maximum payload size, graph depth and step count,
bounded live concurrency, and per-wave token and cost reservations. It does not retry failed
delegations. Its returned trace contains node/agent identifiers, terminal
status, usage, and duration; it omits prompts, outputs, tenants, and grants.

`AgentDelegate` is the adapter boundary for local agents and remote A2A agents.
Reported token and cost usage is checked against the reservation after each
delegate returns, so remote providers must enforce the budget they receive.
Checkpointing and safe recovery for individual `Agent` runs remain the
application's `AgentCheckpointStore` responsibility.
