# External-agent conformance and benchmark (V-DX-11)

Requirement: **V-DX-11** "AI agents get clear interfaces compact context and
verifiable tool contracts" (acceptance criteria: tool contracts are typed;
context can be bounded; tools are explicitly registered).

Executable evidence: `crates/axvora-ai/tests/external_agent_conformance.rs`.

## What is actually exercised

The test starts the real `ToolRegistryServer` on an OS-assigned loopback port
and talks to it with the official MCP client over **Streamable HTTP**. The
"external agent" is therefore a real protocol boundary (separate JSON-RPC
session over TCP), served by the same registry an application embeds.

| Criterion | Check |
|---|---|
| Tool contracts are typed | `list_tools` publishes the JSON-Schema input/output contracts; a valid call is schema-validated in and out by the registry |
| Tools are explicitly registered | only `mcp_exposed` tools are listed; a non-exposed tool and an unregistered name are denied with `Tool unavailable`; registrations are immutable by ID |
| Context can be bounded | the tool catalog is paginated at 100 entries per page; arguments over `max_input_bytes` and results over `max_output_bytes` are rejected before/after the handler |
| Verifiable exchange | audit records contain only the tool ID, principal/tenant identifiers, phase, and the SHA-256 argument digest; raw argument values never appear |

Invalid arguments (wrong type, missing required field, unknown property) are
rejected before the handler runs; the handler invocation counter proves it.

## Benchmark

Deterministic workload: one registered read-only tool, fixed argument, 10 warmup
calls, 100 measured sequential calls, each result asserted. The test prints one
machine-readable line:

```
AGENT_INTEROP_BENCHMARK_RESULT {"checks":{...},"environment":{...},"iterations":100,...}
```

Measured on 2026-12-23 (single run, not a statistical claim):

```json
{
  "scope": "protocol-level external agent: MCP Streamable HTTP over loopback; no LLM",
  "warmup": 10,
  "iterations": 100,
  "latency_us": { "min": 621, "p50": 724, "p95": 1889, "max": 2265, "mean": 848 },
  "throughput_per_sec": 1175.3,
  "environment": {
    "os": "macos",
    "arch": "aarch64",
    "logical_cpus": 18,
    "cpu": "Apple M5 Max",
    "rustc": "rustc 1.100.1 (20ddd0171 2026-11-25)",
    "axvora_ai": "0.0.1",
    "mcp_protocol": "2025-11-25"
  }
}
```

The test asserts only generous ceilings (p95 < 1 s, throughput > 5 calls/s) so
it detects hangs or pathological regressions without flaking on shared CI.

## Run

```sh
cargo test -p axvora-ai --features tools-mcp,mcp-streamable-http \
  --test external_agent_conformance
# benchmark line:
cargo test -p axvora-ai --features tools-mcp,mcp-streamable-http \
  --test external_agent_conformance mcp_agent_loop_benchmark -- --nocapture
```

## What is not verified

- **No real third-party agent.** The peer is this repository's MCP server, not
  an independently implemented external agent.
- **No real LLM.** Nothing here simulates or calls a language model; model
  decisions are out of scope. Agent-level token/context budgets are covered
  separately by `tests/agent_budgets.rs` with a scripted model, and live
  provider behavior is opt-in and ignored by default.
- **A2A is not exercised end to end.** `tests/protocol_conformance.rs` covers
  the official Agent Card types and endpoint policy only; no A2A task exchange
  against a running peer is measured here.
- Latency numbers are machine-specific; the fixture is deterministic, the
  timing is not.
