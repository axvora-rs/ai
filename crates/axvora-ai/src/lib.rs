//! Provider-neutral contracts for optional AI capabilities.
//!
//! This crate has no provider SDK dependencies. Applications choose concrete
//! adapters at the composition boundary and can leave the entire capability
//! out of builds that do not use AI.

#![warn(missing_docs)]

/// Compatibility version for AXVORA AI contracts (MCP/tool/schema surfaces).
pub const AI_CONTRACT_VERSION: &str = "0.1";

#[cfg(feature = "a2a")]
pub mod a2a;
#[cfg(feature = "agents")]
pub mod agents;
pub mod capabilities;
#[cfg(feature = "embeddings")]
pub mod embeddings;
#[cfg(feature = "evaluation")]
pub mod evaluation;
mod gateway;
#[cfg(feature = "mcp")]
pub mod mcp;
#[cfg(feature = "memory")]
pub mod memory;
mod model;
#[cfg(feature = "multi-agent")]
pub mod orchestration;
#[cfg(feature = "prompts")]
pub mod prompts;
mod registry;
#[cfg(feature = "retrieval")]
pub mod retrieval;
mod routing;
pub mod security;
#[cfg(feature = "structured-output")]
pub mod structured;
#[cfg(feature = "telemetry")]
mod telemetry;
#[cfg(feature = "tools")]
pub mod tools;

#[cfg(feature = "plugin-process")]
pub mod plugin_process;

#[cfg(feature = "vector")]
pub mod vector;
#[cfg(feature = "plugin-wasm")]
pub mod wasm_plugin;
#[cfg(feature = "workflows")]
pub mod workflows;

/// Optional GenAI-backed local and cloud providers.
#[cfg(any(
    feature = "provider-openai",
    feature = "provider-ollama",
    feature = "provider-unsloth"
))]
pub mod providers;
#[cfg(any(
    feature = "provider-openai",
    feature = "provider-ollama",
    feature = "provider-unsloth"
))]
pub use providers::{GenAiModelConfig, GenAiProvider, ProviderProtocol};

/// Deterministic provider and model implementations for tests and examples.
pub mod testing;

pub use capabilities::{
    AudioInput, CompletionModel, CompletionRequest, CompletionResponse, GeneratedImage,
    ImageGenerationModel, ImageGenerationRequest, ImageGenerationResponse, ImageInput, ImageSize,
    RankedDocument, RerankDocument, RerankRequest, RerankResponse, RerankingModel, ResponseFormat,
    SpeechFormat, SpeechRequest, SpeechResponse, SpeechSynthesisModel, TranscriptionModel,
    TranscriptionRequest, TranscriptionResponse, VisionModel, VisionRequest, VisionResponse,
};
pub use gateway::PolicyModelGateway;
pub use model::RequestControl;
pub use model::{
    ChatMessage, ChatModel, ChatRequest, ChatResponse, ChatRole, ChatStream, ChatStreamEvent,
    ModelCapabilities, ModelCapability, ModelError, ModelId, ModelInfo, ModelProvider,
    ProviderCallPermit, ProviderErrorKind, ProviderId, TokenUsage,
};
pub use registry::ModelRegistry;
pub use routing::{
    CostThenLatency, ModelRouter, RouteCandidate, RouteStrategy, RoutingAuditRecord,
    RoutingDecision, RoutingError, RoutingPolicy,
};
pub use security::{DataClassification, ProviderApproval};
#[cfg(feature = "telemetry")]
pub use telemetry::{AiOperationTelemetry, CostKind, MAX_TELEMETRY_MODELS, TelemetryError};
