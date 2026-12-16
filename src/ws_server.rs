use std::sync::Arc;

use anyhow::Result;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, RwLock};
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::pty_manager::{PtyManager, ServerEvent};

/// Handle describing the running localhost WebSocket bridge.
#[derive(Clone, Debug)]
pub struct WsServerHandle {
    pub port: u16,
    pub token: String,
}

impl WsServerHandle {
    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    pub fn http_origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Attach {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    Input {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "dataB64")]
        data_b64: String,
    },
    Resize {
        #[serde(rename = "sessionId")]
        session_id: String,
        cols: u16,
        rows: u16,
    },
    Ping,
}

/// Starts the localhost WebSocket server on `127.0.0.1:0` protected by a per-launch token.
pub async fn start_ws_server(pty: PtyManager) -> Result<WsServerHandle> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let expected_token = Arc::new(token.clone());

    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let pty_clone = pty.clone();
                    let tok_clone = Arc::clone(&expected_token);
                    tokio::spawn(async move {
                        if let Err(err) = handle_connection(stream, pty_clone, tok_clone).await {
                            debug!(error = %err, "WebSocket connection ended");
                        }
                    });
                }
                Err(err) => {
                    warn!(error = %err, "WebSocket listener accept failed");
                    break;
                }
            }
        }
    });

    Ok(WsServerHandle { port, token })
}

async fn handle_connection(
    stream: TcpStream,
    pty: PtyManager,
    expected_token: Arc<String>,
) -> Result<()> {
    let ws_stream = accept_hdr_async(stream, |req: &Request, resp: Response| {
        let query = req.uri().query().unwrap_or("");
        let provided = extract_query_param(query, "token").unwrap_or("");
        if constant_time_eq(provided.as_bytes(), expected_token.as_bytes()) {
            Ok(resp)
        } else {
            let mut err_resp = ErrorResponse::new(Some("Unauthorized".to_string()));
            *err_resp.status_mut() = StatusCode::UNAUTHORIZED;
            Err(err_resp)
        }
    })
    .await?;

    let (mut ws_tx, mut ws_rx) = ws_stream.split();
    let attached_session: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
    let mut events_rx = pty.subscribe();

    let attached_for_writer = Arc::clone(&attached_session);
    let writer_task = tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(ServerEvent::Output {
                    session_id,
                    offset,
                    data_b64,
                }) => {
                    let current = attached_for_writer.read().await;
                    if current.as_deref() == Some(session_id.as_str()) {
                        let msg = json!({
                            "type": "output",
                            "sessionId": session_id,
                            "offset": offset,
                            "dataB64": data_b64,
                        });
                        if ws_tx.send(Message::Text(msg.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                }
                Ok(ServerEvent::StateChanged { session }) => {
                    let msg = json!({
                        "type": "session_state",
                        "session": session,
                    });
                    if ws_tx.send(Message::Text(msg.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Ok(ServerEvent::SessionsChanged {
                    sessions,
                    active_session_id,
                }) => {
                    let msg = json!({
                        "type": "sessions",
                        "sessions": sessions,
                        "activeSessionId": active_session_id,
                    });
                    if ws_tx.send(Message::Text(msg.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    debug!(skipped, "WebSocket broadcast receiver lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(frame) = ws_rx.next().await {
        let Ok(msg) = frame else {
            break;
        };
        match msg {
            Message::Text(txt) => {
                let Ok(parsed) = serde_json::from_str::<ClientMsg>(&txt) else {
                    continue;
                };
                match parsed {
                    ClientMsg::Attach { session_id } => {
                        *attached_session.write().await = Some(session_id);
                    }
                    ClientMsg::Input {
                        session_id,
                        data_b64,
                    } => {
                        if let Ok(bytes) = BASE64.decode(data_b64) {
                            let _ = pty.write_user_bytes(&session_id, &bytes).await;
                        }
                    }
                    ClientMsg::Resize {
                        session_id,
                        cols,
                        rows,
                    } => {
                        let _ = pty.resize_session(&session_id, cols, rows).await;
                    }
                    ClientMsg::Ping => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    writer_task.abort();
    Ok(())
}

fn extract_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
