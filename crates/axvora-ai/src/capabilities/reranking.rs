use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl};

use super::{MAX_PROMPT_BYTES, MAX_RERANK_DOCUMENTS};

/// One candidate document for a reranking request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RerankDocument {
    /// Caller-owned stable ID; not interpreted as a path or URL.
    pub id: String,
    /// Candidate text to compare with the query.
    pub text: String,
}

/// One relevance result from a reranking model.
#[derive(Clone, Debug, PartialEq)]
pub struct RankedDocument {
    /// ID of the submitted candidate.
    id: String,
    /// Model relevance score, where higher values rank ahead.
    score: f32,
}

impl RankedDocument {
    /// Validates a ranked candidate ID and finite score.
    pub fn new(id: impl Into<String>, score: f32) -> Result<Self, ModelError> {
        let id = id.into();
        if id.is_empty() || id.len() > 256 || !score.is_finite() {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Reranking,
            });
        }
        Ok(Self { id, score })
    }

    /// Caller-provided candidate identifier.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Relevance score; higher values rank ahead.
    pub fn score(&self) -> f32 {
        self.score
    }
}

/// A request to rank bounded candidate documents against a query.
#[derive(Clone)]
pub struct RerankRequest {
    /// Query being matched against the candidates.
    query: String,
    /// Candidate documents in caller-provided order.
    documents: Vec<RerankDocument>,
    /// Maximum number of results to return; `None` means all candidates.
    top_n: Option<usize>,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl RerankRequest {
    /// Validates candidate count, text sizes, identifiers and result limit.
    pub fn new(
        query: String,
        documents: Vec<RerankDocument>,
        top_n: Option<usize>,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if query.is_empty()
            || query.len() > MAX_PROMPT_BYTES
            || documents.is_empty()
            || documents.len() > MAX_RERANK_DOCUMENTS
            || documents.iter().any(|document| {
                document.id.is_empty()
                    || document.id.len() > 256
                    || document.text.is_empty()
                    || document.text.len() > MAX_PROMPT_BYTES
            })
            || documents
                .iter()
                .map(|document| document.text.len())
                .sum::<usize>()
                > 16 * 1_048_576
            || documents
                .iter()
                .map(|document| document.id.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != documents.len()
            || top_n.is_some_and(|limit| limit == 0 || limit > documents.len())
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Reranking,
            });
        }
        Ok(Self {
            query,
            documents,
            top_n,
            control,
        })
    }

    /// Query being compared with the submitted candidates.
    pub fn query(&self) -> &str {
        &self.query
    }
    /// Caller-provided candidates in original order.
    pub fn documents(&self) -> &[RerankDocument] {
        &self.documents
    }
    /// Maximum result count requested by the caller.
    pub fn top_n(&self) -> Option<usize> {
        self.top_n
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// Result of one reranking request.
#[derive(Clone, Debug, PartialEq)]
pub struct RerankResponse {
    /// Ranked candidate IDs and their relevance scores.
    results: Vec<RankedDocument>,
}

impl RerankResponse {
    /// Validates that result IDs are unique and scores are finite.
    pub fn new(results: Vec<RankedDocument>) -> Result<Self, ModelError> {
        if results.len() > MAX_RERANK_DOCUMENTS
            || results.iter().any(|result| {
                result.id.is_empty() || result.id.len() > 256 || !result.score.is_finite()
            })
            || results
                .iter()
                .map(|result| result.id.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != results.len()
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Reranking,
            });
        }
        Ok(Self { results })
    }

    /// Ranked candidate results.
    pub fn results(&self) -> &[RankedDocument] {
        &self.results
    }

    /// Validates result count and candidate membership against the submitted request.
    pub fn validate_for(&self, request: &RerankRequest) -> Result<(), ModelError> {
        let candidate_ids = request
            .documents
            .iter()
            .map(|document| document.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if self.results.len() > request.top_n.unwrap_or(request.documents.len())
            || self
                .results
                .iter()
                .any(|result| !candidate_ids.contains(result.id.as_str()))
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Reranking,
            });
        }
        Ok(())
    }
}

/// A model that ranks candidate documents.
#[async_trait]
pub trait RerankingModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Ranks the submitted documents; implementations must validate output against the request.
    async fn rerank(&self, request: RerankRequest) -> Result<RerankResponse, ModelError>;
}
