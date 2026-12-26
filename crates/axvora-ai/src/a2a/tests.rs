use super::*;

fn card(url: &str, binding: &str) -> AgentCard {
    AgentCard {
        name: "orders-agent".to_owned(),
        description: "Test agent".to_owned(),
        version: "1".to_owned(),
        supported_interfaces: vec![sdk::AgentInterface::new(url, binding)],
        capabilities: sdk::AgentCapabilities::default(),
        default_input_modes: vec!["text/plain".to_owned()],
        default_output_modes: vec!["text/plain".to_owned()],
        skills: Vec::new(),
        provider: None,
        documentation_url: None,
        icon_url: None,
        security_schemes: None,
        security_requirements: None,
        signatures: None,
    }
}

#[test]
fn accepts_allowlisted_https_card_and_opt_in_loopback_http() {
    let policy = AgentEndpointPolicy::new_with_timeout(
        ["agents.example.test", "127.0.0.1"],
        true,
        std::time::Duration::from_secs(2),
    );
    assert!(
        policy
            .validate_card(&card(
                "https://agents.example.test/a2a",
                sdk::TRANSPORT_PROTOCOL_JSONRPC
            ))
            .is_ok()
    );
    assert!(
        policy
            .validate_card(&card(
                "http://127.0.0.1:8080/a2a",
                sdk::TRANSPORT_PROTOCOL_HTTP_JSON
            ))
            .is_ok()
    );
}

#[test]
fn rejects_untrusted_urls_versions_and_transport_bindings() {
    let policy = AgentEndpointPolicy::new_with_timeout(
        ["agents.example.test"],
        true,
        std::time::Duration::from_secs(2),
    );
    assert_eq!(
        policy.validate_card(&card(
            "https://evil.example.test/a2a",
            sdk::TRANSPORT_PROTOCOL_JSONRPC
        )),
        Err(EndpointPolicyError::HostNotAllowed)
    );
    assert_eq!(
        policy.validate_card(&card(
            "http://agents.example.test/a2a",
            sdk::TRANSPORT_PROTOCOL_JSONRPC
        )),
        Err(EndpointPolicyError::InsecureTransport)
    );
    assert_eq!(
        policy.validate_endpoint("https://user:secret@agents.example.test/a2a"),
        Err(EndpointPolicyError::InvalidEndpoint)
    );
    let mut wrong_version = card(
        "https://agents.example.test/a2a",
        sdk::TRANSPORT_PROTOCOL_JSONRPC,
    );
    wrong_version.supported_interfaces[0].protocol_version = "0.3".to_owned();
    assert_eq!(
        policy.validate_card(&wrong_version),
        Err(EndpointPolicyError::UnsupportedVersion)
    );
    assert_eq!(
        policy.validate_card(&card("https://agents.example.test/a2a", "CUSTOM")),
        Err(EndpointPolicyError::UnsupportedTransport)
    );
}

#[cfg(feature = "a2a-client")]
#[tokio::test]
async fn client_connection_rejects_card_before_network_access() {
    let card = card(
        "http://public.example.test/a2a",
        sdk::TRANSPORT_PROTOCOL_JSONRPC,
    );
    let policy = AgentEndpointPolicy::new_with_timeout(
        ["public.example.test"],
        false,
        std::time::Duration::from_secs(2),
    );

    assert!(matches!(
        connect(&card, &policy, Vec::new()).await,
        Err(ConnectError::Policy(EndpointPolicyError::InsecureTransport))
    ));
}

#[cfg(feature = "a2a-client")]
#[tokio::test]
async fn outbound_client_does_not_follow_redirects_to_other_hosts() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    let target = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind redirect target: {error}"));
    let target_address = target
        .local_addr()
        .unwrap_or_else(|error| panic!("get target address: {error}"));
    let source = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind redirect source: {error}"));
    let source_address = source
        .local_addr()
        .unwrap_or_else(|error| panic!("get source address: {error}"));
    let source_task = tokio::spawn(async move {
        let (mut socket, _) = source
            .accept()
            .await
            .unwrap_or_else(|error| panic!("accept source request: {error}"));
        let mut request = [0; 1024];
        let _ = socket
            .read(&mut request)
            .await
            .unwrap_or_else(|error| panic!("read source request: {error}"));
        socket
                .write_all(
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://{target_address}/blocked\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap_or_else(|error| panic!("write redirect response: {error}"));
    });

    let response = outbound_http_client_with_timeout(std::time::Duration::from_millis(100))
        .unwrap_or_else(|error| panic!("build no-redirect client: {error}"))
        .get(format!("http://{source_address}/a2a"))
        .send()
        .await
        .unwrap_or_else(|error| panic!("send request: {error}"));

    assert_eq!(response.status(), reqwest::StatusCode::FOUND);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), target.accept())
            .await
            .is_err(),
        "the client must not connect to a redirect target"
    );
    source_task
        .await
        .unwrap_or_else(|error| panic!("join source task: {error}"));
}

#[cfg(feature = "a2a-client")]
#[tokio::test]
async fn outbound_client_enforces_request_timeout() {
    use tokio::{net::TcpListener, time::Instant};

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind slow server: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("get slow server address: {error}"));
    let server = tokio::spawn(async move {
        let (_socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|error| panic!("accept slow request: {error}"));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    });
    let client = outbound_http_client_with_timeout(std::time::Duration::from_millis(25))
        .unwrap_or_else(|error| panic!("build timed client: {error}"));
    let start = Instant::now();
    let result = client.get(format!("http://{address}/a2a")).send().await;
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("request must time out before the server responds"),
    };

    assert!(error.is_timeout());
    assert!(start.elapsed() < std::time::Duration::from_millis(150));
    server
        .await
        .unwrap_or_else(|error| panic!("join slow server: {error}"));
}

#[cfg(feature = "a2a-client")]
#[tokio::test]
async fn cancelling_outbound_request_closes_the_pending_connection() {
    use tokio::{io::AsyncReadExt, net::TcpListener, sync::oneshot, time::timeout};

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|error| panic!("bind cancellation server: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("get cancellation server address: {error}"));
    let (accepted, request_seen) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|error| panic!("accept pending request: {error}"));
        let mut request = [0; 1024];
        let _ = socket
            .read(&mut request)
            .await
            .unwrap_or_else(|error| panic!("read pending request: {error}"));
        let _ = accepted.send(());
        let mut trailing = [0; 1];
        timeout(
            std::time::Duration::from_secs(1),
            socket.read(&mut trailing),
        )
        .await
        .unwrap_or_else(|error| panic!("cancelled client connection stays open: {error}"))
        .unwrap_or_else(|error| panic!("observe client cancellation: {error}"))
    });
    let client = outbound_http_client_with_timeout(std::time::Duration::from_secs(2))
        .unwrap_or_else(|error| panic!("build cancellation client: {error}"));
    let request =
        tokio::spawn(async move { client.get(format!("http://{address}/a2a")).send().await });
    request_seen
        .await
        .unwrap_or_else(|error| panic!("request reaches cancellation server: {error}"));
    request.abort();
    assert!(request.await.is_err_and(|error| error.is_cancelled()));
    assert_eq!(
        server
            .await
            .unwrap_or_else(|error| panic!("join cancellation server: {error}")),
        0,
        "dropping the request future closes the pending socket"
    );
}
