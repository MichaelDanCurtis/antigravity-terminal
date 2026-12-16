use serde_json::{json, Value};

use crate::ws_server::WsServerHandle;

pub const APP_URI: &str = "ui://antigravity-terminal/app.html";
pub const SUPPORTED_PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const SERVER_NAME: &str = "antigravity-terminal";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

const EMBEDDED_UI_HTML: &str = include_str!("../ui/dist/index.html");

/// Loads the single-file MCP App HTML, preferring `AGY_TERM_UI_HTML` for live dev iteration.
pub fn load_ui_html() -> String {
    if let Ok(path) = std::env::var("AGY_TERM_UI_HTML") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            if let Ok(contents) = std::fs::read_to_string(trimmed) {
                if !contents.trim().is_empty() {
                    return contents;
                }
            }
        }
    }
    EMBEDDED_UI_HTML.to_string()
}

/// Builds the `_meta.ui` block for the UI resource, including the ephemeral WS `connectDomains` when available.
pub fn resource_ui_meta(ws: Option<&WsServerHandle>) -> Value {
    match ws {
        Some(h) => json!({
            "ui": {
                "prefersBorder": false,
                "csp": {
                    "connectDomains": [h.ws_url(), h.http_origin()]
                }
            }
        }),
        None => json!({
            "ui": {
                "prefersBorder": false
            }
        }),
    }
}

/// Returns the complete `tools/list` payload (model-visible + app-only tools).
pub fn tool_definitions() -> Vec<Value> {
    let app_only = json!({
        "ui": {
            "visibility": ["app"]
        }
    });

    vec![
        // --- Model-visible tools ---
        json!({
            "name": "open_terminal",
            "title": "Antigravity Terminal",
            "description": "Open the interactive shared terminal in the Antigravity side pane (or focus an existing session). Use this when the user needs to see live output or enter passwords/sudo/MFA/interactive input.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string", "description": "Optional session ID to focus or inspect." },
                    "cwd": { "type": "string", "description": "Working directory if creating a new default session." },
                    "title": { "type": "string", "description": "Optional tab title if creating a new session." }
                }
            },
            "_meta": {
                "ui": { "resourceUri": APP_URI },
                "com.google.antigravity/ui": {
                    "entrypoints": [
                        { "type": "aux_pane", "title": "Terminal", "hideFloatingComposer": true },
                        { "type": "global", "title": "Terminal" }
                    ]
                }
            }
        }),
        json!({
            "name": "terminal_create",
            "title": "Create Terminal Session",
            "description": "Create a new persistent PTY shell session tab and set it active.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Optional tab title." },
                    "cwd": { "type": "string", "description": "Initial working directory." },
                    "shell": { "type": "string", "description": "Optional shell binary path." },
                    "cols": { "type": "integer", "minimum": 20, "maximum": 400 },
                    "rows": { "type": "integer", "minimum": 6, "maximum": 200 }
                }
            }
        }),
        json!({
            "name": "terminal_list",
            "title": "List Terminal Sessions",
            "description": "List all open shared terminal sessions, their status, control mode, and whether ECHO is disabled.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "terminal_exec",
            "title": "Execute Command in Shared Terminal",
            "description": "Send a command to a shared terminal session and wait for output to settle or for an interactive/password prompt. Automatically pauses if PTY ECHO turns off (e.g. sudo/ssh password prompt).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command line to run (Enter is appended automatically if missing)." },
                    "sessionId": { "type": "string", "description": "Target session ID (defaults to active session)." },
                    "timeoutMs": { "type": "integer", "minimum": 250, "maximum": 120000, "description": "Max wait in milliseconds (default 15000)." },
                    "idleMs": { "type": "integer", "minimum": 150, "maximum": 10000, "description": "Quiet settle period before returning (default 700)." },
                    "expectPattern": { "type": "string", "description": "Optional substring to stop waiting early when matched." }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "terminal_send",
            "title": "Send Input to Shared Terminal",
            "description": "Send raw text or control sequences (e.g. \"\\u0003\" for Ctrl-C, \"y\\r\") to a shared terminal session when in shared mode.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "Text or control bytes to write to the PTY." },
                    "sessionId": { "type": "string", "description": "Target session ID (defaults to active session)." }
                },
                "required": ["input"]
            }
        }),
        json!({
            "name": "terminal_read",
            "title": "Read Terminal Screen",
            "description": "Read the clean parsed VT100 screen contents of a terminal session (respects user privacy blindfold).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string", "description": "Target session ID (defaults to active session)." }
                }
            }
        }),
        json!({
            "name": "terminal_request_user",
            "title": "Request User Input in Terminal",
            "description": "Pause agent writes on a session, highlight the handoff banner in the Terminal UI, and wait for the user to type (e.g. password, sudo, MFA, or interactive navigation).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Clear instruction explaining what the user should do in the terminal." },
                    "sessionId": { "type": "string", "description": "Target session ID (defaults to active session)." }
                },
                "required": ["reason"]
            }
        }),
        json!({
            "name": "terminal_close",
            "title": "Close Terminal Session",
            "description": "Terminate and close a terminal session tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string", "description": "Session ID to close." }
                },
                "required": ["sessionId"]
            }
        }),
        json!({
            "name": "terminal_suggest",
            "title": "Suggest Command in Terminal",
            "description": "Stage a suggested command banner inside the shared terminal pane so the user can click Run, Insert (edit before running), or Dismiss. Ideal when answering a [Terminal /btw] question.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command to suggest." },
                    "explanation": { "type": "string", "description": "Short 1-line explanation shown next to the command." },
                    "sessionId": { "type": "string", "description": "Target session ID (defaults to active session)." }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "terminal_notes",
            "title": "Read Terminal Selection Notes",
            "description": "Read user-saved # comments and terminal selection excerpts persisted to the terminal notes Markdown log.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string", "description": "Optional session ID filter." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Max recent notes to return (default 25)." }
                }
            }
        }),
        // --- App-only tools (hidden from model) ---
        json!({
            "name": "app_bootstrap",
            "title": "Bootstrap Terminal App",
            "description": "App-only bootstrap returning WebSocket URL, per-launch token, and open sessions.",
            "inputSchema": { "type": "object", "properties": {} },
            "_meta": app_only
        }),
        json!({
            "name": "app_pty_attach",
            "title": "Attach PTY Replay",
            "description": "App-only tool returning session summary and buffered ANSI replay bytes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" }
                },
                "required": ["sessionId"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_pty_poll",
            "title": "Poll PTY Output",
            "description": "App-only long-poll fallback for streaming PTY bytes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "afterOffset": { "type": "integer", "minimum": 0 },
                    "timeoutMs": { "type": "integer", "minimum": 200, "maximum": 30000 }
                },
                "required": ["sessionId", "afterOffset"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_pty_write",
            "title": "Write User Keystrokes",
            "description": "App-only tool writing base64 user keystrokes directly to the PTY.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "dataB64": { "type": "string" }
                },
                "required": ["sessionId", "dataB64"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_pty_resize",
            "title": "Resize PTY",
            "description": "App-only tool resizing the PTY columns and rows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" }
                },
                "required": ["sessionId", "cols", "rows"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_session_create",
            "title": "Create Session from UI",
            "description": "App-only tool creating a new terminal tab from the UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "cwd": { "type": "string" },
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" }
                }
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_session_close",
            "title": "Close Session from UI",
            "description": "App-only tool closing a terminal tab from the UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" }
                },
                "required": ["sessionId"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_set_control",
            "title": "Set Session Control Mode",
            "description": "App-only tool toggling user_only/shared mode and privacy blindfold.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "mode": { "type": "string", "enum": ["shared", "user_only"] },
                    "privacyBlindfold": { "type": "boolean" }
                },
                "required": ["sessionId"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_add_note",
            "title": "Save Terminal Selection Comment",
            "description": "App-only tool saving a # comment and terminal selection excerpt to the notes log.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "selection": { "type": "string" },
                    "comment": { "type": "string" }
                },
                "required": ["sessionId", "comment"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_get_notes",
            "title": "Get Terminal Notes",
            "description": "App-only tool listing saved selection # notes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_search_history",
            "title": "Search Local Shell History",
            "description": "App-only zero-token fuzzy/substring search over local shell history and session commands.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_accept_suggestion",
            "title": "Accept Suggested Command",
            "description": "App-only tool accepting a staged command suggestion to execute or insert at the prompt.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "execute": { "type": "boolean" }
                },
                "required": ["sessionId", "execute"]
            },
            "_meta": app_only
        }),
        json!({
            "name": "app_dismiss_suggestion",
            "title": "Dismiss Suggested Command",
            "description": "App-only tool dismissing a staged command suggestion.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" }
                },
                "required": ["sessionId"]
            },
            "_meta": app_only
        }),
    ]
}
