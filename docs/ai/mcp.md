# MCP client and server

AXVORA uses the official Rust `rmcp` SDK, pinned to 3.12.1. The SDK owns JSON-RPC,
protocol lifecycle and negotiation, capability contracts, typed tool/resource/
prompt requests and results, notifications, pagination, cancellation, progress,
and structured tool output. AXVORA re-exports the SDK contracts; it does not
maintain a parallel MCP protocol implementation.

## Optional features

| Feature | Enables |
|---|---|
| `mcp` | SDK client/server contracts and protocol types |
| `mcp-stdio` | SDK stdio server transport and child-process client transport |
| `mcp-streamable-http` | SDK Streamable HTTP client and server transports with rustls |

The `axvora` facade exposes these as `ai-mcp`, `ai-mcp-stdio`, and
`ai-mcp-streamable-http`. None are enabled by default. Each transport can be
compiled independently. OAuth, legacy HTTP+SSE, local-only SDK mode, and
experimental protocol extensions remain disabled.

## Protocol and lifecycle

This adapter explicitly supports MCP protocol versions `2025-11-25` and
`2026-07-28`, using the corresponding official SDK constants. A local duplex
transport test verifies initialization negotiation with `2025-11-25`; the
version catalog test confirms both pinned revisions are known to rmcp 3.12.1.
Local integration tests negotiate with the official SDK over a child process's
stdio and a loopback Streamable HTTP endpoint, then list and call tools. Both
ends use the same SDK. Third-party interoperability, authentication and TLS
remain unverified. Run `cargo test -p axvora-ai --features mcp-stdio,mcp-streamable-http --test mcp_stdio --test mcp_streamable_http`.

The upstream [stdio client example](https://github.com/modelcontextprotocol/rust-sdk/blob/f68d901718a0df0d05ac8d205bc883d93f09aa3e/examples/clients/src/git_stdio.rs) and
[HTTP server example](https://github.com/modelcontextprotocol/rust-sdk/blob/f68d901718a0df0d05ac8d205bc883d93f09aa3e/examples/servers/src/counter_streamhttp.rs)
were inspected at the pinned SDK commit.

Services can implement the SDK's `ServerHandler` directly or use the optional
`tools-mcp` adapter documented in [the tool registry guide](tools.md). The
adapter exposes only explicitly registered and marked tools, paginated in
bounded pages of 100. AXVORA does not
derive tools, resources, prompts, or schemas from REST routes or database
tables. Apply principal, tenant, resource, approval, destination, and
output-size policy in the application/service boundary. Treat peer-provided
schemas, descriptions, arguments, resources, and results as untrusted.

The SDK provides transport-level framing, protocol errors, cancellation,
notifications, and shutdown behavior. These transport features do not replace
AXVORA authorization, per-service resource budgets, or a product-specific
maximum output size. The tool adapter uses a host-provided principal resolver
and security service; it does not supply authentication, durable audit,
downstream idempotency, external endpoint destination policy, or persisted
contract review history.
