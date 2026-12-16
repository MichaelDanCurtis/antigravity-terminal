use std::path::PathBuf;

use anyhow::Result;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use antigravity_terminal::history::HistoryStore;
use antigravity_terminal::mcp_server::run_stdio;
use antigravity_terminal::notes::NotesStore;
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

    let data_dir = resolve_data_dir();
    let notes = NotesStore::new(data_dir);
    let history = HistoryStore::load_default();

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

    run_stdio(pty, ws, notes, history).await?;
    Ok(())
}

fn resolve_data_dir() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(val) = arg.strip_prefix("--data-dir=") {
            if !val.trim().is_empty() {
                return PathBuf::from(val.trim());
            }
        } else if arg == "--data-dir" {
            if let Some(val) = args.next() {
                if !val.trim().is_empty() {
                    return PathBuf::from(val.trim());
                }
            }
        }
    }
    if let Ok(env_dir) = std::env::var("AGY_TERM_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            return PathBuf::from(env_dir.trim());
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".gemini")
            .join("antigravity-terminal-data");
    }
    PathBuf::from(".antigravity-terminal-data")
}
