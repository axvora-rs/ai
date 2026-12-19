use super::model::OrchestrationLimits;
use super::model::{
    AgentDelegate, DelegationRequest, DelegationStatus, DelegationTraceEvent, OrchestrationError,
    OrchestrationFailure, OrchestrationNode, OrchestrationPlan, OrchestrationResult,
};
use crate::tools::ToolPrincipal;
use futures_util::{StreamExt, TryStreamExt, stream};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;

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
