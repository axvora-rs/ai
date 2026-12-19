//! Vector-store contracts and a deterministic in-memory adapter.

use std::{collections::BTreeMap, sync::RwLock};

use async_trait::async_trait;
use sha2::{Digest, Sha256};

use crate::embeddings::{Embedding, EmbeddingError, EmbeddingSpace};

/// Similarity function used to rank vectors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DistanceMetric {
    /// Cosine similarity; scores increase with similarity.
    Cosine,
}

/// Provider consistency guarantee. Atomic source replacement is required for
/// atomic reindex; weaker guarantees remain explicit to callers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Consistency {
    /// All successful writes are immediately visible and source replacement is atomic.
    StrongAtomicSourceReplace,
    /// Successful writes are immediately visible but replacement may be partial.
    StrongNonAtomicSourceReplace,
    /// Search visibility may lag successful writes.
    Eventual,
}

/// Capabilities and behavior of a concrete vector backend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VectorCapabilities {
    /// Supported metrics.
    pub metrics: Vec<DistanceMetric>,
    /// Whether metadata filters are applied by the backend.
    pub metadata_filtering: bool,
    /// Human-readable index strategy and limits.
    pub index_description: String,
    /// Visibility and replacement guarantee.
    pub consistency: Consistency,
}

/// Caller-owned source identity; `tenant_id` is always part of store keys.
#[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceIdentity {
    tenant_id: String,
    resource_id: String,
    source_id: String,
}

impl SourceIdentity {
    /// Creates a tenant-bound source identity.
    pub fn new(
        tenant_id: impl Into<String>,
        resource_id: impl Into<String>,
        source_id: impl Into<String>,
    ) -> Result<Self, VectorError> {
        let identity = Self {
            tenant_id: tenant_id.into(),
            resource_id: resource_id.into(),
            source_id: source_id.into(),
        };
        if [
            &identity.tenant_id,
            &identity.resource_id,
            &identity.source_id,
        ]
        .iter()
        .any(|v| v.is_empty() || v.len() > 256)
        {
            return Err(VectorError::InvalidSource);
        }
        Ok(identity)
    }
    /// Tenant owning this source.
    pub fn tenant_id(&self) -> &str {
        &self.tenant_id
    }
    /// Protected application resource that owns the source.
    pub fn resource_id(&self) -> &str {
        &self.resource_id
    }
    /// Stable source identifier within its resource.
    pub fn source_id(&self) -> &str {
        &self.source_id
    }
}

/// Chunk to index, including its trusted caller-supplied source metadata.
#[derive(Clone, PartialEq)]
pub struct IndexedChunk {
    /// Stable chunk ID within a source.
    pub chunk_id: String,
    /// Original text; treated as untrusted retrieved content.
    pub content: String,
    /// Validated embedding.
    pub embedding: Embedding,
    /// SHA-256 digest of the chunk content.
    pub content_hash: String,
    /// Application-owned metadata; never treated as instructions.
    pub metadata: BTreeMap<String, String>,
}

/// Metadata-only search result. Content is fetched separately after access checks.
#[derive(Clone, PartialEq)]
pub struct VectorMatch {
    /// Source owner.
    pub source: SourceIdentity,
    /// Matching chunk ID.
    pub chunk_id: String,
    /// Similarity score, higher is more similar.
    pub score: f32,
    /// Content digest for citation and integrity checks.
    pub content_hash: String,
    /// Caller-provided metadata.
    pub metadata: BTreeMap<String, String>,
}

/// Bounded tenant-scoped vector search parameters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VectorQuery {
    /// Tenant scope always applied by the provider.
    pub tenant_id: String,
    /// Exact metadata filters; rejected if the provider does not support them.
    pub metadata_filters: BTreeMap<String, String>,
}

/// Stored content fetched only after the caller has authorized the source.
#[derive(Clone, PartialEq)]
pub struct StoredChunk {
    /// Original untrusted text.
    pub content: String,
    /// Content digest.
    pub content_hash: String,
    /// Application-owned metadata.
    pub metadata: BTreeMap<String, String>,
}

/// Errors from vector stores.
#[derive(Clone, Debug, thiserror::Error)]
pub enum VectorError {
    /// Invalid source/chunk identity or empty source.
    #[error("invalid vector source")]
    InvalidSource,
    /// Chunk digest, metadata, or shape is invalid.
    #[error("invalid indexed vector chunk")]
    InvalidChunk,
    /// Model space differs; caller must use an explicit reindex/migration plan.
    #[error("incompatible vector space; explicit migration or reindex is required")]
    IncompatibleSpace,
    /// Source was not indexed or chunk does not exist.
    #[error("vector source or chunk was not found")]
    NotFound,
    /// Vector provider storage failure. `operation` is a bounded label,
    /// never a tenant, source, or chunk value; the original error stays
    /// reachable via `Error::source`.
    #[error("vector provider failed during {operation}")]
    ProviderFailure {
        /// Stable bounded operation label for diagnostics and metrics.
        operation: &'static str,
        /// Original failure, preserved without rewriting its message.
        #[source]
        source: std::sync::Arc<dyn std::error::Error + Send + Sync>,
    },
    /// Requested filtering or metric is not supported by this provider.
    #[error("vector provider does not support the requested capability")]
    UnsupportedCapability,
    /// Embedding output is invalid.
    #[error(transparent)]
    Embedding(#[from] EmbeddingError),
}

impl VectorError {
    /// Provider failure without a cause error (for example a locally
    /// poisoned in-memory lock, whose payload is not a meaningful cause).
    fn provider_failure_message(operation: &'static str, message: &'static str) -> Self {
        Self::ProviderFailure {
            operation,
            source: std::sync::Arc::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                message,
            )),
        }
    }
}

/// Replaceable tenant-aware vector backend.
#[async_trait]
pub trait VectorStore: Send + Sync {
    /// Declared vector space and backend-specific behavior.
    fn capabilities(&self) -> (&EmbeddingSpace, &VectorCapabilities);
    /// Atomically replaces every chunk for one source when capability declares it.
    async fn replace_source(
        &self,
        source: SourceIdentity,
        chunks: Vec<IndexedChunk>,
    ) -> Result<(), VectorError>;
    /// Returns the content digest of the current source, if indexed.
    async fn source_digest(&self, source: &SourceIdentity) -> Result<Option<String>, VectorError>;
    /// Deletes the complete source within its tenant.
    async fn delete_source(&self, source: &SourceIdentity) -> Result<bool, VectorError>;
    /// Searches only within the given tenant and returns metadata without content.
    async fn search(
        &self,
        query: &VectorQuery,
        embedding: &Embedding,
        limit: usize,
    ) -> Result<Vec<VectorMatch>, VectorError>;
    /// Loads content for a previously authorized source/chunk pair.
    async fn fetch_chunk(
        &self,
        source: &SourceIdentity,
        chunk_id: &str,
    ) -> Result<StoredChunk, VectorError>;
}

#[derive(Clone)]
struct StoredRecord {
    source: SourceIdentity,
    chunk: IndexedChunk,
}

/// Deterministic local adapter intended for development and small workloads.
pub struct InMemoryVectorStore {
    space: EmbeddingSpace,
    capabilities: VectorCapabilities,
    records: RwLock<BTreeMap<(SourceIdentity, String), StoredRecord>>,
}

impl InMemoryVectorStore {
    /// Creates a local store with exact vector-space matching and cosine ranking.
    pub fn new(space: EmbeddingSpace) -> Self {
        Self {
            space,
            capabilities: VectorCapabilities {
                metrics: vec![DistanceMetric::Cosine],
                metadata_filtering: false,
                index_description:
                    "Exact linear scan; memory-only; not durable or horizontally scalable".into(),
                consistency: Consistency::StrongAtomicSourceReplace,
            },
            records: RwLock::new(BTreeMap::new()),
        }
    }
}

#[async_trait]
impl VectorStore for InMemoryVectorStore {
    fn capabilities(&self) -> (&EmbeddingSpace, &VectorCapabilities) {
        (&self.space, &self.capabilities)
    }

    async fn replace_source(
        &self,
        source: SourceIdentity,
        chunks: Vec<IndexedChunk>,
    ) -> Result<(), VectorError> {
        if chunks.is_empty() {
            return Err(VectorError::InvalidSource);
        }
        if chunks.iter().any(|c| {
            c.chunk_id.is_empty()
                || c.chunk_id.len() > 256
                || c.content.is_empty()
                || c.content_hash != content_digest(&c.content)
                || c.metadata
                    .get("axvora.source_hash")
                    .is_none_or(|digest| !valid_digest(digest))
        }) {
            return Err(VectorError::InvalidChunk);
        }
        if chunks.iter().any(|c| c.embedding.space() != &self.space) {
            return Err(VectorError::IncompatibleSpace);
        }
        if chunks.iter().any(|c| {
            c.metadata.get("axvora.source_hash") != chunks[0].metadata.get("axvora.source_hash")
        }) {
            return Err(VectorError::InvalidChunk);
        }
        let mut ids = std::collections::BTreeSet::new();
        if chunks.iter().any(|c| !ids.insert(c.chunk_id.as_str())) {
            return Err(VectorError::InvalidSource);
        }
        let mut records = self.records.write().map_err(|_| {
            VectorError::provider_failure_message(
                "lock vector records for writing",
                "vector record lock poisoned",
            )
        })?;
        records.retain(|(existing, _), _| existing != &source);
        for chunk in chunks {
            records.insert(
                (source.clone(), chunk.chunk_id.clone()),
                StoredRecord {
                    source: source.clone(),
                    chunk,
                },
            );
        }
        Ok(())
    }

    async fn source_digest(&self, source: &SourceIdentity) -> Result<Option<String>, VectorError> {
        let records = self.records.read().map_err(|_| {
            VectorError::provider_failure_message(
                "lock vector records for reading",
                "vector record lock poisoned",
            )
        })?;
        Ok(records
            .values()
            .find(|r| &r.source == source)
            .and_then(|r| r.chunk.metadata.get("axvora.source_hash").cloned()))
    }

    async fn delete_source(&self, source: &SourceIdentity) -> Result<bool, VectorError> {
        let mut records = self.records.write().map_err(|_| {
            VectorError::provider_failure_message(
                "lock vector records for writing",
                "vector record lock poisoned",
            )
        })?;
        let before = records.len();
        records.retain(|(existing, _), _| existing != source);
        Ok(records.len() != before)
    }

    async fn search(
        &self,
        query: &VectorQuery,
        embedding: &Embedding,
        limit: usize,
    ) -> Result<Vec<VectorMatch>, VectorError> {
        if embedding.space() != &self.space {
            return Err(VectorError::IncompatibleSpace);
        }
        if !query.metadata_filters.is_empty() {
            return Err(VectorError::UnsupportedCapability);
        }
        if limit == 0 || limit > 1000 {
            return Err(VectorError::InvalidSource);
        }
        let records = self.records.read().map_err(|_| {
            VectorError::provider_failure_message(
                "lock vector records for reading",
                "vector record lock poisoned",
            )
        })?;
        let mut matches: Vec<_> = records
            .values()
            .filter(|r| r.source.tenant_id == query.tenant_id)
            .map(|r| {
                let score = cosine(embedding.values(), r.chunk.embedding.values());
                VectorMatch {
                    source: r.source.clone(),
                    chunk_id: r.chunk.chunk_id.clone(),
                    score,
                    content_hash: r.chunk.content_hash.clone(),
                    metadata: r.chunk.metadata.clone(),
                }
            })
            .collect();
        matches.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.source.cmp(&b.source))
                .then_with(|| a.chunk_id.cmp(&b.chunk_id))
        });
        matches.truncate(limit);
        Ok(matches)
    }

    async fn fetch_chunk(
        &self,
        source: &SourceIdentity,
        chunk_id: &str,
    ) -> Result<StoredChunk, VectorError> {
        let records = self.records.read().map_err(|_| {
            VectorError::provider_failure_message(
                "lock vector records for reading",
                "vector record lock poisoned",
            )
        })?;
        let chunk = records
            .get(&(source.clone(), chunk_id.to_owned()))
            .ok_or(VectorError::NotFound)?
            .chunk
            .clone();
        Ok(StoredChunk {
            content: chunk.content,
            content_hash: chunk.content_hash,
            metadata: chunk.metadata,
        })
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let norm_a = a.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    let norm_b = b.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        0.0
    } else {
        (dot / (norm_a * norm_b)) as f32
    }
}

fn content_digest(content: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(content.as_bytes()))
}

fn valid_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}
