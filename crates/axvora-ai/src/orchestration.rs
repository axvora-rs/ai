//! Bounded orchestration plans over local or remote agent adapters.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde_json::Value;
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::tools::ToolPrincipal;

/// Hard execution limits for one orchestration graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrchestrationLimits {
    /// Maximum number of nodes in one plan.
    pub max_steps: usize,
    /// Maximum simultaneously running delegations.
    pub max_parallelism: usize,
    /// Maximum dependency depth from a root delegation.
    pub max_delegation_depth: usize,
    /// Maximum total reported tokens across all delegates.
    pub max_tokens: u64,
    /// Maximum total reported cost in micro-units.
    pub max_cost_micros: u64,
    /// Maximum serialized input, dependency context, and output bytes per delegation.
    pub max_payload_bytes: usize,
    /// Total wall-clock deadline, including all delegates.
    pub timeout: Duration,
}

/// A node in a deterministic delegation graph.
#[derive(Clone, Eq, PartialEq)]
pub struct OrchestrationNode {
    /// Stable identifier unique within the plan.
    pub id: String,
    /// Local or remote agent identifier selected by the application.
    pub agent_id: String,
    /// Application-authored task input for this delegate.
    pub input: String,
    /// Permissions this node asks the delegate to use; intersected with the caller.
    pub requested_permissions: BTreeSet<String>,
    /// Node results that must exist before this node starts.
    pub depends_on: Vec<String>,
}

impl fmt::Debug for OrchestrationNode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OrchestrationNode")
            .field("id", &self.id)
            .field("agent_id", &self.agent_id)
            .field("input", &"[REDACTED]")
            .field("requested_permissions", &self.requested_permissions)
            .field("depends_on", &self.depends_on)
            .finish()
    }
}

impl OrchestrationNode {
    /// Creates a node with no permissions or dependencies.
    pub fn new(
        id: impl Into<String>,
        agent_id: impl Into<String>,
        input: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            agent_id: agent_id.into(),
            input: input.into(),
            requested_permissions: BTreeSet::new(),
            depends_on: Vec::new(),
        }
    }

    /// Requests the named permissions; effective authority is narrowed at runtime.
    pub fn with_permissions(
        mut self,
        permissions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.requested_permissions = permissions.into_iter().map(Into::into).collect();
        self
    }

    /// Adds a dependency on an earlier graph node.
    pub fn depends_on(mut self, node_id: impl Into<String>) -> Self {
        self.depends_on.push(node_id.into());
        self
    }
}

/// Named construction pattern; all patterns execute through the same bounded graph scheduler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrchestrationPattern {
    /// Each step receives the previous step's result.
    Sequential,
    /// Independent nodes run concurrently within the configured limit.
    Parallel,
    /// A supervisor produces context for its worker delegates.
    SupervisorWorker,
    /// One specialist handles a narrowly scoped request.
    Specialist,
    /// One agent hands its result to another agent.
    Handoff,
    /// An evaluator reviews a producer's result.
    Evaluator,
    /// An application-defined deterministic dependency graph.
    Graph,
}

/// A bounded orchestration plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrchestrationPlan {
    pattern: OrchestrationPattern,
    nodes: Vec<OrchestrationNode>,
}

impl OrchestrationPlan {
    /// Builds a dependency chain.
    pub fn sequential(mut nodes: Vec<OrchestrationNode>) -> Self {
        for index in 1..nodes.len() {
            let previous_id = nodes[index - 1].id.clone();
            nodes[index].depends_on.push(previous_id);
        }
        Self {
            pattern: OrchestrationPattern::Sequential,
            nodes,
        }
    }

    /// Builds a set of independent delegates.
    pub fn parallel(nodes: Vec<OrchestrationNode>) -> Self {
        Self {
            pattern: OrchestrationPattern::Parallel,
            nodes,
        }
    }

    /// Runs a supervisor first, then gives its result to each worker.
    pub fn supervisor_worker(
        supervisor: OrchestrationNode,
        mut workers: Vec<OrchestrationNode>,
    ) -> Self {
        for worker in &mut workers {
            worker.depends_on.push(supervisor.id.clone());
        }
        let mut nodes = vec![supervisor];
        nodes.extend(workers);
        Self {
            pattern: OrchestrationPattern::SupervisorWorker,
            nodes,
        }
    }

    /// Builds a single-specialist delegation.
    pub fn specialist(node: OrchestrationNode) -> Self {
        Self {
            pattern: OrchestrationPattern::Specialist,
            nodes: vec![node],
        }
    }

    /// Hands one result from a source agent to a target agent.
    pub fn handoff(source: OrchestrationNode, mut target: OrchestrationNode) -> Self {
        target.depends_on.push(source.id.clone());
        Self {
            pattern: OrchestrationPattern::Handoff,
            nodes: vec![source, target],
        }
    }

    /// Runs an evaluator only after the producer completes.
    pub fn evaluator(producer: OrchestrationNode, mut evaluator: OrchestrationNode) -> Self {
        evaluator.depends_on.push(producer.id.clone());
        Self {
            pattern: OrchestrationPattern::Evaluator,
            nodes: vec![producer, evaluator],
        }
    }

    /// Builds an explicit graph with caller-supplied dependencies.
    pub fn graph(nodes: Vec<OrchestrationNode>) -> Self {
        Self {
            pattern: OrchestrationPattern::Graph,
            nodes,
        }
    }

    /// Returns the selected composition pattern.
    pub fn pattern(&self) -> OrchestrationPattern {
        self.pattern
    }
}

/// Request passed to a local or remote agent adapter.
pub struct DelegationRequest {
    /// Stable run identifier shared by all nodes.
    pub run_id: String,
    /// Node identifier within the plan.
    pub node_id: String,
    /// Selected local or remote agent.
    pub agent_id: String,
    /// Original principal identity and tenant, with permissions narrowed.
    pub principal: ToolPrincipal,
    /// Explicit task input.
    pub input: String,
    /// Original orchestration request shared with each selected agent.
    pub orchestration_input: String,
    /// Results from completed dependency nodes only.
    pub dependency_outputs: BTreeMap<String, Value>,
    /// Root-relative graph depth.
    pub delegation_depth: usize,
    /// Token budget reserved for this invocation.
    pub max_tokens: u64,
    /// Cost budget reserved for this invocation in micro-units.
    pub max_cost_micros: u64,
    /// Absolute deadline for this invocation.
    pub deadline: Instant,
    /// Cancellation propagated from the original caller or orchestration failure.
    pub cancellation: CancellationToken,
}

/// Bounded usage reported by one delegated agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegationResponse {
    /// Result available to dependent nodes and the caller.
    pub output: Value,
    /// Tokens charged by the local/remote agent adapter.
    pub tokens_used: u64,
    /// Cost charged by the local/remote agent adapter in micro-units.
    pub cost_micros: u64,
}

/// Safe delegate failure classes; adapters must not include request content or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DelegateError {
    /// The selected agent is unavailable.
    Unavailable,
    /// The delegate rejected or failed the request.
    Failed,
}

/// Port implemented by local agent services or an A2A transport adapter.
#[async_trait]
pub trait AgentDelegate: Send + Sync {
    /// Invokes one agent exactly once with the narrowed caller authority and reserved budget.
    async fn invoke(&self, request: DelegationRequest)
    -> Result<DelegationResponse, DelegateError>;
}

/// Status only; trace data deliberately excludes input, output, tenant, and permission values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DelegationStatus {
    /// Delegate returned within its reserved budget.
    Completed,
    /// Delegate returned an error or exceeded its reserved budget.
    Failed,
}

/// Redacted orchestration trace entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegationTraceEvent {
    /// Node identifier.
    pub node_id: String,
    /// Selected agent identifier.
    pub agent_id: String,
    /// Terminal invocation status.
    pub status: DelegationStatus,
    /// Reported token usage.
    pub tokens_used: u64,
    /// Reported cost.
    pub cost_micros: u64,
    /// Wall-clock execution duration.
    pub elapsed: Duration,
}

/// Completed orchestration result and redacted trace.
#[derive(Clone, Debug, PartialEq)]
pub struct OrchestrationResult {
    /// Output from every node, keyed by stable node id.
    pub outputs: BTreeMap<String, Value>,
    /// Redacted trace of completed delegate calls.
    pub trace: Vec<DelegationTraceEvent>,
    /// Aggregate reported token usage.
    pub tokens_used: u64,
    /// Aggregate reported cost.
    pub cost_micros: u64,
}

/// Stable orchestration failure, with trace events recorded before the failure.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum OrchestrationError {
    /// Limits, ids, or graph dependencies are invalid.
    #[error("orchestration plan or limits are invalid")]
    InvalidPlan,
    /// The dependency graph contains a cycle.
    #[error("orchestration graph contains a cycle")]
    Cycle,
    /// Delegation depth exceeds the configured maximum.
    #[error("delegation depth limit exceeded")]
    DelegationDepthExceeded,
    /// A caller cancellation stopped the orchestration.
    #[error("orchestration was cancelled")]
    Cancelled,
    /// The total orchestration deadline expired.
    #[error("orchestration deadline exceeded")]
    DeadlineExceeded,
    /// A delegate failed; details are intentionally redacted.
    #[error("agent delegate failed")]
    DelegateFailed,
    /// A delegate exceeded its reserved token or cost budget.
    #[error("orchestration usage budget exceeded")]
    BudgetExceeded,
    /// A delegate input or result exceeded the configured payload bound.
    #[error("orchestration payload limit exceeded")]
    PayloadLimitExceeded,
}

/// Failed run with its safe, redacted trace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrchestrationFailure {
    /// Stable failure code.
    pub error: OrchestrationError,
    /// Completed and failed delegate events without request/result content.
    pub trace: Vec<DelegationTraceEvent>,
}

/// Scheduler enforcing one deadline, narrowed authority, and aggregate budgets.
pub struct Orchestrator {
    limits: OrchestrationLimits,
    delegate: Arc<dyn AgentDelegate>,
}

impl Orchestrator {
    /// Creates a runtime with explicit positive execution limits.
    pub fn new(
        limits: OrchestrationLimits,
        delegate: Arc<dyn AgentDelegate>,
    ) -> Result<Self, OrchestrationError> {
        if limits.max_steps == 0
            || limits.max_parallelism == 0
            || limits.max_delegation_depth == 0
            || limits.max_tokens == 0
            || limits.max_payload_bytes == 0
            || limits.timeout.is_zero()
        {
            return Err(OrchestrationError::InvalidPlan);
        }
        Ok(Self { limits, delegate })
    }

    /// Executes the plan once; failures never trigger automatic retries.
    pub async fn execute(
        &self,
        run_id: impl Into<String>,
        principal: ToolPrincipal,
        input: impl Into<String>,
        plan: OrchestrationPlan,
        cancellation: CancellationToken,
    ) -> Result<OrchestrationResult, OrchestrationFailure> {
        let run_id = run_id.into();
        let input = input.into();
        let mut trace = Vec::new();
        if !valid_id(&run_id) || input.len() > self.limits.max_payload_bytes {
            return Err(failure(OrchestrationError::InvalidPlan, trace));
        }
        let layers = match self.execution_layers(&plan) {
            Ok(layers) => layers,
            Err(error) => return Err(failure(error, trace)),
        };
        let deadline = Instant::now() + self.limits.timeout;
        let run_cancellation = cancellation.child_token();
        let mut outputs = BTreeMap::new();
        let mut tokens_used = 0u64;
        let mut cost_micros = 0u64;

        for (depth, layer) in layers.into_iter().enumerate() {
            let remaining_tokens = self.limits.max_tokens.saturating_sub(tokens_used);
            let remaining_cost = self.limits.max_cost_micros.saturating_sub(cost_micros);
            let token_share = remaining_tokens / layer.len() as u64;
            let cost_share = remaining_cost / layer.len() as u64;
            if token_share == 0 {
                run_cancellation.cancel();
                return Err(failure(OrchestrationError::BudgetExceeded, trace));
            }

            let mut dependencies = Vec::with_capacity(layer.len());
            for node in &layer {
                let dependency_outputs = node
                    .depends_on
                    .iter()
                    .filter_map(|id| outputs.get(id).cloned().map(|value| (id.clone(), value)))
                    .collect::<BTreeMap<_, _>>();
                let dependency_bytes = serde_json::to_vec(&dependency_outputs)
                    .map_or(usize::MAX, |serialized| serialized.len());
                let request_bytes = input
                    .len()
                    .saturating_add(node.input.len())
                    .saturating_add(dependency_bytes);
                if request_bytes > self.limits.max_payload_bytes {
                    run_cancellation.cancel();
                    trace.push(DelegationTraceEvent {
                        node_id: node.id.clone(),
                        agent_id: node.agent_id.clone(),
                        status: DelegationStatus::Failed,
                        tokens_used: 0,
                        cost_micros: 0,
                        elapsed: Duration::ZERO,
                    });
                    return Err(failure(OrchestrationError::PayloadLimitExceeded, trace));
                }
                dependencies.push((node.clone(), dependency_outputs, token_share, cost_share));
            }
            let delegate = self.delegate.clone();
            let group_cancellation = run_cancellation.child_token();
            let invocation_cancel = group_cancellation.clone();
            let calls = stream::iter(dependencies.into_iter().map(
                |(node, dependency_outputs, max_tokens, max_cost_micros)| {
                    let delegate = delegate.clone();
                    let invocation_cancellation = invocation_cancel.child_token();
                    let principal = ToolPrincipal {
                        id: principal.id.clone(),
                        tenant_id: principal.tenant_id.clone(),
                        permissions: principal
                            .permissions
                            .intersection(&node.requested_permissions)
                            .cloned()
                            .collect(),
                    };
                    let request = DelegationRequest {
                        run_id: run_id.clone(),
                        node_id: node.id.clone(),
                        agent_id: node.agent_id.clone(),
                        principal,
                        input: node.input.clone(),
                        dependency_outputs,
                        delegation_depth: depth,
                        max_tokens,
                        max_cost_micros,
                        deadline,
                        orchestration_input: input.clone(),
                        cancellation: invocation_cancellation,
                    };
                    async move {
                        let started = Instant::now();
                        match tokio::time::timeout_at(deadline, delegate.invoke(request)).await {
                            Err(_) => Err((
                                node,
                                OrchestrationError::DeadlineExceeded,
                                started.elapsed(),
                            )),
                            Ok(Err(_)) => {
                                Err((node, OrchestrationError::DelegateFailed, started.elapsed()))
                            }
                            Ok(Ok(response)) => Ok((node, response, started.elapsed())),
                        }
                    }
                },
            ))
            .buffer_unordered(self.limits.max_parallelism)
            .try_collect::<Vec<_>>();

            let results = tokio::select! {
                biased;
                _ = cancellation.cancelled() => {
                    group_cancellation.cancel();
                    run_cancellation.cancel();
                    return Err(failure(OrchestrationError::Cancelled, trace));
                }
                _ = sleep_until(deadline) => {
                    group_cancellation.cancel();
                    run_cancellation.cancel();
                    return Err(failure(OrchestrationError::DeadlineExceeded, trace));
                }
                result = calls => result,
            };
            let results = match results {
                Ok(results) => results,
                Err((node, error, elapsed)) => {
                    group_cancellation.cancel();
                    trace.push(DelegationTraceEvent {
                        node_id: node.id,
                        agent_id: node.agent_id,
                        status: DelegationStatus::Failed,
                        tokens_used: 0,
                        cost_micros: 0,
                        elapsed,
                    });
                    return Err(failure(error, trace));
                }
            };

            for (node, response, elapsed) in results {
                let output_bytes = serde_json::to_vec(&response.output)
                    .map_or(usize::MAX, |serialized| serialized.len());
                if output_bytes > self.limits.max_payload_bytes {
                    group_cancellation.cancel();
                    trace.push(DelegationTraceEvent {
                        node_id: node.id,
                        agent_id: node.agent_id,
                        status: DelegationStatus::Failed,
                        tokens_used: response.tokens_used,
                        cost_micros: response.cost_micros,
                        elapsed,
                    });
                    return Err(failure(OrchestrationError::PayloadLimitExceeded, trace));
                }
                if response.tokens_used > token_share || response.cost_micros > cost_share {
                    group_cancellation.cancel();
                    trace.push(DelegationTraceEvent {
                        node_id: node.id,
                        agent_id: node.agent_id,
                        status: DelegationStatus::Failed,
                        tokens_used: response.tokens_used,
                        cost_micros: response.cost_micros,
                        elapsed,
                    });
                    return Err(failure(OrchestrationError::BudgetExceeded, trace));
                }
                tokens_used = tokens_used.saturating_add(response.tokens_used);
                cost_micros = cost_micros.saturating_add(response.cost_micros);
                trace.push(DelegationTraceEvent {
                    node_id: node.id.clone(),
                    agent_id: node.agent_id,
                    status: DelegationStatus::Completed,
                    tokens_used: response.tokens_used,
                    cost_micros: response.cost_micros,
                    elapsed,
                });
                outputs.insert(node.id, response.output);
            }
        }
        run_cancellation.cancel();
        Ok(OrchestrationResult {
            outputs,
            trace,
            tokens_used,
            cost_micros,
        })
    }

    fn execution_layers(
        &self,
        plan: &OrchestrationPlan,
    ) -> Result<Vec<Vec<OrchestrationNode>>, OrchestrationError> {
        if plan.nodes.is_empty() || plan.nodes.len() > self.limits.max_steps {
            return Err(OrchestrationError::InvalidPlan);
        }
        let mut by_id = BTreeMap::new();
        for node in &plan.nodes {
            if !valid_id(&node.id)
                || !valid_id(&node.agent_id)
                || by_id.insert(node.id.clone(), node).is_some()
            {
                return Err(OrchestrationError::InvalidPlan);
            }
        }
        for node in &plan.nodes {
            if node
                .depends_on
                .iter()
                .any(|id| !by_id.contains_key(id) || id == &node.id)
            {
                return Err(OrchestrationError::InvalidPlan);
            }
        }
        let mut completed = BTreeSet::new();
        let mut depths = BTreeMap::new();
        let mut layers = Vec::new();
        while completed.len() < plan.nodes.len() {
            let layer: Vec<_> = plan
                .nodes
                .iter()
                .filter(|node| {
                    !completed.contains(&node.id)
                        && node.depends_on.iter().all(|id| completed.contains(id))
                })
                .cloned()
                .collect();
            if layer.is_empty() {
                return Err(OrchestrationError::Cycle);
            }
            for node in &layer {
                let depth = node
                    .depends_on
                    .iter()
                    .filter_map(|id| depths.get(id))
                    .max()
                    .map_or(0, |depth| depth + 1);
                if depth > self.limits.max_delegation_depth {
                    return Err(OrchestrationError::DelegationDepthExceeded);
                }
                depths.insert(node.id.clone(), depth);
                completed.insert(node.id.clone());
            }
            layers.push(layer);
        }
        Ok(layers)
    }
}

fn failure(error: OrchestrationError, trace: Vec<DelegationTraceEvent>) -> OrchestrationFailure {
    OrchestrationFailure { error, trace }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._/-".contains(&byte)
        })
}
