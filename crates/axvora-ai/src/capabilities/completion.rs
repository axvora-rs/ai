use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl, TokenUsage};

use super::{MAX_OUTPUT_TOKENS, MAX_PROMPT_BYTES, MAX_TEXT_RESPONSE_BYTES, validate_output_limit};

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
