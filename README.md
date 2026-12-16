<div align="center">

<img src="plugin/assets/logo.svg" alt="Antigravity Terminal Logo" width="96" height="96" />

# Antigravity Terminal

**A shared, interactive PTY terminal inside Google Antigravity — with True Blindfold privacy, OS-level `sudo`/password handoff, inline `/btw` command suggestions, and `#` selection notes.**

[![CI](https://github.com/MichaelDanCurtis/antigravity-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/MichaelDanCurtis/antigravity-terminal/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/backend-Rust%20%2B%20portable--pty-orange?logo=rust)](Cargo.toml)
[![MCP App](https://img.shields.io/badge/UI-xterm.js%20MCP%20App-3b82f6)](ui/src/main.ts)
[![License: MIT](https://img.shields.io/badge/license-MIT-22c55e)](LICENSE)

</div>

---

Standard agent command runners are non-interactive: the moment a workflow hits `sudo`, an SSH passphrase, `gh auth login`, 2FA/OTP prompts, interactive wizards, or full-screen TUIs (`vim`, `htop`, `k9s`), automation stalls or forces unsafe workarounds.

**Antigravity Terminal** embeds a real multi-tab pseudo-terminal directly in Antigravity's side pane (`aux_pane`) and sidebar (`global`) so you and the agent collaborate inside **one live shell**—with strict hardware-level and protocol-level boundaries for your secrets.

---

## Highlights

| Capability | What It Does |
| --- | --- |
| **Shared Live PTY Tabs** | Real `zsh`/`bash` login shells powered by `portable-pty`, 60fps token-authenticated `localhost` WebSocket streaming (with automatic MCP long-poll fallback), and a 512 KiB ANSI replay ring for seamless pane reloads. |
| **OS-Level `sudo` & Secret Handoff** | Reads the PTY slave's `termios` (`ICANON != 0 && ECHO == 0` via `TIOCPTYGNAME` on macOS / `ptsname_r` on Linux) + prompt heuristics to auto-pause agent writes on password prompts without false-triggering on `zle`/`readline` or `vim`. |
| **True Blindfold (`🔒`)** | Skips feeding PTY output into the agent's `vt100` buffer while active and inserts a single redaction marker—so blindfolded output **never leaks retroactively** even after you toggle Blindfold off without clearing. |
| **`/btw` + `terminal_suggest`** | Press `Cmd+.` inside the terminal to ask the main thread a quick question or give feedback (`[Terminal /btw]`). The agent can stage a **`[▶ Run] [✎ Insert] [✕ Dismiss]`** command banner directly above your prompt. |
| **`#` Selection Comments & Notes** | Highlight any terminal output, click **Comment**, and add `#` annotations rendered visually in the terminal and saved to `${PLUGIN_DATA}/notes/terminal-notes.md` (openable right in an Antigravity side-pane tab). |
| **Zero-Token History & Search** | `Cmd+Shift+R` searches `~/.zsh_history`, `~/.bash_history`, and session commands locally in Rust (`0` LLM tokens). `Cmd+F` searches the terminal buffer with `@xterm/addon-search`. |
| **Nerd Font & Theme Sync** | Configured with Nerd Font / Powerline stack (`0xProto Nerd Font Mono`, `MesloLGS NF`, `JetBrainsMono Nerd Font Mono`, etc.), `lineHeight: 1.0`, `customGlyphs: true`, and automatic Antigravity light/dark theme syncing. |

---

## How It Works

### System Architecture

```mermaid
flowchart LR
    subgraph AGY["Google Antigravity Host"]
        Agent["Agent / Main Thread"]
        Pane["Side Pane / Sidebar Iframe (xterm.js MCP App)"]
    end

    subgraph Rust["antigravity-terminal (Single Rust Binary)"]
        MCP["Stdio JSON-RPC 2.0 MCP Server"]
        WS["127.0.0.1:0 WebSocket (Per-Launch Token)"]
        PTY["PtyManager (portable-pty + vt100 + termios)"]
        Store["NotesStore & Local HistoryStore"]
    end

    Shell["Interactive Login Shell (zsh / bash / sudo / TUI)"]

    Agent -- "Model Tools (open_terminal, terminal_exec, terminal_suggest)" --> MCP
    Pane -- "App-Only Tools (visibility: [app])" --> MCP
    Pane <-- "60fps ANSI Stream & Private Keystrokes" --> WS
    MCP <--> PTY
    WS <--> PTY
    MCP <--> Store
    PTY <--> Shell
```

### Private `sudo` Handoff & `/btw` Suggestion Flows

```mermaid
sequenceDiagram
    participant U as User (xterm.js UI)
    participant S as Rust PTY Server
    participant A as Antigravity Agent

    Note over U,A: 1. Automatic Private Password Handoff
    A->>S: terminal_exec("sudo apt update")
    S->>S: Slave termios: ICANON=1, ECHO=0
    S-->>A: paused (awaiting_user = true)
    S-->>U: Show 🔒 Private Input banner
    U->>S: Types password via WS / app_pty_write (never sent to model)
    S-->>U: Slave ECHO restored -> "✓ Input received"
    U->>A: Clicks "Done — Resume Agent" (app.sendMessage)
    A->>S: Continues workflow

    Note over U,A: 2. Inline /btw -> One-Click Command Suggestion
    U->>A: Cmd+. "[Terminal /btw · term-1] what's holding port 8080?"
    A->>S: terminal_suggest("lsof -iTCP:8080 -sTCP:LISTEN", ...)
    S-->>U: Renders [▶ Run] [✎ Insert] [✕ Dismiss]
    U->>S: Clicks ▶ Run or ✎ Insert
```

---

## Privacy & Security Model

1. **Keystrokes Never Reach the Model:** User input travels only over the token-authenticated `localhost` WebSocket or `visibility: ["app"]` tools (`app_pty_write`), never through model-visible tool arguments or responses.
2. **Token Isolation:** `wsToken` is generated per launch (`uuid` v4) and returned **only** by app-only `app_bootstrap` (`visibility: ["app"]`), never in `open_terminal`. WebSocket upgrades verify the token in constant time (`401` on mismatch) and fall back to MCP long-polling if loopback sockets are blocked.
3. **True Blindfold:** When **Blindfold** is active, `PtySession` continues streaming to the user's `xterm.js` display while completely withholding PTY bytes from the agent's `vt100::Parser` and clamping `exec_command` byte offsets past the blindfolded span.
4. **User-Only Lock:** Toggling **User Only** immediately rejects `terminal_exec` and `terminal_send` writes until the user switches back to **Shared** or clicks **Done — Resume Agent**.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Cmd + .` | Toggle the inline **`/btw`** quick-ask & feedback bar |
| `Cmd + F` | Open in-terminal search (`@xterm/addon-search`) |
| `Cmd + Shift + R` | Open zero-token local shell history fuzzy picker |
| `Cmd + C` / `Cmd + V` | Copy terminal selection / paste clipboard into PTY |
| `Cmd + K` | Clear visible terminal scrollback |

---

## MCP Tool Reference

### Model-Visible Tools (10)
| Tool | Purpose |
| --- | --- |
| `open_terminal` | Opens/focuses the interactive `xterm.js` side pane (`aux_pane` with `hideFloatingComposer: true`) or `global` sidebar view. |
| `terminal_create` | Spawns a new persistent PTY tab (defaults `cwd` to `$HOME`). |
| `terminal_list` | Lists open tabs, status, `controlMode`, `echoDisabled`, and `pendingSuggestion`. |
| `terminal_exec` | Executes a command and waits for settle, `expectPattern`, or auto-pause on `ECHO`-off / password prompt. |
| `terminal_send` | Sends raw text or control sequences (e.g. Ctrl-C) in `Shared` mode. |
| `terminal_read` | Reads the clean parsed `vt100` screen (respecting True Blindfold). |
| `terminal_request_user` | Explicitly pauses agent writes and shows a handoff banner for manual user interaction. |
| `terminal_suggest` | Stages a `[▶ Run] [✎ Insert] [✕ Dismiss]` suggested command banner in the UI. |
| `terminal_notes` | Lists user-saved `#` comments and terminal selection excerpts from `terminal-notes.md`. |
| `terminal_close` | Terminates and closes a terminal session tab. |

### App-Only Tools (`visibility: ["app"]`, 13)
`app_bootstrap`, `app_pty_attach`, `app_pty_poll`, `app_pty_write`, `app_pty_resize`, `app_session_create`, `app_session_close`, `app_set_control`, `app_add_note`, `app_get_notes`, `app_search_history`, `app_accept_suggestion`, `app_dismiss_suggestion`.

---

## Quick Start

### Prerequisites
- **Rust** (`rustc` / `cargo` 1.80+)
- **Node.js** 20+ (`npm`)
- **Google Antigravity** (with `agy` CLI)

### Build & Install Plugin
```bash
git clone https://github.com/MichaelDanCurtis/antigravity-terminal.git
cd antigravity-terminal
./scripts/install-plugin.sh
```

This builds the self-contained `ui/dist/index.html` (`~658 KB`), compiles `target/release/antigravity-terminal`, and installs the plugin bundle to `~/.gemini/config/plugins/antigravity-terminal/`.

Validate with the Antigravity CLI:
```bash
agy plugin validate ~/.gemini/config/plugins/antigravity-terminal --strict
```

### Development & Testing
```bash
# Rebuild UI only (set AGY_TERM_UI_HTML=/path/to/ui/dist/index.html to hot-reload without rebuilding Rust)
cd ui && npm run build

# Run full Rust integration suite (PTY, macOS termios ECHO, True Blindfold, WS auth, suggest/notes/history, MCP)
cd .. && cargo test --locked
```

---

## Feature Proposal for Google Antigravity

Interested in seeing shared interactive PTY handoff, True Blindfold, and inline `/btw` command suggestions built directly into Google Antigravity or published on the official Marketplace? See [docs/FEATURE_PROPOSAL.md](docs/FEATURE_PROPOSAL.md).

## License

[MIT](LICENSE) © 2026 Michael Curtis
