//! Deterministic evaluations over captured, synthetic-safe AI observations.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_CASES: usize = 1_000;
const MAX_SOURCE_IDS_PER_CASE: usize = 1_000;
const MAX_SOURCE_IDS_TOTAL: usize = 100_000;
const MAX_SOURCE_BYTES_TOTAL: usize = 2 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;

/// One captured evaluation observation. Store only a one-way hash of the input,
/// never prompt or retrieved content.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EvaluationObservation {
    /// Stable case identifier within a dataset.
    pub case_id: String,
    /// SHA-256 of the exact input used to obtain this captured result.
    pub input_sha256: String,
    /// Source IDs judged relevant by the deterministic fixture author.
    pub expected_relevant_sources: BTreeSet<String>,
    /// Source IDs returned by the retrieval implementation.
    pub retrieved_sources: Vec<String>,
    /// Source IDs cited by the generated answer.
    pub cited_sources: Vec<String>,
    /// Captured end-to-end operation latency, when available.
    pub latency_micros: Option<u64>,
    /// Captured estimated cost in integer micro-US-dollars, when available.
    pub estimated_cost_microusd: Option<u64>,
    /// Captured provider-reported cost in integer micro-US-dollars, when available.
    pub provider_reported_cost_microusd: Option<u64>,
}

/// Immutable, versioned dataset of deterministic observations.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EvaluationDataset {
    id: String,
    version: u32,
    observations: Vec<EvaluationObservation>,
}

/// Aggregate deterministic retrieval and citation measures.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluationMetrics {
    /// Micro-averaged relevant retrieved sources / retrieved sources.
    pub precision: f64,
    /// Micro-averaged relevant retrieved sources / expected relevant sources.
    pub recall: f64,
    /// Micro-averaged supported citations / emitted citations.
    pub citation_precision: f64,
    /// Mean captured latency, present only when every observation has latency.
    pub mean_latency_micros: Option<f64>,
    /// Total captured estimates, present only when every observation has an estimate.
    pub estimated_cost_microusd: Option<u64>,
    /// Total provider-reported charges, present only when every observation has a value.
    pub provider_reported_cost_microusd: Option<u64>,
}

/// Per-case evidence retained with the report so aggregate scores can be audited.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EvaluationCaseResult {
    /// Stable fixture case identifier.
    pub case_id: String,
    /// SHA-256 of the exact evaluated input.
    pub input_sha256: String,
    /// Expected relevant source IDs from the fixture.
    pub expected_relevant_sources: BTreeSet<String>,
    /// Captured retrieved source IDs.
    pub retrieved_sources: Vec<String>,
    /// Captured cited source IDs.
    pub cited_sources: Vec<String>,
    /// Captured latency, if available.
    pub latency_micros: Option<u64>,
    /// Captured estimated cost in micro-US-dollars, if available.
    pub estimated_cost_microusd: Option<u64>,
    /// Captured provider-reported cost in micro-US-dollars, if available.
    pub provider_reported_cost_microusd: Option<u64>,
    /// Number of relevant sources returned.
    pub relevant_retrieved: usize,
    /// Number of citations that name a retrieved and expected source.
    pub supported_citations: usize,
}

/// Machine-readable output tied to a versioned dataset and captured results.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluationReport {
    /// Dataset identifier.
    pub dataset_id: String,
    /// Dataset revision.
    pub dataset_version: u32,
    /// SHA-256 of the canonical serialized dataset.
    pub dataset_sha256: String,
    /// SHA-256 of the canonical report serialization while this field is empty.
    pub result_sha256: String,
    /// Captured case count.
    pub case_count: usize,
    /// Deterministic metrics computed from `observations`.
    pub metrics: EvaluationMetrics,
    /// Per-case expected and captured observations.
    pub observations: Vec<EvaluationCaseResult>,
}

/// Invalid or unrecordable deterministic evaluation data.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum EvaluationError {
    /// Dataset metadata, observations, or bounds are invalid.
    #[error("invalid evaluation dataset")]
    InvalidDataset,
    /// Canonical encoding unexpectedly failed.
    #[error("evaluation data could not be encoded")]
    Encoding,
    /// A captured aggregate overflowed the supported integer range.
    #[error("evaluation latency or cost aggregate overflowed u64")]
    AggregateOverflow,
}

impl EvaluationDataset {
    /// Validates and freezes one versioned evaluation dataset.
    pub fn new(
        id: String,
        version: u32,
        observations: Vec<EvaluationObservation>,
    ) -> Result<Self, EvaluationError> {
        if !valid_identifier(&id)
            || version == 0
            || observations.is_empty()
            || observations.len() > MAX_CASES
        {
            return Err(EvaluationError::InvalidDataset);
        }

        let mut cases = BTreeSet::new();
        let mut source_ids_total = 0usize;
        let mut source_bytes_total = 0usize;
        for observation in &observations {
            if !valid_identifier(&observation.case_id)
                || !valid_digest(&observation.input_sha256)
                || !cases.insert(&observation.case_id)
                || observation.expected_relevant_sources.len() > MAX_SOURCE_IDS_PER_CASE
                || observation.retrieved_sources.len() > MAX_SOURCE_IDS_PER_CASE
                || observation.cited_sources.len() > MAX_SOURCE_IDS_PER_CASE
                || !all_valid_ids(&observation.expected_relevant_sources)
                || !all_valid_unique_ids(&observation.retrieved_sources)
                || !all_valid_unique_ids(&observation.cited_sources)
            {
                return Err(EvaluationError::InvalidDataset);
            }
            for id in observation
                .expected_relevant_sources
                .iter()
                .chain(&observation.retrieved_sources)
                .chain(&observation.cited_sources)
            {
                source_ids_total = source_ids_total
                    .checked_add(1)
                    .ok_or(EvaluationError::InvalidDataset)?;
                source_bytes_total = source_bytes_total
                    .checked_add(id.len())
                    .ok_or(EvaluationError::InvalidDataset)?;
            }
            if source_ids_total > MAX_SOURCE_IDS_TOTAL
                || source_bytes_total > MAX_SOURCE_BYTES_TOTAL
            {
                return Err(EvaluationError::InvalidDataset);
            }
        }

        Ok(Self {
            id,
            version,
            observations,
        })
    }

    /// Parses bounded JSON and routes the deserialized content through full validation.
    pub fn from_json(json: &str) -> Result<Self, EvaluationError> {
        if json.len() > MAX_JSON_BYTES {
            return Err(EvaluationError::InvalidDataset);
        }
        let raw: RawEvaluationDataset =
            serde_json::from_str(json).map_err(|_| EvaluationError::InvalidDataset)?;
        Self::new(raw.id, raw.version, raw.observations)
    }

    /// Computes reproducible micro-averaged retrieval and citation metrics.
    ///
    /// The report includes dataset and result hashes plus the exact source IDs
    /// and input fingerprints used to compute each score. It never invokes a
    /// model or treats a model judge as acceptance evidence.
    pub fn evaluate(&self) -> Result<EvaluationReport, EvaluationError> {
        let dataset_bytes = serde_json::to_vec(self).map_err(|_| EvaluationError::Encoding)?;
        let dataset_sha256 = digest(&dataset_bytes);
        let mut true_positives = 0usize;
        let mut retrieved_total = 0usize;
        let mut expected_total = 0usize;
        let mut supported_citations = 0usize;
        let mut citation_total = 0usize;
        let mut latency_total = Some(0u64);
        let mut estimated_total = Some(0u64);
        let mut provider_reported_total = Some(0u64);
        let mut results = Vec::with_capacity(self.observations.len());

        for observation in &self.observations {
            let retrieved = observation
                .retrieved_sources
                .iter()
                .collect::<BTreeSet<_>>();
            let relevant_retrieved = retrieved
                .iter()
                .filter(|source| observation.expected_relevant_sources.contains(**source))
                .count();
            let supported = observation
                .cited_sources
                .iter()
                .filter(|source| {
                    retrieved.contains(source)
                        && observation.expected_relevant_sources.contains(*source)
                })
                .count();

            true_positives += relevant_retrieved;
            retrieved_total += retrieved.len();
            expected_total += observation.expected_relevant_sources.len();
            supported_citations += supported;
            citation_total += observation.cited_sources.len();

            add_optional(&mut latency_total, observation.latency_micros)?;
            add_optional(&mut estimated_total, observation.estimated_cost_microusd)?;
            add_optional(
                &mut provider_reported_total,
                observation.provider_reported_cost_microusd,
            )?;

            results.push(EvaluationCaseResult {
                case_id: observation.case_id.clone(),
                input_sha256: observation.input_sha256.clone(),
                expected_relevant_sources: observation.expected_relevant_sources.clone(),
                retrieved_sources: observation.retrieved_sources.clone(),
                cited_sources: observation.cited_sources.clone(),
                latency_micros: observation.latency_micros,
                estimated_cost_microusd: observation.estimated_cost_microusd,
                provider_reported_cost_microusd: observation.provider_reported_cost_microusd,
                relevant_retrieved,
                supported_citations: supported,
            });
        }

        let case_count = results.len();
        let metrics = EvaluationMetrics {
            precision: ratio(true_positives, retrieved_total),
            recall: ratio(true_positives, expected_total),
            citation_precision: ratio(supported_citations, citation_total),
            mean_latency_micros: latency_total.map(|total| total as f64 / case_count as f64),
            estimated_cost_microusd: estimated_total,
            provider_reported_cost_microusd: provider_reported_total,
        };
        let mut report = EvaluationReport {
            dataset_id: self.id.clone(),
            dataset_version: self.version,
            dataset_sha256,
            result_sha256: String::new(),
            case_count,
            metrics,
            observations: results,
        };
        let report_bytes = serde_json::to_vec(&report).map_err(|_| EvaluationError::Encoding)?;
        report.result_sha256 = digest(&report_bytes);
        Ok(report)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEvaluationDataset {
    id: String,
    version: u32,
    observations: Vec<EvaluationObservation>,
}

fn add_optional(total: &mut Option<u64>, value: Option<u64>) -> Result<(), EvaluationError> {
    match (*total, value) {
        (Some(current), Some(value)) => {
            *total = Some(
                current
                    .checked_add(value)
                    .ok_or(EvaluationError::AggregateOverflow)?,
            );
        }
        _ => *total = None,
    }
    Ok(())
}

fn ratio(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        1.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn valid_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
        })
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_source_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte))
}

fn all_valid_ids(values: &BTreeSet<String>) -> bool {
    values.iter().all(|value| valid_source_id(value))
}

fn all_valid_unique_ids(values: &[String]) -> bool {
    values.iter().all(|value| valid_source_id(value))
        && values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
