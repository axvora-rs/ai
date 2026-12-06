//! Explicit, authorization-gated application tools.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use jsonschema::Validator;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperation, AiOperationTelemetry};

/// A namespaced, major-versioned tool identifier.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ToolId {
    namespace: String,
    name: String,
    version: u16,
}

impl ToolId {
    /// Validates namespace and name segments and rejects version zero.
    pub fn new(
        namespace: impl Into<String>,
        name: impl Into<String>,
        version: u16,
    ) -> Result<Self, ToolError> {
        let namespace = namespace.into();
        let name = name.into();
        if !valid_id_part(&namespace) || !valid_id_part(&name) || version == 0 {
            return Err(ToolError::InvalidId);
        }
        Ok(Self {
            namespace,
            name,
            version,
        })
    }

    /// Returns the namespace assigned to the owning service or external provider.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Returns the stable tool name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the reviewed major contract version.
    pub fn version(&self) -> u16 {
        self.version
    }
}

impl fmt::Display for ToolId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}/v{}",
            self.namespace, self.name, self.version
        )
    }
}

fn valid_id_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._/-".contains(&byte)
        })
}

/// Trusted caller information resolved by the application authentication layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolPrincipal {
    /// Authenticated principal identifier.
    pub id: String,
    /// Tenant selected and authorized by the application, if applicable.
    pub tenant_id: Option<String>,
    /// Permissions issued by the application's authorization layer.
    pub permissions: BTreeSet<String>,
}

/// Whether executing a tool may mutate application or external state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolSideEffect {
    /// Reads only; does not mutate or send data externally.
    ReadOnly,
    /// Mutates application-owned state.
    WritesState,
    /// Sends data or changes state in an external system.
    External,
}

/// Tenant boundary required by a tool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TenantScope {
    /// The tool operates only within the principal's authorized tenant.
    Required,
    /// The tool is explicitly tenant-independent.
    None,
}

/// Idempotency contract declared by the tool owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdempotencyPolicy {
    /// Each operation requires an idempotency key.
    Required,
    /// The caller may supply a key; retries are not implied.
    Optional,
    /// The operation cannot deduplicate retries.
    Unsupported,
}

/// Resource ceilings declared by the tool owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolLimits {
    /// Maximum serialized input bytes.
    pub max_input_bytes: usize,
    /// Maximum serialized output bytes.
    pub max_output_bytes: usize,
    /// Maximum execution duration.
    pub timeout: Duration,
}

/// Authorization, tenancy, side-effect, approval, and audit requirements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolPolicy {
    /// Permissions that must be present in the authenticated principal.
    pub required_permissions: BTreeSet<String>,
    /// Tenant boundary enforced before handler execution.
    pub tenant_scope: TenantScope,
    /// Declared side-effect category.
    pub side_effect: ToolSideEffect,
    /// Require an approval artifact verified by the application authorizer.
    pub approval_required: bool,
    /// Require pre-execution and outcome audit records.
    pub audit_required: bool,
    /// Idempotency behavior exposed to callers.
    pub idempotency: IdempotencyPolicy,
}

/// Reviewed tool contract and MCP exposure choice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDescriptor {
    /// Stable namespaced identity; contract changes require a version change.
    pub id: ToolId,
    /// Owning AXVORA service identifier.
    pub service_id: String,
    /// Human-readable description published to MCP clients when enabled.
    pub description: String,
    /// JSON Schema for input arguments, compiled at registration.
    pub input_schema: Value,
    /// JSON Schema for tool results, compiled at registration.
    pub output_schema: Value,
    /// Explicit execution policy.
    pub policy: ToolPolicy,
    /// Hard input/output/deadline limits.
    pub limits: ToolLimits,
    /// Whether this service explicitly exposes this use case over MCP.
    pub mcp_exposed: bool,
}

/// Opaque approval material; only the application authorizer can validate it.
#[derive(Clone)]
pub struct ApprovalToken(String);

impl fmt::Debug for ApprovalToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("ApprovalToken")
            .field(&"[REDACTED]")
            .finish()
    }
}

impl ApprovalToken {
    /// Wraps an authorization-service token without interpreting or logging it.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    fn expose_to_authorizer(&self) -> &str {
        &self.0
    }
}

/// Execution context constructed only after authorization succeeds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolExecutionContext {
    /// Authenticated principal identifier.
    pub principal_id: String,
    /// Authorized tenant identifier.
    pub tenant_id: Option<String>,
    /// The service that explicitly registered the tool.
    pub service_id: String,
    /// Caller-supplied key for application/provider deduplication.
    pub idempotency_key: Option<String>,
    /// Cancellation signal propagated from the host or MCP request.
    pub cancellation: tokio_util::sync::CancellationToken,
}

/// Application implementation for policy checks and redacted audit persistence.
#[async_trait]
pub trait ToolSecurity: Send + Sync {
    /// Authorizes the exact principal, immutable descriptor, argument digest, token, and key.
    /// Approval verifiers must bind the token to the exact tool, arguments, principal, and expiry.
    async fn authorize(
        &self,
        principal: &ToolPrincipal,
        descriptor: &ToolDescriptor,
        arguments_sha256: &str,
        approval: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> Result<(), ToolError>;

    /// Persists an audit event containing identifiers and digests, never arguments or tokens.
    async fn record(&self, event: ToolAuditEvent) -> Result<(), ToolError>;
}

/// Audit phase for an invocation; carries no tool arguments or approval tokens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolAuditPhase {
    /// Authorization succeeded immediately before execution.
    Authorized,
    /// Handler returned a schema-valid result.
    Succeeded,
    /// Handler failed, timed out, or returned invalid output.
    Failed,
}

/// Redacted tool audit record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolAuditEvent {
    /// Versioned tool identity.
    pub tool_id: ToolId,
    /// Authenticated principal.
    pub principal_id: String,
    /// Authorized tenant, when present.
    pub tenant_id: Option<String>,
    /// SHA-256 digest of serialized input arguments.
    pub arguments_sha256: String,
    /// Invocation phase.
    pub phase: ToolAuditPhase,
}

/// Typed result returned by an approved application use case.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ToolError {
    /// Tool ID is malformed.
    #[error("invalid tool identifier")]
    InvalidId,
    /// Tool ID already exists; registered contracts are immutable.
    #[error("tool is already registered")]
    DuplicateTool,
    /// Tool is not registered or not exposed to MCP.
    #[error("tool is unavailable")]
    Unavailable,
    /// Input or output schema could not be compiled.
    #[error("tool schema is invalid")]
    InvalidSchema,
    /// State-changing tools require approval, audit, and mandatory idempotency keys.
    #[error("tool side-effect policy is unsafe")]
    InvalidPolicy,
    /// Arguments do not match the reviewed input schema or size limit.
    #[error("tool arguments are invalid")]
    InvalidArguments,
    /// Caller lacks a required permission.
    #[error("tool authorization denied")]
    Unauthorized,
    /// Required tenant context is missing.
    #[error("tool tenant context is required")]
    TenantRequired,
    /// Approval is required for this action.
    #[error("tool approval is required")]
    ApprovalRequired,
    /// State-changing call lacks the configured idempotency key.
    #[error("tool idempotency key is required")]
    IdempotencyRequired,
    /// Required audit could not be persisted.
    #[error("tool audit is unavailable")]
    AuditUnavailable,
    /// Tool handler exceeded its declared deadline.
    #[error("tool execution timed out")]
    TimedOut,
    /// Caller cancelled execution.
    #[error("tool execution was cancelled")]
    Cancelled,
    /// Serialized result exceeded the output limit.
    #[error("tool result exceeded its output limit")]
    ResultTooLarge,
    /// Handler returned a result outside the reviewed schema.
    #[error("tool result is invalid")]
    InvalidResult,
    /// Handler failed; details are deliberately not exposed by the registry.
    #[error("tool execution failed")]
    ExecutionFailed,
    /// JSON serialization failed.
    #[error("tool data could not be serialized")]
    SerializationFailed,
}

/// Async handler registered by a service owner.
#[async_trait]
pub trait ToolHandler: Send + Sync {
    /// Executes one already-authorized application use case.
    async fn execute(
        &self,
        context: ToolExecutionContext,
        arguments: Value,
    ) -> Result<Value, ToolError>;
}

struct RegisteredTool {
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
        let input = serde_json::to_vec(&arguments).map_err(|_| ToolError::SerializationFailed)?;
        if input.len() > descriptor.limits.max_input_bytes
            || !tool.input_validator.is_valid(&arguments)
        {
            return Err(ToolError::InvalidArguments);
        }
        let arguments_sha256 = format!("{:x}", Sha256::digest(&input));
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

/// Deterministic contract/schema digest for change review and audit catalogs.
pub fn descriptor_digest(descriptor: &ToolDescriptor) -> Result<String, ToolError> {
    let data = serde_json::to_vec(&serde_json::json!({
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
    }))
    .map_err(|_| ToolError::SerializationFailed)?;
    Ok(format!("{:x}", Sha256::digest(data)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
