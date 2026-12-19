//! Shared SDK fixture for the real stdio and HTTP transport tests.

use std::sync::atomic::{AtomicUsize, Ordering};

use axvora_ai::mcp::{ServerHandler, sdk};
use sdk::{
    ErrorData,
    handler::server::router::tool::ToolRouter,
    model::{
        CallToolRequestParams, CallToolResult, ContentBlock, ListToolsResult, ServerCapabilities,
        ServerConfig,
    },
    tool, tool_handler, tool_router,
};
use sdk::{
    RoleClient,
    service::{RunningService, ServiceError},
};

pub struct Counter {
    counter: AtomicUsize,
    tool_router: ToolRouter<Self>,
}

impl Counter {
    pub fn new() -> Self {
        Self {
            counter: AtomicUsize::new(0),
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl Counter {
    #[tool(description = "Increment the test counter")]
    async fn increment(&self) -> Result<CallToolResult, ErrorData> {
        let value = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(CallToolResult::success(vec![ContentBlock::text(
            value.to_string(),
        )]))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Counter {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

pub struct RoundTrip {
    tools: ListToolsResult,
    calls: [CallToolResult; 2],
}

pub async fn round_trip(
    client: &RunningService<RoleClient, ()>,
) -> Result<RoundTrip, ServiceError> {
    let tools = client.list_tools(None).await?;
    let first = client
        .call_tool(CallToolRequestParams::new("increment"))
        .await?;
    let second = client
        .call_tool(CallToolRequestParams::new("increment"))
        .await?;
    Ok(RoundTrip {
        tools,
        calls: [first, second],
    })
}

pub fn assert_round_trip(result: RoundTrip) {
    assert_eq!(result.tools.tools.len(), 1);
    assert_eq!(result.tools.tools[0].name, "increment");
    for (index, call) in result.calls.into_iter().enumerate() {
        assert_ne!(call.is_error, Some(true));
        assert_eq!(
            call.content,
            vec![ContentBlock::text((index + 1).to_string())]
        );
    }
}
