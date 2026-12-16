---
name: antigravity-terminal
description: Use the shared interactive Antigravity Terminal MCP App for commands requiring sudo, SSH passphrases, MFA/browser login, interactive prompts, TUIs, /btw terminal guidance, or live collaborative terminal sessions.
---

# Antigravity Terminal

Use the `antigravity-terminal` MCP server whenever a task needs an interactive terminal shared between you and the user.

## When to use `antigravity-terminal` vs `run_command`

- Use **`run_command`** for normal, non-interactive commands (builds, tests, git status, file grep).
- Use **`antigravity-terminal`** (`open_terminal` + `terminal_exec`) whenever:
  - A command requires **`sudo`**, an **SSH passphrase**, **`gh auth login`**, **MFA / OTP**, or any credential prompt.
  - A CLI presents an interactive menu, pager, wizard, or TUI (`vim`, `htop`, `k9s`, etc.).
  - The user wants to watch live command output together or take over the shell at a specific state.

## Standard Workflow

1. **Open or focus the terminal pane:** Call `open_terminal` (with optional `cwd`, `title`, or `sessionId`) so the interactive `xterm.js` pane opens in the side pane.
2. **Run commands:** Call `terminal_exec` with `command` and optional `sessionId`.
   - `terminal_exec` automatically detects when the PTY slave's `ECHO` flag turns off (`ICANON && !ECHO`, e.g. `sudo` or `ssh`) or a password prompt appears, pauses agent writes (`awaiting_user`), and returns `awaitingUser: true`.
3. **Hand off to the user:**
   - If `terminal_exec` returns `awaitingUser: true`, or if you reach a step where the user needs to log in / navigate manually (call `terminal_request_user` with a clear `reason`), stop sending input and ask the user to type in the **Antigravity Terminal** side pane and click **"Done — Resume Agent"** when finished.
4. **Resume:** When the user clicks **"Done — Resume Agent"** (or tells you in chat they finished), inspect state with `terminal_read` if needed and continue with `terminal_exec`.

## Handling `[Terminal /btw]` and `[Terminal Note]` Messages

- **`[Terminal /btw · <sessionId>] <question>`:** The user typed an inline question or feedback right inside the terminal pane (possibly with a selected snippet).
  - If they are asking **what command to run** or how to accomplish a shell task, call **`terminal_suggest`** with `{ command, explanation, sessionId }` instead of running it unprompted or making them copy-paste from chat. That renders a `[▶ Run] [✎ Insert] [✕ Dismiss]` bar directly in their terminal!
  - If they are giving **feedback or a correction** ("don't do X again", "switch to Y"), acknowledge it directly in the main thread and adjust immediately.
- **`terminal_notes`:** Read `#` comments and terminal selection excerpts saved by the user via the terminal's **Comment** button (`${PLUGIN_DATA}/notes/terminal-notes.md`).

## Security & Privacy Rules

- **NEVER ask the user to paste passwords, passphrases, tokens, or OTP codes into chat.** Always use `open_terminal` + `terminal_request_user` (or `terminal_exec` auto-pause) so they type directly into the terminal.
- User keystrokes typed in the Terminal UI travel over the app-only bridge (`visibility: ["app"]` or authenticated localhost WebSocket) and are never sent to the model.
- **True Blindfold:** While **Blindfold** is enabled, PTY output is not fed into the agent's `vt100` buffer—never try to work around `[REDACTED]` or `user_only` locks.
