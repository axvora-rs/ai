#![allow(clippy::expect_used)]

use super::*;
use crate::{DataClassification, ModelId, ModelInfo};
use crate::{ModelCapabilities, ProviderId};

#[test]
fn cost_kind_preserves_value_semantics() {
    fn assert_value_type<T: Copy + Eq + std::fmt::Debug>() {}
    assert_value_type::<CostKind>();
    assert_ne!(CostKind::Estimated, CostKind::ProviderReported);
}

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
    #[cfg(feature = "tools")]
    assert_eq!(AiOperation::Tool.as_str(), "tool");
    #[cfg(feature = "retrieval")]
    assert_eq!(AiOperation::RetrievalIngest.as_str(), "retrieval.ingest");
    #[cfg(feature = "retrieval")]
    assert_eq!(AiOperation::RetrievalQuery.as_str(), "retrieval.query");
    #[cfg(feature = "retrieval")]
    assert_eq!(AiOperation::RetrievalDelete.as_str(), "retrieval.delete");
    #[cfg(feature = "workflows")]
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

// QUAL-2: strict Clippy required Default on the public telemetry constructor.
// The trait bound makes removing the impl a compile error, and the handle is
// exercised so Default cannot be an unusable stub.
#[test]
fn default_constructor_is_available_for_operation_telemetry() {
    fn assert_default<T: Default>() {}
    assert_default::<AiOperationTelemetry>();
    AiOperationTelemetry::default()
        .begin(AiOperation::Routing)
        .finish(true);
}
