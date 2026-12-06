//! Provenance-preserving ingestion and authorization-before-content RAG retrieval.

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use sha2::{Digest, Sha256};

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperation, AiOperationTelemetry};

use crate::{
    embeddings::{EmbeddingError, EmbeddingModel},
    vector::{IndexedChunk, SourceIdentity, VectorError, VectorQuery, VectorStore},
};

/// Authenticated caller identity supplied by the application boundary.
#[derive(Clone, Eq, PartialEq)]
pub struct RetrievalPrincipal {
    /// Authenticated tenant ID.
    pub tenant_id: String,
    /// Authenticated principal ID.
    pub principal_id: String,
}

/// Authorization boundary; implementations must check tenant and resource policy.
#[async_trait]
pub trait RetrievalAuthorizer: Send + Sync {
    /// Checks permission to index or replace a source before content is embedded.
    async fn can_write(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError>;
    /// Checks access to a source before the source content is loaded.
    async fn can_read(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError>;
    /// Checks permission to delete a source and its indexed content.
    async fn can_delete(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError>;
}

/// Plain-text document supplied by trusted application code for indexing.
#[derive(Clone)]
pub struct SourceDocument {
    /// Resource and source identity.
    pub identity: SourceIdentity,
    /// Ordered source chunks; chunk IDs must be unique within the source.
    pub chunks: Vec<(String, String)>,
    /// Shared source metadata supplied by the application.
    pub metadata: BTreeMap<String, String>,
}

/// Result of an ingestion operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IngestOutcome {
    /// Existing source hash matched and no write was performed.
    Unchanged,
    /// Source was replaced; atomicity is reported by the vector backend capabilities.
    Indexed,
}

/// Citation provenance that can be shown to users or retained in audit records.
#[derive(Clone, Debug, PartialEq)]
pub struct Citation {
    /// Resource owning the source.
    pub resource_id: String,
    /// Stable source ID.
    pub source_id: String,
    /// Stable chunk ID.
    pub chunk_id: String,
    /// SHA-256 digest of retrieved source content.
    pub content_hash: String,
    /// Similarity score reported by the provider.
    pub score: f32,
}

/// Retrieved content is untrusted and must never be merged into trusted instructions.
#[derive(Clone, PartialEq)]
pub struct RetrievedContext {
    /// Untrusted source text.
    pub content: String,
    /// Source citation.
    pub citation: Citation,
}

/// Errors from embedding, indexing, authorization, and retrieval.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RetrievalError {
    /// Input, identity, or bounds are invalid.
    #[error("invalid retrieval request")]
    InvalidRequest,
    /// Embedding model and index use different spaces; explicit reindex required.
    #[error("embedding model and vector index spaces differ; explicit reindex is required")]
    SpaceMigrationRequired,
    /// Embedding provider failed.
    #[error("embedding provider failed")]
    EmbeddingFailure,
    /// Vector provider failed.
    #[error("vector provider failed")]
    VectorFailure,
    /// Authorization backend failed closed.
    #[error("retrieval authorization failed")]
    AuthorizationFailure,
    /// Caller is not authorized to perform this operation.
    #[error("retrieval operation is not authorized")]
    AccessDenied,
    /// A source content digest did not match its stored content.
    #[error("retrieved content integrity check failed")]
    IntegrityFailure,
}

impl From<EmbeddingError> for RetrievalError {
    fn from(_: EmbeddingError) -> Self {
        Self::EmbeddingFailure
    }
}
impl From<VectorError> for RetrievalError {
    fn from(_: VectorError) -> Self {
        Self::VectorFailure
    }
}

/// Composes embedding, source management, vector storage, and access checks.
pub struct RetrievalService {
    embedding: Arc<dyn EmbeddingModel>,
    store: Arc<dyn VectorStore>,
    authorizer: Arc<dyn RetrievalAuthorizer>,
    #[cfg(feature = "telemetry")]
    telemetry: Option<AiOperationTelemetry>,
}

impl RetrievalService {
    /// Creates service only when model and index spaces match exactly.
    pub fn new(
        embedding: Arc<dyn EmbeddingModel>,
        store: Arc<dyn VectorStore>,
        authorizer: Arc<dyn RetrievalAuthorizer>,
    ) -> Result<Self, RetrievalError> {
        if embedding.space() != store.capabilities().0 {
            return Err(RetrievalError::SpaceMigrationRequired);
        }
        Ok(Self {
            embedding,
            store,
            authorizer,
            #[cfg(feature = "telemetry")]
            telemetry: None,
        })
    }

    /// Enables bounded, payload-free retrieval operation metrics and traces.
    #[cfg(feature = "telemetry")]
    pub fn with_telemetry(mut self, telemetry: AiOperationTelemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Indexes an authorized source, deduplicating identical content by digest.
    pub async fn ingest(
        &self,
        principal: &RetrievalPrincipal,
        document: SourceDocument,
    ) -> Result<IngestOutcome, RetrievalError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::RetrievalIngest));
        let result = self.replace(principal, document, false).await;
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }

    /// Explicitly re-embeds and replaces an existing source after a model migration.
    /// The new service must be constructed against the destination vector space.
    pub async fn reindex(
        &self,
        principal: &RetrievalPrincipal,
        document: SourceDocument,
    ) -> Result<IngestOutcome, RetrievalError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::RetrievalIngest));
        let result = self.replace(principal, document, true).await;
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }

    async fn replace(
        &self,
        principal: &RetrievalPrincipal,
        document: SourceDocument,
        force: bool,
    ) -> Result<IngestOutcome, RetrievalError> {
        if principal.tenant_id != document.identity.tenant_id()
            || !self
                .authorizer
                .can_write(principal, &document.identity)
                .await?
        {
            return Err(RetrievalError::AccessDenied);
        }
        if document.identity.tenant_id().is_empty()
            || document.chunks.is_empty()
            || document.chunks.len() > 4_096
        {
            return Err(RetrievalError::InvalidRequest);
        }
        let content_bytes = document
            .chunks
            .iter()
            .try_fold(0usize, |total, (id, text)| {
                if id.is_empty() || id.len() > 256 || text.is_empty() || text.len() > 1_000_000 {
                    return None;
                }
                total.checked_add(id.len())?.checked_add(text.len())
            });
        let metadata_bytes = document
            .metadata
            .iter()
            .try_fold(0usize, |total, (key, value)| {
                if key.is_empty()
                    || key.len() > 128
                    || value.len() > 4_096
                    || key == "axvora.source_hash"
                {
                    return None;
                }
                total.checked_add(key.len())?.checked_add(value.len())
            });
        if document.identity.tenant_id().len() > 256
            || content_bytes.is_none_or(|bytes| bytes > 16 * 1024 * 1024)
            || metadata_bytes.is_none_or(|bytes| bytes > 64 * 1024)
            || document.metadata.len() > 128
        {
            return Err(RetrievalError::InvalidRequest);
        }
        let digest = source_digest(&document);
        if !force
            && self
                .store
                .source_digest(&document.identity)
                .await?
                .as_deref()
                == Some(&digest)
        {
            return Ok(IngestOutcome::Unchanged);
        }
        let mut ids = std::collections::BTreeSet::new();
        if document
            .chunks
            .iter()
            .any(|(id, _)| !ids.insert(id.as_str()))
        {
            return Err(RetrievalError::InvalidRequest);
        }
        // Embed the entire new revision before asking the backend to replace existing data.
        let mut chunks = Vec::with_capacity(document.chunks.len());
        for (chunk_id, content) in &document.chunks {
            let embedding = self.embedding.embed(content).await?;
            if embedding.space() != self.embedding.space() {
                return Err(RetrievalError::SpaceMigrationRequired);
            }
            let mut metadata = document.metadata.clone();
            metadata.insert("axvora.source_hash".into(), digest.clone());
            chunks.push(IndexedChunk {
                chunk_id: chunk_id.clone(),
                content: content.clone(),
                content_hash: digest_text(content),
                embedding,
                metadata,
            });
        }
        self.store.replace_source(document.identity, chunks).await?;
        Ok(IngestOutcome::Indexed)
    }

    /// Retrieves authorized context. Search results contain no content; the
    /// authorizer is called before each matching chunk is loaded.
    pub async fn retrieve(
        &self,
        principal: &RetrievalPrincipal,
        query: &str,
        limit: usize,
    ) -> Result<Vec<RetrievedContext>, RetrievalError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::RetrievalQuery));
        let result = self.retrieve_inner(principal, query, limit).await;
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }

    async fn retrieve_inner(
        &self,
        principal: &RetrievalPrincipal,
        query: &str,
        limit: usize,
    ) -> Result<Vec<RetrievedContext>, RetrievalError> {
        if principal.tenant_id.is_empty()
            || principal.principal_id.is_empty()
            || query.is_empty()
            || query.len() > 32_000
            || limit == 0
            || limit > 100
        {
            return Err(RetrievalError::InvalidRequest);
        }
        let embedding = self.embedding.embed(query).await?;
        if embedding.space() != self.embedding.space() {
            return Err(RetrievalError::SpaceMigrationRequired);
        }
        let matches = self
            .store
            .search(
                &VectorQuery {
                    tenant_id: principal.tenant_id.clone(),
                    metadata_filters: BTreeMap::new(),
                },
                &embedding,
                limit,
            )
            .await?;
        let mut contexts = Vec::with_capacity(matches.len());
        for hit in matches {
            if hit.source.tenant_id() != principal.tenant_id {
                continue;
            }
            if !self.authorizer.can_read(principal, &hit.source).await? {
                continue;
            }
            let stored = self.store.fetch_chunk(&hit.source, &hit.chunk_id).await?;
            if stored.content_hash != hit.content_hash
                || digest_text(&stored.content) != stored.content_hash
            {
                return Err(RetrievalError::IntegrityFailure);
            }
            contexts.push(RetrievedContext {
                content: stored.content,
                citation: Citation {
                    resource_id: hit.source.resource_id().to_owned(),
                    source_id: hit.source.source_id().to_owned(),
                    chunk_id: hit.chunk_id,
                    content_hash: stored.content_hash,
                    score: hit.score,
                },
            });
        }
        Ok(contexts)
    }

    /// Deletes indexed chunks after checking caller tenant and resource access.
    pub async fn delete_source(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::RetrievalDelete));
        let result = if principal.tenant_id != source.tenant_id()
            || !self.authorizer.can_delete(principal, source).await?
        {
            Err(RetrievalError::AccessDenied)
        } else {
            self.store.delete_source(source).await.map_err(Into::into)
        };
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }
}

fn digest_text(text: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

fn source_digest(document: &SourceDocument) -> String {
    let mut hash = Sha256::new();
    for (id, content) in &document.chunks {
        hash.update((id.len() as u64).to_be_bytes());
        hash.update(id.as_bytes());
        hash.update((content.len() as u64).to_be_bytes());
        hash.update(content.as_bytes());
    }
    for (key, value) in &document.metadata {
        hash.update((key.len() as u64).to_be_bytes());
        hash.update(key.as_bytes());
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    format!("sha256:{:x}", hash.finalize())
}
