use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use axvora_ai::{
    embeddings::{Embedding, EmbeddingError, EmbeddingModel, EmbeddingSpace},
    retrieval::{
        IngestOutcome, RetrievalAuthorizer, RetrievalError, RetrievalPrincipal, RetrievalService,
        SourceDocument,
    },
    vector::{
        Consistency, InMemoryVectorStore, SourceIdentity, StoredChunk, VectorCapabilities,
        VectorError, VectorMatch, VectorQuery, VectorStore,
    },
};

struct TestEmbedding(EmbeddingSpace);

#[async_trait]
impl EmbeddingModel for TestEmbedding {
    fn space(&self) -> &EmbeddingSpace {
        &self.0
    }
    async fn embed(&self, input: &str) -> Result<Embedding, EmbeddingError> {
        let value = if input.contains("private") { 1.0 } else { 0.1 };
        Embedding::new(self.0.clone(), vec![value, 1.0 - value])
    }
}

struct FailIfEmbedded(EmbeddingSpace);

#[async_trait]
impl EmbeddingModel for FailIfEmbedded {
    fn space(&self) -> &EmbeddingSpace {
        &self.0
    }
    async fn embed(&self, _: &str) -> Result<Embedding, EmbeddingError> {
        Err(EmbeddingError::ProviderFailure)
    }
}

struct AllowOnly(&'static str);

#[async_trait]
impl RetrievalAuthorizer for AllowOnly {
    async fn can_write(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(principal.tenant_id == source.tenant_id())
    }

    async fn can_read(
        &self,
        _: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(source.resource_id() == self.0)
    }

    async fn can_delete(
        &self,
        principal: &RetrievalPrincipal,
        source: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(principal.tenant_id == source.tenant_id() && source.resource_id() == self.0)
    }
}

struct ObservedStore {
    inner: InMemoryVectorStore,
    fetches: AtomicUsize,
}

#[async_trait]
impl VectorStore for ObservedStore {
    fn capabilities(&self) -> (&EmbeddingSpace, &VectorCapabilities) {
        self.inner.capabilities()
    }
    async fn replace_source(
        &self,
        source: SourceIdentity,
        chunks: Vec<axvora_ai::vector::IndexedChunk>,
    ) -> Result<(), VectorError> {
        self.inner.replace_source(source, chunks).await
    }
    async fn source_digest(&self, source: &SourceIdentity) -> Result<Option<String>, VectorError> {
        self.inner.source_digest(source).await
    }
    async fn delete_source(&self, source: &SourceIdentity) -> Result<bool, VectorError> {
        self.inner.delete_source(source).await
    }
    async fn search(
        &self,
        query: &VectorQuery,
        embedding: &Embedding,
        limit: usize,
    ) -> Result<Vec<VectorMatch>, VectorError> {
        self.inner.search(query, embedding, limit).await
    }
    async fn fetch_chunk(
        &self,
        source: &SourceIdentity,
        chunk: &str,
    ) -> Result<StoredChunk, VectorError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        self.inner.fetch_chunk(source, chunk).await
    }
}

fn document(resource: &str, text: &str) -> SourceDocument {
    SourceDocument {
        identity: SourceIdentity::new("tenant-a", resource, format!("source-{resource}"))
            .unwrap_or_else(|error| panic!("unexpected error: {error}")),
        chunks: vec![("chunk-1".into(), text.into())],
        metadata: BTreeMap::from([("origin".into(), "test-fixture".into())]),
    }
}

#[tokio::test]
async fn retrieval_authorizes_before_content_load_and_keeps_citations() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let store = Arc::new(ObservedStore {
        inner: InMemoryVectorStore::new(space.clone()),
        fetches: AtomicUsize::new(0),
    });
    let service = RetrievalService::new(
        Arc::new(TestEmbedding(space.clone())),
        store.clone(),
        Arc::new(AllowOnly("public-resource")),
    )
    .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let principal = RetrievalPrincipal {
        tenant_id: "tenant-a".into(),
        principal_id: "user-a".into(),
    };
    service
        .ingest(
            &principal,
            document("secret-resource", "private source text"),
        )
        .await
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    service
        .ingest(
            &principal,
            document("public-resource", "public source text"),
        )
        .await
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let contexts = service
        .retrieve(&principal, "private query", 10)
        .await
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    assert_eq!(contexts.len(), 1);
    assert_eq!(contexts[0].content, "public source text");
    assert_eq!(contexts[0].citation.resource_id, "public-resource");
    assert!(contexts[0].citation.content_hash.starts_with("sha256:"));
    assert_eq!(
        store.fetches.load(Ordering::SeqCst),
        1,
        "unauthorized candidate content must never be fetched"
    );

    let other_tenant = RetrievalPrincipal {
        tenant_id: "tenant-b".into(),
        principal_id: "user-a".into(),
    };
    assert!(
        service
            .retrieve(&other_tenant, "private query", 10)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"))
            .is_empty()
    );
    assert_eq!(
        store.fetches.load(Ordering::SeqCst),
        1,
        "cross-tenant search must return no content"
    );
}

#[tokio::test]
async fn ingestion_deduplicates_replaces_reindexes_and_deletes_sources() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let store = Arc::new(InMemoryVectorStore::new(space.clone()));
    assert_eq!(
        store.capabilities().1.consistency,
        Consistency::StrongAtomicSourceReplace
    );
    let service = RetrievalService::new(
        Arc::new(TestEmbedding(space.clone())),
        store.clone(),
        Arc::new(AllowOnly("resource")),
    )
    .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let principal = RetrievalPrincipal {
        tenant_id: "tenant-a".into(),
        principal_id: "user-a".into(),
    };
    let original = document("resource", "first version");
    let source = original.identity.clone();
    assert_eq!(
        service
            .ingest(&principal, original.clone())
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}")),
        IngestOutcome::Indexed
    );
    assert_eq!(
        service
            .ingest(&principal, original)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}")),
        IngestOutcome::Unchanged
    );
    assert_eq!(
        service
            .reindex(&principal, document("resource", "second version"))
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}")),
        IngestOutcome::Indexed
    );
    let hits = store
        .search(
            &VectorQuery {
                tenant_id: "tenant-a".into(),
                metadata_filters: BTreeMap::new(),
            },
            &Embedding::new(space, vec![1.0, 0.0])
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            10,
        )
        .await
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    assert_eq!(hits.len(), 1, "replace must remove stale source chunks");
    assert!(hits[0].content_hash.starts_with("sha256:"));
    let principal = RetrievalPrincipal {
        tenant_id: "tenant-a".into(),
        principal_id: "user-a".into(),
    };
    assert!(
        service
            .delete_source(&principal, &source)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"))
    );
    assert!(
        store
            .source_digest(&source)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"))
            .is_none()
    );
}

#[tokio::test]
async fn deletion_checks_tenant_and_resource_authorization() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("valid test space: {error}"));
    let store = Arc::new(InMemoryVectorStore::new(space.clone()));
    let service = RetrievalService::new(
        Arc::new(TestEmbedding(space)),
        store.clone(),
        Arc::new(AllowOnly("allowed-resource")),
    )
    .unwrap_or_else(|error| panic!("matching model and index: {error}"));
    let denied_source = document("denied-resource", "private indexed content");
    let source = denied_source.identity.clone();
    let owner = RetrievalPrincipal {
        tenant_id: "tenant-a".into(),
        principal_id: "user-a".into(),
    };
    service
        .ingest(&owner, denied_source)
        .await
        .unwrap_or_else(|error| panic!("valid fixture ingestion: {error}"));
    assert_eq!(
        service.delete_source(&owner, &source).await,
        Err(RetrievalError::AccessDenied)
    );
    assert!(
        store
            .source_digest(&source)
            .await
            .unwrap_or_else(|error| panic!("store read: {error}"))
            .is_some()
    );
    let other_tenant = RetrievalPrincipal {
        tenant_id: "tenant-b".into(),
        principal_id: "user-a".into(),
    };
    assert_eq!(
        service.delete_source(&other_tenant, &source).await,
        Err(RetrievalError::AccessDenied)
    );
}

struct DenyWrite;

#[async_trait]
impl RetrievalAuthorizer for DenyWrite {
    async fn can_write(
        &self,
        _: &RetrievalPrincipal,
        _: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(false)
    }
    async fn can_read(
        &self,
        _: &RetrievalPrincipal,
        _: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(false)
    }
    async fn can_delete(
        &self,
        _: &RetrievalPrincipal,
        _: &SourceIdentity,
    ) -> Result<bool, RetrievalError> {
        Ok(false)
    }
}

#[tokio::test]
async fn write_permission_is_checked_before_content_is_embedded_or_stored() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("valid test space: {error}"));
    let store = Arc::new(InMemoryVectorStore::new(space.clone()));
    let service = RetrievalService::new(
        Arc::new(FailIfEmbedded(space)),
        store.clone(),
        Arc::new(DenyWrite),
    )
    .unwrap_or_else(|error| panic!("matching model and index: {error}"));
    let source = document("resource", "caller controlled sensitive content");
    let identity = source.identity.clone();
    let principal = RetrievalPrincipal {
        tenant_id: "tenant-a".into(),
        principal_id: "user-a".into(),
    };
    assert_eq!(
        service.ingest(&principal, source).await,
        Err(RetrievalError::AccessDenied)
    );
    assert!(
        store
            .source_digest(&identity)
            .await
            .unwrap_or_else(|error| panic!("store read: {error}"))
            .is_none()
    );
}

#[tokio::test]
async fn incompatible_embedding_space_requires_explicit_migration() {
    let source_space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let target_space = EmbeddingSpace::new("test-model", "2", 3)
        .unwrap_or_else(|error| panic!("unexpected error: {error}"));
    let store = Arc::new(InMemoryVectorStore::new(source_space));
    let error = RetrievalService::new(
        Arc::new(TestEmbedding(target_space)),
        store,
        Arc::new(AllowOnly("resource")),
    )
    .err()
    .unwrap_or_else(|| panic!("expected vector-space migration error"));
    assert_eq!(error, RetrievalError::SpaceMigrationRequired);
}

#[test]
fn vectors_validate_dimensions_and_finite_values() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("valid test space: {error}"));
    assert_eq!(
        Embedding::new(space.clone(), vec![1.0]).err(),
        Some(EmbeddingError::InvalidVector)
    );
    assert_eq!(
        Embedding::new(space, vec![1.0, f32::NAN]).err(),
        Some(EmbeddingError::InvalidVector)
    );
}

#[tokio::test]
async fn unsupported_vector_filters_fail_instead_of_being_ignored() {
    let space = EmbeddingSpace::new("test-model", "1", 2)
        .unwrap_or_else(|error| panic!("valid test space: {error}"));
    let store = InMemoryVectorStore::new(space.clone());
    let query = VectorQuery {
        tenant_id: "tenant-a".into(),
        metadata_filters: BTreeMap::from([("category".into(), "docs".into())]),
    };
    let embedding = Embedding::new(space, vec![1.0, 0.0])
        .unwrap_or_else(|error| panic!("valid test vector: {error}"));
    assert!(matches!(
        store.search(&query, &embedding, 10).await,
        Err(VectorError::UnsupportedCapability)
    ));
}
