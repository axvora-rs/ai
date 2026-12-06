# AI CLI diagnostics

Build the CLI with `--features ai-config` to enable the read-only AI command:

```sh
cargo run -p axvora-cli --features ai-config -- ai status --file axvora.toml --json
```

`ai status` validates the AI settings and selected profile structure and reports configured
provider and model identifiers, routing policy, agent limits, MCP transports
and exposed tool IDs, retrieval and memory settings, privacy policy, budgets,
and whether credentials are referenced. JSON is intended for automation; omit
`--json` for a concise text summary.

The command does not instantiate providers, start external processes, send
prompts, resolve AI credential references, resolve database or remote-service
environment references, or write memory. Its diagnostics explicitly report
that runtime activation and credential loading were not performed. A
successful status proves AI configuration validity only; it does not prove
unrelated service/database configuration validity, provider availability, or
runtime readiness. Use `axvora config check` to validate the full application
configuration.
