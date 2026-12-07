//! Entrypoint for `zeropulse-server`.

use zeropulse_server::{start_server, ServerConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = ServerConfig::from_env();
    let handle = start_server(config).await?;
    println!(
        "zeropulse-server listening: signaling={}, stun/relay={}",
        handle.signaling_addr, handle.relay_addr
    );

    tokio::signal::ctrl_c().await?;
    handle.shutdown();
    Ok(())
}
