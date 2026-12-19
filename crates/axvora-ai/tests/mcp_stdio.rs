//! Real stdio round trip. The same test executable acts as the MCP server child.

use std::{error::Error, time::Duration};

use axvora_ai::mcp::{
    ServiceExt,
    stdio::{TokioChildProcess, stdio_pipes},
};
use tokio::{process::Command, time::timeout};

#[path = "support/mcp_transport.rs"]
mod support;

const TIMEOUT: Duration = Duration::from_secs(15);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--stdio-server") {
        support::Counter::new()
            .serve(stdio_pipes())
            .await?
            .waiting()
            .await?;
        return Ok(());
    }

    // Expose the test to libtest-compatible runners such as nextest while
    // keeping their output off the child process's MCP stdout stream.
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            println!("stdio_round_trip: test");
        }
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--ignored")
        || args.iter().any(|arg| arg == "--exact")
            && !args.iter().any(|arg| arg == "stdio_round_trip")
    {
        return Ok(());
    }

    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--stdio-server").env_clear();
    let transport = TokioChildProcess::new(command)?;
    let client = timeout(TIMEOUT, ().serve(transport)).await??;
    let result = timeout(TIMEOUT, support::round_trip(&client)).await;
    // Close the transport even when the exchange fails or times out.
    let closed = timeout(TIMEOUT, client.cancel()).await;
    let result = result??;
    closed??;
    support::assert_round_trip(result);
    Ok(())
}
