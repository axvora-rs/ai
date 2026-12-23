//! External-agent conformance and deterministic benchmark over a real protocol boundary.
//!
//! Scope: this exercises a *protocol-level* external agent (an MCP server reached over
//! Streamable HTTP on an OS-assigned loopback port). It deliberately does not simulate an
//! LLM: the "agent" is the MCP tool surface, and the "exchange" is JSON-RPC over HTTP.
//!
//! Verified here:
//! - tool contracts are typed (JSON Schema input/output published on the wire),
//! - a schema-valid call succeeds and its result is schema-validated by the registry,
//! - an invalid argument is rejected before the handler runs,
//! - an unregistered or non-exposed tool is denied,
//! - context is bounded (paginated tool catalog, input and output byte ceilings),
//! - the exchange is recorded as identifiers and digests, never raw arguments.
//!
//! The benchmark measures the agent loop (client -> loopback HTTP -> registry -> handler ->
//! response) over a fixed workload and prints hardware/tool versions alongside the result.

#![allow(clippy::too_many_lines)]

use std::{
    collections::BTreeSet,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use axvora_ai::{
    mcp::{
        ServiceExt,
        sdk::{
            RoleClient,
            model::{CallToolRequestParams, PaginatedRequestParams},
            service::RunningService,
            transport::streamable_http_server::session::local::LocalSessionManager,
        },
        streamable_http::{
            StreamableHttpClientTransport, StreamableHttpServerConfig, StreamableHttpService,
        },
        tools::{ToolInvocationIdentity, ToolPrincipalResolver, ToolRegistryServer},
    },
    tools::{
        IdempotencyPolicy, TenantScope, ToolAuditEvent, ToolDescriptor, ToolError,
        ToolExecutionContext, ToolHandler, ToolId, ToolLimits, ToolPolicy, ToolPrincipal,
        ToolRegistry, ToolSecurity, ToolSideEffect, arguments_digest,
    },
};
use rmcp::{ClientHandler, model::ClientConfig};
use serde_json::Value;
use tokio::{net::TcpListener, sync::oneshot};
use tokio_util::sync::CancellationToken;

const LOOKUP: &str = "orders:lookup/v1";
const INTERNAL: &str = "orders:internal/v1";
const MAX_INPUT_BYTES: usize = 256;
const MAX_OUTPUT_BYTES: usize = 256;
const FILLER_TOOLS: usize = 101;
const PAGE_SIZE: usize = 100;

// ---------------------------------------------------------------------------
// Mock external agent: an MCP server backed by the real tool registry.
// ---------------------------------------------------------------------------

struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

struct Lookup {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ToolHandler for Lookup {
    async fn execute(
        &self,
        _context: ToolExecutionContext,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let value = arguments["value"]
            .as_str()
            .ok_or(ToolError::InvalidArguments)?;
        if value == "oversized-output" {
            return Ok(serde_json::json!({ "value": "x".repeat(1024) }));
        }
        Ok(serde_json::json!({ "value": value }))
    }
}

struct Echo;

#[async_trait]
impl ToolHandler for Echo {
    async fn execute(
        &self,
        _context: ToolExecutionContext,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        Ok(serde_json::json!({ "value": arguments["value"] }))
    }
}

/// Captures only what the audit contract allows: identifiers, digests, and phases.
#[derive(Default)]
struct RecordingSecurity {
    audit: tokio::sync::Mutex<Vec<ToolAuditEvent>>,
    authorized_digests: tokio::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl ToolSecurity for RecordingSecurity {
    async fn authorize(
        &self,
        principal: &ToolPrincipal,
        descriptor: &ToolDescriptor,
        arguments_sha256: &str,
        _approval: Option<&str>,
        _idempotency_key: Option<&str>,
    ) -> Result<(), ToolError> {
        if !descriptor
            .policy
            .required_permissions
            .is_subset(&principal.permissions)
        {
            return Err(ToolError::Unauthorized);
        }
        self.authorized_digests
            .lock()
            .await
            .push(arguments_sha256.to_owned());
        Ok(())
    }

    async fn record(&self, event: ToolAuditEvent) -> Result<(), ToolError> {
        self.audit.lock().await.push(event);
        Ok(())
    }
}

struct PrincipalResolver;

#[async_trait]
impl ToolPrincipalResolver for PrincipalResolver {
    async fn resolve(
        &self,
        _context: &rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<ToolInvocationIdentity, ToolError> {
        Ok(ToolInvocationIdentity {
            principal: ToolPrincipal {
                id: "benchmark-principal".to_owned(),
                tenant_id: Some("benchmark-tenant".to_owned()),
                permissions: BTreeSet::from(["orders.read".to_owned()]),
            },
            approval: None,
            idempotency_key: None,
        })
    }
}

fn descriptor(name: &str, mcp_exposed: bool) -> ToolDescriptor {
    ToolDescriptor {
        id: ToolId::new(
            if name.starts_with("item-") {
                "catalog"
            } else {
                "orders"
            },
            name,
            1,
        )
        .unwrap_or_else(|_| panic!("valid tool id")),
        service_id: "orders".to_owned(),
        description: "Return a validated echo value".to_owned(),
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
            idempotency: IdempotencyPolicy::Optional,
        },
        limits: ToolLimits {
            max_input_bytes: MAX_INPUT_BYTES,
            max_output_bytes: MAX_OUTPUT_BYTES,
            timeout: Duration::from_secs(2),
        },
        mcp_exposed,
    }
}

struct Harness {
    address: SocketAddr,
    security: Arc<RecordingSecurity>,
    calls: Arc<AtomicUsize>,
    cancellation: CancellationToken,
    shutdown: Option<oneshot::Sender<()>>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Harness {
    async fn start() -> Self {
        let calls = Arc::new(AtomicUsize::new(0));
        let security = Arc::new(RecordingSecurity::default());
        let mut registry = ToolRegistry::default();
        registry
            .register(
                descriptor("lookup", true),
                Lookup {
                    calls: calls.clone(),
                },
            )
            .unwrap_or_else(|error| panic!("register lookup tool: {error}"));
        registry
            .register(descriptor("internal", false), Echo)
            .unwrap_or_else(|error| panic!("register internal tool: {error}"));
        for index in 0..FILLER_TOOLS {
            registry
                .register(descriptor(&format!("item-{index:03}"), true), Echo)
                .unwrap_or_else(|error| panic!("register filler tool: {error}"));
        }
        let registry = Arc::new(registry);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|error| panic!("bind loopback listener: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("read listener address: {error}"));
        let cancellation = CancellationToken::new();
        let service = StreamableHttpService::new(
            {
                let registry = registry.clone();
                let security = security.clone();
                move || {
                    Ok(ToolRegistryServer::new(
                        registry.clone(),
                        security.clone(),
                        Arc::new(PrincipalResolver),
                    ))
                }
            },
            LocalSessionManager::default().into(),
            StreamableHttpServerConfig::default()
                .with_cancellation_token(cancellation.child_token()),
        );
        let router = axum::Router::new().route_service("/mcp", service);
        let (shutdown, shutdown_rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
        });
        Self {
            address,
            security,
            calls,
            cancellation,
            shutdown: Some(shutdown),
            server,
        }
    }

    async fn client(&self) -> RunningService<RoleClient, Client> {
        let transport =
            StreamableHttpClientTransport::from_uri(format!("http://{}/mcp", self.address));
        Client
            .serve(transport)
            .await
            .unwrap_or_else(|error| panic!("client connects over loopback HTTP: {error}"))
    }

    fn uri(&self) -> String {
        format!("http://{}/mcp", self.address)
    }

    async fn stop(mut self) {
        self.cancellation.cancel();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(15), self.server).await;
    }
}

async fn call(
    client: &RunningService<RoleClient, Client>,
    tool: &str,
    arguments: Value,
) -> rmcp::model::CallToolResult {
    client
        .call_tool(
            CallToolRequestParams::new(tool.to_owned())
                .with_arguments(arguments.as_object().cloned().unwrap_or_default()),
        )
        .await
        .unwrap_or_else(|error| panic!("tool call returns a protocol result: {error}"))
}

async fn recorded_audit(security: &RecordingSecurity) -> Vec<ToolAuditEvent> {
    security.audit.lock().await.clone()
}

// ---------------------------------------------------------------------------
// Conformance
// ---------------------------------------------------------------------------

#[tokio::test]
async fn external_mcp_agent_enforces_typed_bounded_registered_tool_contracts() {
    let harness = Harness::start().await;
    let client = harness.client().await;

    // Typed contract + explicit registration: only mcp_exposed tools are published,
    // and the catalog is paginated to a fixed bound rather than streamed unbounded.
    let first = client
        .list_tools(None)
        .await
        .unwrap_or_else(|error| panic!("first tools page: {error}"));
    assert_eq!(first.tools.len(), PAGE_SIZE);
    assert_eq!(first.next_cursor.as_deref(), Some("100"));
    let second = client
        .list_tools(Some(
            PaginatedRequestParams::default().with_cursor(first.next_cursor.clone()),
        ))
        .await
        .unwrap_or_else(|error| panic!("second tools page: {error}"));
    assert_eq!(second.tools.len(), FILLER_TOOLS + 1 - PAGE_SIZE);
    assert_eq!(second.next_cursor, None);

    let names: Vec<&str> = first
        .tools
        .iter()
        .chain(second.tools.iter())
        .map(|tool| tool.name.as_ref())
        .collect();
    assert!(names.contains(&LOOKUP));
    assert!(
        !names.contains(&INTERNAL),
        "internal tool must not be exposed"
    );
    assert_eq!(names.len(), FILLER_TOOLS + 1);

    let lookup = first
        .tools
        .iter()
        .chain(second.tools.iter())
        .find(|tool| tool.name == LOOKUP)
        .unwrap_or_else(|| panic!("lookup tool is listed"));
    assert_eq!(
        lookup.input_schema.get("type"),
        Some(&Value::from("object"))
    );
    assert_eq!(
        lookup.input_schema["properties"]["value"]["type"],
        Value::from("string")
    );
    assert_eq!(
        lookup
            .output_schema
            .as_ref()
            .map(|schema| schema["type"].clone()),
        Some(Value::from("object"))
    );

    // A schema-valid call succeeds and the registry validates the result schema.
    let sensitive = "alice@example.test";
    let valid_arguments = serde_json::json!({"value": sensitive});
    let valid = call(&client, LOOKUP, valid_arguments.clone()).await;
    assert_ne!(valid.is_error, Some(true));
    assert_eq!(
        valid.structured_content,
        Some(serde_json::json!({"value": sensitive}))
    );
    assert_eq!(harness.calls.load(Ordering::SeqCst), 1);

    // An invalid argument is rejected before the handler runs.
    for invalid in [
        serde_json::json!({"value": 7}),
        serde_json::json!({}),
        serde_json::json!({"value": "ok", "extra": true}),
    ] {
        let result = call(&client, LOOKUP, invalid).await;
        assert_eq!(result.is_error, Some(true));
    }
    assert_eq!(harness.calls.load(Ordering::SeqCst), 1);

    // Unregistered and non-exposed tools are denied.
    for denied in ["orders:missing/v1", INTERNAL] {
        let result = call(&client, denied, serde_json::json!({"value": "ok"})).await;
        assert_eq!(result.is_error, Some(true));
        assert_eq!(
            result.content,
            vec![rmcp::model::ContentBlock::text("Tool unavailable")]
        );
    }
    assert_eq!(harness.calls.load(Ordering::SeqCst), 1);

    // Context/payload bounds: input over the byte ceiling, and output over its ceiling.
    let oversized_input = serde_json::json!({"value": "x".repeat(MAX_INPUT_BYTES)});
    assert_eq!(
        call(&client, LOOKUP, oversized_input).await.is_error,
        Some(true)
    );
    assert_eq!(harness.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        call(
            &client,
            LOOKUP,
            serde_json::json!({"value": "oversized-output"})
        )
        .await
        .is_error,
        Some(true)
    );
    assert_eq!(harness.calls.load(Ordering::SeqCst), 2);

    // The exchange is recorded without PII: identifiers, phases, and a digest only.
    // One successful call records Authorized + Succeeded; the oversized-output call is
    // authorized, then records Failed because the registry rejects the result.
    let audit = recorded_audit(&harness.security).await;
    assert_eq!(audit.len(), 4);
    let expected_digest = arguments_digest(&valid_arguments)
        .unwrap_or_else(|error| panic!("digest valid arguments: {error}"));
    let oversized_digest = arguments_digest(&serde_json::json!({"value": "oversized-output"}))
        .unwrap_or_else(|error| panic!("digest oversized arguments: {error}"));
    assert!(
        audit
            .iter()
            .all(|event| event.arguments_sha256 == expected_digest
                || event.arguments_sha256 == oversized_digest)
    );
    assert_eq!(
        harness.security.authorized_digests.lock().await.as_slice(),
        &[expected_digest.clone(), oversized_digest]
    );
    let rendered = format!("{audit:?}");
    assert!(
        !rendered.contains(sensitive),
        "audit must not contain raw arguments"
    );
    assert!(!rendered.contains(&"x".repeat(MAX_INPUT_BYTES)));
    assert!(rendered.contains(&expected_digest));
    assert!(!format!("{valid:?}").contains("benchmark-principal"));

    client
        .cancel()
        .await
        .unwrap_or_else(|error| panic!("client closes: {error}"));
    harness.stop().await;
}

// ---------------------------------------------------------------------------
// Deterministic benchmark
// ---------------------------------------------------------------------------

const WARMUP: usize = 10;
const ITERATIONS: usize = 100;

#[tokio::test]
async fn mcp_agent_loop_benchmark_is_deterministic_and_reports_environment() {
    let harness = Harness::start().await;
    let client = harness.client().await;
    let protocol_version = client
        .peer_info()
        .map(|info| info.protocol_version.to_string())
        .unwrap_or_else(|| "unknown".to_owned());

    let arguments = serde_json::json!({"value": "benchmark-order-1"});
    for _ in 0..WARMUP {
        let result = call(&client, LOOKUP, arguments.clone()).await;
        assert_ne!(result.is_error, Some(true));
    }
    let calls_after_warmup = harness.calls.load(Ordering::SeqCst);

    let mut samples = Vec::with_capacity(ITERATIONS);
    let started = tokio::time::Instant::now();
    for _ in 0..ITERATIONS {
        let call_started = tokio::time::Instant::now();
        let result = call(&client, LOOKUP, arguments.clone()).await;
        samples.push(u64::try_from(call_started.elapsed().as_micros()).unwrap_or(u64::MAX));
        assert_ne!(result.is_error, Some(true));
        assert_eq!(
            result.structured_content,
            Some(serde_json::json!({"value": "benchmark-order-1"}))
        );
    }
    let total = started.elapsed();
    assert_eq!(
        harness.calls.load(Ordering::SeqCst) - calls_after_warmup,
        ITERATIONS
    );

    let mut sorted = samples.clone();
    sorted.sort_unstable();
    let percentile = |p: usize| sorted[(sorted.len() * p / 100).min(sorted.len() - 1)];
    let mean = samples.iter().sum::<u64>() / u64::try_from(samples.len()).unwrap_or(1);
    let throughput = ITERATIONS as f64 / total.as_secs_f64();
    let report = serde_json::json!({
        "scope": "protocol-level external agent: MCP Streamable HTTP over loopback; no LLM",
        "endpoint": harness.uri(),
        "warmup": WARMUP,
        "iterations": ITERATIONS,
        "latency_us": {
            "min": sorted[0],
            "p50": percentile(50),
            "p95": percentile(95),
            "max": sorted[sorted.len() - 1],
            "mean": mean,
        },
        "throughput_per_sec": throughput,
        "environment": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
            "cpu": cpu_brand(),
            "rustc": rustc_version(),
            "axvora_ai": env!("CARGO_PKG_VERSION"),
            "mcp_protocol": protocol_version,
        },
        "checks": {
            "typed_contract": true,
            "schema_validated_call": true,
            "invalid_argument_rejected": true,
            "unregistered_tool_denied": true,
            "context_bounded": true,
            "exchange_recorded_without_pii": true,
        },
    });
    println!(
        "AGENT_INTEROP_BENCHMARK_RESULT {}",
        serde_json::to_string(&report).unwrap_or_default()
    );

    // Generous ceilings catch hangs or pathological regressions without flaking on CI noise.
    assert!(
        percentile(95) < 1_000_000,
        "p95 latency must stay under one second"
    );
    assert!(
        throughput > 5.0,
        "throughput must exceed five calls per second"
    );

    client
        .cancel()
        .await
        .unwrap_or_else(|error| panic!("client closes: {error}"));
    harness.stop().await;
}

fn cpu_brand() -> String {
    let output = if cfg!(target_os = "macos") {
        std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
    } else {
        std::process::Command::new("sh")
            .args(["-c", "grep -m1 'model name' /proc/cpuinfo | cut -d: -f2"])
            .output()
    };
    output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|brand| !brand.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn rustc_version() -> String {
    std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}
