//! Optional, payload-free OpenTelemetry instrumentation for model calls.

use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock},
};

/// Maximum number of configured models represented as metric dimensions.
///
/// A process-wide registry bounds model-label cardinality across gateways.
pub const MAX_TELEMETRY_MODELS: usize = 128;

const INSTRUMENTATION_SCOPE: &str = "axvora.ai";
const OPERATION_DURATION: &str = "gen_ai.client.operation.duration";
const REQUEST_COUNT: &str = "gen_ai.client.request.count";
const TOKEN_USAGE: &str = "gen_ai.client.token.usage";
const COST: &str = "axvora.ai.cost.microusd";
const OPERATION_COUNT: &str = "axvora.ai.operation.count";
const AI_OPERATION_DURATION: &str = "axvora.ai.operation.duration";
type ModelDimension = (String, String);
static MODEL_DIMENSIONS: OnceLock<Mutex<BTreeSet<ModelDimension>>> = OnceLock::new();

mod model_call;
#[cfg(test)]
use model_call::add_model_dimensions;
#[cfg(test)]
use types::operation_outcome;
mod operation;
mod types;

pub(crate) use model_call::AiTelemetry;
pub use operation::AiOperationTelemetry;
pub(crate) use types::AiOperation;
pub use types::{CostKind, TelemetryError};
#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod tests;
