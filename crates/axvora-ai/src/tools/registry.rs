use super::model::IdempotencyPolicy;
use std::{collections::BTreeMap, sync::Arc};

use jsonschema::Validator;
use serde_json::Value;

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperation, AiOperationTelemetry};

use super::handler::ToolHandler;
use super::model::{
    ApprovalToken, TenantScope, ToolAuditEvent, ToolAuditPhase, ToolDescriptor, ToolError,
    ToolExecutionContext, ToolId, ToolPrincipal, ToolSecurity, ToolSideEffect,
};

pub(super) struct RegisteredTool {
    descriptor: ToolDescriptor,
    input_validator: Validator,
    output_validator: Validator,
    handler: Arc<dyn ToolHandler>,
}

/// Authoritative registry for explicitly registered service use cases.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<ToolId, RegisteredTool>,
    #[cfg(feature = "telemetry")]
    telemetry: Option<AiOperationTelemetry>,
}

impl ToolRegistry {
    /// Enables bounded, payload-free tool operation metrics and traces.
    #[cfg(feature = "telemetry")]
    pub fn with_telemetry(mut self, telemetry: AiOperationTelemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Registers an immutable contract; schema or policy changes require a new tool version.
    pub fn register(
        &mut self,
        descriptor: ToolDescriptor,
        handler: impl ToolHandler + 'static,
    ) -> Result<(), ToolError> {
        if self.tools.contains_key(&descriptor.id) {
            return Err(ToolError::DuplicateTool);
        }
        if descriptor.service_id.is_empty()
            || descriptor.description.len() > 1024
            || descriptor.limits.max_input_bytes == 0
            || descriptor.limits.max_output_bytes == 0
            || descriptor.limits.timeout.is_zero()
            || descriptor.input_schema.get("type").and_then(Value::as_str) != Some("object")
            || !descriptor.output_schema.is_object()
        {
            return Err(ToolError::InvalidSchema);
        }
        if descriptor.policy.side_effect != ToolSideEffect::ReadOnly
            && (!descriptor.policy.approval_required
                || !descriptor.policy.audit_required
                || descriptor.policy.idempotency != IdempotencyPolicy::Required)
        {
            return Err(ToolError::InvalidPolicy);
        }
        let input_validator = jsonschema::validator_for(&descriptor.input_schema)
            .map_err(|_| ToolError::InvalidSchema)?;
        let output_validator = jsonschema::validator_for(&descriptor.output_schema)
            .map_err(|_| ToolError::InvalidSchema)?;
        self.tools.insert(
            descriptor.id.clone(),
            RegisteredTool {
                descriptor,
                input_validator,
                output_validator,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    /// Returns only descriptors explicitly marked for MCP exposure.
    pub fn mcp_tools(&self) -> Vec<&ToolDescriptor> {
        self.tools
            .values()
            .filter(|tool| tool.descriptor.mcp_exposed)
            .map(|tool| &tool.descriptor)
            .collect()
    }

    /// Finds a registered contract by its stable display identifier.
    pub fn find_descriptor(&self, display_id: &str) -> Option<&ToolDescriptor> {
        self.tools
            .iter()
            .find(|(id, _)| id.to_string() == display_id)
            .map(|(_, tool)| &tool.descriptor)
    }

    /// Finds a registered typed identifier by its stable display identifier.
    pub fn find_id(&self, display_id: &str) -> Option<ToolId> {
        self.tools
            .keys()
            .find(|id| id.to_string() == display_id)
            .cloned()
    }

    /// Validates, authorizes, audits, and invokes a registered tool exactly once.
    pub async fn execute(
        &self,
        id: &ToolId,
        principal: &ToolPrincipal,
        arguments: Value,
        approval: Option<&ApprovalToken>,
        idempotency_key: Option<&str>,
        security: &dyn ToolSecurity,
    ) -> Result<Value, ToolError> {
        self.execute_cancellable(
            id,
            principal,
            arguments,
            approval,
            idempotency_key,
            security,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
    }

    /// Executes a tool while observing cancellation from its host transport.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_cancellable(
        &self,
        id: &ToolId,
        principal: &ToolPrincipal,
        arguments: Value,
        approval: Option<&ApprovalToken>,
        idempotency_key: Option<&str>,
        security: &dyn ToolSecurity,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<Value, ToolError> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::Tool));
        let result = self
            .execute_cancellable_inner(
                id,
                principal,
                arguments,
                approval,
                idempotency_key,
                security,
                cancellation,
            )
            .await;
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_cancellable_inner(
        &self,
        id: &ToolId,
        principal: &ToolPrincipal,
        arguments: Value,
        approval: Option<&ApprovalToken>,
        idempotency_key: Option<&str>,
        security: &dyn ToolSecurity,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<Value, ToolError> {
        let tool = self.tools.get(id).ok_or(ToolError::Unavailable)?;
        let descriptor = &tool.descriptor;
        principal.validate()?;
        if !tool
            .descriptor
            .policy
            .required_permissions
            .is_subset(&principal.permissions)
        {
            return Err(ToolError::Unauthorized);
        }
        if descriptor.policy.tenant_scope == TenantScope::Required && principal.tenant_id.is_none()
        {
            return Err(ToolError::TenantRequired);
        }
        if descriptor.policy.approval_required && approval.is_none() {
            return Err(ToolError::ApprovalRequired);
        }
        if descriptor.policy.idempotency == IdempotencyPolicy::Required
            && idempotency_key.is_none_or(str::is_empty)
        {
            return Err(ToolError::IdempotencyRequired);
        }
        if idempotency_key.is_some_and(|key| {
            key.is_empty() || key.len() > 256 || key.chars().any(char::is_control)
        }) {
            return Err(ToolError::InvalidIdempotencyKey);
        }
        let input = serde_json::to_vec(&arguments).map_err(|_| ToolError::SerializationFailed)?;
        if input.len() > descriptor.limits.max_input_bytes
            || !tool.input_validator.is_valid(&arguments)
        {
            return Err(ToolError::InvalidArguments);
        }
        let arguments_sha256 = crate::tools::arguments_digest(&arguments)?;
        security
            .authorize(
                principal,
                descriptor,
                &arguments_sha256,
                approval.map(ApprovalToken::expose_to_authorizer),
                idempotency_key,
            )
            .await?;
        let event = |phase| ToolAuditEvent {
            tool_id: id.clone(),
            principal_id: principal.id.clone(),
            tenant_id: principal.tenant_id.clone(),
            arguments_sha256: arguments_sha256.clone(),
            phase,
        };
        if descriptor.policy.audit_required {
            security.record(event(ToolAuditPhase::Authorized)).await?;
        }

        let context = ToolExecutionContext {
            principal_id: principal.id.clone(),
            tenant_id: principal.tenant_id.clone(),
            service_id: descriptor.service_id.clone(),
            idempotency_key: idempotency_key.map(str::to_owned),
            cancellation: cancellation.clone(),
        };
        let result = match tokio::time::timeout(descriptor.limits.timeout, async {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(ToolError::Cancelled),
                result = tool.handler.execute(context, arguments) => result,
            }
        })
        .await
        {
            Err(_) => {
                cancellation.cancel();
                Err(ToolError::TimedOut)
            }
            Ok(Err(ToolError::Cancelled)) => Err(ToolError::Cancelled),
            Ok(Err(_)) => Err(ToolError::ExecutionFailed),
            Ok(Ok(value)) => {
                let bytes =
                    serde_json::to_vec(&value).map_err(|_| ToolError::SerializationFailed)?;
                if bytes.len() > descriptor.limits.max_output_bytes {
                    Err(ToolError::ResultTooLarge)
                } else if !tool.output_validator.is_valid(&value) {
                    Err(ToolError::InvalidResult)
                } else {
                    Ok(value)
                }
            }
        };

        if descriptor.policy.audit_required {
            let phase = if result.is_ok() {
                ToolAuditPhase::Succeeded
            } else {
                ToolAuditPhase::Failed
            };
            security.record(event(phase)).await?;
        }
        result
    }
}
