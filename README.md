<div align="center">

# AXVORA AI

**Optional provider-neutral AI contracts for AXVORA.**

[![crates.io](https://img.shields.io/crates/v/axvora-ai?style=flat-square)](https://crates.io/crates/axvora-ai)
[![docs.rs](https://img.shields.io/docsrs/axvora-ai?style=flat-square)](https://docs.rs/axvora-ai)
[![License](https://img.shields.io/badge/License-Apache%202.0-2563eb?style=flat-square)](LICENSE)
[![MSRV](https://img.shields.io/badge/MSRV-1.94-d97706?style=flat-square)](Cargo.toml)

[Framework](https://github.com/axvora-rs/axvora) · [Examples](https://github.com/axvora-rs/integration) · [AI docs](docs/ai/) · [Implementation status](https://github.com/axvora-rs/axvora/blob/master/docs/implementation-status.md)

</div>

---

Optional provider-neutral AI contracts for AXVORA, with opt-in model providers, tools, MCP, agents, retrieval, memory, and A2A protocols. Provider calls and external service access are not required for local contract tests.

## Install (pin 0.2.1 explicitly)

```toml
[dependencies]
axvora-ai = "0.2.1"
```

Requires Rust 1.94 or newer. Pre-1.0: APIs may change between minor releases.
The authoritative ecosystem line is `0.2.1`; pin it explicitly — a bare
`cargo add` resolves the historical `0.2.0` artifact, a premature release kept
only for transparency. Until `0.2.1` is published (publication requires
separate authorization), pin the Git revision. This checkout's history carries
the local `v0.0.1` tag; see [CHANGELOG.md](CHANGELOG.md) and the
[version policy](https://github.com/axvora-rs/axvora/blob/master/docs/version-policy.md)
(branch `master`, unreleased).

Optional features include: `agents`, `multi-agent`, `a2a` / `a2a-client` / `a2a-server`, `mcp` / `mcp-stdio` / `mcp-streamable-http`, `tools` / `tools-mcp`, `plugin-process`, `plugin-wasm`, `embeddings`, `retrieval`, `vector`, `memory` (`memory-sqlite`, `memory-postgres`, `memory-privacy`), `prompts`, `structured-output`, `workflows`, `evaluation`, `telemetry`, `provider-openai`, `provider-ollama`. The `provider-unsloth` feature is available in the 0.2.1 line.

> Verification level: deterministic fixtures and provider conformance tests. No live vendor inference is claimed; see the [implementation status](https://github.com/axvora-rs/axvora/blob/master/docs/implementation-status.md).

## Local ecosystem build

The ecosystem root Cargo configuration patches the git-pinned jobs, workflow, and tenancy dependencies to local repositories for cross-repository development. All provider and protocol features remain opt-in.

## Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo doc --workspace --no-deps
```

## Support & community

- Questions and ideas: [GitHub Discussions on axvora](https://github.com/axvora-rs/axvora/discussions)
- Bugs and docs fixes: reporting guidance in the [axvora repository](https://github.com/axvora-rs/axvora/blob/master/CONTRIBUTING.md#reporting-bugs); please check the repository-local `AGENTS.md` and the [contribution guide](https://github.com/axvora-rs/axvora/blob/master/CONTRIBUTING.md) first.
- Security issues: follow the [security policy](https://github.com/axvora-rs/axvora/blob/master/SECURITY.md); do not open a public issue with exploit details.

## License

Apache-2.0. See [LICENSE](LICENSE).

## Release notes

See [CHANGELOG.md](CHANGELOG.md) for version changes.
