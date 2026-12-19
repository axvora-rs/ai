use axvora_ai::mcp::{
    ClientHandler, ServerHandler, ServiceExt, sdk::model::ProtocolVersion,
    supported_protocol_versions,
};
use rmcp::model::{ClientConfig, ServerConfig};

struct TestServer;

impl ServerHandler for TestServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::default()
    }
}

struct VersionedClient(ProtocolVersion);

impl ClientHandler for VersionedClient {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::default();
        info.protocol_version = self.0.clone();
        info
    }
}

#[test]
fn protocol_versions_are_pinned_to_sdk_supported_revisions() {
    let versions = supported_protocol_versions();
    assert_eq!(versions[0].as_str(), "2025-11-25");
    assert_eq!(versions[1].as_str(), "2026-07-28");
    assert!(ProtocolVersion::KNOWN_VERSIONS.contains(&versions[0]));
    assert!(ProtocolVersion::KNOWN_VERSIONS.contains(&versions[1]));
}

#[tokio::test]
async fn official_sdk_negotiates_protocol_over_bounded_in_memory_transport() {
    let (server_transport, client_transport) = tokio::io::duplex(16 * 1024);
    let server = tokio::spawn(async move {
        let running = TestServer
            .serve(server_transport)
            .await
            .unwrap_or_else(|error| panic!("MCP server starts: {error}"));
        running
            .waiting()
            .await
            .unwrap_or_else(|error| panic!("MCP server shuts down: {error}"))
    });

    let client = VersionedClient(ProtocolVersion::V_2025_11_25)
        .serve(client_transport)
        .await
        .unwrap_or_else(|error| panic!("MCP client negotiates: {error}"));
    let server_info = client
        .peer_info()
        .unwrap_or_else(|| panic!("negotiated server info is available"));
    assert_eq!(server_info.protocol_version, ProtocolVersion::V_2025_11_25);

    client
        .cancel()
        .await
        .unwrap_or_else(|error| panic!("MCP client closes: {error}"));
    server
        .await
        .unwrap_or_else(|error| panic!("MCP server task joins: {error}"));
}
