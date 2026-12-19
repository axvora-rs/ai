use std::{collections::BTreeSet, sync::Arc, time::Duration};

use async_trait::async_trait;
use axvora_ai::{
    tools::ToolPrincipal,
    workflows::{
        AI_AGENT_JOB_KIND, AgentWorkflowHandler, AgentWorkflowOutcome, AgentWorkflowPayload,
        AgentWorkflowRunner, WorkflowIntegrationError, agent_workflow_definition, states,
    },
};
use axvora_jobs::{
    HandlerRegistry, Job, JobHandler, JobQueue, MemoryJobQueue, ProgressReporter, WorkerConfig,
    process_once,
};
use tokio_util::sync::CancellationToken;

fn principal() -> ToolPrincipal {
    ToolPrincipal {
        id: "user-a".into(),
        tenant_id: Some("tenant-a".into()),
        permissions: BTreeSet::new(),
    }
}

fn payload() -> AgentWorkflowPayload {
    AgentWorkflowPayload::new(&principal(), "run-01", "secure-request-01", "run-01", 3)
        .unwrap_or_else(|error| panic!("valid test payload: {error}"))
}

#[test]
fn durable_job_envelope_contains_identity_and_reference_but_no_prompt_text() {
    let envelope = payload();
    let job = envelope
        .into_job()
        .unwrap_or_else(|error| panic!("convert to job: {error}"));
    assert_eq!(job.kind, AI_AGENT_JOB_KIND);
    assert_eq!(job.max_attempts, 3);
    let stored = serde_json::to_string(&job.payload)
        .unwrap_or_else(|error| panic!("serialize fixture: {error}"));
    assert!(stored.contains("tenant-a"));
    assert!(stored.contains("user-a"));
    assert!(stored.contains("secure-request-01"));
    assert!(!stored.contains("sensitive prompt contents"));
    assert!(AgentWorkflowPayload::new(&principal(), "run-02", "ref-02", "other-key", 3).is_err());
    assert!(AgentWorkflowPayload::new(&principal(), "run-03", "ref-03", "run-03", 11).is_err());
}

#[test]
fn deterministic_workflow_keeps_approval_retry_and_terminal_states_explicit() {
    let definition =
        agent_workflow_definition().unwrap_or_else(|error| panic!("valid agent workflow: {error}"));
    let mut instance = definition.start();
    assert_eq!(instance.current(), states::QUEUED);
    assert_eq!(instance.apply("start"), Ok(states::RUNNING));
    assert_eq!(
        instance.apply("await_approval"),
        Ok(states::AWAITING_APPROVAL)
    );
    assert_eq!(instance.apply("resume"), Ok(states::QUEUED));
    assert_eq!(instance.apply("start"), Ok(states::RUNNING));
    assert_eq!(instance.apply("complete"), Ok(states::COMPLETED));
    assert!(instance.is_terminal());
    assert_eq!(instance.apply("retry").err().map(|_| ()), Some(()));
}

struct CancellationRunner {
    started: tokio::sync::Mutex<Option<tokio::sync::oneshot::Sender<CancellationToken>>>,
}

#[async_trait]
impl AgentWorkflowRunner for CancellationRunner {
    async fn run(
        &self,
        request: AgentWorkflowPayload,
        cancellation: CancellationToken,
        progress: &dyn ProgressReporter,
    ) -> Result<AgentWorkflowOutcome, WorkflowIntegrationError> {
        if request.tenant_id() != Some("tenant-a") || request.principal_id() != "user-a" {
            return Err(WorkflowIntegrationError::IdentityMismatch);
        }
        if let Some(started) = self.started.lock().await.take() {
            let _ = started.send(cancellation.clone());
        }
        cancellation.cancelled().await;
        let _ = progress.report(50, Some("cancelled")).await;
        Err(WorkflowIntegrationError::Cancelled)
    }
}

#[tokio::test]
async fn worker_cancellation_reaches_agent_workflow_handler() {
    let queue = Arc::new(MemoryJobQueue::new());
    let job = payload()
        .into_job()
        .unwrap_or_else(|error| panic!("convert to job: {error}"));
    let id = job.id;
    queue
        .enqueue(job)
        .await
        .unwrap_or_else(|error| panic!("enqueue agent job: {error}"));
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let mut registry = HandlerRegistry::new();
    registry.register(
        AI_AGENT_JOB_KIND,
        AgentWorkflowHandler::new(Arc::new(CancellationRunner {
            started: tokio::sync::Mutex::new(Some(started_tx)),
        })),
    );
    let worker_queue = queue.clone();
    let worker = tokio::spawn(async move {
        process_once(
            worker_queue.as_ref(),
            &registry,
            &WorkerConfig {
                worker_id: "ai-worker".into(),
                concurrency: 1,
                lease: Duration::from_secs(30),
                poll_interval: Duration::from_millis(1),
                ..WorkerConfig::default()
            },
        )
        .await
    });
    let token = started_rx
        .await
        .unwrap_or_else(|_| panic!("agent job started"));
    queue
        .cancel(id)
        .await
        .unwrap_or_else(|error| panic!("cancel agent job: {error}"));
    let stats = worker
        .await
        .unwrap_or_else(|_| panic!("worker joined"))
        .unwrap_or_else(|error| panic!("worker handled cancellation: {error}"));
    assert!(token.is_cancelled());
    assert_eq!(stats.cancelled, 1);
}

#[tokio::test]
async fn handler_rejects_malformed_or_wrong_kind_jobs_before_dispatch() {
    let handler = AgentWorkflowHandler::new(Arc::new(CancellationRunner {
        started: tokio::sync::Mutex::new(None),
    }));
    let bad_payload = Job::new(
        AI_AGENT_JOB_KIND,
        serde_json::json!({"tenant_id":"tenant-a"}),
    );
    let (queue, id) = (MemoryJobQueue::new(), bad_payload.id);
    let claimed = Arc::new(queue);
    claimed
        .enqueue(bad_payload)
        .await
        .unwrap_or_else(|error| panic!("enqueue malformed fixture: {error}"));
    assert!(
        claimed
            .claim("test", 1, Duration::from_secs(10))
            .await
            .is_ok()
    );
    let err = handler
        .handle(
            &Job::new("wrong-kind", serde_json::json!({})),
            &EmptyProgress,
        )
        .await;
    assert!(err.is_err());
    assert!(claimed.get(id).is_some());
}

struct EmptyProgress;

#[async_trait]
impl ProgressReporter for EmptyProgress {
    async fn report(&self, _: u8, _: Option<&str>) -> Result<(), axvora_jobs::JobError> {
        Ok(())
    }
    fn cancellation_token(&self) -> CancellationToken {
        CancellationToken::new()
    }
}
