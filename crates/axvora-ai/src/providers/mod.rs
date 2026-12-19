//! Provider adapters backed by the optional GenAI client.

mod genai_provider;

pub use genai_provider::{GenAiModelConfig, GenAiProvider, ProviderProtocol};
