# Agent2Agent (A2A) protocol

AXVORA uses the official A2A Rust SDK packages from `a2aproject/a2a-rs`, pinned
to the A2A 1.0 line. The Apache-2.0 SDK owns Agent Card, task, message, artifact,
JSON-RPC, HTTP+JSON and streaming contracts. AXVORA does not maintain a parallel
A2A wire format.

## Optional features

| Feature | Surface |
|---|---|
| `a2a` | Official A2A v1 protocol types and endpoint policy |
| `a2a-client` | Official async client with JSON-RPC/HTTP+JSON negotiation and rustls |
| `a2a-server` | Official A2A server contracts and Axum protocol routers |
| `multi-agent` | Bounded local/remote delegation scheduler |

The facade exposes matching `ai-a2a`, `ai-a2a-client`, and `ai-a2a-server`
features. These dependencies are optional; applications that do not enable A2A
do not compile its SDK, HTTP client, protobuf, or server stack.

## Endpoint and identity policy

Before client transport negotiation, `AgentEndpointPolicy` checks every card
interface for protocol version 1.0, a supported JSON-RPC or HTTP+JSON binding,
HTTPS (or explicitly enabled loopback HTTP), and an application allowlisted
host. URL userinfo, query strings, and fragments are rejected. The adapter does
not resolve DNS itself; hosts in the allowlist must be controlled by the
application. Construct the policy with an explicit request timeout; it bounds
connection establishment and the complete outbound HTTP request and response.
Dropping the request future cancels the pending connection. Supply A2A
authentication with the official SDK call interceptors and host-managed secret
sources. Never forward a model-proposed URL or trust identity/tenant values
from an Agent Card.

The optional server SDK provides protocol routers and an `AgentExecutor`
contract. The hosting application must configure `RequestAuthorizer`, tenant
isolation, task storage, TLS, body/rate limits, and lifecycle. Do not mount an
unauthenticated default handler in production. A2A represents independent
agents and durable tasks; MCP remains the boundary for explicitly registered
application tools.

## Limits and verification

The orchestration scheduler bounds graph depth, node count, live concurrency,
total time, tokens, and reported cost; its local/remote adapter receives the
reserved per-invocation budget. The adapter checks reported usage after return,
so this cannot cap spend already incurred by an external agent. Failed calls
are not automatically retried. Push notification callbacks, gRPC, SLIMRPC,
arbitrary discovery, and automatic endpoint enrollment are not enabled.

The local conformance fixture deserializes an official A2A 1.0 Agent Card and
the endpoint-policy tests cover host allowlisting, HTTPS/loopback policy, URL
userinfo, version, and binding rejection. A stalled loopback server verifies
that the configured client deadline is enforced. Feature checks cover the
independent types, client, server, and combined facade surfaces. No external
A2A server or live credential flow has been exercised.
