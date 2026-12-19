use super::operation::AiOperationTelemetry;
use super::types::{CostKind, TelemetryError};
use super::{
    COST, INSTRUMENTATION_SCOPE, MAX_TELEMETRY_MODELS, MODEL_DIMENSIONS, ModelDimension,
    OPERATION_DURATION, REQUEST_COUNT, TOKEN_USAGE,
};
use crate::{DataClassification, ModelId, ModelInfo, TokenUsage};
use opentelemetry::{
    KeyValue,
    global::{self, BoxedSpan, BoxedTracer},
    metrics::{Counter, Histogram},
    trace::{Span, Status, Tracer},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Instant,
};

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

pub(crate) fn reserve_model_dimensions<'a>(
    models: impl IntoIterator<Item = &'a ModelInfo>,
) -> Result<(), TelemetryError> {
    let dimensions = MODEL_DIMENSIONS.get_or_init(|| Mutex::new(BTreeSet::new()));
    let mut dimensions = dimensions
        .lock()
        .map_err(|_| TelemetryError::CardinalityState)?;
    add_model_dimensions(&mut dimensions, models)
}

pub(crate) fn add_model_dimensions<'a>(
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
