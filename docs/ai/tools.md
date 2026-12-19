# AI tool registry

`axvora-ai/tools` provides an explicit, immutable registry for service-owned
use cases. Each tool has a namespace, name and major version; input and output
JSON Schemas; the owning service; permissions; tenant scope; side-effect and
approval policy; audit and idempotency policy; and input, output and duration
limits. Schemas compile at registration, and registration rejects duplicate
ids. Input and output contracts are object schemas so they map safely to MCP.
State-changing tools are rejected unless approval, required audit, and
mandatory idempotency keys are all configured.

Before a handler runs, the registry checks the principal's permissions and
tenant context, approval presence, idempotency requirements, input size and
schema, then invokes the application's `ToolSecurity` authorizer. The host
must resolve principals from authenticated transport state and implement
cryptographic approval-token verification, exact tool/argument/principal
binding, expiry checks, durable audit storage and any downstream idempotency
store. The library passes the immutable descriptor and argument digest to that
verifier; it does not mint or sign approval tokens.
Arguments, approvals and provider secrets are not included in audit events.
Approval tokens also redact their contents from Rust `Debug` output.
Output size and schema are checked before results are returned. Execution
observes host cancellation and the configured deadline; handlers also receive
the cancellation token so they can stop nested work.

## MCP exposure

With `tools-mcp` (or facade feature `ai-tools-mcp`), `ToolRegistryServer`
implements the official `rmcp::ServerHandler`. It lists and invokes only
descriptors explicitly marked `mcp_exposed`. The host supplies a
`ToolPrincipalResolver`; request arguments and model text are never treated as
identity or permission grants. Handler errors are returned with generic text.
No REST route, database table or unmarked local tool is exposed automatically.

The registry accepts application handlers, including adapters that call
external tools, but does not yet provide a remote-tool catalog, destination
policy or managed idempotency store. The hosting application must implement
those boundaries. `descriptor_digest` supplies a deterministic contract digest
for review catalogs; deployment governance must reject schema or permission
changes under an existing version. This crate does not persist that history.

The integration test `tool_authorization` exercises the official SDK over a
bounded duplex transport, verifies only explicit tools appear, and checks both
authorized and denied calls. Run it with:

```sh
cargo nextest run -p axvora-ai --features tools-mcp --test tool_authorization
```
