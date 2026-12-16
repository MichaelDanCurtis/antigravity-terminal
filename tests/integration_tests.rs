use std::time::Duration;

use antigravity_terminal::mcp_server::handle_request;
use antigravity_terminal::protocol::APP_URI;
use antigravity_terminal::pty_manager::{ControlMode, CreateSessionOpts, PtyManager};
use antigravity_terminal::ws_server::start_ws_server;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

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
    pty.write_user_bytes(&created.id, b"echo secret_line\r")
        .await
        .expect("user write succeeds");
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Blindfold must redact terminal_read.
    let redacted = pty.read_screen(&created.id).await.expect("read screen");
    assert!(redacted.redacted);
    assert!(redacted.screen.contains("REDACTED"));
    assert!(!redacted.screen.contains("secret_line"));

    // Turning off blindfold and returning to shared restores normal read + write.
    let restored = pty
        .set_control(&created.id, Some("shared"), Some(false))
        .await
        .expect("restore");
    assert_eq!(restored.control_mode, ControlMode::Shared);
    assert!(!restored.privacy_blindfold);

    let clear = pty.read_screen(&created.id).await.expect("read clear");
    assert!(!clear.redacted);
    assert!(clear.screen.contains("secret_line"));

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
    )
    .await
    .expect("tools/list");
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");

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
    )
    .await
    .expect("app_bootstrap");
    assert_eq!(boot_res["result"]["structuredContent"]["wsToken"], ws.token);
    assert_eq!(boot_res["result"]["structuredContent"]["wsUrl"], ws.ws_url());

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
    )
    .await
    .expect("terminal_exec");
    assert_eq!(exec_res["result"]["isError"], false);
    assert!(exec_res["result"]["structuredContent"]["screen"]
        .as_str()
        .unwrap_or("")
        .contains("mcp_exec_works"));

    pty.shutdown_all().await;
}
