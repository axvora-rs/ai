use super::types::{AiOperation, operation_outcome};
use super::{AI_OPERATION_DURATION, INSTRUMENTATION_SCOPE, OPERATION_COUNT};
use opentelemetry::{
    KeyValue,
    global::{self, BoxedSpan, BoxedTracer},
    metrics::{Counter, Histogram},
    trace::{Span, Status, Tracer},
};
use std::{sync::Arc, time::Instant};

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

impl Default for AiOperationTelemetry {
    fn default() -> Self {
        Self::new()
    }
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
