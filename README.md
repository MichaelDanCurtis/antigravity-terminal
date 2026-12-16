# Antigravity Terminal

**Antigravity Terminal** (`antigravity-terminal`) is a shared, interactive pseudo-terminal (PTY) MCP App plugin for **Google Antigravity**. It embeds a real multi-tab `xterm.js` terminal directly inside Antigravity's side pane (`aux_pane`) and sidebar (`global`), backed by a single-binary **Rust** MCP server with OS-level `sudo`/password detection and private human-in-the-loop handoff.

## Why Antigravity Terminal?

Standard agent command runners are non-interactive: whenever a workflow hits `sudo`, an SSH passphrase, `gh auth login`, MFA/OTP prompts, interactive wizards, or full-screen TUIs (`vim`, `htop`, `k9s`), automation stalls or forces awkward workarounds.

Antigravity Terminal gives the user and agent a **single shared terminal**:
- **Interactive & Live:** Watch commands run in real time, resize smoothly, open multiple tabs, and type directly at any point.
- **Private Secret Input:** Keystrokes typed by the user never pass through the model—they flow exclusively through the authenticated localhost WebSocket or `visibility: ["app"]` MCP App tools.
- **OS-Level `sudo` / Password Handoff:** Automatically detects canonical no-echo mode (`ICANON && !ECHO`) on the PTY slave via `termios` (plus prompt heuristics), pauses agent writes, displays a 🔒 Private Input banner, and lets the user resume the agent with one click.

---

## Architecture

- **Backend (Rust):** Single binary (`antigravity-terminal`) built with `tokio`, `portable-pty`, `vt100`, `tokio-tungstenite`, and `libc`:
  - `src/pty_manager.rs` — Multi-session PTY lifecycle, 512 KiB ANSI replay ring buffer, `vt100::Parser` clean virtual screen for `terminal_read`, `TIOCPTYGNAME`/`ptsname_r` slave `termios` `ECHO` detection, `UserOnly` locks, and `privacy_blindfold` redaction.
  - `src/ws_server.rs` — Ephemeral `127.0.0.1:0` WebSocket server secured by a per-launch random bearer token (constant-time verified on upgrade) with automatic pure-MCP fallback when loopback binding is unavailable.
  - `src/mcp_server.rs` & `src/protocol.rs` — Concurrent stdio JSON-RPC 2.0 MCP server serving `ui://antigravity-terminal/app.html` (`text/html;profile=mcp-app`) and 16 tools.
- **Frontend (MCP App):** Self-contained single-file HTML bundle (`ui/dist/index.html`, embedded via `include_str!`) built with Vite, `vite-plugin-singlefile`, TypeScript, `@xterm/xterm`, `@xterm/addon-fit`, `@xterm/addon-web-links`, and `@modelcontextprotocol/ext-apps`.

---

## Privacy & Security Model

1. **Keystrokes Never Reach the Model:** User typing goes only over the token-authenticated localhost WebSocket or `visibility: ["app"]` tools (`app_pty_write`), never through model-visible tool payloads or chat.
2. **Token Isolation:** `wsToken` is returned only by app-only `app_bootstrap` (`visibility: ["app"]`) and is never included in `open_terminal` or other model-visible responses.
3. **OS-Level `ECHO` Detection:** Checks `(c_lflag & ECHO) == 0 && (c_lflag & ICANON) != 0` on the PTY slave device (`TIOCPTYGNAME` on macOS, `ptsname_r` on Linux/Unix), distinguishing password prompts (`sudo`, `ssh`, `passwd`) from shell line editors (`zle`/`libedit`/`readline`) and raw-mode TUIs.
4. **User Controls:**
   - **Shared / User Only:** Lock out agent writes at any time while keeping full manual control.
   - **🔒 Blindfold:** Redacts `terminal_read` and `terminal_exec` screen output returned to the model.
   - **Send Selection:** Attaches selected terminal text to chat via `app.updateModelContext()`.
   - **Done — Resume Agent:** Restores `Shared` mode and notifies the conversation via `app.sendMessage()`.

---

## MCP Tools

### Model-Visible Tools (8)
| Tool | Purpose |
| --- | --- |
| `open_terminal` | Opens/focuses the interactive `xterm.js` side pane (`aux_pane` with `hideFloatingComposer: true`) or sidebar (`global`). |
| `terminal_create` | Spawns a new persistent PTY tab. |
| `terminal_list` | Lists open sessions, control modes, and `echoDisabled` state. |
| `terminal_exec` | Executes a command and waits for settle, pattern match, or auto-pause on `ECHO`-off/password prompt. |
| `terminal_send` | Sends raw text or control sequences (e.g. Ctrl-C) in `Shared` mode. |
| `terminal_read` | Reads the clean parsed VT100 screen (respecting `privacy_blindfold`). |
| `terminal_request_user` | Explicitly pauses agent writes and displays a handoff banner for manual user action. |
| `terminal_close` | Terminates and closes a session tab. |

### App-Only Tools (`visibility: ["app"]`, 8)
`app_bootstrap`, `app_pty_attach`, `app_pty_poll`, `app_pty_write`, `app_pty_resize`, `app_session_create`, `app_session_close`, `app_set_control`.

---

## Build & Install

### Prerequisites
- Rust toolchain (`rustc` / `cargo`)
- Node.js 20+ (`npm`)

### Build & Install Locally
```bash
./scripts/install-plugin.sh
```
This builds `ui/dist/index.html`, compiles `target/release/antigravity-terminal`, and installs the plugin bundle into `~/.gemini/config/plugins/antigravity-terminal/`.

Validate the installed plugin with the Antigravity CLI:
```bash
agy plugin validate ~/.gemini/config/plugins/antigravity-terminal --strict
```

### Fast UI Iteration
Set `AGY_TERM_UI_HTML=/path/to/antigravity-terminal/ui/dist/index.html` in the server environment to reload rebuilt HTML without recompiling the Rust binary.

### Running Tests
```bash
cd ui && npm run build
cd .. && cargo test
```

---

## License

[MIT](LICENSE)
