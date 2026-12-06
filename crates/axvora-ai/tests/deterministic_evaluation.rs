use std::collections::BTreeSet;

use axvora_ai::evaluation::{EvaluationDataset, EvaluationObservation};

fn observation(
    id: &str,
    expected: &[&str],
    retrieved: &[&str],
    citations: &[&str],
) -> EvaluationObservation {
    EvaluationObservation {
        case_id: id.to_owned(),
        input_sha256: "a".repeat(64),
        expected_relevant_sources: expected.iter().map(|value| (*value).to_owned()).collect(),
        retrieved_sources: retrieved.iter().map(|value| (*value).to_owned()).collect(),
        cited_sources: citations.iter().map(|value| (*value).to_owned()).collect(),
        latency_micros: None,
        estimated_cost_microusd: None,
        provider_reported_cost_microusd: None,
    }
}

#[test]
fn evaluation_report_reproduces_captured_retrieval_and_citation_metrics() {
    let dataset = EvaluationDataset::from_json(include_str!("fixtures/ai-rag-synthetic-v1.json"))
        .unwrap_or_else(|error| panic!("captured synthetic dataset is valid: {error}"));

    let report = dataset
        .evaluate()
        .unwrap_or_else(|error| panic!("evaluation succeeds: {error}"));
    assert_eq!(report.metrics.precision, 0.5);
    assert_eq!(report.metrics.recall, 0.5);
    assert_eq!(report.metrics.citation_precision, 0.5);
    assert_eq!(report.dataset_id, "synthetic-rag");
    assert_eq!(report.observations.len(), 1);
    assert_eq!(report.metrics.mean_latency_micros, Some(120_000.0));
    assert_eq!(report.metrics.estimated_cost_microusd, Some(750));
    assert_eq!(report.metrics.provider_reported_cost_microusd, Some(800));
    assert_eq!(
        report.observations[0].input_sha256,
        "96c265b2fa2485b8f514de42f6cb30139e65ade8915d04ce825a9b055b8eead4"
    );
    assert_eq!(
        report.observations[0].retrieved_sources,
        ["source-a", "source-c"]
    );
    assert_eq!(
        report,
        dataset
            .evaluate()
            .unwrap_or_else(|error| panic!("evaluation is deterministic: {error}"))
    );
}

#[test]
fn empty_retrieval_and_citation_sets_are_scored_without_nan() {
    let dataset = EvaluationDataset::new(
        "synthetic-empty".to_owned(),
        1,
        vec![observation("case-empty", &[], &[], &[])],
    )
    .unwrap_or_else(|error| panic!("empty expected set is valid: {error}"));

    let report = dataset
        .evaluate()
        .unwrap_or_else(|error| panic!("evaluation succeeds: {error}"));
    assert_eq!(report.metrics.precision, 1.0);
    assert_eq!(report.metrics.recall, 1.0);
    assert_eq!(report.metrics.citation_precision, 1.0);
}

#[test]
fn evaluation_rejects_malformed_input_hashes_and_duplicate_source_ids() {
    let mut invalid = observation("case-1", &["source-a"], &["source-a"], &["source-a"]);
    invalid.input_sha256 = "not-a-hash".to_owned();
    assert!(EvaluationDataset::new("bad".to_owned(), 1, vec![invalid]).is_err());

    let mut duplicate = observation("case-1", &["source-a"], &["source-a"], &["source-a"]);
    duplicate.expected_relevant_sources = BTreeSet::from(["source-a".to_owned()]);
    duplicate.retrieved_sources.push("source-a".to_owned());
    assert!(EvaluationDataset::new("bad".to_owned(), 1, vec![duplicate]).is_err());
}

#[test]
fn json_loading_applies_constructor_validation_and_input_size_limits() {
    assert!(
        EvaluationDataset::from_json(r#"{"id":"empty","version":1,"observations":[]}"#).is_err()
    );

    let oversized = " ".repeat(4 * 1024 * 1024 + 1);
    assert!(EvaluationDataset::from_json(&oversized).is_err());
}

#[test]
fn aggregate_overflow_is_reported_instead_of_saturating() {
    let mut first = observation("case-1", &["source-a"], &["source-a"], &["source-a"]);
    first.latency_micros = Some(u64::MAX);
    let mut second = observation("case-2", &["source-a"], &["source-a"], &["source-a"]);
    second.latency_micros = Some(1);
    let dataset = EvaluationDataset::new("overflow".to_owned(), 1, vec![first, second])
        .unwrap_or_else(|error| panic!("bounded input is valid: {error}"));

    assert!(matches!(
        dataset.evaluate(),
        Err(axvora_ai::evaluation::EvaluationError::AggregateOverflow)
    ));
}
