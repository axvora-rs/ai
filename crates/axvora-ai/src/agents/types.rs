use std::{fmt, time::Duration};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ChatMessage, ModelId, RoutingPolicy,
    tools::{BoundApproval, ToolPrincipal},
};

/// Hard limits for a single-agent run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentBudgets {
    /// Maximum model decisions, including the final response.
    pub max_steps: u32,
    /// Maximum tool calls during the run.
    pub max_tool_calls: u32,
    /// Maximum output tokens requested from one model call and charged when usage is absent.
    pub max_tokens: u32,
    /// Maximum UTF-8 bytes accepted for the input and explicit context.
    pub max_context_bytes: usize,
    /// Total wall-clock deadline for model and tool work.
    pub timeout: Duration,
}

/// Immutable agent configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentConfig {
    /// Stable agent identifier.
    pub name: String,
    /// Trusted application-authored instructions.
    pub instructions: String,
    /// Explicitly registered model identifier.
    pub model: ModelId,
    /// Trusted provider, region, locality, and classification constraints for each model call.
    pub routing_policy: RoutingPolicy,
    /// JSON Schema for the final typed output.
    pub output_schema: Value,
    /// Per-run resource limits.
    pub budgets: AgentBudgets,
}

/// Additive tool allowlist and content-policy settings for an agent.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSecurityConfig {
    /// Tools this agent may propose or resume. Empty means no tools.
    pub allowed_tools: std::collections::BTreeSet<String>,
    /// Optional content policy for input, context, tool results, and output.
    pub dlp: Option<axvora_core::DlpPolicy>,
}

/// Caller request with explicit context and trusted identity.
pub struct AgentRequest {
    /// Stable idempotent run identifier chosen by the application.
    pub run_id: String,
    /// Authenticated caller resolved by the application.
    pub principal: ToolPrincipal,
    /// User request; treated as untrusted model input.
    pub input: String,
    /// Explicit application-provided context; treated as untrusted model input.
    pub context: Vec<ChatMessage>,
    /// Caller cancellation signal.
    pub cancellation: CancellationToken,
    /// Verified approval claims for a previously checkpointed consequential action.
    pub approval: Option<BoundApproval>,
}

/// State of an agent run returned to the caller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentRunStatus {
    /// Run needs approval for the exact pending action.
    AwaitingApproval {
        /// Explicit namespaced tool identity.
        tool_id: String,
        /// Exact arguments retained for human review.
        arguments: Value,
    },
    /// Run completed with schema-validated output.
    Completed(Value),
}

/// Checkpoint state persisted between model decisions and side effects.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AgentCheckpoint {
    /// Stable application-selected run identifier.
    pub run_id: String,
    /// Monotonic compare-and-set revision.
    pub revision: u64,
    /// Authenticated principal that started the run.
    pub principal_id: String,
    /// Tenant selected and authorized by the application, if applicable.
    pub tenant_id: Option<String>,
    /// Model selected by application configuration.
    pub model_id: ModelId,
    /// Digest that binds retries to the original input and explicit context.
    pub request_sha256: String,
    /// Conversation state including untrusted tool results.
    pub messages: Vec<ChatMessage>,
    /// Provider-reported or conservatively charged token total.
    pub tokens_used: u64,
    /// Number of model decisions already requested.
    pub steps_used: u32,
    /// Number of completed or currently executing tool calls.
    pub tool_calls: u32,
    /// Current recoverable state.
    pub state: AgentCheckpointState,
}

/// Durable run states; executing actions are never automatically replayed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AgentCheckpointState {
    /// The next model decision has not yet been requested.
    Ready,
    /// A billable model call may have started; retry requires operator recovery.
    ModelCallInFlight {
        /// Decision number saved before dispatching the provider request.
        step: u32,
    },
    /// A successful provider response is durable and awaits local interpretation.
    ModelResponseReady {
        /// Decision number represented by the last assistant message.
        step: u32,
    },
    /// A consequential action is paused for human approval.
    AwaitingApproval {
        /// Exact proposed action awaiting an approval decision.
        action: PendingToolAction,
    },
    /// The side effect may have started; recovery must not replay it automatically.
    Executing {
        /// Action whose execution outcome may be ambiguous.
        action: PendingToolAction,
    },
    /// Final structured result.
    Completed {
        /// Schema-validated result.
        output: Value,
    },
}

/// Exact model-proposed action retained for approval and recovery.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct PendingToolAction {
    /// Versioned registry identity.
    pub tool_id: String,
    /// Contract digest approved by the registry when the proposal was checkpointed.
    pub descriptor_sha256: String,
    /// Untrusted model-proposed arguments validated by the registry before execution.
    pub arguments: Value,
}

impl fmt::Debug for PendingToolAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingToolAction")
            .field("tool_id", &self.tool_id)
            .field("descriptor_sha256", &self.descriptor_sha256)
            .field("arguments", &"[REDACTED]")
            .finish()
    }
}

/// Application-owned durable checkpoint storage with atomic revision checks.
#[async_trait]
pub trait AgentCheckpointStore: Send + Sync {
    /// Loads one checkpoint within the authenticated principal's tenant scope.
    async fn load(
        &self,
        principal: &ToolPrincipal,
        run_id: &str,
    ) -> Result<Option<AgentCheckpoint>, AgentError>;
    /// Stores the next checkpoint only if the expected revision still matches.
    async fn compare_and_set(
        &self,
        principal: &ToolPrincipal,
        run_id: &str,
        expected_revision: Option<u64>,
        checkpoint: AgentCheckpoint,
    ) -> Result<(), AgentError>;
}

/// Optional context assembly port for access-controlled retrieval and deterministic preparation.
#[async_trait]
pub trait AgentContextProvider: Send + Sync {
    /// Builds bounded, caller-authorized context for one request.
    async fn assemble(
        &self,
        principal: &ToolPrincipal,
        input: &str,
        max_context_bytes: usize,
        deadline: Instant,
        cancellation: CancellationToken,
    ) -> Result<Vec<ChatMessage>, AgentError>;
}

/// Typed runtime failures; provider and handler details are not exposed in model messages.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AgentError {
    /// Configuration, run identifier, or budget is invalid.
    #[error("invalid agent configuration or request")]
    InvalidConfiguration,
    /// Checkpoint belongs to a different principal or model.
    #[error("agent checkpoint identity mismatch")]
    IdentityMismatch,
    /// Another worker changed the checkpoint revision.
    #[error("agent checkpoint revision conflict")]
    CheckpointConflict,
    /// A side effect may have started and cannot be safely replayed.
    #[error("agent run requires operator recovery and cannot be replayed automatically")]
    RecoveryRequired,
    /// Execution exceeded configured resource budgets.
    #[error("agent execution budget exceeded")]
    BudgetExceeded,
    /// Model produced an invalid decision or output.
    #[error("agent model output is invalid")]
    InvalidModelOutput,
    /// Caller cancelled the run.
    #[error("agent run was cancelled")]
    Cancelled,
    /// Run deadline expired.
    #[error("agent run deadline exceeded")]
    DeadlineExceeded,
    /// Checkpoint storage failed.
    #[error("agent checkpoint storage failed")]
    CheckpointUnavailable,
    /// Model call failed.
    #[error("agent model call failed")]
    ModelFailed,
    /// Tool registry rejected execution.
    #[error("agent tool execution failed")]
    ToolFailed,
}
