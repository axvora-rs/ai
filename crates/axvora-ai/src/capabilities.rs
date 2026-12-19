//! Capability-specific request and response contracts for non-chat model operations.
//!
//! Each submodule defines one provider-neutral capability contract. Provider
//! adapters implement only the traits they support. Requests carry cancellation
//! and deadline controls; adapters must propagate them and must not log request
//! payloads.

const MAX_PROMPT_BYTES: usize = 1_048_576;
const MAX_TEXT_RESPONSE_BYTES: usize = 1_048_576;
const MAX_MEDIA_BYTES: usize = 32 * 1_048_576;
const MAX_GENERATED_MEDIA_BYTES: usize = 128 * 1_048_576;
const MAX_RERANK_DOCUMENTS: usize = 1_000;
const MAX_OUTPUT_TOKENS: u32 = 65_536;

fn validate_output_limit(
    model: &crate::ModelInfo,
    capability: crate::ModelCapability,
    requested: Option<u32>,
) -> Result<(), crate::ModelError> {
    model.capabilities.require(&model.id, capability)?;
    if requested.is_some_and(|tokens| {
        tokens == 0
            || tokens > MAX_OUTPUT_TOKENS
            || model
                .capabilities
                .max_output_tokens
                .is_some_and(|maximum| tokens > maximum)
    }) {
        return Err(crate::ModelError::InvalidCapabilityRequest { capability });
    }
    Ok(())
}

mod audio;
mod completion;
mod image_generation;
mod reranking;
mod vision;

pub use audio::*;
pub use completion::*;
pub use image_generation::*;
pub use reranking::*;
pub use vision::*;
