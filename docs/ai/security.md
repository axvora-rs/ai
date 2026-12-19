# AI security boundaries

AI model responses, MCP data, retrieved context and tool output are untrusted.
They cannot supply identity, tenant scope, permissions or approval decisions.
Resolve principals from authenticated application state and enforce access in
the tool registry, data service and retrieval provider.

The public `PolicyModelGateway` checks provider allowlists, trusted data
classification, locality, region, health and resource ranking constraints
before each call. Candidate metadata is trusted deployment configuration;
applications must protect its source and refresh dynamic health/region data.

The AI tool runtime validates schemas and resource limits before use-case
handlers run. A host-supplied authorizer cryptographically verifies approval
tokens and binds them to the principal, exact tool, argument digest and expiry. Audit providers should
record identifiers and digests without storing prompts, arguments, credentials
or approval artifacts. Outbound provider and external-tool endpoints require
independent destination validation, TLS, timeouts and safe redirect policy.

Agent checkpoints may contain sensitive context and tool results. The
application-owned checkpoint store must enforce tenant isolation, encryption,
retention, atomic compare-and-set and access controls. An Executing checkpoint
is treated as an ambiguous side effect and is never automatically replayed.
This reduces duplicate execution risk but requires the application to
reconcile uncertain outcomes.

These controls are implementation boundaries, not a claim that prompt
injection is eliminated or formal OWASP ASVS compliance has been achieved.
