use std::{fmt, future::Future, pin::Pin};

use async_trait::async_trait;
use futures_util::{Stream, StreamExt, stream};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

fn is_valid_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._:/-".contains(&byte)
        })
}

/// Stable identifier for a configured model, such as `local.assistant`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ModelId(String);

impl ModelId {
    /// Validates a lowercase, namespaced model identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if !is_valid_identifier(&value) {
            return Err(ModelError::InvalidModelId);
        }
        Ok(Self(value))
    }

    /// Returns the identifier as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ModelId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Stable identifier for a configured model provider.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ProviderId(String);

impl ProviderId {
    /// Validates a lowercase provider identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if !is_valid_identifier(&value) {
            return Err(ModelError::InvalidProviderId);
        }
        Ok(Self(value))
    }

    /// Returns the identifier as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ProviderId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A capability whose support must be explicitly advertised by a model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelCapability {
    /// Text conversation requests.
    Chat,
    /// Single-prompt text generation.
    Completion,
    /// Vector embedding generation.
    Embeddings,
    /// Ranking a set of candidate documents.
    Reranking,
    /// Image input or analysis.
    Vision,
    /// Audio-to-text transcription.
    AudioTranscription,
    /// Text-to-audio generation.
    SpeechSynthesis,
    /// Image generation.
    ImageGeneration,
    /// Incremental response delivery.
    Streaming,
    /// Provider-constrained structured output.
    StructuredOutput,
    /// Model-selected function calls.
    ToolCalling,
}

impl fmt::Display for ModelCapability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Chat => "chat",
            Self::Completion => "completion",
            Self::Embeddings => "embeddings",
            Self::Reranking => "reranking",
            Self::Vision => "vision",
            Self::AudioTranscription => "audio transcription",
            Self::SpeechSynthesis => "speech synthesis",
            Self::ImageGeneration => "image generation",
            Self::Streaming => "streaming",
            Self::StructuredOutput => "structured output",
            Self::ToolCalling => "tool calling",
        };
        formatter.write_str(name)
    }
}

/// Explicit model operations and limits; absent features are never inferred.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    /// Supports text chat.
    pub chat: bool,
    /// Supports single-prompt completion.
    pub completion: bool,
    /// Supports text embeddings.
    pub embeddings: bool,
    /// Supports reranking candidate inputs.
    pub reranking: bool,
    /// Supports image inputs.
    pub vision: bool,
    /// Supports audio transcription.
    pub audio_transcription: bool,
    /// Supports speech synthesis.
    pub speech_synthesis: bool,
    /// Supports image generation.
    pub image_generation: bool,
    /// Supports streaming for the relevant operation.
    pub streaming: bool,
    /// Supports provider-constrained structured output.
    pub structured_output: bool,
    /// Supports model-generated tool calls.
    pub tool_calling: bool,
    /// Maximum supported input context in tokens, when known.
    pub max_context_tokens: Option<u32>,
    /// Maximum output in tokens, when known.
    pub max_output_tokens: Option<u32>,
    /// Supported response format names.
    #[serde(default)]
    pub response_formats: Vec<String>,
    /// Provider-specific capabilities not represented by common flags.
    #[serde(default)]
    pub provider_features: Vec<String>,
}

impl ModelCapabilities {
    /// Returns an explicit error when the model does not advertise an operation.
    pub fn require(&self, model: &ModelId, capability: ModelCapability) -> Result<(), ModelError> {
        let supported = match capability {
            ModelCapability::Chat => self.chat,
            ModelCapability::Completion => self.completion,
            ModelCapability::Embeddings => self.embeddings,
            ModelCapability::Reranking => self.reranking,
            ModelCapability::Vision => self.vision,
            ModelCapability::AudioTranscription => self.audio_transcription,
            ModelCapability::SpeechSynthesis => self.speech_synthesis,
            ModelCapability::ImageGeneration => self.image_generation,
            ModelCapability::Streaming => self.streaming,
            ModelCapability::StructuredOutput => self.structured_output,
            ModelCapability::ToolCalling => self.tool_calling,
        };
        if supported {
            Ok(())
        } else {
            Err(ModelError::UnsupportedCapability {
                model: model.clone(),
                capability,
            })
        }
    }
}

/// Provider and capability metadata for a model registered with AXVORA.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Stable model identifier.
    pub id: ModelId,
    /// Stable provider identifier.
    pub provider: ProviderId,
    /// Declared provider capability and model limit metadata.
    pub capabilities: ModelCapabilities,
}

/// A role-tagged chat message.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Message role.
    pub role: ChatRole,
    /// Plain text message content.
    pub content: String,
}

impl fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMessage")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// Supported conversation roles in a provider-neutral chat request.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    /// System role; callers should supply only trusted application instructions here.
    System,
    /// Caller-provided content.
    User,
    /// Previously generated model content.
    Assistant,
}

/// Input for one chat completion.
#[derive(Clone)]
pub struct ChatRequest {
    /// Ordered conversation messages.
    pub messages: Vec<ChatMessage>,
    /// Optional maximum output token budget.
    pub max_output_tokens: Option<u32>,
    /// Cancellation and monotonic deadline propagated through the gateway.
    pub control: RequestControl,
}

/// Cooperative cancellation and deadline controls for one provider call.
#[derive(Clone)]
pub struct RequestControl {
    cancellation: CancellationToken,
    deadline: Option<Instant>,
}

impl RequestControl {
    /// Creates an uncancelled request with no deadline.
    pub fn new() -> Self {
        Self {
            cancellation: CancellationToken::new(),
            deadline: None,
        }
    }

    /// Creates controls using a caller-owned cancellation token and deadline.
    pub fn with_deadline(cancellation: CancellationToken, deadline: Option<Instant>) -> Self {
        Self {
            cancellation,
            deadline,
        }
    }

    /// Returns a clone of the cancellation token for request propagation.
    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    /// Returns the absolute monotonic deadline, if one was supplied.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Runs one provider future until it completes, is cancelled, or reaches its deadline.
    pub async fn run<T>(
        &self,
        operation: impl Future<Output = Result<T, ModelError>>,
    ) -> Result<T, ModelError> {
        let cancellation = self.cancellation.clone();
        let deadline = deadline_wait(self.deadline);
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(ModelError::Cancelled),
            _ = deadline => Err(ModelError::DeadlineExceeded),
            result = operation => result,
        }
    }

    /// Stops polling a provider stream on cancellation or deadline expiry.
    pub fn guard_stream(&self, source: ChatStream) -> ChatStream {
        let control = self.clone();
        let events = stream::unfold(
            (source, control, false),
            |(mut source, control, done)| async move {
                if done {
                    return None;
                }
                let cancellation = control.cancellation.clone();
                let deadline = deadline_wait(control.deadline);
                tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => Some((Err(ModelError::Cancelled), (source, control, true))),
                    _ = deadline => Some((Err(ModelError::DeadlineExceeded), (source, control, true))),
                    item = source.next() => item.map(|item| (item, (source, control, false))),
                }
            },
        );
        Box::pin(events)
    }
}

impl Default for RequestControl {
    fn default() -> Self {
        Self::new()
    }
}

async fn deadline_wait(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending::<()>().await,
    }
}

/// Token counts returned when a provider reports usage.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TokenUsage {
    /// Provider-reported input token count.
    pub input_tokens: Option<u64>,
    /// Provider-reported output token count.
    pub output_tokens: Option<u64>,
}

/// A completed chat response.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    /// Generated plain text.
    pub content: String,
    /// Provider-reported usage, when available.
    pub usage: Option<TokenUsage>,
    /// Provider finish reason, when available.
    pub finish_reason: Option<String>,
}

/// A typed event emitted during a streaming chat response.
#[derive(Clone, Eq, PartialEq)]
pub enum ChatStreamEvent {
    /// Text content delta.
    Text(String),
    /// Usage metadata, possibly emitted at the end of a stream.
    Usage(TokenUsage),
    /// End of the response.
    Finished {
        /// Provider-reported finish reason, when available.
        reason: Option<String>,
    },
}

/// A stream of chat events returned by providers that advertise streaming.
pub type ChatStream =
    Pin<Box<dyn Stream<Item = Result<ChatStreamEvent, ModelError>> + Send + 'static>>;

/// Error returned by provider-neutral model contracts.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ModelError {
    /// A model identifier did not match the identifier grammar.
    #[error("invalid model identifier")]
    InvalidModelId,
    /// A provider identifier did not match the identifier grammar.
    #[error("invalid provider identifier")]
    InvalidProviderId,
    /// A provider configuration did not match its declared identity or capabilities.
    #[error("invalid provider model configuration")]
    InvalidProviderConfiguration,
    /// A provider described a model as owned by a different provider.
    #[error("provider `{provider}` metadata is attributed to a different provider")]
    ProviderMetadataMismatch {
        /// Provider whose metadata lists another provider identity.
        provider: ProviderId,
    },
    /// A model identifier was already registered.
    #[error("model `{0}` is already registered")]
    DuplicateModel(ModelId),
    /// A provider identifier was already registered.
    #[error("provider `{0}` is already registered")]
    DuplicateProvider(ProviderId),
    /// The provider instance no longer matches the metadata registered at startup.
    #[error("provider contract changed for model `{model}`")]
    ProviderContractMismatch {
        /// Model whose adapter metadata no longer matches its registration.
        model: ModelId,
    },
    /// No configured provider advertised the requested model.
    #[error("model `{0}` is not registered")]
    ModelNotFound(ModelId),
    /// Trusted provider, locality, region, or classification policy denied the request.
    #[error("model request denied by provider policy")]
    PolicyDenied,
    /// The requested operation was not declared by this model.
    #[error("model `{model}` does not support {capability}")]
    UnsupportedCapability {
        /// Model that does not advertise the requested operation.
        model: ModelId,
        /// Operation requested by the caller.
        capability: ModelCapability,
    },
    /// A normalized, non-sensitive failure from a provider adapter.
    #[error("provider `{provider}` failed ({kind}, retryable: {retryable})")]
    ProviderFailure {
        /// Normalized provider identifier.
        provider: ProviderId,
        /// Sanitized category of the failure.
        kind: ProviderErrorKind,
        /// Whether retrying the operation may succeed.
        retryable: bool,
    },
    /// The caller cancelled the request.
    #[error("request was cancelled")]
    Cancelled,
    /// The request deadline elapsed before completion.
    #[error("request deadline elapsed")]
    DeadlineExceeded,
    /// A capability-specific request violated its input or resource bounds.
    #[error("invalid {capability} request")]
    InvalidCapabilityRequest {
        /// Operation whose request validation failed.
        capability: ModelCapability,
    },
}

/// Sanitized provider failure category suitable for application diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderErrorKind {
    /// Credentials were rejected or absent.
    Authentication,
    /// The provider rejected the request.
    InvalidRequest,
    /// The provider applied a rate limit.
    RateLimited,
    /// The request exceeded its deadline.
    Timeout,
    /// The provider could not process the request.
    Unavailable,
    /// The provider response could not be decoded.
    ResponseDecode,
    /// A provider failure with no more specific safe classification.
    Other,
}

impl fmt::Display for ProviderErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Authentication => "authentication error",
            Self::InvalidRequest => "invalid request",
            Self::RateLimited => "rate limited",
            Self::Timeout => "timeout",
            Self::Unavailable => "unavailable",
            Self::ResponseDecode => "response decode error",
            Self::Other => "provider error",
        };
        formatter.write_str(name)
    }
}

/// One provider-neutral chat model implementation.
#[async_trait]
pub trait ChatModel: Send + Sync {
    /// Returns stable model metadata.
    fn info(&self) -> &ModelInfo;

    /// Runs one non-streaming completion.
    async fn complete(
        &self,
        permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatResponse, ModelError>;

    /// Runs one streaming completion when explicitly supported.
    async fn stream(
        &self,
        permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatStream, ModelError>;
}

/// Opaque proof that a model call passed through the policy-enforcing gateway.
/// It has no public constructor and is valid only for the in-flight provider call.
pub struct ProviderCallPermit(());

impl ProviderCallPermit {
    pub(crate) fn new() -> Self {
        Self(())
    }
}

/// A replaceable provider that exposes its supported model instances.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Returns this provider's stable identifier.
    fn id(&self) -> &ProviderId;
    /// Lists the provider's configured model metadata.
    fn models(&self) -> Vec<ModelInfo>;
    /// Resolves a model only when it belongs to this provider.
    async fn chat_model(
        &self,
        model: &ModelId,
        permit: &ProviderCallPermit,
    ) -> Result<std::sync::Arc<dyn ChatModel>, ModelError>;
}
