use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use axvora_ai::{
    orchestration::{
        AgentDelegate, DelegateError, DelegationRequest, DelegationResponse, DelegationStatus,
        OrchestrationError, OrchestrationFailure, OrchestrationLimits, OrchestrationNode,
        OrchestrationPlan, Orchestrator,
    },
    tools::ToolPrincipal,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
struct RecordedCall {
    node_id: String,
    agent_id: String,
    input: String,
    orchestration_input: String,
    permissions: BTreeSet<String>,
    dependencies: BTreeMap<String, Value>,
    max_tokens: u64,
}

#[derive(Default)]
struct EchoDelegate {
    active: AtomicUsize,
    peak_active: AtomicUsize,
    calls: Mutex<Vec<RecordedCall>>,
    reported_tokens: u64,
    reported_cost: u64,
    fails: bool,
    output: Option<Value>,
}

#[async_trait]
impl AgentDelegate for EchoDelegate {
    async fn invoke(
        &self,
        request: DelegationRequest,
    ) -> Result<DelegationResponse, DelegateError> {
        let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak_active.fetch_max(current, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(5)).await;
        self.active.fetch_sub(1, Ordering::SeqCst);
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(RecordedCall {
                node_id: request.node_id.clone(),
                agent_id: request.agent_id.clone(),
                input: request.input.clone(),
                orchestration_input: request.orchestration_input.clone(),
                permissions: request.principal.permissions.clone(),
                dependencies: request.dependency_outputs.clone(),
                max_tokens: request.max_tokens,
            });
        if self.fails {
            return Err(DelegateError::Failed);
        }
        Ok(DelegationResponse {
            output: self.output.clone().unwrap_or_else(
                || serde_json::json!({"node": request.node_id, "agent": request.agent_id}),
            ),
            tokens_used: self.reported_tokens.max(1),
            cost_micros: self.reported_cost.max(1),
        })
    }
}

fn principal() -> ToolPrincipal {
    ToolPrincipal {
        id: "caller-1".to_owned(),
        tenant_id: Some("tenant-1".to_owned()),
        permissions: BTreeSet::from(["orders.read".to_owned(), "billing.read".to_owned()]),
    }
}

fn limits(max_parallelism: usize, max_delegation_depth: usize) -> OrchestrationLimits {
    OrchestrationLimits {
        max_steps: 8,
        max_parallelism,
        max_delegation_depth,
        max_tokens: 32,
        max_cost_micros: 64,
        max_payload_bytes: 4096,
        timeout: Duration::from_secs(2),
    }
}

fn node(id: &str, agent_id: &str) -> OrchestrationNode {
    OrchestrationNode::new(id, agent_id, format!("task for {id}"))
}

fn expect_failure(
    result: Result<axvora_ai::orchestration::OrchestrationResult, OrchestrationFailure>,
) -> OrchestrationFailure {
    match result {
        Err(failure) => failure,
        Ok(_) => panic!("orchestration unexpectedly succeeded"),
    }
}

#[tokio::test]
async fn sequential_handoff_and_evaluator_receive_dependency_results_and_narrow_authority() {
    let delegate = Arc::new(EchoDelegate::default());
    let orchestrator = Orchestrator::new(limits(3, 3), delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let plan = OrchestrationPlan::sequential(vec![
        node("research", "research-agent").with_permissions(["orders.read"]),
        node("draft", "writer-agent").with_permissions(["orders.read", "orders.write"]),
        node("review", "review-agent").with_permissions(["billing.read"]),
    ]);

    let result = orchestrator
        .execute(
            "run-1",
            principal(),
            "order request",
            plan,
            CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|failure| panic!("orchestration succeeds: {}", failure.error));
    assert_eq!(result.outputs.len(), 3);
    assert_eq!(result.trace.len(), 3);
    assert!(
        result
            .trace
            .iter()
            .all(|event| event.status == DelegationStatus::Completed)
    );
    let calls = delegate
        .calls
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    assert_eq!(
        calls[0].permissions,
        BTreeSet::from(["orders.read".to_owned()])
    );
    assert_eq!(calls[0].agent_id, "research-agent");
    assert_eq!(calls[0].orchestration_input, "order request");
    assert_eq!(calls[0].input, "task for research");
    assert_eq!(
        calls[1].permissions,
        BTreeSet::from(["orders.read".to_owned()])
    );
    assert_eq!(
        calls[1].dependencies.keys().cloned().collect::<Vec<_>>(),
        vec!["research"]
    );
    assert_eq!(
        calls[2].dependencies.keys().cloned().collect::<Vec<_>>(),
        vec!["draft"]
    );
}

#[tokio::test]
async fn parallel_and_named_patterns_use_the_same_concurrency_bound() {
    let delegate = Arc::new(EchoDelegate::default());
    let orchestrator = Orchestrator::new(limits(2, 2), delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let plan = OrchestrationPlan::supervisor_worker(
        node("supervisor", "supervisor-agent"),
        vec![node("worker-a", "a"), node("worker-b", "b")],
    );
    assert_eq!(
        plan.pattern(),
        axvora_ai::orchestration::OrchestrationPattern::SupervisorWorker
    );
    let result = orchestrator
        .execute(
            "run-2",
            principal(),
            "delegate",
            plan,
            CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|failure| panic!("supervisor plan succeeds: {}", failure.error));

    assert_eq!(result.outputs.len(), 3);
    assert_eq!(delegate.peak_active.load(Ordering::SeqCst), 2);
    {
        let calls = delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for call in calls
            .iter()
            .filter(|call| call.node_id.starts_with("worker"))
        {
            assert!(call.dependencies.contains_key("supervisor"));
            assert!(call.max_tokens > 0);
        }
    }

    let plans = [
        (
            "specialist",
            OrchestrationPlan::specialist(node("specialist", "domain-agent")),
            axvora_ai::orchestration::OrchestrationPattern::Specialist,
        ),
        (
            "handoff",
            OrchestrationPlan::handoff(node("first", "one"), node("second", "two")),
            axvora_ai::orchestration::OrchestrationPattern::Handoff,
        ),
        (
            "evaluator",
            OrchestrationPlan::evaluator(node("draft", "writer"), node("score", "evaluator")),
            axvora_ai::orchestration::OrchestrationPattern::Evaluator,
        ),
        (
            "graph",
            OrchestrationPlan::graph(vec![node("graph", "agent")]),
            axvora_ai::orchestration::OrchestrationPattern::Graph,
        ),
    ];
    for (run_id, plan, expected_pattern) in plans {
        assert_eq!(plan.pattern(), expected_pattern);
        let result = orchestrator
            .execute(
                run_id,
                principal(),
                "pattern input",
                plan,
                CancellationToken::new(),
            )
            .await
            .unwrap_or_else(|failure| panic!("named pattern succeeds: {}", failure.error));
        assert!(!result.outputs.is_empty());
    }
}

#[tokio::test]
async fn cycles_depth_excess_and_over_budget_delegates_fail_without_retries() {
    let delegate = Arc::new(EchoDelegate {
        reported_tokens: 99,
        ..EchoDelegate::default()
    });
    let orchestrator = Orchestrator::new(limits(2, 1), delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let cycle = OrchestrationPlan::graph(vec![
        node("a", "one").depends_on("b"),
        node("b", "two").depends_on("a"),
    ]);
    assert_eq!(
        expect_failure(
            orchestrator
                .execute(
                    "cycle",
                    principal(),
                    "input",
                    cycle,
                    CancellationToken::new()
                )
                .await
        )
        .error,
        OrchestrationError::Cycle
    );
    assert!(
        delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    );

    let deep =
        OrchestrationPlan::sequential(vec![node("a", "one"), node("b", "two"), node("c", "three")]);
    assert_eq!(
        expect_failure(
            orchestrator
                .execute(
                    "depth",
                    principal(),
                    "input",
                    deep,
                    CancellationToken::new()
                )
                .await
        )
        .error,
        OrchestrationError::DelegationDepthExceeded
    );
    assert!(
        delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    );

    let one = OrchestrationPlan::specialist(node("one", "one"));
    let failure = expect_failure(
        orchestrator
            .execute(
                "budget",
                principal(),
                "input",
                one,
                CancellationToken::new(),
            )
            .await,
    );
    assert_eq!(failure.error, OrchestrationError::BudgetExceeded);
    assert_eq!(failure.trace.len(), 1);
    assert_eq!(failure.trace[0].status, DelegationStatus::Failed);
    assert_eq!(
        delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len(),
        1
    );

    let failing_delegate = Arc::new(EchoDelegate {
        fails: true,
        ..EchoDelegate::default()
    });
    let orchestrator = Orchestrator::new(limits(1, 1), failing_delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let failure = expect_failure(
        orchestrator
            .execute(
                "failed-delegate",
                principal(),
                "input",
                OrchestrationPlan::specialist(node("one", "one")),
                CancellationToken::new(),
            )
            .await,
    );
    assert_eq!(failure.error, OrchestrationError::DelegateFailed);
    assert_eq!(failure.trace[0].status, DelegationStatus::Failed);
    assert_eq!(
        failing_delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len(),
        1
    );
}

#[tokio::test]
async fn payload_limit_cancellation_and_deadline_are_enforced() {
    let oversized_delegate = Arc::new(EchoDelegate {
        output: Some(Value::String("x".repeat(128))),
        ..EchoDelegate::default()
    });
    let mut small_limits = limits(1, 1);
    small_limits.max_payload_bytes = 16;
    let orchestrator = Orchestrator::new(small_limits, oversized_delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let failure = expect_failure(
        orchestrator
            .execute(
                "payload",
                principal(),
                "i",
                OrchestrationPlan::specialist(OrchestrationNode::new("x", "a", "i")),
                CancellationToken::new(),
            )
            .await,
    );
    assert_eq!(failure.error, OrchestrationError::PayloadLimitExceeded);
    assert_eq!(
        oversized_delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len(),
        1
    );

    let cancelled_delegate = Arc::new(EchoDelegate::default());
    let orchestrator = Orchestrator::new(limits(1, 1), cancelled_delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let failure = expect_failure(
        orchestrator
            .execute(
                "cancelled",
                principal(),
                "input",
                OrchestrationPlan::specialist(node("x", "a")),
                cancellation,
            )
            .await,
    );
    assert_eq!(failure.error, OrchestrationError::Cancelled);
    assert!(
        cancelled_delegate
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    );

    let deadline_delegate = Arc::new(EchoDelegate::default());
    let mut tiny_deadline = limits(1, 1);
    tiny_deadline.timeout = Duration::from_millis(1);
    let orchestrator = Orchestrator::new(tiny_deadline, deadline_delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let failure = expect_failure(
        orchestrator
            .execute(
                "deadline",
                principal(),
                "input",
                OrchestrationPlan::specialist(node("x", "a")),
                CancellationToken::new(),
            )
            .await,
    );
    assert_eq!(failure.error, OrchestrationError::DeadlineExceeded);
}

#[tokio::test]
async fn deterministic_parallel_pattern_caps_live_concurrency() {
    let delegate = Arc::new(EchoDelegate::default());
    let orchestrator = Orchestrator::new(limits(1, 1), delegate.clone())
        .unwrap_or_else(|error| panic!("valid orchestration limits: {error}"));
    let plan = OrchestrationPlan::parallel(vec![node("a", "a"), node("b", "b"), node("c", "c")]);
    orchestrator
        .execute(
            "parallel",
            principal(),
            "input",
            plan,
            CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|failure| panic!("parallel plan succeeds: {}", failure.error));
    assert_eq!(delegate.peak_active.load(Ordering::SeqCst), 1);
}
