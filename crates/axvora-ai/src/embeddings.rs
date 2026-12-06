//! Provider-neutral embedding contracts and vector-space validation.

use async_trait::async_trait;

/// A versioned embedding model space. Vectors are compatible only when all
/// three fields match exactly.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct EmbeddingSpace {
    model: String,
    version: String,
    dimensions: usize,
}

impl EmbeddingSpace {
    /// Creates a validated, versioned vector space.
    pub fn new(
        model: impl Into<String>,
        version: impl Into<String>,
        dimensions: usize,
    ) -> Result<Self, EmbeddingError> {
        let model = model.into();
        let version = version.into();
        if !valid_identifier(&model)
            || !valid_identifier(&version)
            || dimensions == 0
            || dimensions > 65_536
        {
            return Err(EmbeddingError::InvalidSpace);
        }
        Ok(Self {
            model,
            version,
            dimensions,
        })
    }

    /// Stable model identifier.
    pub fn model(&self) -> &str {
        &self.model
    }
    /// Explicit model version; mutable aliases such as `latest` are discouraged.
    pub fn version(&self) -> &str {
        &self.version
    }
    /// Expected vector length.
    pub fn dimensions(&self) -> usize {
        self.dimensions
    }
}

/// Validated embedding output.
#[derive(Clone, PartialEq)]
pub struct Embedding {
    space: EmbeddingSpace,
    values: Vec<f32>,
}

impl Embedding {
    /// Validates dimensions and rejects non-finite components.
    pub fn new(space: EmbeddingSpace, values: Vec<f32>) -> Result<Self, EmbeddingError> {
        if values.len() != space.dimensions || values.iter().any(|value| !value.is_finite()) {
            return Err(EmbeddingError::InvalidVector);
        }
        Ok(Self { space, values })
    }
    /// Vector-space declaration.
    pub fn space(&self) -> &EmbeddingSpace {
        &self.space
    }
    /// Components in the model's declared vector space.
    pub fn values(&self) -> &[f32] {
        &self.values
    }
}

/// Errors returned by embedding implementations and validation.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum EmbeddingError {
    /// Model identity or dimensions are invalid.
    #[error("invalid embedding space")]
    InvalidSpace,
    /// Vector length or values do not match the declared space.
    #[error("embedding vector is invalid")]
    InvalidVector,
    /// Provider inference failed.
    #[error("embedding provider failed")]
    ProviderFailure,
}

/// Replaceable model that produces vectors in one declared space.
#[async_trait]
pub trait EmbeddingModel: Send + Sync {
    /// Model space returned by every embedding operation.
    fn space(&self) -> &EmbeddingSpace;
    /// Embeds one input. Implementations must not log input text.
    async fn embed(&self, input: &str) -> Result<Embedding, EmbeddingError>;
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}
