use sha2::{Digest, Sha256};

use super::model::{ToolDescriptor, ToolError};

/// Deterministic contract/schema digest for change review and audit catalogs.
pub fn descriptor_digest(descriptor: &ToolDescriptor) -> Result<String, ToolError> {
    let mut digest_input = serde_json::json!({
        "id": descriptor.id.to_string(),
        "service_id": descriptor.service_id,
        "description": descriptor.description,
        "input_schema": descriptor.input_schema,
        "output_schema": descriptor.output_schema,
        "required_permissions": descriptor.policy.required_permissions,
        "tenant_scope": format!("{:?}", descriptor.policy.tenant_scope),
        "side_effect": format!("{:?}", descriptor.policy.side_effect),
        "approval_required": descriptor.policy.approval_required,
        "audit_required": descriptor.policy.audit_required,
        "idempotency": format!("{:?}", descriptor.policy.idempotency),
        "max_input_bytes": descriptor.limits.max_input_bytes,
        "max_output_bytes": descriptor.limits.max_output_bytes,
        "timeout_ms": descriptor.limits.timeout.as_millis(),
        "mcp_exposed": descriptor.mcp_exposed,
    });
    let submillisecond_nanos = descriptor.limits.timeout.subsec_nanos() % 1_000_000;
    if submillisecond_nanos != 0
        && let Some(fields) = digest_input.as_object_mut()
    {
        fields.insert(
            "timeout_submillis_ns".to_owned(),
            serde_json::json!(submillisecond_nanos),
        );
    }
    let data = serde_json::to_vec(&digest_input).map_err(|_| ToolError::SerializationFailed)?;
    Ok(format!("{:x}", Sha256::digest(data)))
}
