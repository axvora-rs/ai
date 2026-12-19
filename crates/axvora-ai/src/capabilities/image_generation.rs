use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl};

use super::{MAX_GENERATED_MEDIA_BYTES, MAX_MEDIA_BYTES, MAX_PROMPT_BYTES};

/// Requested dimensions for image generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageSize {
    /// Pixel width; must be between 1 and 8192.
    pub width: u32,
    /// Pixel height; must be between 1 and 8192.
    pub height: u32,
}

/// Image generation request.
#[derive(Clone)]
pub struct ImageGenerationRequest {
    /// Untrusted image description prompt.
    prompt: String,
    /// Requested output dimensions.
    size: ImageSize,
    /// Number of images requested, from 1 through 16.
    count: u8,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl ImageGenerationRequest {
    /// Validates prompt size, output dimensions, and requested image count.
    pub fn new(
        prompt: String,
        size: ImageSize,
        count: u8,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if prompt.is_empty()
            || prompt.len() > MAX_PROMPT_BYTES
            || size.width == 0
            || size.width > 8_192
            || size.height == 0
            || size.height > 8_192
            || count == 0
            || count > 16
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::ImageGeneration,
            });
        }
        Ok(Self {
            prompt,
            size,
            count,
            control,
        })
    }

    /// Image description prompt supplied by the caller.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
    /// Requested output dimensions.
    pub fn size(&self) -> ImageSize {
        self.size
    }
    /// Number of images requested.
    pub fn count(&self) -> u8 {
        self.count
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// One generated image result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GeneratedImage {
    /// Media type of the encoded image.
    media_type: String,
    /// Encoded image bytes.
    bytes: Vec<u8>,
}

impl GeneratedImage {
    /// Validates bounded generated image bytes and supported media type.
    pub fn new(media_type: impl Into<String>, bytes: Vec<u8>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if !matches!(
            media_type.as_str(),
            "image/jpeg" | "image/png" | "image/webp"
        ) || bytes.is_empty()
            || bytes.len() > MAX_MEDIA_BYTES
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::ImageGeneration,
            });
        }
        Ok(Self { media_type, bytes })
    }

    /// Media type of the generated image.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
    /// Encoded image bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Result of image generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageGenerationResponse {
    /// Generated images in provider order.
    images: Vec<GeneratedImage>,
}

impl ImageGenerationResponse {
    /// Validates output count and aggregate encoded image size.
    pub fn new(images: Vec<GeneratedImage>) -> Result<Self, ModelError> {
        if images.is_empty()
            || images.len() > 16
            || images.iter().map(|image| image.bytes.len()).sum::<usize>()
                > MAX_GENERATED_MEDIA_BYTES
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::ImageGeneration,
            });
        }
        Ok(Self { images })
    }

    /// Generated images in provider order.
    pub fn images(&self) -> &[GeneratedImage] {
        &self.images
    }
}

/// A model that generates images from text prompts.
#[async_trait]
pub trait ImageGenerationModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Generates images. Implementations must verify `image_generation` is advertised.
    async fn generate_images(
        &self,
        request: ImageGenerationRequest,
    ) -> Result<ImageGenerationResponse, ModelError>;
}
