<div align="center">

<a href="https://github.com/MichaelDanCurtis/antigravity-terminal">
  <img src="docs/assets/hero-banner.png" alt="Antigravity Terminal — Shared Interactive PTY · True Blindfold · Inline /btw" width="100%" />
</a>

<br /><br />

# Antigravity Terminal

**One live pseudo-terminal shared between you and Google Antigravity — with True Blindfold privacy, OS-level `sudo`/password handoff, inline `/btw` command suggestions, and `#` selection notes.**

<p>
  <a href="https://github.com/MichaelDanCurtis/antigravity-terminal/actions/workflows/ci.yml"><img src="https://github.com/MichaelDanCurtis/antigravity-terminal/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/release-v0.2.0-58a6ff" alt="Release v0.2.0" />
  <img src="https://img.shields.io/badge/backend-Rust%20%2B%20portable--pty-orange?logo=rust" alt="Rust Backend" />
  <img src="https://img.shields.io/badge/UI-xterm.js%20MCP%20App-3b82f6" alt="xterm.js MCP App" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-22c55e" alt="MIT License" /></a>
</p>

<p>
  <a href="#live-demo">Live Demo</a> ·
  <a href="#why-antigravity-terminal">Why</a> ·
  <a href="#core-features">Features</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#privacy--security-model">Security</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#quick-start">Install</a>
</p>

</div>

---

## Live Demo

<div align="center">
  <img src="docs/assets/demo-workflow.svg" alt="Animated walkthrough of OS-level sudo handoff, /btw + terminal_suggest, and True Blindfold + # selection notes" width="100%" />
</div>

<p align="center">
  <em>18-second loop: (1) OS-level <code>termios</code> private <code>sudo</code> handoff → (2) inline <code>/btw</code> + one-click <code>terminal_suggest</code> → (3) True Blindfold isolation &amp; <code>#</code> selection notes</em>
</p>

---

## Why Antigravity Terminal?

Standard AI coding agents rely on non-interactive command runners. The moment a real engineering workflow hits `sudo`, an SSH passphrase, `gh auth login`, MFA, or a full-screen TUI, automation stalls or pushes users into unsafe workarounds.

| Workflow | Standard Non-Interactive Runner | Antigravity Terminal |
| --- | --- | --- |
| **`sudo` / SSH / MFA Prompts** | Hangs until timeout or asks you to paste secrets in chat | Detects `ICANON && !ECHO` at the OS slave PTY level, pauses agent writes, and keeps your typing off the model |
| **Interactive CLIs & TUIs** | Cannot drive `vim`, `htop`, `k9s`, or interactive wizards | Real `xterm-256color` login shell right in Antigravity's side pane (`aux_pane`) & sidebar (`global`) |
| **Mid-Task Help (`/btw`)** | Switch back to chat, lose focus, copy-paste commands manually | Press <kbd>Cmd</kbd>+<kbd>.</kbd> inside the terminal; agent stages `[▶ Run] [✎ Insert] [✕ Dismiss]` directly above your prompt |
| **Sensitive Output** | Everything on stdout enters agent context | **True Blindfold** stops feeding bytes into the agent's `vt100` parser—even toggling Blindfold off never leaks retroactively |
| **Terminal Annotations** | Ephemeral scrollback disappears | Highlight lines → **Comment** renders dimmed `#` lines visually and saves to `terminal-notes.md` |

---

## Core Features

- **Shared Live PTY Tabs (`portable-pty`)** — Persistent `zsh`/`bash` login shells defaulting to `$HOME`, 60fps token-authenticated `127.0.0.1` WebSocket streaming (with automatic MCP long-poll fallback), and a 512 KiB ANSI replay ring so pane reloads never lose state.
- **OS-Level `sudo` & Secret Handoff (`termios`)** — Inspects the PTY slave (`TIOCPTYGNAME` on macOS, `ptsname_r` on Linux/Unix) for `(c_lflag & ECHO) == 0 && (c_lflag & ICANON) != 0`, distinguishing password prompts from shell line editors (`zle`/`libedit`/`readline`) and raw-mode TUIs.
- **True Blindfold (`🔒`)** — While **Blindfold** is active, PTY bytes continue rendering to your `xterm.js` screen while being completely withheld from the agent's `vt100::Parser` (and `exec_command` byte offsets are clamped past the blindfolded span).
- **Inline `/btw` + `terminal_suggest`** — Press <kbd>Cmd</kbd>+<kbd>.</kbd> to ask the main thread for a command or send inline feedback (`[Terminal /btw · term-1]`). The agent replies via `terminal_suggest`, rendering a one-click **`[▶ Run]`**, **`[✎ Insert]`**, **`[✕ Dismiss]`** bar in your terminal.
- **`#` Selection Comments & Side-Pane Notes** — Select any terminal output and click **Comment** to render safe, dimmed `#` lines visually in `xterm.js` and append them to `${PLUGIN_DATA}/notes/terminal-notes.md` (viewable in an adjacent Antigravity side-pane tab via **Notes** and readable by the agent via `terminal_notes`).
- **Zero-Token Local History & Search** — <kbd>Cmd</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> searches `~/.zsh_history`, `~/.bash_history`, and session commands locally in Rust (`0` LLM tokens). <kbd>Cmd</kbd>+<kbd>F</kbd> searches terminal scrollback with `@xterm/addon-search`.
- **Nerd Font & Theme Sync** — Pre-configured with Nerd Font / Powerline fallbacks (`0xProto Nerd Font Mono`, `MesloLGS NF`, `JetBrainsMono Nerd Font Mono`, `Symbols Nerd Font Mono`), `lineHeight: 1.0`, `customGlyphs: true`, and live Antigravity light/dark theme variables.

---

## Architecture

<div align="center">
  <img src="docs/assets/architecture-animated.svg" alt="Animated Antigravity Terminal system architecture showing private keystroke lane vs agent MCP lane" width="100%" />
</div>

<details>
<summary><strong>Deep-Dive Sequence Diagram (Private <code>sudo</code> Handoff &amp; <code>/btw</code> Command Suggestion Flows)</strong></summary>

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

</details>

---

## Privacy & Security Model

1. **Keystrokes Never Reach the Model:** User typing flows exclusively through the token-authenticated `127.0.0.1` WebSocket or `visibility: ["app"]` tools (`app_pty_write`), never through model-visible tool arguments or chat.
2. **Per-Launch Token Isolation:** `wsToken` (`uuid` v4) is returned **only** by app-only `app_bootstrap` (`visibility: ["app"]`), never in `open_terminal`. WebSocket handshakes compare the token in constant time (`401` on mismatch).
3. **True Blindfold Guarantee:** Turning Blindfold off (even without running `clear`) cannot reveal output printed while Blindfold was active.
4. **User-Only Lock:** Toggling **User Only** immediately blocks `terminal_exec` and `terminal_send` until you return to **Shared** or click **Done — Resume Agent**.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| <kbd>Cmd</kbd> + <kbd>.</kbd> | Toggle inline **`/btw`** quick-ask & feedback bar |
| <kbd>Cmd</kbd> + <kbd>F</kbd> | Open in-terminal search (`@xterm/addon-search`) |
| <kbd>Cmd</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> | Open zero-token local shell history fuzzy picker |
| <kbd>Cmd</kbd> + <kbd>C</kbd> / <kbd>Cmd</kbd> + <kbd>V</kbd> | Copy terminal selection / paste clipboard into PTY |
| <kbd>Cmd</kbd> + <kbd>K</kbd> | Clear visible terminal scrollback |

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

This builds the self-contained single-file MCP App (`ui/dist/index.html`), compiles `target/release/antigravity-terminal`, and installs the plugin bundle to `~/.gemini/config/plugins/antigravity-terminal/`.

Validate with the Antigravity CLI:
```bash
agy plugin validate ~/.gemini/config/plugins/antigravity-terminal --strict
```

### Fast UI Development & Testing
```bash
# Rebuild UI only (set AGY_TERM_UI_HTML=/path/to/ui/dist/index.html to hot-reload without recompiling Rust)
cd ui && npm run build

# Run all 6 Rust integration tests (PTY, macOS termios ECHO, True Blindfold, WS auth, suggest/notes/history, MCP)
cd .. && cargo test --locked
```

<details>
<summary><strong>Complete MCP Tool Reference (10 Model-Visible + 13 App-Only Tools)</strong></summary>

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

</details>

---

## Feature Proposal for Google Antigravity

Interested in seeing shared interactive PTY handoff, True Blindfold, and inline `/btw` command suggestions built natively into Google Antigravity or published on the official Marketplace? Read the full proposal in [docs/FEATURE_PROPOSAL.md](docs/FEATURE_PROPOSAL.md).

---

<div align="center">
  <a href="LICENSE">MIT License</a> © 2026 Michael Curtis
</div>
