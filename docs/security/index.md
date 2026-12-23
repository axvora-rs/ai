# Security documentation (`docs/security/`)

## Purpose and scope

This section covers the security boundary of the `axvora-ai` capability:
assets, trust boundaries, threats, implemented controls, and residual risk. It
is the L2 index for security material in this repository.

## Authority

The [AI threat model](threat-model.md) is the authoritative security boundary
document for this repository. It does not replace the crate's implementation or
the coordinator's ecosystem-wide security policy.

## Documents

- [`threat-model.md`](threat-model.md) - assets, trust boundaries, STRIDE
  threats with implemented controls and evidence, and residual risks. Reviewed
  2026-12-22.

## Related standards and documents

- [`../ai/security.md`](../ai/security.md) - the implemented AI security
  boundaries and their explicit limits (prompt injection is reduced, not
  eliminated; no OWASP ASVS compliance is claimed).
- [`../ai/privacy.md`](../ai/privacy.md) - data classification, provider
  approval, and what must not be logged.
- [`../ai/memory.md`](../ai/memory.md) and
  [`../ai/workflows.md`](../ai/workflows.md) - persistence, tenant isolation,
  and ambiguous-side-effect handling.
- [`../../AGENTS.md`](../../AGENTS.md) - repository rules for treating model,
  tool, protocol, and provider output as untrusted.
- [`../../SECURITY.md`](../../SECURITY.md) - vulnerability reporting and the
  dependency exception register (RUSTSEC-2026-0543, expires 2027-01-05).
- Coordinator security policy lives in the coordinator documentation layer
  (`docs/security/` of the AXVORA ecosystem root) and is not published as a
  standalone repository, so it is referenced by name rather than URL (DA-N9).

## Verification sources

Test names cited by the threat model's evidence column live in
`crates/axvora-ai/tests/` and `crates/axvora-ai/src/`, for example:

- `memory_isolation` - `crates/axvora-ai/tests/memory_isolation.rs`
- `memory_privacy` - `crates/axvora-ai/tests/memory_privacy.rs`
- `retrieval_authorization` - `crates/axvora-ai/tests/retrieval_authorization.rs`
- `protocol_conformance` - `crates/axvora-ai/tests/protocol_conformance.rs`
- `tool_authorization` - `crates/axvora-ai/tests/tool_authorization.rs`

See [`../implementation-status.md`](../implementation-status.md) for per-capability
verification status. The threat model's residual risks remain open: prompt
injection is not eliminated, checkpoint durability is application-owned, and
input tokens cannot be bounded before a provider responds.
