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
