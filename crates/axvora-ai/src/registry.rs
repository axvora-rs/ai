use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    ChatModel, ModelCapability, ModelError, ModelId, ModelInfo, ModelProvider, ProviderCallPermit,
    ProviderId,
};

/// Application-owned registry for explicitly configured model providers.
#[derive(Default)]
pub struct ModelRegistry {
    providers: BTreeMap<ProviderId, RegisteredProvider>,
}

struct RegisteredProvider {
    adapter: Arc<dyn ModelProvider>,
    models: Vec<ModelInfo>,
}

impl ModelRegistry {
    /// Registers one provider and validates its model identities and metadata.
    pub fn register<P: ModelProvider + 'static>(&mut self, provider: P) -> Result<(), ModelError> {
        let provider_id = provider.id().clone();
        if self.providers.contains_key(&provider_id) {
            return Err(ModelError::DuplicateProvider(provider_id));
        }
        let registered_ids = self
            .models()?
            .into_iter()
            .map(|model| model.id)
            .collect::<BTreeSet<_>>();
        let provider_models = provider.models();
        let mut model_ids = BTreeSet::new();
        for info in &provider_models {
            if info.provider != provider_id {
                return Err(ModelError::ProviderMetadataMismatch {
                    provider: provider_id,
                });
            }
            if !model_ids.insert(info.id.clone()) || registered_ids.contains(&info.id) {
                return Err(ModelError::DuplicateModel(info.id.clone()));
            }
        }
        self.providers.insert(
            provider_id,
            RegisteredProvider {
                adapter: Arc::new(provider),
                models: provider_models,
            },
        );
        Ok(())
    }

    /// Returns stable metadata for all configured providers, sorted by model id.
    pub fn models(&self) -> Result<Vec<ModelInfo>, ModelError> {
        let mut models = BTreeMap::new();
        for provider in self.providers.values() {
            for model in &provider.models {
                if models.insert(model.id.clone(), model.clone()).is_some() {
                    return Err(ModelError::DuplicateModel(model.id.clone()));
                }
            }
        }
        Ok(models.into_values().collect())
    }

    /// Resolves a registered chat model by its stable model identifier.
    pub(crate) async fn chat_model(
        &self,
        id: &ModelId,
        permit: &ProviderCallPermit,
    ) -> Result<Arc<dyn ChatModel>, ModelError> {
        let info = self
            .models()?
            .into_iter()
            .find(|model| &model.id == id)
            .ok_or_else(|| ModelError::ModelNotFound(id.clone()))?;
        info.capabilities.require(id, ModelCapability::Chat)?;
        let provider = self
            .providers
            .get(&info.provider)
            .ok_or_else(|| ModelError::ModelNotFound(id.clone()))?;
        let model = provider.adapter.chat_model(id, permit).await?;
        if model.info() != &info {
            return Err(ModelError::ProviderContractMismatch { model: id.clone() });
        }
        Ok(model)
    }
}
