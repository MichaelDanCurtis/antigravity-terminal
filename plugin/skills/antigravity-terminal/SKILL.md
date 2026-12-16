---
name: antigravity-terminal
description: Use the shared interactive Antigravity Terminal MCP App for commands requiring sudo, SSH passphrases, MFA/browser login, interactive prompts, TUIs, or live collaborative terminal sessions.
---

# Antigravity Terminal

Use the `antigravity-terminal` MCP server whenever a task needs an interactive terminal shared between you and the user.

## When to use `antigravity-terminal` vs `run_command`

- Use **`run_command`** for normal, non-interactive commands (builds, tests, git status, file grep).
- Use **`antigravity-terminal`** (`terminal_open` / `open_terminal` + `terminal_exec`) whenever:
  - A command requires **`sudo`**, an **SSH passphrase**, **`gh auth login`**, **MFA / OTP**, or any credential prompt.
  - A CLI presents an interactive menu, pager, wizard, or TUI (`vim`, `htop`, `k9s`, `npm init`, etc.).
  - The user wants to watch live command output together or take over the shell at a specific state.

## Standard Workflow

1. **Open or focus the terminal pane:** Call `open_terminal` (with optional `cwd`, `title`, or `sessionId`) so the interactive `xterm.js` pane opens in the side pane.
2. **Run commands:** Call `terminal_exec` with `command` and optional `sessionId`.
   - `terminal_exec` automatically detects when the PTY's `ECHO` flag turns off (`ICANON && !ECHO`, e.g. `sudo` or `ssh`) or a password prompt appears, pauses agent writes (`awaiting_user`), and returns `awaitingUser: true`.
3. **Hand off to the user:**
   - If `terminal_exec` returns `awaitingUser: true`, or if you reach a step where the user needs to log in / navigate manually (call `terminal_request_user` with a clear `reason`), stop sending input and ask the user to type in the **Antigravity Terminal** side pane and click **"Done — Resume Agent"** when finished.
4. **Resume:** When the user clicks **"Done — Resume Agent"** (or tells you in chat they finished), inspect state with `terminal_read` if needed and continue with `terminal_exec`.

## Security & Privacy Rules

- **NEVER ask the user to paste passwords, passphrases, tokens, or OTP codes into chat.** Always use `open_terminal` + `terminal_request_user` (or `terminal_exec` auto-pause) so they type directly into the terminal.
- User keystrokes typed in the Terminal UI travel over the app-only bridge (`visibility: ["app"]` or authenticated localhost WebSocket) and are never sent to the model.
- Respect **Blindfold** and **User Only** modes: if `terminal_read` returns redacted output or `terminal_exec`/`terminal_send` says the session is in `user_only` mode, wait for the user to release control rather than trying to work around it.
