# AI repository instructions

- Treat model, tool, protocol, and provider output as untrusted input.
- Enforce authorization and tenant scope before tool execution and persistence.
- Keep prompts, credentials, memory content, and provider responses out of logs by default.
- Bound tokens, tool calls, memory queries, payloads, and retry behavior.
- Preserve opt-in features and validate offline contract behavior without live providers.
