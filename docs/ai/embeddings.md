# AI embeddings and vector storage

Embedding, vector, and retrieval code is optional. Enable the facade features
`ai-embeddings`, `ai-vector`, or `ai-retrieval` as needed. The crate-level
features are additive and can also be selected independently.

`EmbeddingSpace` fixes model ID, explicit version, and dimensions. `Embedding`
rejects dimension mismatches and non-finite values. A retrieval service rejects
an index whose vector space differs from the configured model. Changing model
or version requires creating a destination index and explicitly re-embedding
each source; a mutable model alias is not a migration strategy.

`VectorStore` exposes metric support, metadata-filter support, index behavior,
and consistency guarantees. Its `search` operation returns only source/chunk
metadata. It does not return content. `fetch_chunk` is a separate operation
that retrieval invokes only after authorization succeeds. Provider adapters
must accurately declare their consistency and replacement semantics.

The included `InMemoryVectorStore` is a deterministic cosine implementation
using an exact linear scan. It is volatile, intended for development and small
workloads, and is not durable or horizontally scalable. No external embedding
or durable vector-store adapter is currently included. See the [compatibility
matrix](compatibility-matrix.md) for what has and has not been verified.
