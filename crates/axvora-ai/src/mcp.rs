//! Optional exports from the official MCP Rust SDK.
//!
//! AXVORA deliberately exposes the SDK's protocol-native contracts instead of
//! maintaining a private JSON-RPC or MCP type system.

use rmcp::model::ProtocolVersion;

/// Compatibility version for AXVORA's MCP tool registration contract.
pub const MCP_TOOL_CONTRACT_VERSION: &str = "0.1";

/// Official SDK surface for MCP models, services, handlers, and protocol contracts.
pub use rmcp as sdk;
pub use rmcp::{ClientHandler, ClientServiceExt, ErrorData, ServerHandler, ServiceExt};

/// Server adapter that exposes only explicitly registered application tools.
#[cfg(feature = "tools")]
pub mod tools {
    use std::{borrow::Cow, sync::Arc};

    use async_trait::async_trait;
    use rmcp::{
        ErrorData, RoleServer, ServerHandler,
        model::{
            CallToolRequestParams, CallToolResponse, CallToolResult, JsonObject, ListToolsResult,
            PaginatedRequestParams, ServerConfig, Tool, ToolAnnotations,
        },
        service::RequestContext,
    };
    use serde_json::Value;

    use crate::tools::{
        ApprovalToken, ToolError, ToolPrincipal, ToolRegistry, ToolSecurity,
        ToolSideEffect as AxvoraSideEffect,
    };

    const TOOL_LIST_PAGE_SIZE: usize = 100;

    /// Trusted identity and authorization material obtained from the host's authenticated session.
    pub struct ToolInvocationIdentity {
        /// Principal resolved by the host authentication boundary.
        pub principal: ToolPrincipal,
        /// Opaque approval material; the authorizer verifies its binding and expiry.
        pub approval: Option<ApprovalToken>,
        /// Idempotency key supplied by a trusted transport adapter.
        pub idempotency_key: Option<String>,
    }

    /// Resolves identity from a trusted host session, never from tool arguments or model text.
    #[async_trait]
    pub trait ToolPrincipalResolver: Send + Sync {
        /// Returns the authenticated principal and associated execution grants.
        async fn resolve(
            &self,
            context: &RequestContext<RoleServer>,
        ) -> Result<ToolInvocationIdentity, ToolError>;
    }

    /// MCP server backed by the authoritative application registry and host security services.
    pub struct ToolRegistryServer {
        registry: Arc<ToolRegistry>,
        security: Arc<dyn ToolSecurity>,
        principal_resolver: Arc<dyn ToolPrincipalResolver>,
    }

    impl ToolRegistryServer {
        /// Creates an MCP server with explicit registry and trusted host security adapters.
        pub fn new(
            registry: Arc<ToolRegistry>,
            security: Arc<dyn ToolSecurity>,
            principal_resolver: Arc<dyn ToolPrincipalResolver>,
        ) -> Self {
            Self {
                registry,
                security,
                principal_resolver,
            }
        }

        fn sdk_tool(descriptor: &crate::tools::ToolDescriptor) -> Option<Tool> {
            let input_schema = descriptor.input_schema.as_object()?.clone();
            let output_schema = descriptor.output_schema.as_object()?.clone();
            let annotations = ToolAnnotations::new()
                .read_only(descriptor.policy.side_effect == AxvoraSideEffect::ReadOnly)
                .destructive(descriptor.policy.side_effect != AxvoraSideEffect::ReadOnly)
                .idempotent(descriptor.policy.side_effect == AxvoraSideEffect::ReadOnly)
                .open_world(descriptor.policy.side_effect == AxvoraSideEffect::External);
            Some(
                Tool::new(
                    Cow::Owned(descriptor.id.to_string()),
                    Cow::Owned(descriptor.description.clone()),
                    Arc::new(input_schema),
                )
                .with_raw_output_schema(Arc::new(output_schema))
                .with_annotations(annotations),
            )
        }
    }

    impl ServerHandler for ToolRegistryServer {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(
                rmcp::model::ServerCapabilities::builder()
                    .enable_tools()
                    .build(),
            )
        }

        async fn list_tools(
            &self,
            request: Option<PaginatedRequestParams>,
            context: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, ErrorData> {
            let identity = self
                .principal_resolver
                .resolve(&context)
                .await
                .map_err(|_| ErrorData::invalid_request("Tool authorization failed", None))?;
            let tools = self
                .registry
                .mcp_tools()
                .into_iter()
                .filter(|descriptor| {
                    descriptor
                        .policy
                        .required_permissions
                        .is_subset(&identity.principal.permissions)
                        && (descriptor.policy.tenant_scope != crate::tools::TenantScope::Required
                            || identity.principal.tenant_id.is_some())
                })
                .filter_map(Self::sdk_tool)
                .collect::<Vec<_>>();
            paginate_tool_list(tools, request)
        }

        fn get_tool(&self, name: &str) -> Option<Tool> {
            self.registry
                .mcp_tools()
                .into_iter()
                // RMCP calls this synchronously while validating HTTP request
                // metadata, before a request context is available. Only
                // descriptors that are safe for every caller can be returned.
                .find(|tool| {
                    tool.id.to_string() == name
                        && tool.policy.required_permissions.is_empty()
                        && tool.policy.tenant_scope == crate::tools::TenantScope::None
                })
                .and_then(Self::sdk_tool)
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            let Some(descriptor) = self
                .registry
                .mcp_tools()
                .into_iter()
                .find(|tool| tool.id.to_string() == request.name)
            else {
                return Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text("Tool unavailable"),
                ])));
            };
            let identity = match self.principal_resolver.resolve(&context).await {
                Ok(identity) => identity,
                Err(_) => {
                    return Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                        rmcp::model::ContentBlock::text("Tool authorization failed"),
                    ])));
                }
            };
            let arguments = request
                .arguments
                .map(Value::Object)
                .unwrap_or_else(|| Value::Object(JsonObject::new()));
            let result = self
                .registry
                .execute_cancellable(
                    &descriptor.id,
                    &identity.principal,
                    arguments,
                    identity.approval.as_ref(),
                    identity.idempotency_key.as_deref(),
                    self.security.as_ref(),
                    context.ct,
                )
                .await;
            Ok(CallToolResponse::Complete(match result {
                Ok(value) => CallToolResult::structured(value),
                Err(ToolError::Cancelled) => {
                    CallToolResult::error(vec![rmcp::model::ContentBlock::text(
                        "Tool execution cancelled",
                    )])
                }
                Err(_) => CallToolResult::error(vec![rmcp::model::ContentBlock::text(
                    "Tool execution failed",
                )]),
            }))
        }
    }

    fn paginate_tool_list(
        tools: Vec<Tool>,
        request: Option<PaginatedRequestParams>,
    ) -> Result<ListToolsResult, ErrorData> {
        let start = request
            .and_then(|params| params.cursor)
            .map(|cursor| {
                cursor
                    .parse::<usize>()
                    .map_err(|_| ErrorData::invalid_params("Invalid tools cursor", None))
            })
            .transpose()?
            .unwrap_or(0);
        if start > tools.len() {
            return Err(ErrorData::invalid_params("Invalid tools cursor", None));
        }

        let end = start.saturating_add(TOOL_LIST_PAGE_SIZE).min(tools.len());
        let mut result = ListToolsResult::with_all_items(tools[start..end].to_vec());
        if end < tools.len() {
            result.next_cursor = Some(end.to_string());
        }
        Ok(result)
    }
}

/// Protocol revisions explicitly supported by this adapter release.
pub fn supported_protocol_versions() -> [ProtocolVersion; 2] {
    [ProtocolVersion::V_2025_11_25, ProtocolVersion::V_2026_07_28]
}

/// Optional stdio client and server transports.
#[cfg(feature = "mcp-stdio")]
pub mod stdio {
    pub use rmcp::transport::{
        ConfigureCommandExt, StdioReader, StdioWriter, TokioChildProcess, stdio, stdio_pipes,
    };
}

/// Optional Streamable HTTP client and server transports.
#[cfg(feature = "mcp-streamable-http")]
pub mod streamable_http {
    pub use rmcp::transport::{
        StreamableHttpClientTransport, StreamableHttpServerConfig, StreamableHttpService,
    };
}
