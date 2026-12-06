use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use axvora_ai::{
    ChatMessage, ChatModel, ChatRequest, ChatResponse, ChatRole, ChatStream, DataClassification,
    GenAiModelConfig, GenAiProvider, ModelCapabilities, ModelCapability, ModelError, ModelId,
    ModelInfo, ModelProvider, ModelRegistry, PolicyModelGateway, ProviderApproval,
    ProviderCallPermit, ProviderId, ProviderProtocol, RequestControl, RouteCandidate,
    RoutingPolicy,
};
use genai::resolver::AuthData;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::Instant,
};

fn provider_info() -> ModelInfo {
    ModelInfo {
        id: ModelId::new("cloud.test")
            .unwrap_or_else(|error| panic!("valid test model id: {error}")),
        provider: ProviderId::new("cloud")
            .unwrap_or_else(|error| panic!("valid provider id: {error}")),
        capabilities: ModelCapabilities {
            chat: true,
            streaming: true,
            ..Default::default()
        },
    }
}

fn candidate(info: ModelInfo) -> RouteCandidate {
    RouteCandidate {
        model: info,
        local: false,
        region: Some("test-region".to_owned()),
        approval: ProviderApproval::new([DataClassification::Public], false),
        healthy: true,
        estimated_cost_micros_per_1k_tokens: 0,
        estimated_latency_ms: 0,
        billable: false,
    }
}

fn policy(info: &ModelInfo, capability: ModelCapability) -> RoutingPolicy {
    let mut policy = RoutingPolicy::new(capability, DataClassification::Public);
    policy.allowed_providers.push(info.provider.clone());
    policy
}

fn gateway(registry: ModelRegistry, info: ModelInfo) -> PolicyModelGateway {
    PolicyModelGateway::new(Arc::new(registry), [candidate(info)])
        .unwrap_or_else(|error| panic!("secure gateway configuration is valid: {error}"))
}

fn request(control: RequestControl) -> ChatRequest {
    ChatRequest {
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: "synthetic prompt".to_owned(),
        }],
        max_output_tokens: Some(19),
        control,
    }
}

#[tokio::test]
async fn openai_compatible_adapter_sends_expected_request_and_maps_response() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("loopback listener binds: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("listener has address: {error}"));
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|error| panic!("accepts client: {error}"));
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 1024];
        let header_end = loop {
            let count = socket
                .read(&mut chunk)
                .await
                .unwrap_or_else(|error| panic!("reads request: {error}"));
            assert_ne!(count, 0, "client did not close before sending HTTP headers");
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                break index + 4;
            }
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]).to_ascii_lowercase();
        let content_length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        while bytes.len() < header_end + content_length {
            let count = socket
                .read(&mut chunk)
                .await
                .unwrap_or_else(|error| panic!("reads request body: {error}"));
            assert_ne!(count, 0, "request ended before its declared body length");
            bytes.extend_from_slice(&chunk[..count]);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&bytes[header_end..header_end + content_length])
                .unwrap_or_else(|error| panic!("request body is JSON: {error}"));
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["messages"][0]["content"], "synthetic prompt");
        assert_eq!(body["max_tokens"], 19);
        assert!(
            headers.contains("authorization: bearer synthetic-test-key"),
            "secret source reaches provider auth header"
        );
        let response = r#"{"id":"fixture","object":"chat.completion","created":1,"model":"test-model","choices":[{"index":0,"message":{"role":"assistant","content":"synthetic response"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#;
        let wire = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response.len(),
            response
        );
        socket
            .write_all(wire.as_bytes())
            .await
            .unwrap_or_else(|error| panic!("writes fixture response: {error}"));
    });

    let info = provider_info();
    let provider = GenAiProvider::new(
        info.provider.clone(),
        vec![GenAiModelConfig {
            info: info.clone(),
            protocol: ProviderProtocol::OpenAiCompatible,
            native_model_id: "test-model".to_owned(),
            endpoint: format!("http://{address}/v1/"),
            auth: AuthData::from_single("synthetic-test-key"),
            options: None,
        }],
    )
    .unwrap_or_else(|error| panic!("provider configuration is valid: {error}"));
    let mut registry = ModelRegistry::default();
    registry
        .register(provider)
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = gateway(registry, info.clone());
    let response = gateway
        .complete(
            &info.id,
            &policy(&info, ModelCapability::Chat),
            request(RequestControl::default()),
        )
        .await
        .unwrap_or_else(|error| panic!("provider completion succeeds: {error}"));
    assert_eq!(response.content, "synthetic response");
    assert_eq!(response.usage.and_then(|usage| usage.input_tokens), Some(3));
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap_or_else(|error| panic!("loopback provider responds: {error}"))
        .unwrap_or_else(|error| panic!("loopback server task joins: {error}"));
}

#[tokio::test]
async fn gateway_enforces_cancellation_and_deadline_before_dispatch() {
    let info = provider_info();
    let model = axvora_ai::testing::FixedChatModel::new(
        info.clone(),
        axvora_ai::ChatResponse {
            content: "never returned".to_owned(),
            usage: None,
            finish_reason: None,
        },
    );
    let provider = axvora_ai::testing::FixedProvider::new(info.provider.clone(), model);
    let mut registry = ModelRegistry::default();
    registry
        .register(provider)
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = gateway(registry, info.clone());

    let cancellation = tokio_util::sync::CancellationToken::new();
    cancellation.cancel();
    assert!(matches!(
        gateway
            .complete(
                &info.id,
                &policy(&info, ModelCapability::Chat),
                request(RequestControl::with_deadline(cancellation, None))
            )
            .await,
        Err(axvora_ai::ModelError::Cancelled)
    ));

    let expired = RequestControl::with_deadline(
        tokio_util::sync::CancellationToken::new(),
        Some(Instant::now() - Duration::from_secs(1)),
    );
    assert!(matches!(
        gateway
            .complete(
                &info.id,
                &policy(&info, ModelCapability::Chat),
                request(expired),
            )
            .await,
        Err(axvora_ai::ModelError::DeadlineExceeded)
    ));
}

#[tokio::test]
async fn openai_compatible_stream_maps_text_and_finish_reason() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("loopback listener binds: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("listener has address: {error}"));
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|error| panic!("accepts client: {error}"));
        let mut bytes = [0_u8; 4096];
        let _ = socket
            .read(&mut bytes)
            .await
            .unwrap_or_else(|error| panic!("reads request: {error}"));
        let body = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"streamed\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let wire = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(wire.as_bytes())
            .await
            .unwrap_or_else(|error| panic!("writes stream fixture: {error}"));
    });
    let info = provider_info();
    let provider = GenAiProvider::new(
        info.provider.clone(),
        vec![GenAiModelConfig {
            info: info.clone(),
            protocol: ProviderProtocol::OpenAiCompatible,
            native_model_id: "test-model".to_owned(),
            endpoint: format!("http://{address}/v1/"),
            auth: AuthData::from_single("synthetic-test-key"),
            options: None,
        }],
    )
    .unwrap_or_else(|error| panic!("provider configuration is valid: {error}"));
    let mut registry = ModelRegistry::default();
    registry
        .register(provider)
        .unwrap_or_else(|error| panic!("provider registers: {error}"));
    let gateway = gateway(registry, info.clone());
    let mut events = gateway
        .stream(
            &info.id,
            &policy(&info, ModelCapability::Streaming),
            request(RequestControl::default()),
        )
        .await
        .unwrap_or_else(|error| panic!("provider stream starts: {error}"));
    let mut text = String::new();
    let mut finish_reason = None;
    while let Some(event) = futures_util::StreamExt::next(&mut events).await {
        match event.unwrap_or_else(|error| panic!("stream event maps: {error}")) {
            axvora_ai::ChatStreamEvent::Text(chunk) => text.push_str(&chunk),
            axvora_ai::ChatStreamEvent::Finished { reason } => finish_reason = reason,
            axvora_ai::ChatStreamEvent::Usage(_) => {}
        }
    }
    assert_eq!(text, "streamed");
    assert_eq!(finish_reason.as_deref(), Some("stop"));
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap_or_else(|error| panic!("loopback stream completes: {error}"))
        .unwrap_or_else(|error| panic!("loopback server task joins: {error}"));
}

#[derive(Clone)]
struct PendingProvider {
    info: ModelInfo,
}

struct PendingModel {
    info: ModelInfo,
}

#[async_trait]
impl ModelProvider for PendingProvider {
    fn id(&self) -> &ProviderId {
        &self.info.provider
    }
    fn models(&self) -> Vec<ModelInfo> {
        vec![self.info.clone()]
    }
    async fn chat_model(
        &self,
        _model: &ModelId,
        _permit: &ProviderCallPermit,
    ) -> Result<Arc<dyn ChatModel>, ModelError> {
        Ok(Arc::new(PendingModel {
            info: self.info.clone(),
        }))
    }
}

#[async_trait]
impl ChatModel for PendingModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }
    async fn complete(
        &self,
        _permit: &ProviderCallPermit,
        _request: ChatRequest,
    ) -> Result<ChatResponse, ModelError> {
        std::future::pending().await
    }
    async fn stream(
        &self,
        _permit: &ProviderCallPermit,
        _request: ChatRequest,
    ) -> Result<ChatStream, ModelError> {
        Ok(Box::pin(futures_util::stream::pending()))
    }
}

#[tokio::test]
async fn gateway_cancels_in_flight_completion_and_stream() {
    let info = provider_info();
    let mut registry = ModelRegistry::default();
    registry
        .register(PendingProvider { info: info.clone() })
        .unwrap_or_else(|error| panic!("pending provider registers: {error}"));
    let gateway = Arc::new(gateway(registry, info.clone()));

    let completion_cancel = tokio_util::sync::CancellationToken::new();
    let completion_signal = completion_cancel.clone();
    let completion_gateway = Arc::clone(&gateway);
    let completion_model = info.id.clone();
    let completion_policy = policy(&info, ModelCapability::Chat);
    let completion = tokio::spawn(async move {
        completion_gateway
            .complete(
                &completion_model,
                &completion_policy,
                request(RequestControl::with_deadline(completion_cancel, None)),
            )
            .await
    });
    tokio::task::yield_now().await;
    completion_signal.cancel();
    assert!(matches!(
        completion
            .await
            .unwrap_or_else(|error| panic!("completion task joins: {error}")),
        Err(ModelError::Cancelled)
    ));

    let stream_cancel = tokio_util::sync::CancellationToken::new();
    let stream_signal = stream_cancel.clone();
    let mut stream = gateway
        .stream(
            &info.id,
            &policy(&info, ModelCapability::Streaming),
            request(RequestControl::with_deadline(stream_cancel, None)),
        )
        .await
        .unwrap_or_else(|error| panic!("stream starts: {error}"));
    stream_signal.cancel();
    assert!(matches!(
        futures_util::StreamExt::next(&mut stream).await,
        Some(Err(ModelError::Cancelled))
    ));
    assert!(futures_util::StreamExt::next(&mut stream).await.is_none());
}
