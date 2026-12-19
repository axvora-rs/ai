use async_trait::async_trait;
use axvora_ai::testing::{FixedChatModel, FixedProvider};
use axvora_ai::{
    ChatMessage, ChatRequest, ChatResponse, ChatRole, DataClassification, ModelCapabilities,
    ModelCapability, ModelError, ModelId, ModelInfo, ModelRegistry, PolicyModelGateway,
    ProviderApproval, ProviderCallPermit, RouteCandidate, RoutingPolicy,
};
use axvora_ai::{ChatModel, ModelProvider, ProviderId};
use std::sync::Arc;

fn info(id: &str, provider: &str, chat: bool) -> ModelInfo {
    ModelInfo {
        id: ModelId::new(id).unwrap_or_else(|error| panic!("test model id is valid: {error}")),
        provider: ProviderId::new(provider)
            .unwrap_or_else(|error| panic!("test provider id is valid: {error}")),
        capabilities: ModelCapabilities {
            chat,
            max_context_tokens: Some(4096),
            ..ModelCapabilities::default()
        },
    }
}

fn candidate(model: ModelInfo) -> RouteCandidate {
    RouteCandidate {
        model,
        local: true,
        region: None,
        approval: ProviderApproval::new([DataClassification::Public], true),
        healthy: true,
        estimated_cost_micros_per_1k_tokens: 0,
        estimated_latency_ms: 0,
        billable: false,
    }
}

fn policy(provider: ProviderId, capability: ModelCapability) -> RoutingPolicy {
    let mut policy = RoutingPolicy::new(capability, DataClassification::Public);
    policy.allowed_providers.push(provider);
    policy.local_only = true;
    policy
}

#[test]
fn model_ids_reject_uppercase_and_whitespace() {
    assert_eq!(
        ModelId::new("Local.Assistant"),
        Err(ModelError::InvalidModelId)
    );
    assert_eq!(
        ModelId::new("local assistant"),
        Err(ModelError::InvalidModelId)
    );
    assert_eq!(
        ModelId::new("local.assistant")
            .unwrap_or_else(|error| panic!("test model id is valid: {error}"))
            .as_str(),
        "local.assistant"
    );
    assert_eq!(
        ModelId::new("a".repeat(129)),
        Err(ModelError::InvalidModelId)
    );
    assert_eq!(ProviderId::new("Cloud"), Err(ModelError::InvalidProviderId));
}

#[test]
fn unsupported_capabilities_are_explicit() {
    let model = info("local.assistant", "local", true);
    assert_eq!(
        model
            .capabilities
            .require(&model.id, ModelCapability::Vision),
        Err(ModelError::UnsupportedCapability {
            model: model.id,
            capability: ModelCapability::Vision,
        })
    );
}

#[tokio::test]
async fn registry_resolves_a_deterministic_chat_provider() {
    let model_info = info("local.assistant", "local", true);
    let model = FixedChatModel::new(
        model_info.clone(),
        ChatResponse {
            content: "synthetic answer".to_owned(),
            usage: None,
            finish_reason: Some("stop".to_owned()),
        },
    );
    let mut registry = ModelRegistry::default();
    registry
        .register(FixedProvider::new(
            ProviderId::new("local")
                .unwrap_or_else(|error| panic!("test provider id is valid: {error}")),
            model,
        ))
        .unwrap_or_else(|error| panic!("provider registers: {error}"));

    let gateway = PolicyModelGateway::new(Arc::new(registry), [candidate(model_info.clone())])
        .unwrap_or_else(|error| panic!("policy gateway builds: {error}"));
    #[cfg(feature = "telemetry")]
    let gateway = gateway
        .enable_telemetry()
        .unwrap_or_else(|error| panic!("telemetry configuration is bounded: {error}"));
    #[cfg(feature = "telemetry")]
    assert!(gateway.record_cost(&model_info.id, axvora_ai::CostKind::Estimated, 1_000,));
    let response = gateway
        .complete(
            &model_info.id,
            &policy(model_info.provider.clone(), ModelCapability::Chat),
            ChatRequest {
                messages: vec![ChatMessage {
                    role: ChatRole::User,
                    content: "hello".to_owned(),
                }],
                max_output_tokens: Some(32),
                control: Default::default(),
            },
        )
        .await
        .unwrap_or_else(|error| panic!("mock completion succeeds: {error}"));
    assert_eq!(response.content, "synthetic answer");
}

#[tokio::test]
async fn policy_gateway_denies_unapproved_classification_before_provider_dispatch() {
    let model_info = info("local.assistant", "local", true);
    let model = FixedChatModel::new(
        model_info.clone(),
        ChatResponse {
            content: "must not dispatch".to_owned(),
            usage: None,
            finish_reason: None,
        },
    );
    let mut registry = ModelRegistry::default();
    registry
        .register(FixedProvider::new(model_info.provider.clone(), model))
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = PolicyModelGateway::new(Arc::new(registry), [candidate(model_info.clone())])
        .unwrap_or_else(|error| panic!("policy gateway builds: {error}"));
    let mut restricted =
        RoutingPolicy::new(ModelCapability::Chat, DataClassification::Confidential);
    restricted
        .allowed_providers
        .push(model_info.provider.clone());

    assert!(matches!(
        gateway
            .complete(
                &model_info.id,
                &restricted,
                ChatRequest {
                    messages: vec![ChatMessage {
                        role: ChatRole::User,
                        content: "synthetic secret".to_owned(),
                    }],
                    max_output_tokens: Some(32),
                    control: Default::default(),
                },
            )
            .await,
        Err(ModelError::PolicyDenied)
    ));
}

#[tokio::test]
async fn registry_rejects_a_model_without_chat_support() {
    let model_info = info("local.embedder", "local", false);
    let model = FixedChatModel::new(
        model_info.clone(),
        ChatResponse {
            content: String::new(),
            usage: None,
            finish_reason: None,
        },
    );
    let mut registry = ModelRegistry::default();
    registry
        .register(FixedProvider::new(
            ProviderId::new("local")
                .unwrap_or_else(|error| panic!("test provider id is valid: {error}")),
            model,
        ))
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = PolicyModelGateway::new(Arc::new(registry), [candidate(model_info.clone())])
        .unwrap_or_else(|error| panic!("policy gateway builds: {error}"));
    assert!(matches!(
        gateway
            .complete(
                &model_info.id,
                &policy(model_info.provider.clone(), ModelCapability::Chat),
                ChatRequest {
                    messages: Vec::new(),
                    max_output_tokens: None,
                    control: Default::default(),
                },
            )
            .await,
        Err(ModelError::UnsupportedCapability {
            capability: ModelCapability::Chat,
            ..
        })
    ));
}

#[tokio::test]
async fn fixed_provider_reports_streaming_as_unsupported() {
    let model_info = info("local.assistant", "local", true);
    let model = FixedChatModel::new(
        model_info.clone(),
        ChatResponse {
            content: "synthetic answer".to_owned(),
            usage: None,
            finish_reason: None,
        },
    );
    let mut registry = ModelRegistry::default();
    registry
        .register(FixedProvider::new(model_info.provider.clone(), model))
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = PolicyModelGateway::new(Arc::new(registry), [candidate(model_info.clone())])
        .unwrap_or_else(|error| panic!("policy gateway builds: {error}"));
    assert!(matches!(
        gateway
            .stream(
                &model_info.id,
                &policy(model_info.provider, ModelCapability::Streaming),
                ChatRequest {
                    messages: Vec::new(),
                    max_output_tokens: None,
                    control: Default::default(),
                },
            )
            .await,
        Err(ModelError::UnsupportedCapability {
            capability: ModelCapability::Streaming,
            ..
        })
    ));
}

#[tokio::test]
async fn registry_rejects_provider_returning_a_different_model() {
    let advertised = info("local.assistant", "local", true);
    let returned = info("local.other", "local", true);
    let model = FixedChatModel::new(
        returned,
        ChatResponse {
            content: "wrong model".to_owned(),
            usage: None,
            finish_reason: None,
        },
    );
    let mut registry = ModelRegistry::default();
    registry
        .register(MismatchedProvider {
            provider: ProviderId::new("local")
                .unwrap_or_else(|error| panic!("test provider id is valid: {error}")),
            advertised: advertised.clone(),
            model,
        })
        .unwrap_or_else(|error| panic!("provider registers: {error}"));

    let gateway = PolicyModelGateway::new(Arc::new(registry), [candidate(advertised.clone())])
        .unwrap_or_else(|error| panic!("policy gateway builds: {error}"));
    assert!(matches!(
        gateway
            .complete(
                &advertised.id,
                &policy(advertised.provider.clone(), ModelCapability::Chat),
                ChatRequest {
                    messages: Vec::new(),
                    max_output_tokens: None,
                    control: Default::default(),
                },
            )
            .await,
        Err(ModelError::ProviderContractMismatch { .. })
    ));
}

struct MismatchedProvider {
    provider: ProviderId,
    advertised: ModelInfo,
    model: FixedChatModel,
}

#[async_trait]
impl ModelProvider for MismatchedProvider {
    fn id(&self) -> &ProviderId {
        &self.provider
    }

    fn models(&self) -> Vec<ModelInfo> {
        vec![self.advertised.clone()]
    }

    async fn chat_model(
        &self,
        _model: &ModelId,
        _permit: &ProviderCallPermit,
    ) -> Result<Arc<dyn ChatModel>, ModelError> {
        Ok(Arc::new(self.model.clone()))
    }
}
