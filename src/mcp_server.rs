use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::history::HistoryStore;
use crate::notes::NotesStore;
use crate::protocol::{
    load_ui_html, resource_ui_meta, tool_definitions, APP_URI, SERVER_NAME, SERVER_VERSION,
    SUPPORTED_PROTOCOLS,
};
use crate::pty_manager::{CreateSessionOpts, PtyManager};
use crate::ws_server::WsServerHandle;

/// Runs the newline-delimited JSON-RPC 2.0 MCP server over stdio until stdin reaches EOF.
pub async fn run_stdio(
    pty: PtyManager,
    ws: Option<WsServerHandle>,
    notes: NotesStore,
    history: HistoryStore,
) -> anyhow::Result<()> {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

    let writer_task = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = out_rx.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdout.write_all(b"\n").await.is_err() {
                break;
            }
            if stdout.flush().await.is_err() {
                break;
            }
        }
    });

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();

    while let Ok(Some(raw)) = lines.next_line().await {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                warn!(error = %err, "ignoring invalid JSON-RPC line");
                continue;
            }
        };

        let pty_clone = pty.clone();
        let ws_clone = ws.clone();
        let notes_clone = notes.clone();
        let history_clone = history.clone();
        let tx_clone = out_tx.clone();
        tokio::spawn(async move {
            if let Some(resp) =
                handle_request(req, &pty_clone, ws_clone.as_ref(), &notes_clone, &history_clone)
                    .await
            {
                if let Ok(serialized) = serde_json::to_string(&resp) {
                    let _ = tx_clone.send(serialized);
                }
            }
        });
    }

    drop(out_tx);
    let _ = writer_task.await;
    pty.shutdown_all().await;
    Ok(())
}

/// Processes a single JSON-RPC 2.0 request and returns an optional response value.
pub async fn handle_request(
    req: Value,
    pty: &PtyManager,
    ws: Option<&WsServerHandle>,
    notes: &NotesStore,
    history: &HistoryStore,
) -> Option<Value> {
    let req_id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if method.starts_with("notifications/") {
        return None;
    }

    let id = req_id?;

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(SUPPORTED_PROTOCOLS[0]);
            let negotiated = if SUPPORTED_PROTOCOLS.contains(&requested) {
                requested
            } else {
                SUPPORTED_PROTOCOLS[0]
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false }
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    }
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        })),
        "resources/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "resources": [
                    {
                        "uri": APP_URI,
                        "name": "Antigravity Terminal UI",
                        "description": "Interactive shared xterm.js terminal with private password handoff.",
                        "mimeType": "text/html;profile=mcp-app",
                        "_meta": resource_ui_meta(ws)
                    }
                ]
            }
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri == APP_URI {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "contents": [
                            {
                                "uri": APP_URI,
                                "mimeType": "text/html;profile=mcp-app",
                                "text": load_ui_html(),
                                "_meta": resource_ui_meta(ws)
                            }
                        ]
                    }
                }))
            } else {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32002,
                        "message": format!("Unknown resource: {uri}")
                    }
                }))
            }
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let result = call_tool(name, &args, pty, ws, notes, history).await;
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }))
        }
        other => {
            debug!(method = %other, "unsupported JSON-RPC method");
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {other}")
                }
            }))
        }
    }
}

async fn call_tool(
    name: &str,
    args: &serde_json::Map<String, Value>,
    pty: &PtyManager,
    ws: Option<&WsServerHandle>,
    notes: &NotesStore,
    history: &HistoryStore,
) -> Value {
    match dispatch_tool(name, args, pty, ws, notes, history).await {
        Ok(val) => val,
        Err(err) => tool_error(format!("{err:#}")),
    }
}

async fn dispatch_tool(
    name: &str,
    args: &serde_json::Map<String, Value>,
    pty: &PtyManager,
    ws: Option<&WsServerHandle>,
    notes: &NotesStore,
    history: &HistoryStore,
) -> anyhow::Result<Value> {
    match name {
        // --- Model-visible tools ---
        "open_terminal" => {
            let requested_id = opt_str(args, "sessionId");
            let active_id = if let Some(sid) = requested_id {
                pty.set_active_session(sid).await?.id
            } else if pty.list_sessions().await.is_empty() {
                pty.create_session(CreateSessionOpts {
                    title: opt_str(args, "title").map(str::to_string),
                    cwd: opt_str(args, "cwd").map(str::to_string),
                    ..Default::default()
                })
                .await?
                .id
            } else {
                pty.ensure_default_session().await?
            };
            let sessions = pty.list_sessions().await;
            // IMPORTANT: Never expose wsToken in open_terminal's result.
            Ok(tool_ok(
                format!(
                    "Antigravity Terminal is open on session `{active_id}` ({} active tab(s)).",
                    sessions.len()
                ),
                json!({
                    "activeSessionId": active_id,
                    "sessions": sessions
                }),
            ))
        }
        "terminal_create" => {
            let created = pty
                .create_session(CreateSessionOpts {
                    title: opt_str(args, "title").map(str::to_string),
                    cwd: opt_str(args, "cwd").map(str::to_string),
                    shell: opt_str(args, "shell").map(str::to_string),
                    cols: opt_u16(args, "cols"),
                    rows: opt_u16(args, "rows"),
                })
                .await?;
            let sessions = pty.list_sessions().await;
            Ok(tool_ok(
                format!("Created terminal session `{}` ({}).", created.id, created.title),
                json!({
                    "session": created,
                    "sessions": sessions
                }),
            ))
        }
        "terminal_list" => {
            let sessions = pty.list_sessions().await;
            let active = pty.active_session_id().await;
            Ok(tool_ok(
                format!(
                    "{} terminal session(s) open; active: {}.",
                    sessions.len(),
                    active.as_deref().unwrap_or("none")
                ),
                json!({
                    "activeSessionId": active,
                    "sessions": sessions
                }),
            ))
        }
        "terminal_exec" => {
            let command = req_str(args, "command")?;
            let sid = resolve_target_session(args, pty).await?;
            history.record(command);
            let timeout_ms = opt_u64(args, "timeoutMs").unwrap_or(15_000);
            let idle_ms = opt_u64(args, "idleMs").unwrap_or(700);
            let expect = opt_str(args, "expectPattern");
            let res = pty
                .exec_command(&sid, command, timeout_ms, idle_ms, expect)
                .await?;
            let summary = if res.awaiting_user {
                format!(
                    "Session `{}` paused — awaiting user input ({}). Ask the user to type in the Antigravity Terminal pane and click 'Done — Resume Agent'.\n\nVisible screen:\n{}",
                    res.session_id,
                    res.reason.as_deref().unwrap_or("interactive prompt"),
                    res.screen
                )
            } else {
                format!(
                    "Session `{}` ({}):\n{}",
                    res.session_id, res.status, res.screen
                )
            };
            Ok(tool_ok(summary, serde_json::to_value(&res)?))
        }
        "terminal_send" => {
            let input = req_str(args, "input")?;
            let sid = resolve_target_session(args, pty).await?;
            pty.write_agent_bytes(&sid, input.as_bytes()).await?;
            Ok(tool_ok(
                format!("Sent {} byte(s) to `{sid}`.", input.len()),
                json!({ "sessionId": sid, "bytesSent": input.len() }),
            ))
        }
        "terminal_read" => {
            let sid = resolve_target_session(args, pty).await?;
            let read_res = pty.read_screen(&sid).await?;
            Ok(tool_ok(
                format!("Screen for `{sid}`:\n{}", read_res.screen),
                serde_json::to_value(&read_res)?,
            ))
        }
        "terminal_request_user" => {
            let reason = req_str(args, "reason")?;
            let sid = resolve_target_session(args, pty).await?;
            let session = pty.request_user(&sid, reason).await?;
            Ok(tool_ok(
                format!(
                    "Session `{sid}` is now paused for user input: {reason}. Prompt the user to complete it in the Antigravity Terminal pane."
                ),
                json!({ "session": session }),
            ))
        }
        "terminal_close" => {
            let sid = req_str(args, "sessionId")?;
            let next_active = pty.close_session(sid).await?;
            let sessions = pty.list_sessions().await;
            Ok(tool_ok(
                format!("Closed session `{sid}`."),
                json!({
                    "closedSessionId": sid,
                    "activeSessionId": next_active,
                    "sessions": sessions
                }),
            ))
        }
        "terminal_suggest" => {
            let command = req_str(args, "command")?;
            let explanation = opt_str(args, "explanation");
            let sid = resolve_target_session(args, pty).await?;
            let session = pty.suggest_command(&sid, command, explanation).await?;
            Ok(tool_ok(
                format!(
                    "Staged suggested command in `{sid}`: `{command}`. The user can click Run, Insert, or Dismiss in the Terminal pane."
                ),
                json!({ "session": session }),
            ))
        }
        "terminal_notes" => {
            let sid = opt_str(args, "sessionId");
            let limit = opt_u64(args, "limit").unwrap_or(25) as usize;
            let (items, file_uri) = notes.list_notes(sid, limit);
            let summary = if items.is_empty() {
                format!("No terminal selection notes recorded yet (file: {file_uri}).")
            } else {
                let mut lines = vec![format!("{} note(s) (file: {file_uri}):", items.len())];
                for n in &items {
                    lines.push(format!("- [{}] `{}`: {}", n.timestamp, n.session_id, n.comment));
                }
                lines.join("\n")
            };
            Ok(tool_ok(
                summary,
                json!({
                    "notes": items,
                    "notesFileUri": file_uri
                }),
            ))
        }
        // --- App-only tools ---
        "app_bootstrap" => {
            let active_id = pty.ensure_default_session().await?;
            let sessions = pty.list_sessions().await;
            Ok(tool_ok(
                "ok",
                json!({
                    "wsUrl": ws.map(WsServerHandle::ws_url).unwrap_or_default(),
                    "wsToken": ws.map(|h| h.token.clone()).unwrap_or_default(),
                    "activeSessionId": active_id,
                    "sessions": sessions,
                    "notesFileUri": notes.notes_file_uri()
                }),
            ))
        }
        "app_pty_attach" => {
            let sid = req_str(args, "sessionId")?;
            pty.set_active_session(sid).await?;
            let chunk = pty.get_replay(sid, 0).await?;
            Ok(tool_ok("ok", serde_json::to_value(&chunk)?))
        }
        "app_pty_poll" => {
            let sid = req_str(args, "sessionId")?;
            let after_offset = opt_u64(args, "afterOffset").unwrap_or(0);
            let timeout_ms = opt_u64(args, "timeoutMs").unwrap_or(12_000);
            let chunk = pty.poll_output(sid, after_offset, timeout_ms).await?;
            Ok(tool_ok("ok", serde_json::to_value(&chunk)?))
        }
        "app_pty_write" => {
            let sid = req_str(args, "sessionId")?;
            let data_b64 = req_str(args, "dataB64")?;
            let bytes = BASE64.decode(data_b64)?;
            pty.write_user_bytes(sid, &bytes).await?;
            Ok(tool_ok("ok", json!({ "ok": true })))
        }
        "app_pty_resize" => {
            let sid = req_str(args, "sessionId")?;
            let cols = opt_u16(args, "cols").unwrap_or(100);
            let rows = opt_u16(args, "rows").unwrap_or(30);
            pty.resize_session(sid, cols, rows).await?;
            Ok(tool_ok("ok", json!({ "ok": true })))
        }
        "app_session_create" => {
            let created = pty
                .create_session(CreateSessionOpts {
                    title: opt_str(args, "title").map(str::to_string),
                    cwd: opt_str(args, "cwd").map(str::to_string),
                    cols: opt_u16(args, "cols"),
                    rows: opt_u16(args, "rows"),
                    ..Default::default()
                })
                .await?;
            let sessions = pty.list_sessions().await;
            Ok(tool_ok(
                "ok",
                json!({
                    "session": created,
                    "sessions": sessions
                }),
            ))
        }
        "app_session_close" => {
            let sid = req_str(args, "sessionId")?;
            let next_active = pty.close_session(sid).await?;
            let sessions = pty.list_sessions().await;
            Ok(tool_ok(
                "ok",
                json!({
                    "activeSessionId": next_active,
                    "sessions": sessions
                }),
            ))
        }
        "app_set_control" => {
            let sid = req_str(args, "sessionId")?;
            let mode = opt_str(args, "mode");
            let blindfold = args.get("privacyBlindfold").and_then(Value::as_bool);
            let session = pty.set_control(sid, mode, blindfold).await?;
            Ok(tool_ok("ok", json!({ "session": session })))
        }
        "app_add_note" => {
            let sid = req_str(args, "sessionId")?;
            let selection = opt_str(args, "selection").unwrap_or("");
            let comment = req_str(args, "comment")?;
            let (note, file_uri) = notes.add_note(sid, selection, comment)?;
            Ok(tool_ok(
                "ok",
                json!({
                    "note": note,
                    "notesFileUri": file_uri
                }),
            ))
        }
        "app_get_notes" => {
            let sid = opt_str(args, "sessionId");
            let limit = opt_u64(args, "limit").unwrap_or(50) as usize;
            let (items, file_uri) = notes.list_notes(sid, limit);
            Ok(tool_ok(
                "ok",
                json!({
                    "notes": items,
                    "notesFileUri": file_uri
                }),
            ))
        }
        "app_search_history" => {
            let query = opt_str(args, "query").unwrap_or("");
            let limit = opt_u64(args, "limit").unwrap_or(40) as usize;
            let commands = history.search(query, limit);
            Ok(tool_ok("ok", json!({ "commands": commands })))
        }
        "app_accept_suggestion" => {
            let sid = req_str(args, "sessionId")?;
            let execute = args
                .get("execute")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (session, cmd) = pty.accept_suggestion(sid, execute).await?;
            if execute {
                if let Some(c) = cmd {
                    history.record(&c);
                }
            }
            Ok(tool_ok("ok", json!({ "session": session })))
        }
        "app_dismiss_suggestion" => {
            let sid = req_str(args, "sessionId")?;
            let session = pty.dismiss_suggestion(sid).await?;
            Ok(tool_ok("ok", json!({ "session": session })))
        }
        unknown => anyhow::bail!("unknown tool: {unknown}"),
    }
}

async fn resolve_target_session(
    args: &serde_json::Map<String, Value>,
    pty: &PtyManager,
) -> anyhow::Result<String> {
    if let Some(sid) = opt_str(args, "sessionId") {
        return Ok(sid.to_string());
    }
    pty.ensure_default_session().await
}

fn opt_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn req_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> anyhow::Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `{key}`"))
}

fn opt_u16(args: &serde_json::Map<String, Value>, key: &str) -> Option<u16> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
}

fn opt_u64(args: &serde_json::Map<String, Value>, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

fn tool_ok(text: impl Into<String>, structured: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": text.into() }],
        "structuredContent": structured,
        "isError": false
    })
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": format!("Error: {message}") }],
        "isError": true
    })
}
