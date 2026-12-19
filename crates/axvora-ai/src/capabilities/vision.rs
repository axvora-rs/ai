use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl, TokenUsage};

use super::{
    MAX_MEDIA_BYTES, MAX_OUTPUT_TOKENS, MAX_PROMPT_BYTES, MAX_TEXT_RESPONSE_BYTES,
    validate_output_limit,
};

/// One bounded image input. Remote URLs are intentionally not accepted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageInput {
    /// Supported image media type.
    media_type: String,
    /// Encoded image bytes.
    bytes: Vec<u8>,
}

impl ImageInput {
    /// Creates an image input with an allowlisted media type and bounded size.
    pub fn new(media_type: impl Into<String>, bytes: Vec<u8>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if !matches!(
            media_type.as_str(),
            "image/jpeg" | "image/png" | "image/webp"
        ) || bytes.is_empty()
            || bytes.len() > MAX_MEDIA_BYTES
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Vision,
            });
        }
        Ok(Self { media_type, bytes })
    }

    /// Encoded image media type.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
    /// Encoded image bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Request for image-conditioned text analysis.
#[derive(Clone)]
pub struct VisionRequest {
    /// Untrusted question or instruction for the image model.
    prompt: String,
    /// Images supplied as bounded bytes rather than model-selected URLs.
    images: Vec<ImageInput>,
    /// Maximum output tokens requested from the provider.
    max_output_tokens: Option<u32>,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl VisionRequest {
    /// Creates a request with bounded text, image count, and output tokens.
    pub fn new(
        prompt: String,
        images: Vec<ImageInput>,
        max_output_tokens: Option<u32>,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if prompt.is_empty()
            || prompt.len() > MAX_PROMPT_BYTES
            || images.is_empty()
            || images.len() > 16
            || images.iter().map(|image| image.bytes.len()).sum::<usize>() > MAX_MEDIA_BYTES
            || max_output_tokens.is_some_and(|tokens| tokens == 0 || tokens > MAX_OUTPUT_TOKENS)
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Vision,
            });
        }
        Ok(Self {
            prompt,
            images,
            max_output_tokens,
            control,
        })
    }

    /// Prompt text supplied by the caller.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
    /// Bounded image inputs.
    pub fn images(&self) -> &[ImageInput] {
        &self.images
    }
    /// Requested maximum output tokens.
    pub fn max_output_tokens(&self) -> Option<u32> {
        self.max_output_tokens
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }

    /// Validates operation support and the model's declared output limit.
    pub fn validate_for(&self, model: &ModelInfo) -> Result<(), ModelError> {
        validate_output_limit(model, ModelCapability::Vision, self.max_output_tokens)
    }
}

/// Result of image-conditioned text analysis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisionResponse {
    /// Generated text response.
    text: String,
    /// Provider-reported usage when available.
    usage: Option<TokenUsage>,
}

impl VisionResponse {
    /// Validates bounded generated text.
    pub fn new(text: String, usage: Option<TokenUsage>) -> Result<Self, ModelError> {
        if text.is_empty() || text.len() > MAX_TEXT_RESPONSE_BYTES {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Vision,
            });
        }
        Ok(Self { text, usage })
    }

    /// Generated text response.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Provider-reported usage when available.
    pub fn usage(&self) -> Option<TokenUsage> {
        self.usage
    }
}

/// A model that accepts image inputs and returns text.
#[async_trait]
pub trait VisionModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Analyzes images. Implementations must call `request.validate_for(self.info())` before dispatch.
    async fn analyze(&self, request: VisionRequest) -> Result<VisionResponse, ModelError>;
}
