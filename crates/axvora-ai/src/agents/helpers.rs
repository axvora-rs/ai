use sha2::{Digest, Sha256};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::types::{AgentConfig, AgentError, AgentRequest, PendingToolAction};
use crate::ModelError;
use crate::tools::ToolError;

pub(super) fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

pub(super) fn request_digest(
    config: &AgentConfig,
    request: &AgentRequest,
) -> Result<String, AgentError> {
    let mut digest_input = serde_json::json!({
        "agent": config.name,
        "instructions": config.instructions,
        "model": config.model,
        "output_schema": config.output_schema,
        "budgets": {
            "max_steps": config.budgets.max_steps,
            "max_tool_calls": config.budgets.max_tool_calls,
            "max_tokens": config.budgets.max_tokens,
            "max_context_bytes": config.budgets.max_context_bytes,
            "timeout_ms": config.budgets.timeout.as_millis(),
        },
        "input": request.input,
        "context": request.context,
        "principal": request.principal.id,
    });
    let submillisecond_nanos = config.budgets.timeout.subsec_nanos() % 1_000_000;
    if submillisecond_nanos != 0
        && let Some(budgets) = digest_input
            .get_mut("budgets")
            .and_then(serde_json::Value::as_object_mut)
    {
        budgets.insert(
            "timeout_submillis_ns".to_owned(),
            serde_json::json!(submillisecond_nanos),
        );
    }
    let bytes = serde_json::to_vec(&digest_input).map_err(|_| AgentError::InvalidConfiguration)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn requires_guardrails(descriptor: &crate::tools::ToolDescriptor) -> bool {
    descriptor.policy.side_effect != crate::tools::ToolSideEffect::ReadOnly
        && (!descriptor.policy.approval_required
            || descriptor.policy.idempotency != crate::tools::IdempotencyPolicy::Required)
}

pub(super) fn needs_approval(descriptor: &crate::tools::ToolDescriptor) -> bool {
    descriptor.policy.approval_required
        || descriptor.policy.side_effect != crate::tools::ToolSideEffect::ReadOnly
}

pub(super) fn action_idempotency_key(
    run_id: &str,
    principal: &crate::tools::ToolPrincipal,
    action: &PendingToolAction,
) -> Result<String, AgentError> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "run_id": run_id,
        "principal_id": principal.id,
        "tenant_id": principal.tenant_id,
        "tool_id": action.tool_id,
        "arguments": action.arguments,
    }))
    .map_err(|_| AgentError::InvalidModelOutput)?;
    Ok(format!("agent-{:x}", Sha256::digest(bytes)))
}

pub(super) fn apply_dlp(
    policy: Option<&axvora_core::DlpPolicy>,
    value: &str,
) -> Result<String, AgentError> {
    let Some(policy) = policy else {
        return Ok(value.to_owned());
    };
    let inspection = policy
        .inspect(value)
        .map_err(|_| AgentError::InvalidModelOutput)?;
    match inspection.decision(policy) {
        axvora_core::DlpDecision::Allow => Ok(value.to_owned()),
        axvora_core::DlpDecision::Redact => inspection
            .redact(policy, value)
            .map_err(|_| AgentError::InvalidModelOutput),
        axvora_core::DlpDecision::Block => Err(AgentError::InvalidModelOutput),
    }
}

pub(super) fn ensure_live(
    cancellation: &CancellationToken,
    deadline: Instant,
) -> Result<(), AgentError> {
    if cancellation.is_cancelled() {
        Err(AgentError::Cancelled)
    } else if Instant::now() >= deadline {
        Err(AgentError::DeadlineExceeded)
    } else {
        Ok(())
    }
}

pub(super) async fn run_control<T>(
    cancellation: &CancellationToken,
    deadline: Instant,
    operation: impl std::future::Future<Output = Result<T, AgentError>>,
) -> Result<T, AgentError> {
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(AgentError::Cancelled),
        result = tokio::time::timeout_at(deadline, operation) => {
            result.map_err(|_| AgentError::DeadlineExceeded)?
        }
    }
}

pub(super) fn map_model_error(error: ModelError) -> AgentError {
    match error {
        ModelError::Cancelled => AgentError::Cancelled,
        ModelError::DeadlineExceeded => AgentError::DeadlineExceeded,
        ModelError::ProviderFailure {
            kind: crate::ProviderErrorKind::Timeout,
            ..
        } => AgentError::DeadlineExceeded,
        _ => AgentError::ModelFailed,
    }
}

impl From<ToolError> for AgentError {
    fn from(_: ToolError) -> Self {
        Self::ToolFailed
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::tools::ToolPrincipal;

    fn principal(tenant: &str) -> ToolPrincipal {
        ToolPrincipal {
            id: "principal-1".to_owned(),
            tenant_id: Some(tenant.to_owned()),
            permissions: BTreeSet::new(),
        }
    }

    #[test]
    fn idempotency_keys_are_scoped_to_principal_and_tenant() {
        let action = PendingToolAction {
            tool_id: "contracts:approve/v1".to_owned(),
            descriptor_sha256: "digest".to_owned(),
            arguments: serde_json::json!({"contract": "C-7"}),
        };
        let first = action_idempotency_key("run-1", &principal("tenant-a"), &action)
            .unwrap_or_else(|error| panic!("{error:?}"));
        let second = action_idempotency_key("run-1", &principal("tenant-b"), &action)
            .unwrap_or_else(|error| panic!("{error:?}"));
        assert_ne!(first, second);
        assert!(!first.contains("tenant-a"));
    }
}
