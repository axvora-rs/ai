use std::{sync::Arc, time::Duration};

use jsonschema::Validator;

use crate::{
    PolicyModelGateway,
    tools::{ToolRegistry, ToolSecurity},
};

use super::helpers::valid_id;
use super::types::{
    AgentCheckpointStore, AgentConfig, AgentContextProvider, AgentError, AgentSecurityConfig,
};

/// Runs a bounded agent with explicit authorization and checkpoint handling.
pub struct Agent {
    pub(super) config: AgentConfig,
    pub(super) agent_security: AgentSecurityConfig,
    pub(super) output_validator: Validator,
    pub(super) gateway: Arc<PolicyModelGateway>,
    pub(super) tools: Arc<ToolRegistry>,
    pub(super) security: Arc<dyn ToolSecurity>,
    pub(super) checkpoints: Arc<dyn AgentCheckpointStore>,
    pub(super) context_provider: Option<Arc<dyn AgentContextProvider>>,
}

impl Agent {
    /// Validates configuration and composes application-provided runtime boundaries.
    /// Uses default agent security (no tools, no DLP).
    pub fn new(
        config: AgentConfig,
        gateway: Arc<PolicyModelGateway>,
        tools: Arc<ToolRegistry>,
        security: Arc<dyn ToolSecurity>,
        checkpoints: Arc<dyn AgentCheckpointStore>,
    ) -> Result<Self, AgentError> {
        Self::new_with_security(
            config,
            AgentSecurityConfig::default(),
            gateway,
            tools,
            security,
            checkpoints,
        )
    }

    /// Validates configuration with an explicit tool allowlist and DLP policy.
    pub fn new_with_security(
        config: AgentConfig,
        agent_security: AgentSecurityConfig,
        gateway: Arc<PolicyModelGateway>,
        tools: Arc<ToolRegistry>,
        security: Arc<dyn ToolSecurity>,
        checkpoints: Arc<dyn AgentCheckpointStore>,
    ) -> Result<Self, AgentError> {
        if !valid_id(&config.name)
            || config.instructions.is_empty()
            || config.instructions.len() > 16_384
            || config.budgets.max_steps == 0
            || config.budgets.max_tool_calls == 0
            || config.budgets.max_tokens == 0
            || config.budgets.max_context_bytes == 0
            || config.budgets.timeout.is_zero()
            || config.budgets.timeout > Duration::from_secs(86_400)
        {
            return Err(AgentError::InvalidConfiguration);
        }
        let output_validator = jsonschema::validator_for(&config.output_schema)
            .map_err(|_| AgentError::InvalidConfiguration)?;
        Ok(Self {
            config,
            agent_security,
            output_validator,
            gateway,
            tools,
            security,
            checkpoints,
            context_provider: None,
        })
    }

    /// Adds application-owned retrieval or deterministic context assembly.
    pub fn with_context_provider(mut self, provider: Arc<dyn AgentContextProvider>) -> Self {
        self.context_provider = Some(provider);
        self
    }
}

mod run;
mod run_support;
