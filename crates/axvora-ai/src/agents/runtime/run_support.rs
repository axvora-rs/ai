use super::super::{
    helpers::{needs_approval, requires_guardrails},
    types::AgentRequest,
};
use crate::ChatRole;
use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{
    ChatMessage,
    tools::{ToolError, ToolPrincipal},
};

use super::super::helpers::{action_idempotency_key, ensure_live, run_control};
use super::super::types::{AgentCheckpoint, AgentCheckpointState, AgentError, PendingToolAction};
use super::Agent;

impl Agent {
    pub(super) async fn execute_action(
        &self,
        request: &AgentRequest,
        checkpoint: &mut AgentCheckpoint,
        action: PendingToolAction,
        deadline: Instant,
    ) -> Result<Value, AgentError> {
        ensure_live(&request.cancellation, deadline)?;
        if !self.agent_security.allowed_tools.contains(&action.tool_id) {
            return Err(AgentError::ToolFailed);
        }
        let descriptor = self
            .tools
            .find_descriptor(&action.tool_id)
            .ok_or(AgentError::ToolFailed)?;
        if crate::tools::descriptor_digest(descriptor).map_err(|_| AgentError::ToolFailed)?
            != action.descriptor_sha256
        {
            return Err(AgentError::IdentityMismatch);
        }
        if requires_guardrails(descriptor) {
            return Err(AgentError::ToolFailed);
        }
        if needs_approval(descriptor) {
            let approval = request.approval.as_ref().ok_or(AgentError::ToolFailed)?;
            let arguments_sha256 = crate::tools::arguments_digest(&action.arguments)
                .map_err(|_| AgentError::ToolFailed)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| AgentError::ToolFailed)?
                .as_secs();
            approval
                .verify(&action.tool_id, &arguments_sha256, &request.principal, now)
                .map_err(|_| AgentError::ToolFailed)?;
        }
        if checkpoint.tool_calls >= self.config.budgets.max_tool_calls
            || checkpoint.tokens_used > u64::from(self.config.budgets.max_tokens)
        {
            return Err(AgentError::BudgetExceeded);
        }
        checkpoint.tool_calls = checkpoint.tool_calls.saturating_add(1);
        checkpoint.state = AgentCheckpointState::Executing {
            action: action.clone(),
        };
        self.save(
            &request.principal,
            checkpoint,
            deadline,
            &request.cancellation,
        )
        .await?;
        let id = self
            .tools
            .find_id(&action.tool_id)
            .ok_or(AgentError::ToolFailed)?;
        let cancellation = request.cancellation.child_token();
        let key = action_idempotency_key(&request.run_id, &request.principal, &action)?;
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(AgentError::Cancelled),
            result = tokio::time::timeout_at(
                deadline,
                self.tools.execute_cancellable(
                &id,
                &request.principal,
                action.arguments.clone(),
                request.approval.as_ref().map(|approval| approval.token()),
                Some(&key),
                self.security.as_ref(),
                cancellation.clone(),
                ),
            ) => result.map_err(|_| AgentError::DeadlineExceeded),
        };
        let value = match result {
            Err(error) => {
                cancellation.cancel();
                return Err(error);
            }
            Ok(Err(ToolError::ApprovalRequired)) => {
                checkpoint.tool_calls = checkpoint.tool_calls.saturating_sub(1);
                checkpoint.state = AgentCheckpointState::AwaitingApproval { action };
                self.save(
                    &request.principal,
                    checkpoint,
                    deadline,
                    &request.cancellation,
                )
                .await?;
                return Err(AgentError::ToolFailed);
            }
            Ok(Err(ToolError::Unauthorized)) => {
                checkpoint.tool_calls = checkpoint.tool_calls.saturating_sub(1);
                checkpoint.state = AgentCheckpointState::ModelResponseReady {
                    step: checkpoint.steps_used,
                };
                self.save(
                    &request.principal,
                    checkpoint,
                    deadline,
                    &request.cancellation,
                )
                .await?;
                return Err(AgentError::ToolFailed);
            }
            Ok(Err(_)) => return Err(AgentError::ToolFailed),
            Ok(Ok(value)) => value,
        };
        let content = format!("Untrusted tool result for {}: {}", action.tool_id, value);
        let context_bytes = checkpoint
            .messages
            .iter()
            .fold(content.len(), |total, message| {
                total.saturating_add(message.content.len())
            });
        if context_bytes > self.config.budgets.max_context_bytes {
            return Err(AgentError::BudgetExceeded);
        }
        checkpoint.messages.push(ChatMessage {
            role: ChatRole::User,
            content,
        });
        checkpoint.state = AgentCheckpointState::Ready;
        self.save(
            &request.principal,
            checkpoint,
            deadline,
            &request.cancellation,
        )
        .await?;
        Ok(value)
    }

    pub(super) async fn save(
        &self,
        principal: &ToolPrincipal,
        checkpoint: &mut AgentCheckpoint,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), AgentError> {
        let previous = checkpoint.revision;
        checkpoint.revision = previous
            .checked_add(1)
            .ok_or(AgentError::CheckpointConflict)?;
        let save = run_control(
            cancellation,
            deadline,
            self.checkpoints.compare_and_set(
                principal,
                &checkpoint.run_id,
                Some(previous),
                checkpoint.clone(),
            ),
        )
        .await;
        if let Err(error) = save {
            checkpoint.revision = previous;
            return Err(error);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum AgentDecision {
    Final { output: Value },
    Tool { tool_id: String, arguments: Value },
}
