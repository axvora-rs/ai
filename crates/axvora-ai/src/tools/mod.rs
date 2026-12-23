//! Explicit, authorization-gated application tools.

mod digest;
mod handler;
mod model;
mod registry;

pub use digest::descriptor_digest;
pub use handler::ToolHandler;
pub use model::{
    ApprovalBinding, ApprovalToken, BoundApproval, IdempotencyPolicy, TenantScope, ToolAuditEvent,
    ToolAuditPhase, ToolDescriptor, ToolError, ToolExecutionContext, ToolId, ToolLimits,
    ToolPolicy, ToolPrincipal, ToolSecurity, ToolSideEffect, arguments_digest,
};
pub use registry::ToolRegistry;

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct Echo;

    #[async_trait]
    impl ToolHandler for Echo {
        async fn execute(
            &self,
            _context: ToolExecutionContext,
            arguments: Value,
        ) -> Result<Value, ToolError> {
            Ok(serde_json::json!({"value": arguments["value"]}))
        }
    }

    #[derive(Default)]
    struct AllowAll {
        audit: tokio::sync::Mutex<Vec<ToolAuditEvent>>,
        authorized: tokio::sync::Mutex<Vec<(String, String, String)>>,
    }

    #[async_trait]
    impl ToolSecurity for AllowAll {
        async fn authorize(
            &self,
            principal: &ToolPrincipal,
            descriptor: &ToolDescriptor,
            arguments_sha256: &str,
            approval: Option<&str>,
            idempotency_key: Option<&str>,
        ) -> Result<(), ToolError> {
            if descriptor.policy.approval_required && approval != Some("approved") {
                return Err(ToolError::Unauthorized);
            }
            self.authorized.lock().await.push((
                principal.id.clone(),
                arguments_sha256.to_owned(),
                idempotency_key.unwrap_or_default().to_owned(),
            ));
            Ok(())
        }

        async fn record(&self, event: ToolAuditEvent) -> Result<(), ToolError> {
            self.audit.lock().await.push(event);
            Ok(())
        }
    }

    fn descriptor(name: &str, mcp_exposed: bool) -> ToolDescriptor {
        ToolDescriptor {
            id: ToolId::new("orders", name, 1).unwrap_or_else(|_| panic!("valid test tool id")),
            service_id: "orders".to_owned(),
            description: "Return a validated echo value".to_owned(),
            input_schema: serde_json::json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "type": "object",
                "properties": {"value": {"type": "string"}},
                "required": ["value"],
                "additionalProperties": false
            }),
            output_schema: serde_json::json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "type": "object",
                "properties": {"value": {"type": "string"}},
                "required": ["value"],
                "additionalProperties": false
            }),
            policy: ToolPolicy {
                required_permissions: ["orders.read".to_owned()].into_iter().collect(),
                tenant_scope: TenantScope::Required,
                side_effect: ToolSideEffect::ReadOnly,
                approval_required: false,
                audit_required: true,
                idempotency: IdempotencyPolicy::Optional,
            },
            limits: ToolLimits {
                max_input_bytes: 256,
                max_output_bytes: 256,
                timeout: Duration::from_secs(1),
            },
            mcp_exposed,
        }
    }

    fn principal(permissions: &[&str]) -> ToolPrincipal {
        ToolPrincipal {
            id: "user-1".to_owned(),
            tenant_id: Some("tenant-1".to_owned()),
            permissions: permissions
                .iter()
                .map(|permission| (*permission).to_owned())
                .collect(),
        }
    }

    #[tokio::test]
    async fn validates_and_authorizes_model_arguments_before_handler_execution() {
        let mut registry = ToolRegistry::default();
        registry
            .register(descriptor("lookup", true), Echo)
            .unwrap_or_else(|error| panic!("register valid tool: {error}"));
        let security = AllowAll::default();
        let id = ToolId::new("orders", "lookup", 1).unwrap_or_else(|_| panic!("valid test id"));

        assert_eq!(
            registry
                .execute(
                    &id,
                    &principal(&[]),
                    serde_json::json!({"value": "secret"}),
                    None,
                    None,
                    &security,
                )
                .await,
            Err(ToolError::Unauthorized)
        );
        assert_eq!(
            registry
                .execute(
                    &id,
                    &principal(&["orders.read"]),
                    serde_json::json!({"value": 4}),
                    None,
                    None,
                    &security,
                )
                .await,
            Err(ToolError::InvalidArguments)
        );
        assert!(security.authorized.lock().await.is_empty());
    }

    #[tokio::test]
    async fn rejects_malformed_or_empty_principal_context() {
        let mut registry = ToolRegistry::default();
        registry
            .register(descriptor("lookup", true), Echo)
            .unwrap_or_else(|error| panic!("register valid tool: {error}"));
        let security = AllowAll::default();
        let id = ToolId::new("orders", "lookup", 1).unwrap_or_else(|_| panic!("valid test id"));

        let mut missing_tenant = principal(&["orders.read"]);
        missing_tenant.tenant_id = None;
        assert_eq!(
            registry
                .execute(
                    &id,
                    &missing_tenant,
                    serde_json::json!({"value": "ok"}),
                    None,
                    None,
                    &security,
                )
                .await,
            Err(ToolError::TenantRequired)
        );

        for value in [String::new(), "tenant\n1".to_owned()] {
            let mut invalid = principal(&["orders.read"]);
            invalid.tenant_id = Some(value);
            assert_eq!(
                registry
                    .execute(
                        &id,
                        &invalid,
                        serde_json::json!({"value": "ok"}),
                        None,
                        None,
                        &security,
                    )
                    .await,
                Err(ToolError::TenantRequired),
                "invalid tenant"
            );
        }
        let mut invalid_principal = principal(&["orders.read"]);
        invalid_principal.id = String::new();
        assert_eq!(
            registry
                .execute(
                    &id,
                    &invalid_principal,
                    serde_json::json!({"value": "ok"}),
                    None,
                    None,
                    &security,
                )
                .await,
            Err(ToolError::InvalidArguments),
            "principal"
        );
        assert!(security.authorized.lock().await.is_empty());
    }

    #[tokio::test]
    async fn requires_tenant_approval_and_idempotency_and_records_redacted_audit() {
        let mut registry = ToolRegistry::default();
        let mut definition = descriptor("change", true);
        definition.policy.side_effect = ToolSideEffect::External;
        definition.policy.approval_required = true;
        definition.policy.idempotency = IdempotencyPolicy::Required;
        registry
            .register(definition, Echo)
            .unwrap_or_else(|error| panic!("register valid tool: {error}"));
        let security = AllowAll::default();
        let id = ToolId::new("orders", "change", 1).unwrap_or_else(|_| panic!("valid test id"));
        let result = registry
            .execute(
                &id,
                &principal(&["orders.read"]),
                serde_json::json!({"value": "private"}),
                Some(&ApprovalToken::new("approved")),
                Some("request-1"),
                &security,
            )
            .await
            .unwrap_or_else(|error| panic!("authorized tool executes: {error}"));
        assert_eq!(result, serde_json::json!({"value": "private"}));
        assert_eq!(security.audit.lock().await.len(), 2);
        assert_eq!(security.authorized.lock().await.len(), 1);
    }

    struct ExactApprovalSecurity {
        now: i64,
        invocations: AtomicUsize,
    }

    #[async_trait]
    impl ToolSecurity for ExactApprovalSecurity {
        async fn authorize(
            &self,
            principal: &ToolPrincipal,
            descriptor: &ToolDescriptor,
            arguments_sha256: &str,
            approval: Option<&str>,
            _idempotency_key: Option<&str>,
        ) -> Result<(), ToolError> {
            self.invocations.fetch_add(1, Ordering::SeqCst);
            let Some(claims) = approval else {
                return Err(ToolError::Unauthorized);
            };
            let expected = format!(
                "{}|{}|{}|{}",
                descriptor.id,
                principal.id,
                arguments_sha256,
                self.now + 1
            );
            if claims == expected {
                Ok(())
            } else {
                Err(ToolError::Unauthorized)
            }
        }

        async fn record(&self, _event: ToolAuditEvent) -> Result<(), ToolError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn approval_must_match_exact_tool_arguments_principal_and_unexpired_claim() {
        let mut registry = ToolRegistry::default();
        let mut definition = descriptor("change", false);
        definition.policy.side_effect = ToolSideEffect::External;
        definition.policy.approval_required = true;
        definition.policy.idempotency = IdempotencyPolicy::Required;
        registry
            .register(definition.clone(), Echo)
            .unwrap_or_else(|error| panic!("register approved tool: {error}"));
        let security = ExactApprovalSecurity {
            now: 1_000,
            invocations: AtomicUsize::new(0),
        };
        let id = definition.id;
        let owner = principal(&["orders.read"]);
        let arguments = serde_json::json!({"value": "contract-7"});
        let digest = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&arguments)
                    .unwrap_or_else(|error| panic!("serialize fixture: {error}"))
            )
        );
        let approval = ApprovalToken::new(format!(
            "{}|{}|{}|{}",
            id,
            owner.id,
            digest,
            security.now + 1
        ));

        assert!(
            registry
                .execute(
                    &id,
                    &owner,
                    arguments.clone(),
                    Some(&approval),
                    Some("request-1"),
                    &security,
                )
                .await
                .is_ok()
        );
        assert_eq!(
            registry
                .execute(
                    &id,
                    &owner,
                    serde_json::json!({"value": "contract-8"}),
                    Some(&approval),
                    Some("request-2"),
                    &security,
                )
                .await,
            Err(ToolError::Unauthorized)
        );
        let other = principal(&["orders.read"]);
        let other = ToolPrincipal {
            id: "other-user".to_owned(),
            ..other
        };
        assert_eq!(
            registry
                .execute(
                    &id,
                    &other,
                    arguments.clone(),
                    Some(&approval),
                    Some("request-3"),
                    &security,
                )
                .await,
            Err(ToolError::Unauthorized)
        );
        let expired =
            ApprovalToken::new(format!("{}|{}|{}|{}", id, owner.id, digest, security.now));
        assert_eq!(
            registry
                .execute(
                    &id,
                    &owner,
                    arguments,
                    Some(&expired),
                    Some("request-4"),
                    &security,
                )
                .await,
            Err(ToolError::Unauthorized)
        );
    }

    #[test]
    fn state_changing_tools_require_approval_audit_and_mandatory_idempotency() {
        let mut registry = ToolRegistry::default();
        let mut definition = descriptor("write", false);
        definition.policy.side_effect = ToolSideEffect::WritesState;
        definition.policy.audit_required = false;
        assert_eq!(
            registry.register(definition.clone(), Echo),
            Err(ToolError::InvalidPolicy)
        );

        definition.policy.approval_required = true;
        assert_eq!(
            registry.register(definition.clone(), Echo),
            Err(ToolError::InvalidPolicy)
        );

        definition.policy.audit_required = true;
        definition.policy.idempotency = IdempotencyPolicy::Required;
        assert!(registry.register(definition, Echo).is_ok());
    }

    #[test]
    fn mcp_exposure_is_explicit_and_registrations_are_immutable() {
        let mut registry = ToolRegistry::default();
        registry
            .register(descriptor("private", false), Echo)
            .unwrap_or_else(|error| panic!("register private tool: {error}"));
        registry
            .register(descriptor("public", true), Echo)
            .unwrap_or_else(|error| panic!("register MCP tool: {error}"));
        assert_eq!(registry.mcp_tools().len(), 1);
        assert_eq!(registry.mcp_tools()[0].id.name(), "public");
        assert_eq!(
            registry.register(descriptor("public", true), Echo),
            Err(ToolError::DuplicateTool)
        );
    }

    #[test]
    fn approval_token_debug_output_redacts_secret_material() {
        let token = ApprovalToken::new("approval-secret");

        assert!(!format!("{token:?}").contains("approval-secret"));
    }
}
