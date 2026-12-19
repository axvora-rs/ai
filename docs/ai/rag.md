# AI retrieval and RAG

`RetrievalService` is an application-composed boundary over an
`EmbeddingModel`, a `VectorStore`, and a `RetrievalAuthorizer`. Applications
must build `RetrievalPrincipal` from authenticated identity and provide an
authorizer that checks current tenant and resource permissions. Authorization
backend errors fail closed.

Indexing requires the authenticated principal and a successful application
write-authorization check before source hashing or embedding. It keeps
tenant/resource/source identity, chunk IDs, caller metadata, and SHA-256 content
hashes. Repeating an unchanged ingestion is deduplicated.
Ingestion is bounded to 16 MiB aggregate chunk content and 64 KiB of metadata
per source, with per-field and per-chunk limits.
Changed sources are embedded fully before `replace_source` is called; provider
atomicity is available through `VectorCapabilities`. `reindex` deliberately
forces re-embedding. To migrate model spaces, provision a destination vector
store with the new space, construct a service using the new embedding model,
and explicitly reindex each authorized source into it before switching reads.
`delete_source` requires the authenticated principal, checks tenant equality,
and calls the application's resource delete authorizer before removing data.

Retrieval scopes vector search to the authenticated tenant. The backend returns
metadata-only matches. The authorizer checks each resource before text is
loaded; unauthorized matches are discarded without fetching their contents.
Retrieved text is always untrusted input. Keep it separate from system/developer
instructions and preserve its citation (`resource`, `source`, `chunk`, digest,
and score) through prompt construction and user-visible answers. This crate
does not assemble model prompts automatically.

The in-memory implementation is volatile and is not a production persistence
claim. There is no live external provider or durable vector backend conformance
evidence yet.
