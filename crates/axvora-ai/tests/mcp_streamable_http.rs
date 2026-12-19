//! Real streamable HTTP round trip on an OS-assigned loopback port.

use std::{error::Error, time::Duration};

use axvora_ai::mcp::{
    ServiceExt,
    sdk::transport::streamable_http_server::session::local::LocalSessionManager,
    streamable_http::{
        StreamableHttpClientTransport, StreamableHttpServerConfig, StreamableHttpService,
    },
};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_util::sync::CancellationToken;

#[path = "support/mcp_transport.rs"]
mod support;

const TIMEOUT: Duration = Duration::from_secs(15);

#[tokio::test]
async fn discovers_and_calls_tools_over_loopback_http() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let cancellation = CancellationToken::new();
    let service = StreamableHttpService::new(
        || Ok(support::Counter::new()),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default().with_cancellation_token(cancellation.child_token()),
    );
    let router = axum::Router::new().route_service("/mcp", service);
    let (shutdown, shutdown_rx) = oneshot::channel();
    let mut server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
    });

    // Keep cleanup outside the exchange so every error and timeout closes the server.
    let exchange = timeout(TIMEOUT, async {
        let transport = StreamableHttpClientTransport::from_uri(format!("http://{address}/mcp"));
        let client = ().serve(transport).await?;
        let result = timeout(TIMEOUT, support::round_trip(&client)).await;
        let closed = timeout(TIMEOUT, client.cancel()).await;
        let result = result??;
        closed??;
        Ok::<_, Box<dyn Error>>(result)
    })
    .await;
    cancellation.cancel();
    let _ = shutdown.send(());
    let stopped = match timeout(TIMEOUT, &mut server).await {
        Ok(result) => result?,
        Err(error) => {
            server.abort();
            let _ = server.await;
            return Err(error.into());
        }
    };
    stopped?;
    support::assert_round_trip(exchange??);
    Ok(())
}
