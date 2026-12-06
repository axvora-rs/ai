//! Capability-specific request and response contracts for non-chat model operations.
//!
//! Provider adapters implement only the traits they support. Each request
//! carries cancellation and deadline controls; adapters must propagate them to
//! their transport and must not log request payloads.

use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl, TokenUsage};

const MAX_PROMPT_BYTES: usize = 1_048_576;
const MAX_TEXT_RESPONSE_BYTES: usize = 1_048_576;
const MAX_MEDIA_BYTES: usize = 32 * 1_048_576;
const MAX_GENERATED_MEDIA_BYTES: usize = 128 * 1_048_576;
const MAX_RERANK_DOCUMENTS: usize = 1_000;
const MAX_OUTPUT_TOKENS: u32 = 65_536;

fn validate_output_limit(
    model: &ModelInfo,
    capability: ModelCapability,
    requested: Option<u32>,
) -> Result<(), ModelError> {
    model.capabilities.require(&model.id, capability)?;
    if requested.is_some_and(|tokens| {
        tokens == 0
            || tokens > MAX_OUTPUT_TOKENS
            || model
                .capabilities
                .max_output_tokens
                .is_some_and(|maximum| tokens > maximum)
    }) {
        return Err(ModelError::InvalidCapabilityRequest { capability });
    }
    Ok(())
}

/// A provider-neutral output format request for text generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResponseFormat {
    /// Return ordinary text.
    Text,
    /// Return a JSON object; callers still validate the result against their schema.
    JsonObject,
}

/// One single-prompt text generation request.
#[derive(Clone)]
pub struct CompletionRequest {
    /// Untrusted prompt text supplied by the caller.
    prompt: String,
    /// Maximum completion tokens requested from the provider.
    max_output_tokens: Option<u32>,
    /// Requested response representation.
    response_format: ResponseFormat,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl CompletionRequest {
    /// Validates bounded prompt and output limits.
    pub fn new(
        prompt: String,
        max_output_tokens: Option<u32>,
        response_format: ResponseFormat,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if prompt.is_empty()
            || prompt.len() > MAX_PROMPT_BYTES
            || max_output_tokens.is_some_and(|tokens| tokens == 0 || tokens > MAX_OUTPUT_TOKENS)
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Completion,
            });
        }
        Ok(Self {
            prompt,
            max_output_tokens,
            response_format,
            control,
        })
    }

    /// Prompt text supplied by the caller.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
    /// Requested maximum output tokens.
    pub fn max_output_tokens(&self) -> Option<u32> {
        self.max_output_tokens
    }
    /// Requested response representation.
    pub fn response_format(&self) -> &ResponseFormat {
        &self.response_format
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }

    /// Validates operation support and the model's declared output limit.
    pub fn validate_for(&self, model: &ModelInfo) -> Result<(), ModelError> {
        validate_output_limit(model, ModelCapability::Completion, self.max_output_tokens)
    }
}

/// Result of one single-prompt text generation request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionResponse {
    /// Generated plain text.
    text: String,
    /// Provider-reported usage when available.
    usage: Option<TokenUsage>,
    /// Sanitized provider finish reason when available.
    finish_reason: Option<String>,
}

impl CompletionResponse {
    /// Validates bounded generated text and finish-reason metadata.
    pub fn new(
        text: String,
        usage: Option<TokenUsage>,
        finish_reason: Option<String>,
    ) -> Result<Self, ModelError> {
        if text.is_empty()
            || text.len() > MAX_TEXT_RESPONSE_BYTES
            || finish_reason
                .as_ref()
                .is_some_and(|reason| reason.len() > 128)
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::Completion,
            });
        }
        Ok(Self {
            text,
            usage,
            finish_reason,
        })
    }

    /// Generated plain text.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Provider-reported usage when available.
    pub fn usage(&self) -> Option<TokenUsage> {
        self.usage
    }
    /// Sanitized provider finish reason.
    pub fn finish_reason(&self) -> Option<&str> {
        self.finish_reason.as_deref()
    }
}

/// A model that supports single-prompt text generation.
#[async_trait]
pub trait CompletionModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Generates text. Implementations must call `request.validate_for(self.info())` before dispatch.
    async fn complete_text(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError>;
}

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

/// Bounded encoded audio input for transcription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioInput {
    /// Allowlisted audio media type.
    media_type: String,
    /// Encoded audio bytes.
    bytes: Vec<u8>,
}

impl AudioInput {
    /// Creates an audio input with an allowlisted media type and bounded size.
    pub fn new(media_type: impl Into<String>, bytes: Vec<u8>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if !matches!(
            media_type.as_str(),
            "audio/mpeg" | "audio/mp4" | "audio/wav" | "audio/webm"
        ) || bytes.is_empty()
            || bytes.len() > MAX_MEDIA_BYTES
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self { media_type, bytes })
    }

    /// Encoded audio media type.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
    /// Encoded audio bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Audio-to-text transcription request.
#[derive(Clone)]
pub struct TranscriptionRequest {
    /// Encoded source audio.
    audio: AudioInput,
    /// Optional BCP-47 language hint.
    language: Option<String>,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl TranscriptionRequest {
    /// Creates a transcription request with a basic BCP-47 language tag.
    pub fn new(
        audio: AudioInput,
        language: Option<String>,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if language
            .as_ref()
            .is_some_and(|language| !valid_language_tag(language))
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self {
            audio,
            language,
            control,
        })
    }

    /// Encoded audio input.
    pub fn audio(&self) -> &AudioInput {
        &self.audio
    }
    /// Optional validated BCP-47 language tag.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// Result of audio transcription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptionResponse {
    /// Transcribed text.
    text: String,
    /// Language identified by the provider, if available.
    language: Option<String>,
}

impl TranscriptionResponse {
    /// Validates bounded transcript text and optional BCP-47 language metadata.
    pub fn new(text: String, language: Option<String>) -> Result<Self, ModelError> {
        if text.is_empty()
            || text.len() > MAX_TEXT_RESPONSE_BYTES
            || language
                .as_ref()
                .is_some_and(|value| !valid_language_tag(value))
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self { text, language })
    }

    /// Transcribed text.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Language identified by the provider, if available.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
}

/// A model that transcribes audio into text.
#[async_trait]
pub trait TranscriptionModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Transcribes audio. Implementations must verify `audio_transcription` is advertised.
    async fn transcribe(
        &self,
        request: TranscriptionRequest,
    ) -> Result<TranscriptionResponse, ModelError>;
}

/// Output format for synthesized speech.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpeechFormat {
    /// MPEG audio output.
    Mp3,
    /// WAV audio output.
    Wav,
    /// Opus audio output.
    Opus,
}

/// Text-to-audio speech synthesis request.
#[derive(Clone)]
pub struct SpeechRequest {
    /// Text that will be spoken.
    text: String,
    /// Optional provider-declared voice identifier.
    voice: Option<String>,
    /// Requested output encoding.
    format: SpeechFormat,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl SpeechRequest {
    /// Validates text and the optional provider voice identifier.
    pub fn new(
        text: String,
        voice: Option<String>,
        format: SpeechFormat,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if text.is_empty()
            || text.len() > MAX_PROMPT_BYTES
            || voice
                .as_ref()
                .is_some_and(|voice| voice.is_empty() || voice.len() > 128)
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::SpeechSynthesis,
            });
        }
        Ok(Self {
            text,
            voice,
            format,
            control,
        })
    }

    /// Text supplied for speech synthesis.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Provider-declared voice identifier, if configured.
    pub fn voice(&self) -> Option<&str> {
        self.voice.as_deref()
    }
    /// Requested encoded audio format.
    pub fn format(&self) -> SpeechFormat {
        self.format
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// Result of speech synthesis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpeechResponse {
    /// Encoded audio output.
    audio: Vec<u8>,
    /// Provider-reported media type.
    media_type: String,
}

impl SpeechResponse {
    /// Validates bounded audio output and the returned media type.
    pub fn new(audio: Vec<u8>, media_type: impl Into<String>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if audio.is_empty()
            || audio.len() > MAX_MEDIA_BYTES
            || !matches!(
                media_type.as_str(),
                "audio/mpeg" | "audio/wav" | "audio/opus"
            )
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::SpeechSynthesis,
            });
        }
        Ok(Self { audio, media_type })
    }

    /// Encoded speech output.
    pub fn audio(&self) -> &[u8] {
        &self.audio
    }
    /// Media type of the encoded output.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
}

/// A model that synthesizes speech from text.
#[async_trait]
pub trait SpeechSynthesisModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Synthesizes speech. Implementations must verify `speech_synthesis` is advertised.
    async fn synthesize(&self, request: SpeechRequest) -> Result<SpeechResponse, ModelError>;
}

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

fn valid_language_tag(value: &str) -> bool {
    if value.len() > 64 {
        return false;
    }
    let subtags = value.split('-').collect::<Vec<_>>();
    let Some(language) = subtags.first() else {
        return false;
    };
    if !(2..=8).contains(&language.len())
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return false;
    }

    let mut index = 1;
    if language.len() <= 3 {
        let mut extlangs = 0;
        while index < subtags.len()
            && extlangs < 3
            && subtags[index].len() == 3
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
        {
            index += 1;
            extlangs += 1;
        }
    }
    if index < subtags.len()
        && subtags[index].len() == 4
        && subtags[index]
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic())
    {
        index += 1;
    }
    if index < subtags.len()
        && ((subtags[index].len() == 2
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic()))
            || (subtags[index].len() == 3
                && subtags[index].bytes().all(|byte| byte.is_ascii_digit())))
    {
        index += 1;
    }
    while index < subtags.len() {
        let subtag = subtags[index];
        let variant = ((5..=8).contains(&subtag.len())
            || (subtag.len() == 4 && subtag.as_bytes()[0].is_ascii_digit()))
            && subtag.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !variant {
            break;
        }
        index += 1;
    }

    let mut extensions = std::collections::BTreeSet::new();
    while index < subtags.len() && subtags[index].len() == 1 {
        let singleton = subtags[index].as_bytes()[0].to_ascii_lowercase();
        if !singleton.is_ascii_alphanumeric() || singleton == b'x' || !extensions.insert(singleton)
        {
            return false;
        }
        index += 1;
        let start = index;
        while index < subtags.len() && (2..=8).contains(&subtags[index].len()) {
            if !subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
            {
                return false;
            }
            index += 1;
        }
        if start == index {
            return false;
        }
    }
    if index < subtags.len() && subtags[index].eq_ignore_ascii_case("x") {
        index += 1;
        let start = index;
        while index < subtags.len()
            && (1..=8).contains(&subtags[index].len())
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
        {
            index += 1;
        }
        return start < index && index == subtags.len();
    }
    index == subtags.len()
}
