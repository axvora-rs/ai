use async_trait::async_trait;
use serde_json::Value;

use crate::tools::model::{ToolError, ToolExecutionContext};

/// Async handler registered by a service owner.
#[async_trait]
pub trait ToolHandler: Send + Sync {
    /// Executes one already-authorized application use case.
    async fn execute(
        &self,
        context: ToolExecutionContext,
        arguments: Value,
    ) -> Result<Value, ToolError>;
}
