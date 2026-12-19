#![cfg(any(
    feature = "provider-openai",
    feature = "provider-ollama",
    feature = "provider-unsloth"
))]

use std::sync::Arc;

use axvora_ai::{
    ChatMessage, ChatRequest, ChatRole, DataClassification, GenAiModelConfig, GenAiProvider,
    ModelCapabilities, ModelInfo, ModelRegistry, PolicyModelGateway, ProviderApproval, ProviderId,
    ProviderProtocol, RouteCandidate, RoutingPolicy,
};
use genai::resolver::AuthData;

fn info(provider: &str, model: &str) -> ModelInfo {
    ModelInfo {
        id: axvora_ai::ModelId::new(model)
            .unwrap_or_else(|error| panic!("valid test model id: {error}")),
        provider: ProviderId::new(provider)
            .unwrap_or_else(|error| panic!("valid test provider id: {error}")),
        capabilities: ModelCapabilities {
            chat: true,
            ..Default::default()
        },
    }
}

async fn complete_live(
    protocol: ProviderProtocol,
    provider_name: &str,
    model_name: String,
    endpoint: String,
    auth: AuthData,
    local: bool,
    billable: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let model_info = info(provider_name, &model_name);
    let provider = GenAiProvider::new(
        model_info.provider.clone(),
        vec![GenAiModelConfig {
            info: model_info.clone(),
            protocol,
            native_model_id: model_name,
            endpoint,
            auth,
            options: None,
        }],
    )?;
    let mut registry = ModelRegistry::default();
    registry.register(provider)?;
    let gateway = PolicyModelGateway::new(
        Arc::new(registry),
        [RouteCandidate {
            model: model_info.clone(),
            local,
            region: Some("test".to_owned()),
            approval: ProviderApproval::new([DataClassification::Public], false),
            healthy: true,
            estimated_cost_micros_per_1k_tokens: 0,
            estimated_latency_ms: 0,
            billable,
        }],
    )?;
    let mut policy =
        RoutingPolicy::new(axvora_ai::ModelCapability::Chat, DataClassification::Public);
    policy.allowed_providers.push(model_info.provider.clone());
    let response = gateway
        .complete(
            &model_info.id,
            &policy,
            ChatRequest {
                messages: vec![ChatMessage {
                    role: ChatRole::User,
                    content: "Reply with the single word READY.".to_owned(),
                }],
                max_output_tokens: Some(8),
                control: Default::default(),
            },
        )
        .await?;
    assert!(
        !response.content.trim().is_empty(),
        "provider returned no content"
    );
    Ok(())
}

#[cfg(feature = "provider-ollama")]
#[tokio::test]
#[ignore = "requires a pulled local Ollama model"]
async fn ollama_live_chat_completes() -> Result<(), Box<dyn std::error::Error>> {
    let model = std::env::var("AXVORA_TEST_OLLAMA_MODEL")?;
    let endpoint = std::env::var("AXVORA_TEST_OLLAMA_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:11434".to_owned());
    complete_live(
        ProviderProtocol::Ollama,
        "ollama-live",
        model,
        endpoint,
        AuthData::None,
        true,
        false,
    )
    .await
}

#[cfg(feature = "provider-unsloth")]
#[tokio::test]
#[ignore = "requires a configured local Unsloth API and model"]
async fn unsloth_live_chat_completes() -> Result<(), Box<dyn std::error::Error>> {
    let model = std::env::var("AXVORA_TEST_UNSLOTH_MODEL")?;
    let endpoint = std::env::var("AXVORA_TEST_UNSLOTH_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:30000/v1/".to_owned());
    complete_live(
        ProviderProtocol::Unsloth,
        "unsloth-live",
        model,
        endpoint,
        AuthData::from_env("AXVORA_UNSLOTH_API_KEY"),
        true,
        false,
    )
    .await
}

#[cfg(feature = "provider-openai")]
#[tokio::test]
#[ignore = "requires OpenAI credentials and an explicitly configured model"]
async fn openai_live_chat_completes() -> Result<(), Box<dyn std::error::Error>> {
    let model = std::env::var("AXVORA_TEST_OPENAI_MODEL")?;
    let endpoint = std::env::var("AXVORA_TEST_OPENAI_ENDPOINT")
        .unwrap_or_else(|_| "https://api.openai.com/v1/".to_owned());
    complete_live(
        ProviderProtocol::OpenAiCompatible,
        "openai-live",
        model,
        endpoint,
        AuthData::from_env("OPENAI_API_KEY"),
        false,
        true,
    )
    .await
}
