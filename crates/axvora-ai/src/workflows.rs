//! Durable queue and deterministic workflow adapters for tenant-scoped agents.

use std::sync::Arc;

use async_trait::async_trait;
use axvora_jobs::{Job, JobHandler, ProgressReporter};
use axvora_workflow::{Transition, WorkflowBuilder, WorkflowDefinition};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    agents::{Agent, AgentRequest, AgentRunStatus},
    tools::ToolPrincipal,
};

#[cfg(feature = "telemetry")]
use crate::telemetry::{AiOperation, AiOperationTelemetry};

/// Registered job kind for agent runs.
pub const AI_AGENT_JOB_KIND: &str = "axvora.ai.agent.v1";

/// Deterministic workflow states.
pub mod states {
    /// Job accepted and ready for execution.
    pub const QUEUED: &str = "queued";
    /// Agent is executing model and tool steps.
    pub const RUNNING: &str = "running";
    /// An exact checkpointed action requires human approval.
    pub const AWAITING_APPROVAL: &str = "awaiting_approval";
    /// The caller or queue cancelled execution.
    pub const CANCELLED: &str = "cancelled";
    /// Agent completed with validated output.
    pub const COMPLETED: &str = "completed";
    /// Execution failed and may be explicitly retried.
    pub const FAILED: &str = "failed";
}

/// Deterministic AI-agent workflow graph. Persist instances and history using
/// an application-owned workflow repository.
pub fn agent_workflow_definition() -> Result<WorkflowDefinition, WorkflowIntegrationError> {
    WorkflowBuilder::new("axvora.ai.agent", states::QUEUED)
        .transition(Transition::new("start", states::QUEUED, states::RUNNING))
        .transition(Transition::new(
            "resume",
            states::AWAITING_APPROVAL,
            states::QUEUED,
        ))
        .transition(Transition::new("retry", states::FAILED, states::QUEUED))
        .transition(Transition::new(
            "await_approval",
            states::RUNNING,
            states::AWAITING_APPROVAL,
        ))
        .transition(Transition::new(
            "complete",
            states::RUNNING,
            states::COMPLETED,
        ))
        .transition(Transition::new("fail", states::RUNNING, states::FAILED))
        .transition(Transition::new("cancel", states::QUEUED, states::CANCELLED))
        .transition(Transition::new(
            "cancel",
            states::RUNNING,
            states::CANCELLED,
        ))
        .transition(Transition::new(
            "cancel",
            states::AWAITING_APPROVAL,
            states::CANCELLED,
        ))
        .terminal(states::COMPLETED)
        .terminal(states::CANCELLED)
        .build()
        .map_err(|_| WorkflowIntegrationError::InvalidWorkflow)
}

/// Opaque, non-sensitive reference to application-persisted agent input.
/// The queue payload contains this reference, never prompt contents.
#[derive(Clone, Eq, PartialEq, Serialize)]
pub struct AgentWorkflowPayload {
    workflow_id: String,
    run_id: String,
    tenant_id: Option<String>,
    principal_id: String,
    request_reference: String,
    idempotency_key: String,
    max_attempts: u32,
}

#[derive(Deserialize)]
struct AgentWorkflowWirePayload {
    workflow_id: String,
    run_id: String,
    tenant_id: Option<String>,
    principal_id: String,
    request_reference: String,
    idempotency_key: String,
    max_attempts: u32,
}

impl AgentWorkflowPayload {
    /// Creates a queue-safe request envelope from authenticated identity and
    /// an application-owned, access-controlled input reference.
    pub fn new(
        principal: &ToolPrincipal,
        run_id: impl Into<String>,
        request_reference: impl Into<String>,
        idempotency_key: impl Into<String>,
        max_attempts: u32,
    ) -> Result<Self, WorkflowIntegrationError> {
        let payload = Self {
            workflow_id: "agent.run.v1".into(),
            run_id: run_id.into(),
            tenant_id: principal.tenant_id.clone(),
            principal_id: principal.id.clone(),
            request_reference: request_reference.into(),
            idempotency_key: idempotency_key.into(),
            max_attempts,
        };
        payload.validate()?;
        Ok(payload)
    }

    /// Stable caller-selected run identifier.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
    /// Authenticated tenant scope.
    pub fn tenant_id(&self) -> Option<&str> {
        self.tenant_id.as_deref()
    }
    /// Authenticated principal identity.
    pub fn principal_id(&self) -> &str {
        &self.principal_id
    }
    /// Opaque reference resolved only by the application request store.
    pub fn request_reference(&self) -> &str {
        &self.request_reference
    }
    /// Stable idempotency key; must match the Agent checkpoint run ID.
    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }

    /// Creates a durable-queue job without embedding user prompt text in its payload.
    pub fn into_job(self) -> Result<Job, WorkflowIntegrationError> {
        self.validate()?;
        let max_attempts = self.max_attempts;
        let payload =
            serde_json::to_value(self).map_err(|_| WorkflowIntegrationError::InvalidPayload)?;
        Ok(Job::new(AI_AGENT_JOB_KIND, payload).with_max_attempts(max_attempts))
    }

    fn from_job(job: &Job) -> Result<Self, WorkflowIntegrationError> {
        if job.kind != AI_AGENT_JOB_KIND {
            return Err(WorkflowIntegrationError::InvalidPayload);
        }
        let wire: AgentWorkflowWirePayload = serde_json::from_value(job.payload.clone())
            .map_err(|_| WorkflowIntegrationError::InvalidPayload)?;
        let payload = Self {
            workflow_id: wire.workflow_id,
            run_id: wire.run_id,
            tenant_id: wire.tenant_id,
            principal_id: wire.principal_id,
            request_reference: wire.request_reference,
            idempotency_key: wire.idempotency_key,
            max_attempts: wire.max_attempts,
        };
        payload.validate()?;
        Ok(payload)
    }

    fn validate(&self) -> Result<(), WorkflowIntegrationError> {
        if self.workflow_id != "agent.run.v1"
            || !valid_id(&self.run_id)
            || self
                .tenant_id
                .as_ref()
                .is_some_and(|tenant| !valid_id(tenant))
            || !valid_id(&self.principal_id)
            || !valid_id(&self.request_reference)
            || self.idempotency_key != self.run_id
            || self.max_attempts == 0
            || self.max_attempts > 10
        {
            return Err(WorkflowIntegrationError::InvalidPayload);
        }
        Ok(())
    }
}

/// Result of a deterministic workflow step; approval remains a distinct state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentWorkflowOutcome {
    /// Agent produced a validated final answer.
    Completed,
    /// Agent checkpointed an action and is waiting for human approval.
    AwaitingApproval,
}

/// Sanitized workflow failures; request content and provider errors are excluded.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorkflowIntegrationError {
    /// Queue payload is malformed or exceeds identifier/retry bounds.
    #[error("invalid AI workflow payload")]
    InvalidPayload,
    /// Deterministic workflow graph could not be constructed.
    #[error("invalid AI workflow definition")]
    InvalidWorkflow,
    /// Caller identity does not match the durable run envelope.
    #[error("AI workflow request identity mismatch")]
    IdentityMismatch,
    /// The underlying agent run failed.
    #[error("AI workflow execution failed")]
    ExecutionFailed,
    /// The job's worker cancellation token was signaled.
    #[error("AI workflow was cancelled")]
    Cancelled,
}

/// Application boundary that loads a persisted request under the envelope's
/// tenant and principal and applies any checkpointed approval.
#[async_trait]
pub trait AgentRequestResolver: Send + Sync {
    /// Resolves an opaque reference only after verifying current ownership and provenance.
    async fn resolve(
        &self,
        payload: &AgentWorkflowPayload,
    ) -> Result<AgentRequest, WorkflowIntegrationError>;
}

/// Loads requests safely and runs the existing bounded agent with its durable checkpoints.
pub struct AgentBackedWorkflowExecutor {
    agent: Arc<Agent>,
    requests: Arc<dyn AgentRequestResolver>,
}

impl AgentBackedWorkflowExecutor {
    /// Composes an existing Agent with an application-owned secure request resolver.
    pub fn new(agent: Arc<Agent>, requests: Arc<dyn AgentRequestResolver>) -> Self {
        Self { agent, requests }
    }

    /// Executes one checkpointed agent run and reports only non-sensitive progress.
    pub async fn run(
        &self,
        payload: &AgentWorkflowPayload,
        cancellation: CancellationToken,
        progress: &dyn ProgressReporter,
    ) -> Result<AgentWorkflowOutcome, WorkflowIntegrationError> {
        let mut request = self.requests.resolve(payload).await?;
        if request.run_id != payload.run_id
            || request.principal.id != payload.principal_id
            || request.principal.tenant_id != payload.tenant_id
        {
            return Err(WorkflowIntegrationError::IdentityMismatch);
        }
        request.cancellation = cancellation;
        if request.cancellation.is_cancelled() {
            return Err(WorkflowIntegrationError::Cancelled);
        }
        progress
            .report(5, Some("agent started"))
            .await
            .map_err(|_| WorkflowIntegrationError::Cancelled)?;
        match self
            .agent
            .run(request)
            .await
            .map_err(|_| WorkflowIntegrationError::ExecutionFailed)?
        {
            AgentRunStatus::Completed(_) => {
                progress
                    .report(100, Some("agent completed"))
                    .await
                    .map_err(|_| WorkflowIntegrationError::Cancelled)?;
                Ok(AgentWorkflowOutcome::Completed)
            }
            AgentRunStatus::AwaitingApproval { .. } => {
                progress
                    .report(60, Some("awaiting approval"))
                    .await
                    .map_err(|_| WorkflowIntegrationError::Cancelled)?;
                Ok(AgentWorkflowOutcome::AwaitingApproval)
            }
        }
    }
}

/// Executes agent queue jobs and supplies the worker's cancellation token to the agent.
pub struct AgentWorkflowHandler {
    runner: Arc<dyn AgentWorkflowRunner>,
    #[cfg(feature = "telemetry")]
    telemetry: Option<AiOperationTelemetry>,
}

impl AgentWorkflowHandler {
    /// Creates a handler for [`AI_AGENT_JOB_KIND`].
    pub fn new(runner: Arc<dyn AgentWorkflowRunner>) -> Self {
        Self {
            runner,
            #[cfg(feature = "telemetry")]
            telemetry: None,
        }
    }

    /// Enables bounded, payload-free workflow operation metrics and traces.
    #[cfg(feature = "telemetry")]
    pub fn with_telemetry(mut self, telemetry: AiOperationTelemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    async fn handle_inner(&self, job: &Job, progress: &dyn ProgressReporter) -> Result<(), String> {
        let payload = AgentWorkflowPayload::from_job(job).map_err(|error| error.to_string())?;
        let outcome = self
            .runner
            .run(payload, progress.cancellation_token(), progress)
            .await
            .map_err(|error| error.to_string())?;
        match outcome {
            AgentWorkflowOutcome::Completed | AgentWorkflowOutcome::AwaitingApproval => Ok(()),
        }
    }
}

#[async_trait]
impl JobHandler for AgentWorkflowHandler {
    async fn handle(&self, job: &Job, progress: &dyn ProgressReporter) -> Result<(), String> {
        #[cfg(feature = "telemetry")]
        let call = self
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.begin(AiOperation::Workflow));
        let result = self.handle_inner(job, progress).await;
        #[cfg(feature = "telemetry")]
        if let Some(call) = call {
            call.finish(result.is_ok());
        }
        result
    }
}

/// Optional queue-independent runner contract for hosts that compose workers differently.
#[async_trait]
pub trait AgentWorkflowRunner: Send + Sync {
    /// Executes one validated queue envelope with cancellation and progress.
    async fn run(
        &self,
        payload: AgentWorkflowPayload,
        cancellation: CancellationToken,
        progress: &dyn ProgressReporter,
    ) -> Result<AgentWorkflowOutcome, WorkflowIntegrationError>;
}

#[async_trait]
impl AgentWorkflowRunner for AgentBackedWorkflowExecutor {
    async fn run(
        &self,
        payload: AgentWorkflowPayload,
        cancellation: CancellationToken,
        progress: &dyn ProgressReporter,
    ) -> Result<AgentWorkflowOutcome, WorkflowIntegrationError> {
        self.run(&payload, cancellation, progress).await
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._/-".contains(&byte)
        })
}
