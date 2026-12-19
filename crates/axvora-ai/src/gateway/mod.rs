#[cfg(feature = "telemetry")]
use futures_util::StreamExt;
use std::{collections::BTreeMap, sync::Arc};

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperationTelemetry, AiTelemetry};
use crate::{
    ChatRequest, ChatResponse, ChatStream, ModelError, ModelId, ModelRegistry, ModelRouter,
    ProviderCallPermit, RouteCandidate, RoutingPolicy,
};

/// Internal raw gateway; external applications use [`PolicyModelGateway`].
pub(crate) struct ModelGateway {
    registry: Arc<ModelRegistry>,
}

impl ModelGateway {
    /// Builds a gateway around an immutable provider registry.
    pub(crate) fn new(registry: Arc<ModelRegistry>) -> Self {
        Self { registry }
    }

    fn model_info(&self, id: &ModelId) -> Result<crate::ModelInfo, ModelError> {
        self.registry
            .models()?
            .into_iter()
            .find(|model| &model.id == id)
            .ok_or_else(|| ModelError::ModelNotFound(id.clone()))
    }

    /// Completes a chat request while enforcing caller cancellation and deadline.
    pub(crate) async fn complete(
        &self,
        id: &ModelId,
        permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatResponse, ModelError> {
        let control = request.control.clone();
        let model = self.registry.chat_model(id, permit).await?;
        control.run(model.complete(permit, request)).await
    }

    /// Starts a stream while enforcing controls during setup and every stream poll.
    pub(crate) async fn stream(
        &self,
        id: &ModelId,
        permit: &ProviderCallPermit,
        request: ChatRequest,
    ) -> Result<ChatStream, ModelError> {
        let control = request.control.clone();
        let model = self.registry.chat_model(id, permit).await?;
        let source = control.run(model.stream(permit, request)).await?;
        Ok(control.guard_stream(source))
    }
}

/// Public model gateway that requires an explicit classification and provider policy per call.
pub struct PolicyModelGateway {
    gateway: ModelGateway,
    candidates: BTreeMap<ModelId, RouteCandidate>,
    #[cfg(feature = "telemetry")]
    telemetry: Option<AiTelemetry>,
}

impl PolicyModelGateway {
    /// Builds a fail-closed gateway from reviewed provider locality, region, health, and approval
    /// metadata. Each candidate must exactly match the registered model metadata.
    pub fn new(
        registry: Arc<ModelRegistry>,
        candidates: impl IntoIterator<Item = RouteCandidate>,
    ) -> Result<Self, ModelError> {
        let gateway = ModelGateway::new(registry);
        let mut indexed = BTreeMap::new();
        for candidate in candidates {
            let registered = gateway.model_info(&candidate.model.id)?;
            if candidate.model != registered
                || indexed
                    .insert(candidate.model.id.clone(), candidate)
                    .is_some()
            {
                return Err(ModelError::InvalidProviderConfiguration);
            }
        }
        Ok(Self {
            gateway,
            candidates: indexed,
            #[cfg(feature = "telemetry")]
            telemetry: None,
        })
    }

    /// Enables payload-free OpenTelemetry metrics and traces for the configured models.
    /// Exporters and provider lifecycle remain the application's responsibility.
    #[cfg(feature = "telemetry")]
    pub fn enable_telemetry(mut self) -> Result<Self, crate::TelemetryError> {
        self.telemetry = Some(AiTelemetry::new(
            self.candidates
                .values()
                .map(|candidate| candidate.model.clone()),
        )?);
        Ok(self)
    }

    /// Returns a cloneable recorder for routing and other AI operation telemetry.
    ///
    /// Pass this handle to tool, retrieval, and workflow components to collect
    /// bounded operation counts and durations without adding request data.
    #[cfg(feature = "telemetry")]
    pub fn operation_telemetry(&self) -> Option<AiOperationTelemetry> {
        self.telemetry
            .as_ref()
            .map(AiTelemetry::operation_telemetry)
    }

    /// Records a cost observation when telemetry is enabled.
    /// Returns `false` when telemetry is disabled or the model/value is invalid.
    #[cfg(feature = "telemetry")]
    pub fn record_cost(&self, id: &ModelId, kind: crate::CostKind, amount_microusd: u64) -> bool {
        self.telemetry
            .as_ref()
            .is_some_and(|telemetry| telemetry.record_cost(id, kind, amount_microusd))
    }

    /// Runs one chat completion only when the trusted policy permits this exact model.
    pub async fn complete(
        &self,
        id: &ModelId,
        policy: &RoutingPolicy,
        request: ChatRequest,
    ) -> Result<ChatResponse, ModelError> {
        let candidate = self.candidates.get(id).ok_or(ModelError::PolicyDenied)?;
        candidate
            .model
            .capabilities
            .require(id, crate::ModelCapability::Chat)?;
        let router = ModelRouter::default();
        #[cfg(feature = "telemetry")]
        let router = match self.operation_telemetry() {
            Some(telemetry) => router.with_telemetry(telemetry),
            None => router,
        };
        let route_allowed = router
            .route(policy, std::slice::from_ref(candidate))
            .is_ok();
        if policy.capability != crate::ModelCapability::Chat || !route_allowed {
            return Err(ModelError::PolicyDenied);
        }
        #[cfg(feature = "telemetry")]
        let call = self.telemetry.as_ref().and_then(|telemetry| {
            telemetry.begin(id, "chat", policy.classification, policy.local_only)
        });
        let permit = ProviderCallPermit::new();
        let result = self.gateway.complete(id, &permit, request).await;
        #[cfg(feature = "telemetry")]
        if let Some(mut call) = call {
            if let Ok(response) = &result
                && let Some(usage) = response.usage
            {
                call.record_usage(usage);
            }
            call.finish(result.is_ok());
        }
        result
    }

    /// Starts one stream only when the trusted policy permits this exact model.
    pub async fn stream(
        &self,
        id: &ModelId,
        policy: &RoutingPolicy,
        request: ChatRequest,
    ) -> Result<ChatStream, ModelError> {
        let candidate = self.candidates.get(id).ok_or(ModelError::PolicyDenied)?;
        candidate
            .model
            .capabilities
            .require(id, crate::ModelCapability::Streaming)?;
        let router = ModelRouter::default();
        #[cfg(feature = "telemetry")]
        let router = match self.operation_telemetry() {
            Some(telemetry) => router.with_telemetry(telemetry),
            None => router,
        };
        let route_allowed = router
            .route(policy, std::slice::from_ref(candidate))
            .is_ok();
        if policy.capability != crate::ModelCapability::Streaming || !route_allowed {
            return Err(ModelError::PolicyDenied);
        }
        #[cfg(feature = "telemetry")]
        let call = self.telemetry.as_ref().and_then(|telemetry| {
            telemetry.begin(id, "stream", policy.classification, policy.local_only)
        });
        let permit = ProviderCallPermit::new();
        let result = self.gateway.stream(id, &permit, request).await;
        #[cfg(feature = "telemetry")]
        match result {
            Ok(source) => {
                let mut call = call;
                let source = source.inspect(move |event| match event {
                    Ok(crate::ChatStreamEvent::Text(_)) => {
                        if let Some(call) = call.as_mut() {
                            call.record_first_token();
                        }
                    }
                    Ok(crate::ChatStreamEvent::Usage(usage)) => {
                        if let Some(call) = call.as_mut() {
                            call.record_usage(*usage);
                        }
                    }
                    Ok(crate::ChatStreamEvent::Finished { .. }) => {
                        if let Some(call) = call.take() {
                            call.finish(true);
                        }
                    }
                    Err(_) => {
                        if let Some(call) = call.take() {
                            call.finish(false);
                        }
                    }
                });
                Ok(Box::pin(source))
            }
            Err(error) => {
                if let Some(call) = call {
                    call.finish(false);
                }
                Err(error)
            }
        }
        #[cfg(not(feature = "telemetry"))]
        result
    }
}
