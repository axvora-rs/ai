use std::sync::Arc;

use async_trait::async_trait;

use crate::{
    ChatModel, ChatRequest, ChatResponse, ChatStream, ModelCapability, ModelError, ModelId,
    ModelInfo, ModelProvider, ProviderCallPermit, ProviderId,
};

/// Deterministic chat model for tests and local examples.
#[derive(Clone)]
pub struct FixedChatModel {
    info: ModelInfo,
    response: ChatResponse,
}

impl FixedChatModel {
    /// Creates a model returning the same synthetic response for every request.
    pub fn new(info: ModelInfo, response: ChatResponse) -> Self {
        Self { info, response }
    }
}

#[async_trait]
impl ChatModel for FixedChatModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn complete(
        &self,
        _permit: &ProviderCallPermit,
        _request: ChatRequest,
    ) -> Result<ChatResponse, ModelError> {
        Ok(self.response.clone())
    }

    async fn stream(
        &self,
        _permit: &ProviderCallPermit,
        _request: ChatRequest,
    ) -> Result<ChatStream, ModelError> {
        Err(ModelError::UnsupportedCapability {
            model: self.info.id.clone(),
            capability: ModelCapability::Streaming,
        })
    }
}

/// Provider adapter exposing one deterministic model.
pub struct FixedProvider {
    id: ProviderId,
    model: FixedChatModel,
}

impl FixedProvider {
    /// Creates a provider exposing exactly one deterministic model.
    pub fn new(id: ProviderId, model: FixedChatModel) -> Self {
        Self { id, model }
    }
}

#[async_trait]
impl ModelProvider for FixedProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn models(&self) -> Vec<ModelInfo> {
        vec![self.model.info().clone()]
    }

    async fn chat_model(
        &self,
        model: &ModelId,
        _permit: &ProviderCallPermit,
    ) -> Result<Arc<dyn ChatModel>, ModelError> {
        if &self.model.info().id != model {
            return Err(ModelError::ModelNotFound(model.clone()));
        }
        Ok(Arc::new(self.model.clone()))
    }
}
