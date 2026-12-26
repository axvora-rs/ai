use std::{collections::BTreeSet, sync::Arc, time::Duration};

use async_trait::async_trait;
use axvora_ai::{
    mcp::{
        ServerHandler, ServiceExt,
        sdk::model::{CallToolRequestParams, PaginatedRequestParams},
        tools::{ToolInvocationIdentity, ToolPrincipalResolver, ToolRegistryServer},
    },
    tools::{
        IdempotencyPolicy, TenantScope, ToolAuditEvent, ToolDescriptor, ToolError,
        ToolExecutionContext, ToolHandler, ToolId, ToolLimits, ToolPolicy, ToolPrincipal,
        ToolRegistry, ToolSecurity, ToolSideEffect,
    },
};
use rmcp::{ClientHandler, model::ClientConfig};
use serde_json::Value;

struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

#[test]
fn mcp_descriptor_lookup_does_not_disclose_authorized_tool_schemas() {
    let protected = descriptor("protected", true);
    let mut public = descriptor("public", true);
    let internal = descriptor("internal", false);
    public.policy.required_permissions.clear();
    public.policy.tenant_scope = TenantScope::None;
    let mut registry = ToolRegistry::default();
    registry
        .register(protected.clone(), Echo)
        .unwrap_or_else(|error| panic!("register protected tool: {error}"));
    registry
        .register(public.clone(), Echo)
        .unwrap_or_else(|error| panic!("register public tool: {error}"));
    registry
        .register(internal, Echo)
        .unwrap_or_else(|error| panic!("register internal tool: {error}"));
    let server = ToolRegistryServer::new(
        Arc::new(registry),
        Arc::new(Security),
        Arc::new(PrincipalResolver {
            permissions: BTreeSet::new(),
        }),
    );

    assert!(server.get_tool("orders:protected/v1").is_none());
    assert!(server.get_tool("orders:public/v1").is_some());
    assert!(server.get_tool("orders:internal/v1").is_none());
}

struct Echo;

#[async_trait]
impl ToolHandler for Echo {
    async fn execute(
        &self,
        _context: ToolExecutionContext,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        Ok(serde_json::json!({"value": arguments["value"]}))
    }
}

struct Security;

#[async_trait]
impl ToolSecurity for Security {
    async fn authorize(
        &self,
        principal: &ToolPrincipal,
        descriptor: &ToolDescriptor,
        _arguments_sha256: &str,
        _approval: Option<&str>,
        _idempotency_key: Option<&str>,
    ) -> Result<(), ToolError> {
        if descriptor
            .policy
            .required_permissions
            .is_subset(&principal.permissions)
        {
            Ok(())
        } else {
            Err(ToolError::Unauthorized)
        }
    }

    async fn record(&self, _event: ToolAuditEvent) -> Result<(), ToolError> {
        Ok(())
    }
}

struct PrincipalResolver {
    permissions: BTreeSet<String>,
}

#[async_trait]
impl ToolPrincipalResolver for PrincipalResolver {
    async fn resolve(
        &self,
        _context: &rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<ToolInvocationIdentity, ToolError> {
        Ok(ToolInvocationIdentity {
            principal: ToolPrincipal {
                id: "authenticated-user".to_owned(),
                tenant_id: Some("tenant-1".to_owned()),
                permissions: self.permissions.clone(),
            },
            approval: None,
            idempotency_key: None,
        })
    }
}

fn descriptor(name: &str, mcp_exposed: bool) -> ToolDescriptor {
    ToolDescriptor {
        id: ToolId::new("orders", name, 1).unwrap_or_else(|_| panic!("valid test tool id")),
        service_id: "orders".to_owned(),
        description: "Read one order value".to_owned(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"],
            "additionalProperties": false
        }),
        output_schema: serde_json::json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"],
            "additionalProperties": false
        }),
        policy: ToolPolicy {
            required_permissions: ["orders.read".to_owned()].into_iter().collect(),
            tenant_scope: TenantScope::Required,
            side_effect: ToolSideEffect::ReadOnly,
            approval_required: false,
            audit_required: true,
            idempotency: IdempotencyPolicy::Unsupported,
        },
        limits: ToolLimits {
            max_input_bytes: 256,
            max_output_bytes: 256,
            timeout: Duration::from_secs(2),
        },
        mcp_exposed,
    }
}

#[tokio::test]
async fn mcp_lists_only_explicit_tools_and_authorizes_calls_outside_tool_arguments() {
    let mut registry = ToolRegistry::default();
    registry
        .register(descriptor("visible", true), Echo)
        .unwrap_or_else(|error| panic!("register visible tool: {error}"));
    registry
        .register(descriptor("internal", false), Echo)
        .unwrap_or_else(|error| panic!("register internal tool: {error}"));
    let registry = Arc::new(registry);

    for (permissions, expected_error) in [
        (BTreeSet::from(["orders.read".to_owned()]), false),
        (BTreeSet::new(), true),
    ] {
        let expected_tools = if permissions.is_empty() { 0 } else { 1 };
        let (server_io, client_io) = tokio::io::duplex(16 * 1024);
        let server = ToolRegistryServer::new(
            registry.clone(),
            Arc::new(Security),
            Arc::new(PrincipalResolver { permissions }),
        );
        let server_task = tokio::spawn(async move {
            server
                .serve(server_io)
                .await
                .unwrap_or_else(|error| panic!("MCP server starts: {error}"))
                .waiting()
                .await
                .unwrap_or_else(|error| panic!("MCP server stops: {error}"))
        });
        let client = Client
            .serve(client_io)
            .await
            .unwrap_or_else(|error| panic!("MCP client connects: {error}"));
        let listed = client
            .list_tools(None)
            .await
            .unwrap_or_else(|error| panic!("tools list succeeds: {error}"));
        assert_eq!(listed.tools.len(), expected_tools);
        assert_eq!(
            listed.tools.first().map(|tool| tool.name.as_ref()),
            (!expected_error).then_some("orders:visible/v1")
        );
        let result = client
            .call_tool(
                CallToolRequestParams::new("orders:visible/v1").with_arguments(
                    serde_json::json!({"value": "order-1"})
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                ),
            )
            .await
            .unwrap_or_else(|error| panic!("tool call returns a result: {error}"));
        assert_eq!(result.is_error, Some(expected_error));
        if !expected_error {
            assert_eq!(
                result.structured_content,
                Some(serde_json::json!({"value": "order-1"}))
            );
        }
        client
            .cancel()
            .await
            .unwrap_or_else(|error| panic!("MCP client closes: {error}"));
        server_task
            .await
            .unwrap_or_else(|error| panic!("MCP server task joins: {error}"));
    }
}

#[tokio::test]
async fn mcp_tool_registry_pages_large_tool_lists_and_rejects_invalid_cursors() {
    let mut registry = ToolRegistry::default();
    for index in 0..101 {
        registry
            .register(descriptor(&format!("tool-{index:03}"), true), Echo)
            .unwrap_or_else(|error| panic!("register MCP tool: {error}"));
    }
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = ToolRegistryServer::new(
        Arc::new(registry),
        Arc::new(Security),
        Arc::new(PrincipalResolver {
            permissions: BTreeSet::from(["orders.read".to_owned()]),
        }),
    );
    let server_task = tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap_or_else(|error| panic!("MCP server starts: {error}"))
            .waiting()
            .await
            .unwrap_or_else(|error| panic!("MCP server stops: {error}"))
    });
    let client = Client
        .serve(client_io)
        .await
        .unwrap_or_else(|error| panic!("MCP client connects: {error}"));

    let first_page = client
        .list_tools(None)
        .await
        .unwrap_or_else(|error| panic!("first tools page succeeds: {error}"));
    assert_eq!(first_page.tools.len(), 100);
    assert_eq!(first_page.next_cursor.as_deref(), Some("100"));

    let second_page = client
        .list_tools(Some(
            PaginatedRequestParams::default().with_cursor(first_page.next_cursor),
        ))
        .await
        .unwrap_or_else(|error| panic!("second tools page succeeds: {error}"));
    assert_eq!(second_page.tools.len(), 1);
    assert_eq!(second_page.next_cursor, None);

    let invalid_cursor = client
        .list_tools(Some(
            PaginatedRequestParams::default().with_cursor(Some("invalid".to_owned())),
        ))
        .await;
    assert!(invalid_cursor.is_err());

    client
        .cancel()
        .await
        .unwrap_or_else(|error| panic!("MCP client closes: {error}"));
    server_task
        .await
        .unwrap_or_else(|error| panic!("MCP server task joins: {error}"));
}
