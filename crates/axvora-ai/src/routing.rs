//! Deterministic, policy-first model selection.

use std::{cmp::Ordering, fmt};

use serde::{Deserialize, Serialize};

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperation, AiOperationTelemetry};

use crate::{
    DataClassification, ModelCapabilities, ModelCapability, ModelId, ModelInfo, ProviderApproval,
    ProviderId,
};

const MAX_FALLBACKS: usize = 3;

/// A model candidate with operator-supplied trust and routing metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteCandidate {
    /// Registered model and declared capabilities.
    pub model: ModelInfo,
    /// True only when the operator controls the model execution boundary.
    pub local: bool,
    /// Provider region, when applicable.
    pub region: Option<String>,
    /// Operator-reviewed data handling approval for this provider.
    pub approval: ProviderApproval,
    /// Health state supplied by trusted runtime monitoring.
    pub healthy: bool,
    /// Estimated cost per 1,000 input tokens in integer micro-units.
    pub estimated_cost_micros_per_1k_tokens: u64,
    /// Recent latency estimate in milliseconds.
    pub estimated_latency_ms: u32,
    /// Whether this route can incur an external bill.
    pub billable: bool,
}

/// Constraints applied before a ranking strategy can order candidates.
#[derive(Clone, Eq, PartialEq)]
pub struct RoutingPolicy {
    /// Required provider capability.
    pub capability: ModelCapability,
    /// Trusted classification of the input.
    pub classification: DataClassification,
    /// Explicit provider allowlist. An empty set denies every provider.
    pub allowed_providers: Vec<ProviderId>,
    /// Optional region allowlist; `None` permits any region.
    pub allowed_regions: Option<Vec<String>>,
    /// Require operator-controlled local execution.
    pub local_only: bool,
    /// Maximum estimated cost per 1,000 input tokens.
    pub max_cost_micros_per_1k_tokens: Option<u64>,
    /// Maximum accepted latency estimate.
    pub max_latency_ms: Option<u32>,
    /// Maximum number of ordered fallback candidates, bounded to three.
    pub max_fallbacks: usize,
    /// Shared idempotency key required when a fallback chain may repeat billing.
    pub idempotency_key: Option<String>,
}

impl fmt::Debug for RoutingPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RoutingPolicy")
            .field("capability", &self.capability)
            .field("classification", &self.classification)
            .field("allowed_providers", &self.allowed_providers)
            .field("allowed_regions", &self.allowed_regions)
            .field("local_only", &self.local_only)
            .field(
                "max_cost_micros_per_1k_tokens",
                &self.max_cost_micros_per_1k_tokens,
            )
            .field("max_latency_ms", &self.max_latency_ms)
            .field("max_fallbacks", &self.max_fallbacks)
            .field(
                "idempotency_key",
                &self.idempotency_key.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl RoutingPolicy {
    /// Creates a deny-by-default policy for one capability and data class.
    pub fn new(capability: ModelCapability, classification: DataClassification) -> Self {
        Self {
            capability,
            classification,
            allowed_providers: Vec::new(),
            allowed_regions: None,
            local_only: classification == DataClassification::Restricted,
            max_cost_micros_per_1k_tokens: None,
            max_latency_ms: None,
            max_fallbacks: 0,
            idempotency_key: None,
        }
    }
}

/// Pluggable deterministic ordering that cannot override policy filters.
pub trait RouteStrategy: Send + Sync {
    /// Compares eligible candidates. The router uses model id as a stable tie-breaker.
    fn compare(&self, left: &RouteCandidate, right: &RouteCandidate) -> Ordering;
}

/// Ranks eligible models by estimated cost, then latency.
#[derive(Clone, Copy, Debug, Default)]
pub struct CostThenLatency;

impl RouteStrategy for CostThenLatency {
    fn compare(&self, left: &RouteCandidate, right: &RouteCandidate) -> Ordering {
        left.estimated_cost_micros_per_1k_tokens
            .cmp(&right.estimated_cost_micros_per_1k_tokens)
            .then_with(|| left.estimated_latency_ms.cmp(&right.estimated_latency_ms))
    }
}

/// Stable result of a policy-filtered routing decision; contains no prompt data.
#[derive(Clone, Eq, PartialEq)]
pub struct RoutingDecision {
    /// Selected primary model.
    pub selected: ModelId,
    /// Ordered, bounded fallbacks. Callers must not attempt unlisted models.
    pub fallbacks: Vec<ModelId>,
    /// Shared idempotency key to propagate across billable attempts, when supplied.
    pub idempotency_key: Option<String>,
    /// Number of candidates rejected by policy or health filters.
    pub rejected_candidates: usize,
}

impl RoutingDecision {
    /// Returns serializable audit data without the provider idempotency key.
    pub fn audit_record(&self) -> RoutingAuditRecord {
        RoutingAuditRecord {
            selected: self.selected.clone(),
            fallbacks: self.fallbacks.clone(),
            rejected_candidates: self.rejected_candidates,
        }
    }
}

impl fmt::Debug for RoutingDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RoutingDecision")
            .field("selected", &self.selected)
            .field("fallbacks", &self.fallbacks)
            .field(
                "idempotency_key",
                &self.idempotency_key.as_ref().map(|_| "<redacted>"),
            )
            .field("rejected_candidates", &self.rejected_candidates)
            .finish()
    }
}

/// Safe, serializable routing metadata that excludes request idempotency keys.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RoutingAuditRecord {
    /// Selected primary model.
    pub selected: ModelId,
    /// Ordered, bounded fallbacks.
    pub fallbacks: Vec<ModelId>,
    /// Number of candidates rejected by policy or health filters.
    pub rejected_candidates: usize,
}

/// Failure to produce a safe deterministic route.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RoutingError {
    /// The policy requests more fallback attempts than the hard maximum.
    #[error("fallback limit exceeds the maximum of three")]
    FallbackLimitExceeded,
    /// No healthy candidate satisfies every declared policy constraint.
    #[error("no model satisfies the routing policy")]
    NoEligibleModel,
    /// A billable fallback chain needs one idempotency key shared by every attempt.
    #[error("billable fallbacks require a shared idempotency key")]
    MissingIdempotencyKey,
}

/// Applies mandatory filters, then ranks only candidates left eligible.
pub struct ModelRouter<S = CostThenLatency> {
    strategy: S,
    #[cfg(feature = "telemetry")]
    telemetry: Option<AiOperationTelemetry>,
}

impl Default for ModelRouter<CostThenLatency> {
    fn default() -> Self {
        Self::new(CostThenLatency)
    }
}

impl<S: RouteStrategy> ModelRouter<S> {
    /// Creates a router with a replaceable ordering strategy.
    pub fn new(strategy: S) -> Self {
        Self {
            strategy,
            #[cfg(feature = "telemetry")]
            telemetry: None,
        }
    }

    /// Enables bounded, payload-free routing metrics and traces.
    #[cfg(feature = "telemetry")]
    pub fn with_telemetry(mut self, telemetry: AiOperationTelemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Selects one model and an explicitly bounded sequence of allowed fallbacks.
    pub fn route(
        &self,
        policy: &RoutingPolicy,
        candidates: &[RouteCandidate],
    ) -> Result<RoutingDecision, RoutingError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::Routing));
        let result = self.route_inner(policy, candidates);
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }

    fn route_inner(
        &self,
        policy: &RoutingPolicy,
        candidates: &[RouteCandidate],
    ) -> Result<RoutingDecision, RoutingError> {
        if policy.max_fallbacks > MAX_FALLBACKS {
            return Err(RoutingError::FallbackLimitExceeded);
        }

        let mut eligible = candidates
            .iter()
            .filter(|candidate| is_eligible(policy, candidate))
            .cloned()
            .collect::<Vec<_>>();
        let rejected_candidates = candidates.len() - eligible.len();
        eligible.sort_by(|left, right| {
            self.strategy
                .compare(left, right)
                .then_with(|| left.model.id.cmp(&right.model.id))
        });
        if eligible.is_empty() {
            return Err(RoutingError::NoEligibleModel);
        }

        let selected = eligible.remove(0);
        let fallbacks = eligible
            .into_iter()
            .take(policy.max_fallbacks)
            .collect::<Vec<_>>();
        if fallbacks.iter().any(|candidate| candidate.billable)
            && policy.idempotency_key.as_deref().is_none_or(str::is_empty)
        {
            return Err(RoutingError::MissingIdempotencyKey);
        }

        Ok(RoutingDecision {
            selected: selected.model.id,
            fallbacks: fallbacks
                .into_iter()
                .map(|candidate| candidate.model.id)
                .collect(),
            idempotency_key: policy.idempotency_key.clone(),
            rejected_candidates,
        })
    }
}

fn is_eligible(policy: &RoutingPolicy, candidate: &RouteCandidate) -> bool {
    candidate.healthy
        && policy.allowed_providers.contains(&candidate.model.provider)
        && candidate
            .approval
            .permits(policy.classification, candidate.local)
        && (!policy.local_only || candidate.local)
        && policy.allowed_regions.as_ref().is_none_or(|regions| {
            candidate
                .region
                .as_ref()
                .is_some_and(|region| regions.contains(region))
        })
        && policy
            .max_cost_micros_per_1k_tokens
            .is_none_or(|limit| candidate.estimated_cost_micros_per_1k_tokens <= limit)
        && policy
            .max_latency_ms
            .is_none_or(|limit| candidate.estimated_latency_ms <= limit)
        && supports(&candidate.model.capabilities, policy.capability)
}

fn supports(capabilities: &ModelCapabilities, capability: ModelCapability) -> bool {
    match capability {
        ModelCapability::Chat => capabilities.chat,
        ModelCapability::Completion => capabilities.completion,
        ModelCapability::Embeddings => capabilities.embeddings,
        ModelCapability::Reranking => capabilities.reranking,
        ModelCapability::Vision => capabilities.vision,
        ModelCapability::AudioTranscription => capabilities.audio_transcription,
        ModelCapability::SpeechSynthesis => capabilities.speech_synthesis,
        ModelCapability::ImageGeneration => capabilities.image_generation,
        ModelCapability::Streaming => capabilities.streaming,
        ModelCapability::StructuredOutput => capabilities.structured_output,
        ModelCapability::ToolCalling => capabilities.tool_calling,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(id: &str, provider: &str, local: bool, cost: u64) -> RouteCandidate {
        RouteCandidate {
            model: ModelInfo {
                id: ModelId::new(id).unwrap_or_else(|_| panic!("valid test model id")),
                provider: ProviderId::new(provider)
                    .unwrap_or_else(|_| panic!("valid test provider id")),
                capabilities: ModelCapabilities {
                    chat: true,
                    ..ModelCapabilities::default()
                },
            },
            local,
            region: Some("eu-west".to_owned()),
            approval: ProviderApproval::new([DataClassification::Public], false),
            healthy: true,
            estimated_cost_micros_per_1k_tokens: cost,
            estimated_latency_ms: 100,
            billable: !local,
        }
    }

    fn policy(classification: DataClassification) -> RoutingPolicy {
        let mut policy = RoutingPolicy::new(ModelCapability::Chat, classification);
        policy.allowed_providers = ["local", "cloud"]
            .into_iter()
            .map(|id| ProviderId::new(id).unwrap_or_else(|_| panic!("valid test provider id")))
            .collect();
        policy
    }

    #[test]
    fn deterministic_cost_ranking_uses_stable_model_id_tiebreaker() {
        let router = ModelRouter::default();
        let decision = router
            .route(
                &policy(DataClassification::Public),
                &[
                    candidate("cloud.z", "cloud", false, 10),
                    candidate("cloud.a", "cloud", false, 10),
                ],
            )
            .unwrap_or_else(|error| panic!("valid route: {error}"));
        assert_eq!(decision.selected.as_str(), "cloud.a");
    }

    #[test]
    fn restricted_inputs_never_fall_back_to_cloud() {
        let router = ModelRouter::default();
        let mut local = candidate("local.model", "local", true, 0);
        local.approval = ProviderApproval::new([DataClassification::Restricted], true);
        let cloud = candidate("cloud.model", "cloud", false, 0);
        let decision = router
            .route(&policy(DataClassification::Restricted), &[cloud, local])
            .unwrap_or_else(|error| panic!("local route is available: {error}"));
        assert_eq!(decision.selected.as_str(), "local.model");
        assert!(decision.fallbacks.is_empty());
    }

    #[test]
    fn configured_region_and_provider_allowlists_fail_closed() {
        let router = ModelRouter::default();
        let mut policy = policy(DataClassification::Public);
        policy.allowed_regions = Some(vec!["us-east".to_owned()]);
        assert_eq!(
            router.route(&policy, &[candidate("cloud.eu", "cloud", false, 1)]),
            Err(RoutingError::NoEligibleModel)
        );

        policy.allowed_regions = None;
        policy.allowed_providers.clear();
        assert_eq!(
            router.route(&policy, &[candidate("cloud.eu", "cloud", false, 1)]),
            Err(RoutingError::NoEligibleModel)
        );
    }

    #[test]
    fn billable_fallbacks_require_one_shared_idempotency_key() {
        let router = ModelRouter::default();
        let mut policy = policy(DataClassification::Public);
        policy.max_fallbacks = 1;
        assert_eq!(
            router.route(
                &policy,
                &[
                    candidate("cloud.a", "cloud", false, 1),
                    candidate("cloud.b", "cloud", false, 2),
                ],
            ),
            Err(RoutingError::MissingIdempotencyKey)
        );
        policy.idempotency_key = Some("request-42".to_owned());
        let decision = router
            .route(
                &policy,
                &[
                    candidate("cloud.a", "cloud", false, 1),
                    candidate("cloud.b", "cloud", false, 2),
                ],
            )
            .unwrap_or_else(|error| panic!("idempotent route succeeds: {error}"));
        assert_eq!(decision.fallbacks.len(), 1);
        assert_eq!(decision.idempotency_key.as_deref(), Some("request-42"));

        let serialized_audit = serde_json::to_string(&decision.audit_record())
            .unwrap_or_else(|error| panic!("audit record serializes: {error}"));
        assert!(!serialized_audit.contains("request-42"));
        assert!(!format!("{decision:?}").contains("request-42"));
        assert!(!format!("{policy:?}").contains("request-42"));
    }

    #[test]
    fn fallback_chains_are_bounded_and_unhealthy_models_are_rejected() {
        let router = ModelRouter::default();
        let mut policy = policy(DataClassification::Public);
        policy.max_fallbacks = MAX_FALLBACKS + 1;
        assert_eq!(
            router.route(&policy, &[candidate("cloud.a", "cloud", false, 1)]),
            Err(RoutingError::FallbackLimitExceeded)
        );
        policy.max_fallbacks = 0;
        let mut unhealthy = candidate("cloud.a", "cloud", false, 1);
        unhealthy.healthy = false;
        assert_eq!(
            router.route(&policy, &[unhealthy]),
            Err(RoutingError::NoEligibleModel)
        );
    }
}
