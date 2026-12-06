//! Optional, payload-free OpenTelemetry instrumentation for model calls.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use opentelemetry::{
    KeyValue,
    global::{self, BoxedSpan, BoxedTracer},
    metrics::{Counter, Histogram},
    trace::{Span, Status, Tracer},
};

use crate::{DataClassification, ModelId, ModelInfo, TokenUsage};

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

/// A cost observation with its provenance kept explicit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CostKind {
    /// Application estimate based on its own configured pricing data.
    Estimated,
    /// Amount reported by the provider's billing interface.
    ProviderReported,
}

impl CostKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Estimated => "estimated",
            Self::ProviderReported => "provider_reported",
        }
    }
}

/// Telemetry configuration failure.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TelemetryError {
    /// Configured model count would exceed the fixed cardinality budget.
    #[error("AI telemetry supports at most {MAX_TELEMETRY_MODELS} configured models")]
    TooManyModels,
    /// The same model was included more than once.
    #[error("duplicate model in AI telemetry configuration")]
    DuplicateModel,
    /// Process-wide model cardinality state is unavailable.
    #[error("AI telemetry cardinality state is unavailable")]
    CardinalityState,
}

/// A bounded AI operation name for payload-free telemetry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AiOperation {
    Routing,
    Tool,
    RetrievalIngest,
    RetrievalQuery,
    RetrievalDelete,
    Workflow,
}

impl AiOperation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Routing => "routing",
            Self::Tool => "tool",
            Self::RetrievalIngest => "retrieval.ingest",
            Self::RetrievalQuery => "retrieval.query",
            Self::RetrievalDelete => "retrieval.delete",
            Self::Workflow => "workflow",
        }
    }
}

fn operation_outcome(success: bool) -> &'static str {
    if success { "success" } else { "error" }
}

/// Cloneable handle for bounded routing, tool, retrieval, and workflow telemetry.
///
/// The handle accepts only fixed operation names and never accepts request,
/// principal, tenant, document, or tool identifiers as metric dimensions.
#[derive(Clone)]
pub struct AiOperationTelemetry {
    operations: Counter<u64>,
    duration: Histogram<f64>,
    tracer: Arc<BoxedTracer>,
}

impl AiOperationTelemetry {
    /// Creates a payload-free operation recorder using the application's global
    /// OpenTelemetry providers.
    pub fn new() -> Self {
        let meter = global::meter(INSTRUMENTATION_SCOPE);
        Self {
            operations: meter
                .u64_counter(OPERATION_COUNT)
                .with_description("Number of AI routing, tool, retrieval, and workflow operations")
                .build(),
            duration: meter
                .f64_histogram(AI_OPERATION_DURATION)
                .with_unit("s")
                .with_description(
                    "Duration of AI routing, tool, retrieval, and workflow operations",
                )
                .build(),
            tracer: Arc::new(global::tracer(INSTRUMENTATION_SCOPE)),
        }
    }

    pub(crate) fn begin(&self, operation: AiOperation) -> OperationCall {
        let mut span = self.tracer.start("axvora.ai.operation");
        span.set_attribute(KeyValue::new(
            "axvora.ai.operation.name",
            operation.as_str(),
        ));
        OperationCall {
            operation,
            operations: self.operations.clone(),
            duration: self.duration.clone(),
            span,
            started: Instant::now(),
            finished: false,
        }
    }
}

/// One in-flight non-model AI operation. An unclosed operation is recorded as failed.
pub(crate) struct OperationCall {
    operation: AiOperation,
    operations: Counter<u64>,
    duration: Histogram<f64>,
    span: BoxedSpan,
    started: Instant,
    finished: bool,
}

impl OperationCall {
    pub(crate) fn finish(mut self, success: bool) {
        self.record_outcome(success);
        self.finished = true;
        self.span.end();
    }

    fn record_outcome(&mut self, success: bool) {
        let attributes = [
            KeyValue::new("axvora.ai.operation.name", self.operation.as_str()),
            KeyValue::new("axvora.ai.operation.outcome", operation_outcome(success)),
        ];
        self.operations.add(1, &attributes);
        self.duration
            .record(self.started.elapsed().as_secs_f64(), &attributes);
        self.span.set_attribute(KeyValue::new(
            "axvora.ai.operation.outcome",
            operation_outcome(success),
        ));
        if !success {
            self.span.set_status(Status::error("AI operation failed"));
        }
    }
}

impl Drop for OperationCall {
    fn drop(&mut self) {
        if !self.finished {
            self.record_outcome(false);
            self.span
                .set_status(Status::error("AI operation was interrupted"));
            self.span.end();
        }
    }
}

/// Reusable GenAI metrics and traces using the application's global providers.
///
/// Construction is explicit. Without the `telemetry` feature or without calling
/// [`PolicyModelGateway::enable_telemetry`], model calls emit no AI telemetry.
pub(crate) struct AiTelemetry {
    models: BTreeMap<ModelId, ModelInfo>,
    requests: Counter<u64>,
    duration: Histogram<f64>,
    time_to_first_token: Histogram<f64>,
    token_usage: Counter<u64>,
    cost: Histogram<u64>,
    operations: AiOperationTelemetry,
    tracer: BoxedTracer,
}

impl AiTelemetry {
    pub(crate) fn new(models: impl IntoIterator<Item = ModelInfo>) -> Result<Self, TelemetryError> {
        let mut configured = BTreeMap::new();
        for model in models {
            if configured.len() == MAX_TELEMETRY_MODELS {
                return Err(TelemetryError::TooManyModels);
            }
            if configured.insert(model.id.clone(), model).is_some() {
                return Err(TelemetryError::DuplicateModel);
            }
        }
        reserve_model_dimensions(configured.values())?;

        let meter = global::meter(INSTRUMENTATION_SCOPE);
        Ok(Self {
            models: configured,
            requests: meter
                .u64_counter(REQUEST_COUNT)
                .with_description("Number of AI model operations")
                .build(),
            duration: meter
                .f64_histogram(OPERATION_DURATION)
                .with_unit("s")
                .with_description("AI model operation duration")
                .build(),
            time_to_first_token: meter
                .f64_histogram("gen_ai.client.operation.time_to_first_token")
                .with_unit("s")
                .with_description("Time from AI stream dispatch to its first text token")
                .build(),
            token_usage: meter
                .u64_counter(TOKEN_USAGE)
                .with_unit("{token}")
                .with_description("Provider-reported AI token usage")
                .build(),
            cost: meter
                .u64_histogram(COST)
                .with_unit("{micro_usd}")
                .with_description("AI cost observation, classified by its source")
                .build(),
            operations: AiOperationTelemetry::new(),
            tracer: global::tracer(INSTRUMENTATION_SCOPE),
        })
    }

    pub(crate) fn operation_telemetry(&self) -> AiOperationTelemetry {
        self.operations.clone()
    }

    pub(crate) fn begin(
        &self,
        id: &ModelId,
        operation: &'static str,
        classification: DataClassification,
        local_only: bool,
    ) -> Option<ModelCall> {
        let model = self.models.get(id)?;
        let mut span = self.tracer.start("gen_ai.client.operation");
        span.set_attribute(KeyValue::new("gen_ai.operation.name", operation));
        span.set_attribute(KeyValue::new(
            "axvora.ai.data.classification",
            classification_label(classification),
        ));
        span.set_attribute(KeyValue::new("axvora.ai.route.local_only", local_only));
        span.set_attribute(KeyValue::new(
            "gen_ai.provider.name",
            model.provider.as_str().to_owned(),
        ));
        span.set_attribute(KeyValue::new(
            "gen_ai.request.model",
            model.id.as_str().to_owned(),
        ));
        Some(ModelCall {
            info: model.clone(),
            operation,
            classification: classification_label(classification),
            local_only,
            requests: self.requests.clone(),
            duration: self.duration.clone(),
            time_to_first_token: self.time_to_first_token.clone(),
            token_usage: self.token_usage.clone(),
            span,
            started: Instant::now(),
            first_token_recorded: false,
            finished: false,
        })
    }

    /// Records a cost value supplied by an application's pricing or billing adapter.
    ///
    /// Invalid values and models outside the configured model set are ignored so
    /// telemetry cannot make a model request fail. Estimated and provider-reported
    /// values use a separate `gen_ai.cost.type` dimension. Amounts are always
    /// non-negative integer micro-US-dollars, avoiding mixed currency scales.
    pub(crate) fn record_cost(&self, id: &ModelId, kind: CostKind, amount_microusd: u64) -> bool {
        let Some(model) = self.models.get(id) else {
            return false;
        };
        let attributes = [
            KeyValue::new("gen_ai.provider.name", model.provider.as_str().to_owned()),
            KeyValue::new("gen_ai.request.model", model.id.as_str().to_owned()),
            KeyValue::new("gen_ai.cost.type", kind.as_str()),
        ];
        self.cost.record(amount_microusd, &attributes);
        true
    }
}

/// One in-flight provider operation. Dropping it records an incomplete call
/// without retaining or exporting request or response content.
pub(crate) struct ModelCall {
    info: ModelInfo,
    operation: &'static str,
    classification: &'static str,
    local_only: bool,
    requests: Counter<u64>,
    duration: Histogram<f64>,
    time_to_first_token: Histogram<f64>,
    token_usage: Counter<u64>,
    span: BoxedSpan,
    started: Instant,
    first_token_recorded: bool,
    finished: bool,
}

impl ModelCall {
    pub(crate) fn record_first_token(&mut self) {
        if self.first_token_recorded {
            return;
        }
        self.first_token_recorded = true;
        self.time_to_first_token.record(
            self.started.elapsed().as_secs_f64(),
            &self.operation_attributes(),
        );
    }

    pub(crate) fn record_usage(&mut self, usage: TokenUsage) {
        for (kind, count) in [
            ("input", usage.input_tokens),
            ("output", usage.output_tokens),
        ] {
            if let Some(value) = count {
                self.token_usage.add(
                    value,
                    &[
                        KeyValue::new(
                            "gen_ai.provider.name",
                            self.info.provider.as_str().to_owned(),
                        ),
                        KeyValue::new("gen_ai.request.model", self.info.id.as_str().to_owned()),
                        KeyValue::new("gen_ai.token.type", kind),
                    ],
                );
                self.span.set_attribute(KeyValue::new(
                    if kind == "input" {
                        "gen_ai.usage.input_tokens"
                    } else {
                        "gen_ai.usage.output_tokens"
                    },
                    i64::try_from(value).unwrap_or(i64::MAX),
                ));
            }
        }
    }

    pub(crate) fn finish(mut self, success: bool) {
        self.record_outcome(success);
        self.finished = true;
        self.span.end();
    }

    fn operation_attributes(&self) -> [KeyValue; 5] {
        [
            KeyValue::new(
                "gen_ai.provider.name",
                self.info.provider.as_str().to_owned(),
            ),
            KeyValue::new("gen_ai.request.model", self.info.id.as_str().to_owned()),
            KeyValue::new("gen_ai.operation.name", self.operation),
            KeyValue::new("axvora.ai.data.classification", self.classification),
            KeyValue::new("axvora.ai.route.local_only", self.local_only),
        ]
    }

    fn record_outcome(&mut self, success: bool) {
        let outcome = if success { "success" } else { "error" };
        self.requests.add(
            1,
            &[
                KeyValue::new(
                    "gen_ai.provider.name",
                    self.info.provider.as_str().to_owned(),
                ),
                KeyValue::new("gen_ai.request.model", self.info.id.as_str().to_owned()),
                KeyValue::new("gen_ai.operation.name", self.operation),
                KeyValue::new("axvora.ai.data.classification", self.classification),
                KeyValue::new("axvora.ai.route.local_only", self.local_only),
                KeyValue::new(
                    "error.type",
                    if success { "none" } else { "provider_error" },
                ),
            ],
        );
        self.duration.record(
            self.started.elapsed().as_secs_f64(),
            &self.operation_attributes(),
        );
        self.span
            .set_attribute(KeyValue::new("gen_ai.request.outcome", outcome));
        if !success {
            self.span
                .set_status(Status::error("AI provider operation failed"));
        }
    }
}

fn classification_label(classification: DataClassification) -> &'static str {
    match classification {
        DataClassification::Public => "public",
        DataClassification::Internal => "internal",
        DataClassification::Confidential => "confidential",
        DataClassification::Restricted => "restricted",
    }
}

impl Drop for ModelCall {
    fn drop(&mut self) {
        if !self.finished {
            self.record_outcome(false);
            self.span
                .set_status(Status::error("AI provider operation was interrupted"));
            self.span.end();
        }
    }
}

fn reserve_model_dimensions<'a>(
    models: impl IntoIterator<Item = &'a ModelInfo>,
) -> Result<(), TelemetryError> {
    let dimensions = MODEL_DIMENSIONS.get_or_init(|| Mutex::new(BTreeSet::new()));
    let mut dimensions = dimensions
        .lock()
        .map_err(|_| TelemetryError::CardinalityState)?;
    add_model_dimensions(&mut dimensions, models)
}

fn add_model_dimensions<'a>(
    dimensions: &mut BTreeSet<ModelDimension>,
    models: impl IntoIterator<Item = &'a ModelInfo>,
) -> Result<(), TelemetryError> {
    let additions = models
        .into_iter()
        .map(|model| {
            (
                model.provider.as_str().to_owned(),
                model.id.as_str().to_owned(),
            )
        })
        .filter(|model| !dimensions.contains(model))
        .collect::<BTreeSet<_>>();
    if dimensions.len().saturating_add(additions.len()) > MAX_TELEMETRY_MODELS {
        return Err(TelemetryError::TooManyModels);
    }
    dimensions.extend(additions);
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::{ModelCapabilities, ProviderId};

    fn info(id: &str) -> ModelInfo {
        ModelInfo {
            id: ModelId::new(id).expect("valid test model id"),
            provider: ProviderId::new("local").expect("valid test provider id"),
            capabilities: ModelCapabilities {
                chat: true,
                ..ModelCapabilities::default()
            },
        }
    }

    #[test]
    fn model_dimensions_are_allowlisted_and_bounded() {
        let telemetry = AiTelemetry::new([info("local.one")]).expect("telemetry config");
        assert!(
            telemetry
                .begin(
                    &ModelId::new("local.one").expect("valid id"),
                    "chat",
                    DataClassification::Public,
                    true,
                )
                .is_some()
        );
        assert!(
            telemetry
                .begin(
                    &ModelId::new("local.other").expect("valid id"),
                    "chat",
                    DataClassification::Public,
                    true,
                )
                .is_none()
        );

        let models = (0..=MAX_TELEMETRY_MODELS).map(|index| info(&format!("local.{index}")));
        assert!(matches!(
            AiTelemetry::new(models),
            Err(TelemetryError::TooManyModels)
        ));
    }

    #[test]
    fn operation_labels_are_fixed_and_low_cardinality() {
        assert_eq!(AiOperation::Routing.as_str(), "routing");
        assert_eq!(AiOperation::Tool.as_str(), "tool");
        assert_eq!(AiOperation::RetrievalIngest.as_str(), "retrieval.ingest");
        assert_eq!(AiOperation::RetrievalQuery.as_str(), "retrieval.query");
        assert_eq!(AiOperation::RetrievalDelete.as_str(), "retrieval.delete");
        assert_eq!(AiOperation::Workflow.as_str(), "workflow");
        assert_eq!(operation_outcome(true), "success");
        assert_eq!(operation_outcome(false), "error");
    }

    #[test]
    fn cost_observations_require_a_configured_model_and_share_one_canonical_unit() {
        let telemetry = AiTelemetry::new([info("local.one")]).expect("telemetry config");
        let id = ModelId::new("local.one").expect("valid id");
        assert!(telemetry.record_cost(&id, CostKind::Estimated, 250_000));
        assert!(telemetry.record_cost(&id, CostKind::ProviderReported, 250_000));
        assert!(!telemetry.record_cost(
            &ModelId::new("local.other").expect("valid id"),
            CostKind::ProviderReported,
            250_000,
        ));
    }

    #[test]
    fn model_dimension_budget_is_shared_across_gateway_configurations() {
        let mut dimensions = BTreeSet::new();
        let first = (0..100).map(|index| info(&format!("first.{index}")));
        let first = first.collect::<Vec<_>>();
        add_model_dimensions(&mut dimensions, &first).expect("first configuration fits");

        let second = (0..28).map(|index| info(&format!("second.{index}")));
        let second = second.collect::<Vec<_>>();
        add_model_dimensions(&mut dimensions, &second).expect("combined count is at most 128");

        let third = [info("third.one")];
        assert!(matches!(
            add_model_dimensions(&mut dimensions, &third),
            Err(TelemetryError::TooManyModels)
        ));
    }
}
