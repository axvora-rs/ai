# Reproducible AI evaluation

Enable `axvora-ai/evaluation` to score deterministic, versioned observations.
An observation stores a SHA-256 input fingerprint, expected source IDs,
captured retrieval/citation IDs, and optional measured latency and cost. It
never stores prompt text or retrieved content. The evaluator computes
micro-averaged retrieval precision/recall and citation precision, retains each
case's captured evidence, and emits dataset/result SHA-256 digests in a
serializable report.

Latency and cost are included only when every case has a captured value.
Estimated and provider-reported costs remain separate and use integer
micro-US-dollars. No price or model-generated score is inferred. Empty
retrieval/citation denominators score as 1.0; this convention is explicit in
the implementation and fixture.

The dedicated `ai-evaluation` gate combines the evaluator's deterministic
fixture with existing structured-output, tool-authorization, memory-tenancy,
retrieval-access, and AI-workflow suites. These tests are deterministic
acceptance evidence; any later stochastic model evaluation must be reported
separately with captured input, output, model identity, and run metadata.
