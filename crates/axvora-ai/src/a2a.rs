//! Optional Agent2Agent Protocol v1 adapters from the official Rust SDK.
//!
//! A2A represents independent agents and durable tasks. It remains separate
//! from MCP, which exposes bounded application tools.

#[cfg(feature = "a2a-client")]
use std::sync::Arc;
use std::{collections::BTreeSet, net::IpAddr};

#[cfg(feature = "a2a-client")]
use a2a::A2AError;
use a2a::AgentCard;
use thiserror::Error;
use url::Url;

/// Official A2A v1 protocol types and constants.
pub use ::a2a as sdk;

/// Official A2A server framework, available only with `a2a-server`.
#[cfg(feature = "a2a-server")]
pub use ::a2a_server as server_sdk;

/// Host policy for remote A2A agent-card interface destinations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentEndpointPolicy {
    allowed_hosts: BTreeSet<String>,
    allow_loopback_http: bool,
}

impl AgentEndpointPolicy {
    /// Creates an allowlist policy; entries are normalized DNS names or IP literals.
    pub fn new(
        allowed_hosts: impl IntoIterator<Item = impl Into<String>>,
        allow_loopback_http: bool,
    ) -> Self {
        Self {
            allowed_hosts: allowed_hosts
                .into_iter()
                .map(Into::into)
                .map(|host: String| host.trim_end_matches('.').to_ascii_lowercase())
                .collect(),
            allow_loopback_http,
        }
    }

    /// Validates every interface before a client factory can make a network request.
    pub fn validate_card(&self, card: &AgentCard) -> Result<(), EndpointPolicyError> {
        if card.supported_interfaces.is_empty() {
            return Err(EndpointPolicyError::MissingInterface);
        }
        for interface in &card.supported_interfaces {
            if interface.protocol_version != sdk::VERSION {
                return Err(EndpointPolicyError::UnsupportedVersion);
            }
            if interface.protocol_binding != sdk::TRANSPORT_PROTOCOL_JSONRPC
                && interface.protocol_binding != sdk::TRANSPORT_PROTOCOL_HTTP_JSON
            {
                return Err(EndpointPolicyError::UnsupportedTransport);
            }
            self.validate_endpoint(&interface.url)?;
        }
        Ok(())
    }

    /// Validates an endpoint without resolving DNS or making a request.
    pub fn validate_endpoint(&self, endpoint: &str) -> Result<(), EndpointPolicyError> {
        let url = Url::parse(endpoint).map_err(|_| EndpointPolicyError::InvalidEndpoint)?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(EndpointPolicyError::InvalidEndpoint);
        }
        let host = url
            .host_str()
            .ok_or(EndpointPolicyError::InvalidEndpoint)?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if !self.allowed_hosts.contains(&host) {
            return Err(EndpointPolicyError::HostNotAllowed);
        }
        match url.scheme() {
            "https" => Ok(()),
            "http" if self.allow_loopback_http && is_loopback_host(&host) => Ok(()),
            _ => Err(EndpointPolicyError::InsecureTransport),
        }
    }
}

fn is_loopback_host(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Endpoint policy failures use stable, non-sensitive messages.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum EndpointPolicyError {
    /// The card has no usable protocol interface.
    #[error("A2A agent card has no supported interfaces")]
    MissingInterface,
    /// The interface declares an A2A version this SDK does not implement.
    #[error("A2A protocol version is unsupported")]
    UnsupportedVersion,
    /// The interface uses a transport binding this adapter does not enable.
    #[error("A2A transport binding is unsupported")]
    UnsupportedTransport,
    /// The interface endpoint is malformed or contains forbidden URL components.
    #[error("A2A endpoint is invalid")]
    InvalidEndpoint,
    /// The interface host is not present in the application's allowlist.
    #[error("A2A endpoint host is not allowed")]
    HostNotAllowed,
    /// The endpoint does not use HTTPS or explicitly allowed loopback HTTP.
    #[error("A2A endpoint transport is insecure")]
    InsecureTransport,
}

/// Errors while connecting through the official A2A client SDK.
#[cfg(feature = "a2a-client")]
#[derive(Debug, Error)]
pub enum ConnectError {
    /// Host policy rejected the remote agent card.
    #[error(transparent)]
    Policy(#[from] EndpointPolicyError),
    /// The official SDK could not select or connect a supported transport.
    #[error("A2A client could not connect")]
    Sdk(#[source] A2AError),
}

#[cfg(feature = "a2a-client")]
fn outbound_http_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

/// Validates a discovered card and constructs a client using official JSON-RPC/HTTP+JSON bindings.
#[cfg(feature = "a2a-client")]
pub async fn connect(
    card: &AgentCard,
    policy: &AgentEndpointPolicy,
    interceptors: Vec<Arc<dyn a2a_client::middleware::CallInterceptor>>,
) -> Result<a2a_client::A2AClient<Box<dyn a2a_client::Transport>>, ConnectError> {
    policy.validate_card(card)?;
    let http_client = outbound_http_client().map_err(|_| {
        ConnectError::Sdk(A2AError::internal("A2A HTTP client initialization failed"))
    })?;
    let mut factory = a2a_client::A2AClientFactory::builder()
        .no_defaults()
        .register(Arc::new(a2a_client::jsonrpc::JsonRpcTransportFactory::new(
            Some(http_client.clone()),
        )))
        .register(Arc::new(a2a_client::rest::RestTransportFactory::new(Some(
            http_client,
        ))));
    for interceptor in interceptors {
        factory = factory.with_interceptor(interceptor);
    }
    factory
        .build()
        .create_from_card(card)
        .await
        .map_err(ConnectError::Sdk)
}

#[cfg(test)]
mod tests {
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
        let policy = AgentEndpointPolicy::new(["agents.example.test", "127.0.0.1"], true);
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
        let policy = AgentEndpointPolicy::new(["agents.example.test"], true);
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
        let policy = AgentEndpointPolicy::new(["public.example.test"], false);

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

        let response = outbound_http_client()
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
}
