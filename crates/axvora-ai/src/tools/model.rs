use std::{collections::BTreeSet, fmt, time::Duration};

use async_trait::async_trait;
use serde_json::Value;
use sha2::{Digest, Sha256};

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

impl ToolPrincipal {
    /// Rejects empty, oversized, or control-character-bearing identity values.
    /// A missing tenant stays `None`; an empty string is never a tenant.
    pub fn validate(&self) -> Result<(), ToolError> {
        let valid = |value: &str| {
            !value.is_empty()
                && value.len() <= 256
                && !value.chars().any(char::is_control)
                && !value.trim().is_empty()
        };
        if !valid(&self.id) {
            return Err(ToolError::InvalidPrincipal);
        }
        if self
            .tenant_id
            .as_deref()
            .is_some_and(|tenant| !valid(tenant))
        {
            return Err(ToolError::InvalidPrincipal);
        }
        if self.permissions.iter().any(|permission| !valid(permission)) {
            return Err(ToolError::InvalidPrincipal);
        }
        Ok(())
    }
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

    pub(super) fn expose_to_authorizer(&self) -> &str {
        &self.0
    }
}

/// SHA-256 of the canonical JSON serialization used to bind tool arguments.
pub fn arguments_digest(arguments: &Value) -> Result<String, ToolError> {
    let input = serde_json::to_vec(arguments).map_err(|_| ToolError::SerializationFailed)?;
    Ok(format!("{:x}", Sha256::digest(&input)))
}

/// Claims a host approval verifier established for one pending action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApprovalBinding {
    /// Exact versioned tool identity.
    pub tool_id: String,
    /// Digest of the exact arguments.
    pub arguments_sha256: String,
    /// Authenticated principal that requested the action.
    pub principal_id: String,
    /// Authorized tenant, if the principal has one.
    pub tenant_id: Option<String>,
    /// Absolute expiry in UTC Unix seconds.
    pub expires_at_unix_seconds: u64,
}

/// Approval token paired with its verified claims.
#[derive(Clone)]
pub struct BoundApproval {
    token: ApprovalToken,
    binding: ApprovalBinding,
}

impl BoundApproval {
    /// Pairs an opaque token with claims already verified by the host.
    pub fn new(token: ApprovalToken, binding: ApprovalBinding) -> Self {
        Self { token, binding }
    }

    /// Opaque token passed to the registry authorizer.
    pub fn token(&self) -> &ApprovalToken {
        &self.token
    }

    /// Verified claims this approval is bound to.
    pub fn binding(&self) -> &ApprovalBinding {
        &self.binding
    }

    /// Requires the approval to match this exact action, principal, tenant,
    /// and an unexpired deadline. A mismatch is an authorization failure, never
    /// a reason to reuse the token for another action.
    pub fn verify(
        &self,
        tool_id: &str,
        arguments_sha256: &str,
        principal: &ToolPrincipal,
        now_unix_seconds: u64,
    ) -> Result<(), ToolError> {
        let binding = &self.binding;
        if binding.tool_id != tool_id
            || binding.arguments_sha256 != arguments_sha256
            || binding.principal_id != principal.id
            || binding.tenant_id != principal.tenant_id
            || binding.expires_at_unix_seconds <= now_unix_seconds
        {
            return Err(ToolError::ApprovalRequired);
        }
        Ok(())
    }
}

impl fmt::Debug for BoundApproval {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BoundApproval")
            .field("token", &"[REDACTED]")
            .field("tool_id", &self.binding.tool_id)
            .field("principal_present", &!self.binding.principal_id.is_empty())
            .field("tenant_present", &self.binding.tenant_id.is_some())
            .field(
                "expires_at_unix_seconds",
                &self.binding.expires_at_unix_seconds,
            )
            .finish()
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
    /// Idempotency keys must be nonempty, bounded, and free of control characters.
    #[error("tool idempotency key is invalid")]
    InvalidIdempotencyKey,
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
    /// Tool principal identity or tenant context is malformed.
    #[error("tool principal is invalid")]
    InvalidPrincipal,
}
