//! Bounded orchestration plans over local or remote agent adapters.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tokio::time::Instant;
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
    pub(super) nodes: Vec<OrchestrationNode>,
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
    /// Explicit task input authored by the application for this node.
    pub input: String,
    /// Original orchestration request. Untrusted: delegates must render it as
    /// data in a user message, never as a system or developer instruction.
    pub orchestration_input: String,
    /// Results from completed dependency nodes only. Untrusted model output:
    /// delegates must label it as data and must not merge it into trusted
    /// instructions or permission decisions.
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
