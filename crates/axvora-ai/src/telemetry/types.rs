use super::MAX_TELEMETRY_MODELS;

/// A cost observation with its provenance kept explicit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CostKind {
    /// Application estimate based on its own configured pricing data.
    Estimated,
    /// Amount reported by the provider's billing interface.
    ProviderReported,
}

impl CostKind {
    pub(crate) fn as_str(self) -> &'static str {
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
    #[cfg(feature = "tools")]
    Tool,
    #[cfg(feature = "retrieval")]
    RetrievalIngest,
    #[cfg(feature = "retrieval")]
    RetrievalQuery,
    #[cfg(feature = "retrieval")]
    RetrievalDelete,
    #[cfg(feature = "workflows")]
    Workflow,
}

impl AiOperation {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Routing => "routing",
            #[cfg(feature = "tools")]
            Self::Tool => "tool",
            #[cfg(feature = "retrieval")]
            Self::RetrievalIngest => "retrieval.ingest",
            #[cfg(feature = "retrieval")]
            Self::RetrievalQuery => "retrieval.query",
            #[cfg(feature = "retrieval")]
            Self::RetrievalDelete => "retrieval.delete",
            #[cfg(feature = "workflows")]
            Self::Workflow => "workflow",
        }
    }
}

pub(crate) fn operation_outcome(success: bool) -> &'static str {
    if success { "success" } else { "error" }
}
