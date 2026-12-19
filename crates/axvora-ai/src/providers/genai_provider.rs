use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use genai::{
    Client, ModelIden, ModelSpec, ServiceTarget,
    adapter::AdapterKind,
    chat::{
        ChatMessage as NativeMessage, ChatOptions, ChatRequest as NativeRequest,
        ChatRole as NativeRole, ChatStreamEvent as NativeEvent,
    },
    resolver::{AuthData, Endpoint},
};

use crate::{
    ChatMessage, ChatModel, ChatRequest, ChatResponse, ChatRole, ChatStream, ChatStreamEvent,
    ModelError, ModelId, ModelInfo, ModelProvider, ProviderCallPermit, ProviderErrorKind,
    ProviderId, TokenUsage,
};
use url::Url;

/// Protocol adapter selected for one model target.
#[derive(Clone, Copy)]
pub enum ProviderProtocol {
    /// OpenAI Chat Completions protocol, including compatible cloud services.
    #[cfg(feature = "provider-openai")]
    OpenAiCompatible,
    /// Ollama's native protocol.
    #[cfg(feature = "provider-ollama")]
    Ollama,
    /// Unsloth's OpenAI-compatible API.
    #[cfg(feature = "provider-unsloth")]
    Unsloth,
}

impl ProviderProtocol {
    fn adapter_kind(self) -> AdapterKind {
        match self {
            #[cfg(feature = "provider-openai")]
            Self::OpenAiCompatible => AdapterKind::OpenAI,
            #[cfg(feature = "provider-ollama")]
            Self::Ollama => AdapterKind::Ollama,
            #[cfg(feature = "provider-unsloth")]
            Self::Unsloth => AdapterKind::OpenAI,
        }
    }
}

/// Configuration for one explicitly declared provider model.
pub struct GenAiModelConfig {
    /// AXVORA model identity and declared capability set.
    pub info: ModelInfo,
    /// Native GenAI protocol used by this model.
    pub protocol: ProviderProtocol,
    /// Model name understood by the configured provider.
    pub native_model_id: String,
    /// Complete service endpoint, such as `https://api.openai.com/v1/`.
    pub endpoint: String,
    /// Secret-source authentication. `AuthData` redacts values from its debug output.
    pub auth: AuthData,
    /// Native GenAI chat options retained for provider-specific behavior.
    pub options: Option<ChatOptions>,
}

/// Replaceable provider implementing only explicitly declared chat capabilities.
pub struct GenAiProvider {
    id: ProviderId,
    models: BTreeMap<ModelId, Arc<GenAiChatModel>>,
}

impl GenAiProvider {
    /// Creates a provider from explicit model targets and secret-source credentials.
    pub fn new(id: ProviderId, configs: Vec<GenAiModelConfig>) -> Result<Self, ModelError> {
        let client = Client::new().map_err(|_| ModelError::ProviderFailure {
            provider: id.clone(),
            kind: ProviderErrorKind::Other,
            retryable: false,
        })?;
        let mut models = BTreeMap::new();
        for config in configs {
            let capabilities = &config.info.capabilities;
            if config.info.provider != id
                || !capabilities.chat
                || capabilities.completion
                || capabilities.embeddings
                || capabilities.reranking
                || capabilities.vision
                || capabilities.audio_transcription
                || capabilities.speech_synthesis
                || capabilities.image_generation
                || capabilities.structured_output
                || capabilities.tool_calling
                || !is_allowed_endpoint(&config.endpoint)
            {
                return Err(ModelError::InvalidProviderConfiguration);
            }
            let target = ServiceTarget {
                endpoint: Endpoint::from_owned(config.endpoint),
                auth: config.auth,
                model: ModelIden::new(config.protocol.adapter_kind(), config.native_model_id),
            };
            let model = Arc::new(GenAiChatModel {
                info: config.info.clone(),
                spec: ModelSpec::from_target(target),
                client: client.clone(),
                options: config.options,
            });
            if models.insert(config.info.id.clone(), model).is_some() {
                return Err(ModelError::DuplicateModel(config.info.id));
            }
        }
        Ok(Self { id, models })
    }
}

struct GenAiChatModel {
    info: ModelInfo,
    spec: ModelSpec,
    client: Client,
    options: Option<ChatOptions>,
}

#[async_trait]
impl ModelProvider for GenAiProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn models(&self) -> Vec<ModelInfo> {
        self.models
            .values()
            .map(|model| model.info.clone())
            .collect()
    }

    async fn chat_model(
        &self,
        model: &ModelId,
        _permit: &ProviderCallPermit,
    ) -> Result<Arc<dyn ChatModel>, ModelError> {
        self.models
            .get(model)
            .cloned()
            .map(|model| model as Arc<dyn ChatModel>)
            .ok_or_else(|| ModelError::ModelNotFound(model.clone()))
    }
}

#[async_trait]
impl ChatModel for GenAiChatModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn complete(
        &self,
        _permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatResponse, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, crate::ModelCapability::Chat)?;
        let control = request.control.clone();
        let output_limit = request.max_output_tokens;
        let native = to_native_request(request);
        let options = output_limit.map(|limit| {
            self.options
                .clone()
                .unwrap_or_default()
                .with_max_tokens(limit)
        });
        let options = options.as_ref().or(self.options.as_ref());
        let response = control
            .run(async {
                self.client
                    .exec_chat(self.spec.clone(), native, options)
                    .await
                    .map_err(|error| map_provider_error(&self.info.provider, error))
            })
            .await?;
        let genai::chat::ChatResponse {
            content,
            usage,
            stop_reason,
            ..
        } = response;
        let content = content
            .into_first_text()
            .ok_or_else(|| ModelError::ProviderFailure {
                provider: self.info.provider.clone(),
                kind: ProviderErrorKind::ResponseDecode,
                retryable: false,
            })?;
        Ok(ChatResponse {
            content,
            usage: Some(TokenUsage {
                input_tokens: usage
                    .prompt_tokens
                    .and_then(|count| u64::try_from(count).ok()),
                output_tokens: usage
                    .completion_tokens
                    .and_then(|count| u64::try_from(count).ok()),
            }),
            finish_reason: stop_reason.map(|reason| reason.raw().to_owned()),
        })
    }

    async fn stream(
        &self,
        _permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatStream, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, crate::ModelCapability::Streaming)?;
        let control = request.control.clone();
        let output_limit = request.max_output_tokens;
        let options = output_limit.map(|limit| {
            self.options
                .clone()
                .unwrap_or_default()
                .with_max_tokens(limit)
        });
        let options = options.as_ref().or(self.options.as_ref());
        let response = control
            .run(async {
                self.client
                    .exec_chat_stream(self.spec.clone(), to_native_request(request), options)
                    .await
                    .map_err(|error| map_provider_error(&self.info.provider, error))
            })
            .await?;
        let provider = self.info.provider.clone();
        let events = futures_util::stream::unfold(
            (response.stream, false, None, false),
            move |(mut source, finish_pending, finish_reason, done)| {
                let provider = provider.clone();
                async move {
                    if done {
                        return None;
                    }
                    if finish_pending {
                        return Some((
                            Ok(ChatStreamEvent::Finished {
                                reason: finish_reason,
                            }),
                            (source, false, None, true),
                        ));
                    }
                    loop {
                        match futures_util::StreamExt::next(&mut source).await {
                            Some(Ok(NativeEvent::Chunk(chunk))) => {
                                return Some((
                                    Ok(ChatStreamEvent::Text(chunk.content)),
                                    (source, false, None, false),
                                ));
                            }
                            Some(Ok(NativeEvent::End(end))) => {
                                let finish_reason = end
                                    .captured_stop_reason
                                    .map(|reason| reason.raw().to_owned());
                                if let Some(usage) = end.captured_usage {
                                    return Some((
                                        Ok(ChatStreamEvent::Usage(TokenUsage {
                                            input_tokens: usage
                                                .prompt_tokens
                                                .and_then(|count| u64::try_from(count).ok()),
                                            output_tokens: usage
                                                .completion_tokens
                                                .and_then(|count| u64::try_from(count).ok()),
                                        })),
                                        (source, true, finish_reason, false),
                                    ));
                                }
                                return Some((
                                    Ok(ChatStreamEvent::Finished {
                                        reason: finish_reason,
                                    }),
                                    (source, false, None, true),
                                ));
                            }
                            Some(Ok(_)) => continue,
                            Some(Err(error)) => {
                                return Some((
                                    Err(map_provider_error(&provider, error)),
                                    (source, false, None, true),
                                ));
                            }
                            None => return None,
                        }
                    }
                }
            },
        );
        Ok(control.guard_stream(Box::pin(events)))
    }
}

fn to_native_request(request: ChatRequest) -> NativeRequest {
    NativeRequest::new(
        request
            .messages
            .into_iter()
            .map(to_native_message)
            .collect(),
    )
}

fn to_native_message(message: ChatMessage) -> NativeMessage {
    let role = match message.role {
        ChatRole::System => NativeRole::System,
        ChatRole::User => NativeRole::User,
        ChatRole::Assistant => NativeRole::Assistant,
    };
    NativeMessage::new(role, message.content)
}

fn map_provider_error(provider: &ProviderId, error: genai::Error) -> ModelError {
    let kind = match &error {
        genai::Error::RequiresApiKey { .. }
        | genai::Error::NoAuthResolver { .. }
        | genai::Error::NoAuthData { .. } => ProviderErrorKind::Authentication,
        genai::Error::HttpError { status, .. }
            if status.as_u16() == 401 || status.as_u16() == 403 =>
        {
            ProviderErrorKind::Authentication
        }
        genai::Error::HttpError { status, .. } if status.as_u16() == 429 => {
            ProviderErrorKind::RateLimited
        }
        genai::Error::HttpError { status, .. }
            if status.as_u16() == 400 || status.as_u16() == 422 =>
        {
            ProviderErrorKind::InvalidRequest
        }
        genai::Error::HttpError { status, .. } if status.is_server_error() => {
            ProviderErrorKind::Unavailable
        }
        genai::Error::ChatResponseGeneration { .. } | genai::Error::StreamParse { .. } => {
            ProviderErrorKind::ResponseDecode
        }
        _ => ProviderErrorKind::Other,
    };
    // Error payloads may contain prompts, responses, URLs, or credentials.
    ModelError::ProviderFailure {
        provider: provider.clone(),
        kind,
        retryable: false,
    }
}

fn is_allowed_endpoint(endpoint: &str) -> bool {
    let Ok(url) = Url::parse(endpoint) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => url.host_str().is_some_and(|host| {
            host == "localhost" || host == "127.0.0.1" || host == "[::1]" || host == "::1"
        }),
        _ => false,
    }
}
