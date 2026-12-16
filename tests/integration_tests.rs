use std::path::PathBuf;
use std::time::Duration;

use antigravity_terminal::history::HistoryStore;
use antigravity_terminal::mcp_server::handle_request;
use antigravity_terminal::notes::NotesStore;
use antigravity_terminal::protocol::APP_URI;
use antigravity_terminal::pty_manager::{ControlMode, CreateSessionOpts, PtyManager};
use antigravity_terminal::ws_server::start_ws_server;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

fn temp_test_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("agy-term-{tag}-{}", Uuid::new_v4().simple()))
}

fn sh_opts() -> CreateSessionOpts {
    CreateSessionOpts {
        title: Some("Test Shell".to_string()),
        shell: Some("/bin/sh".to_string()),
        cols: Some(100),
        rows: Some(30),
        ..Default::default()
    }
}

#[tokio::test]
async fn test_pty_spawn_and_exec() {
    let pty = PtyManager::new();
    let created = pty.create_session(sh_opts()).await.expect("create session");
    let res = pty
        .exec_command(&created.id, "echo hello_agy_term", 8000, 350, Some("hello_agy_term"))
        .await
        .expect("exec command");

    assert!(
        res.screen.contains("hello_agy_term"),
        "expected vt100 screen to contain output, got:\n{}",
        res.screen
    );

    let replay = pty.get_replay(&created.id, 0).await.expect("get replay");
    let raw_bytes = BASE64.decode(&replay.data_b64).expect("decode replay");
    let raw_str = String::from_utf8_lossy(&raw_bytes);
    assert!(
        raw_str.contains("hello_agy_term"),
        "expected raw replay to contain output, got:\n{raw_str}"
    );

    pty.shutdown_all().await;
}

#[tokio::test]
async fn test_termios_echo_detection() {
    let pty = PtyManager::new();
    let created = pty.create_session(sh_opts()).await.expect("create session");

    // Settle initial shell prompt.
    let _ = pty
        .exec_command(&created.id, "echo ready", 5000, 250, Some("ready"))
        .await
        .expect("ready");

    // Run `stty -echo; echo ECHO_OFF_NOW; sleep 1.2; stty echo; echo ECHO_ON_NOW`
    let exec_res = pty
        .exec_command(
            &created.id,
            "stty -echo; echo ECHO_OFF_NOW; sleep 1.2; stty echo; echo ECHO_ON_NOW",
            8000,
            250,
            None,
        )
        .await
        .expect("exec stty -echo");

    assert!(
        exec_res.echo_disabled || exec_res.awaiting_user,
        "expected echo_disabled or awaiting_user while stty -echo is active: {:?}",
        exec_res
    );

    // Wait for `sleep 1.2; stty echo` to complete and echo to flip back on.
    let mut turned_back_on = false;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let list = pty.list_sessions().await;
        if let Some(s) = list.iter().find(|s| s.id == created.id) {
            if !s.echo_disabled && s.total_bytes > exec_res.session.total_bytes {
                // Verify by checking screen has ECHO_ON_NOW and echo_disabled is false.
                let read = pty.read_screen(&created.id).await.expect("read");
                if read.screen.contains("ECHO_ON_NOW") && !read.session.echo_disabled {
                    turned_back_on = true;
                    break;
                }
            }
        }
    }
    assert!(turned_back_on, "expected echo_disabled to return to false after stty echo");

    pty.shutdown_all().await;
}

#[tokio::test]
async fn test_control_mode_and_blindfold() {
    let pty = PtyManager::new();
    let created = pty.create_session(sh_opts()).await.expect("create session");

    let updated = pty
        .set_control(&created.id, Some("user_only"), Some(true))
        .await
        .expect("set control");
    assert_eq!(updated.control_mode, ControlMode::UserOnly);
    assert!(updated.privacy_blindfold);

    // Agent write must fail in user_only mode.
    let agent_err = pty
        .write_agent_bytes(&created.id, b"echo should_fail\r")
        .await;
    assert!(agent_err.is_err(), "agent write should fail in user_only mode");

    // User write must succeed even in user_only mode.
    pty.write_user_bytes(&created.id, b"echo true_blindfold_secret\r")
        .await
        .expect("user write succeeds");
    tokio::time::sleep(Duration::from_millis(350)).await;

    // Blindfold must redact terminal_read.
    let redacted = pty.read_screen(&created.id).await.expect("read screen");
    assert!(redacted.redacted);
    assert!(redacted.screen.contains("REDACTED"));
    assert!(!redacted.screen.contains("true_blindfold_secret"));

    // True Blindfold: turning off blindfold (without `clear`) must NOT expose secret output.
    let restored = pty
        .set_control(&created.id, Some("shared"), Some(false))
        .await
        .expect("restore");
    assert_eq!(restored.control_mode, ControlMode::Shared);
    assert!(!restored.privacy_blindfold);

    let clear = pty.read_screen(&created.id).await.expect("read clear");
    assert!(!clear.redacted);
    assert!(!clear.screen.contains("true_blindfold_secret"));
    assert!(clear
        .screen
        .contains("[... output hidden during privacy blindfold ...]"));

    let after_exec = pty
        .exec_command(&created.id, "echo after_blindfold", 6000, 300, Some("after_blindfold"))
        .await
        .expect("exec after blindfold");
    assert!(after_exec.screen.contains("after_blindfold"));
    assert!(!after_exec.screen.contains("true_blindfold_secret"));
    assert!(!after_exec.new_output.contains("true_blindfold_secret"));

    pty.shutdown_all().await;
}

#[tokio::test]
async fn test_ws_auth_and_stream() {
    let pty = PtyManager::new();
    let ws = start_ws_server(pty.clone()).await.expect("start ws");
    let created = pty.create_session(sh_opts()).await.expect("create session");

    // Missing or wrong token must be rejected with HTTP 401.
    let bad_url = format!("{}/?token=wrongtoken", ws.ws_url());
    let bad_res = connect_async(&bad_url).await;
    match bad_res {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status().as_u16(), 401);
        }
        other => panic!("expected 401 HTTP rejection, got: {:?}", other),
    }

    // Valid token connects, attaches, sends input, and receives streamed PTY output.
    let good_url = format!("{}/?token={}", ws.ws_url(), ws.token);
    let (mut socket, _) = connect_async(&good_url).await.expect("valid ws connect");

    socket
        .send(Message::Text(
            json!({ "type": "attach", "sessionId": created.id })
                .to_string()
                .into(),
        ))
        .await
        .expect("send attach");

    let input_b64 = BASE64.encode(b"echo ws_stream_ok\r");
    socket
        .send(Message::Text(
            json!({
                "type": "input",
                "sessionId": created.id,
                "dataB64": input_b64
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send input");

    let mut received = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let maybe_msg = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
        if let Ok(Some(Ok(Message::Text(txt)))) = maybe_msg {
            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                if v.get("type").and_then(Value::as_str) == Some("output") {
                    if let Some(b64) = v.get("dataB64").and_then(Value::as_str) {
                        if let Ok(bytes) = BASE64.decode(b64) {
                            received.push_str(&String::from_utf8_lossy(&bytes));
                            if received.contains("ws_stream_ok") {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        received.contains("ws_stream_ok"),
        "expected WS output stream to contain ws_stream_ok, got:\n{received}"
    );

    pty.shutdown_all().await;
}

#[tokio::test]
async fn test_mcp_protocol_handlers() {
    let pty = PtyManager::new();
    let ws = start_ws_server(pty.clone()).await.expect("start ws");
    let data_dir = temp_test_dir("mcp");
    let notes = NotesStore::new(data_dir.clone());
    let history = HistoryStore::empty();

    // 1. initialize
    let init_resp = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-11-25" }
        }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("initialize response");
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-11-25");
    assert!(init_resp["result"]["capabilities"]["resources"].is_object());
    assert!(init_resp["result"]["capabilities"]["tools"].is_object());

    // 2. tools/list metadata verification
    let list_resp = handle_request(
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("tools/list");
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 23);

    let open_tool = tools
        .iter()
        .find(|t| t["name"] == "open_terminal")
        .expect("open_terminal tool");
    assert_eq!(open_tool["_meta"]["ui"]["resourceUri"], APP_URI);
    let entrypoints = open_tool["_meta"]["com.google.antigravity/ui"]["entrypoints"]
        .as_array()
        .expect("entrypoints");
    assert!(entrypoints
        .iter()
        .any(|e| e["type"] == "aux_pane" && e["hideFloatingComposer"] == true));
    assert!(entrypoints.iter().any(|e| e["type"] == "global"));

    // Only open_terminal should carry resourceUri.
    for t in tools {
        if t["name"] != "open_terminal" {
            assert!(
                t["_meta"]["ui"]["resourceUri"].is_null(),
                "tool {} should not carry resourceUri",
                t["name"]
            );
        }
        if t["name"].as_str().unwrap_or("").starts_with("app_") {
            assert_eq!(t["_meta"]["ui"]["visibility"], json!(["app"]));
        }
    }

    // 3. resources/list & resources/read CSP connectDomains
    let res_list = handle_request(
        json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("resources/list");
    let connect_domains = res_list["result"]["resources"][0]["_meta"]["ui"]["csp"]["connectDomains"]
        .as_array()
        .expect("connectDomains");
    assert!(connect_domains.contains(&json!(ws.ws_url())));

    let res_read = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "resources/read",
            "params": { "uri": APP_URI }
        }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("resources/read");
    let html = res_read["result"]["contents"][0]["text"]
        .as_str()
        .expect("html text");
    assert!(html.contains("<html") || html.contains("<!doctype html"));
    assert_eq!(
        res_read["result"]["contents"][0]["mimeType"],
        "text/html;profile=mcp-app"
    );

    // 4. open_terminal does NOT leak wsToken, while app_bootstrap DOES return wsToken.
    let open_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "open_terminal", "arguments": {} }
        }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("open_terminal");
    assert!(open_res["result"]["structuredContent"]["wsToken"].is_null());
    assert!(open_res["result"]["structuredContent"]["activeSessionId"].is_string());

    let boot_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "app_bootstrap", "arguments": {} }
        }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("app_bootstrap");
    assert_eq!(boot_res["result"]["structuredContent"]["wsToken"], ws.token);
    assert_eq!(boot_res["result"]["structuredContent"]["wsUrl"], ws.ws_url());
    assert!(boot_res["result"]["structuredContent"]["notesFileUri"].is_string());

    // 5. terminal_exec via MCP
    let exec_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "terminal_exec",
                "arguments": {
                    "command": "echo mcp_exec_works",
                    "expectPattern": "mcp_exec_works",
                    "timeoutMs": 6000
                }
            }
        }),
        &pty,
        Some(&ws),
        &notes,
        &history,
    )
    .await
    .expect("terminal_exec");
    assert_eq!(exec_res["result"]["isError"], false);
    assert!(exec_res["result"]["structuredContent"]["screen"]
        .as_str()
        .unwrap_or("")
        .contains("mcp_exec_works"));

    pty.shutdown_all().await;
    let _ = std::fs::remove_dir_all(data_dir);
}

#[tokio::test]
async fn test_suggest_notes_and_history() {
    let pty = PtyManager::new();
    let created = pty.create_session(sh_opts()).await.expect("create session");
    let data_dir = temp_test_dir("notes");
    let notes = NotesStore::new(data_dir.clone());
    let history = HistoryStore::empty();

    // 1. terminal_suggest -> app_accept_suggestion (insert first, then run)
    let sugg_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "terminal_suggest",
                "arguments": {
                    "sessionId": created.id,
                    "command": "echo suggested_insert_ok",
                    "explanation": "Prints confirmation"
                }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("suggest");
    assert_eq!(
        sugg_res["result"]["structuredContent"]["session"]["pendingSuggestion"]["command"],
        "echo suggested_insert_ok"
    );

    let insert_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "app_accept_suggestion",
                "arguments": { "sessionId": created.id, "execute": false }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("insert");
    assert!(insert_res["result"]["structuredContent"]["session"]["pendingSuggestion"].is_null());

    // Execute the staged command with execute=true and verify it records in history.
    let _ = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "terminal_suggest",
                "arguments": {
                    "sessionId": created.id,
                    "command": "echo suggested_run_ok"
                }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("suggest 2");

    // Clear partial inserted line first with Ctrl-U so execute=true runs cleanly.
    pty.write_user_bytes(&created.id, b"\x15").await.expect("ctrl-u");
    let _ = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "app_accept_suggestion",
                "arguments": { "sessionId": created.id, "execute": true }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("run");

    tokio::time::sleep(Duration::from_millis(350)).await;
    let screen_res = pty.read_screen(&created.id).await.expect("read");
    assert!(screen_res.screen.contains("suggested_run_ok"));

    let hist_res = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "app_search_history",
                "arguments": { "query": "suggested_run" }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("search history");
    assert_eq!(
        hist_res["result"]["structuredContent"]["commands"][0],
        "echo suggested_run_ok"
    );

    // 2. app_add_note -> terminal_notes + markdown file on disk
    let add_note = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "app_add_note",
                "arguments": {
                    "sessionId": created.id,
                    "selection": "error: connection refused on 8080",
                    "comment": "Remember to start backend first\nCheck port 8080"
                }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("add note");
    assert_eq!(
        add_note["result"]["structuredContent"]["note"]["commentLines"],
        json!([
            "# Remember to start backend first",
            "# Check port 8080"
        ])
    );

    let list_notes = handle_request(
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "terminal_notes",
                "arguments": { "sessionId": created.id }
            }
        }),
        &pty,
        None,
        &notes,
        &history,
    )
    .await
    .expect("terminal_notes");
    assert_eq!(
        list_notes["result"]["structuredContent"]["notes"]
            .as_array()
            .expect("notes")
            .len(),
        1
    );
    let md_path = data_dir.join("notes").join("terminal-notes.md");
    let md_text = std::fs::read_to_string(&md_path).expect("read markdown notes");
    assert!(md_text.contains("# Remember to start backend first"));
    assert!(md_text.contains("error: connection refused on 8080"));

    pty.shutdown_all().await;
    let _ = std::fs::remove_dir_all(data_dir);
}
