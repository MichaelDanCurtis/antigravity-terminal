use anyhow::Result;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use antigravity_terminal::mcp_server::run_stdio;
use antigravity_terminal::pty_manager::PtyManager;
use antigravity_terminal::ws_server::start_ws_server;

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let pty = PtyManager::new();
    let ws = match start_ws_server(pty.clone()).await {
        Ok(handle) => {
            info!(port = handle.port, "antigravity-terminal MCP server started (WS + MCP)");
            Some(handle)
        }
        Err(err) => {
            warn!(error = %err, "WebSocket server unavailable; falling back to pure-MCP mode");
            None
        }
    };

    run_stdio(pty, ws).await?;
    Ok(())
}
