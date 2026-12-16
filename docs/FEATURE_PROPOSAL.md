# Feature Proposal: Built-In Shared Interactive Terminal with Private Password Handoff for Google Antigravity

**Reference Implementation & Plugin:** https://github.com/MichaelDanCurtis/antigravity-terminal

## Summary

Add a native **Shared Interactive Terminal** experience to Google Antigravity (or distribute **Antigravity Terminal** as an official Marketplace plugin) so agents and users share a persistent, interactive PTY directly inside the auxiliary side pane (`aux_pane`) with OS-level private password/MFA handoff, inline `/btw` command guidance, and `#` selection annotations.

## Problem Statement

Today, AI coding agents rely on non-interactive command execution (`run_command`). That breaks down whenever a real-world engineering workflow hits:
- `sudo` prompts or OS privilege escalation
- SSH key passphrases or interactive `git` / `gh auth login` / cloud CLI logins
- 2FA / OTP / browser-device verification codes
- Interactive wizards, pagers, or full-screen TUIs (`vim`, `htop`, `k9s`, database shells)
- Long-running dev servers where the user wants to inspect or drive the same terminal session alongside the agent

Asking users to paste secrets into chat is unsafe, and forcing them to switch to an external terminal loses session state and breaks agent continuity.

## Proposed Solution

A shared PTY model with **clear human ↔ agent boundaries**:

1. **Interactive `xterm.js` Side Pane & Sidebar Terminal:**
   - Multi-tab persistent PTY sessions rendered directly beside the conversation (`aux_pane` with `hideFloatingComposer: true`, plus `global` sidebar entrypoint).
   - Nerd Font + Powerline glyph rendering, `vt100` clean screen reads for the agent, and a 512 KiB ANSI replay ring for seamless pane reloads.
2. **OS-Level Secret Prompt Detection (`termios`):**
   - Monitors the PTY slave's `termios` flags (`ICANON != 0 && ECHO == 0`, e.g., via `TIOCPTYGNAME` on macOS and `ptsname_r` on Linux) plus prompt heuristics.
   - Automatically pauses agent input when `sudo` / `ssh` / `passwd` enters canonical no-echo mode, avoiding false positives on shell line editors (`zle`/`libedit`/`readline`) and raw-mode TUIs, and transitions cleanly when `ECHO` returns.
3. **True Blindfold & Private Input Channel:**
   - User keystrokes go strictly through a token-authenticated localhost WebSocket or app-only MCP tools (`visibility: ["app"]`) and are never exposed to the model.
   - **True Blindfold** skips feeding PTY bytes into the agent's `vt100` buffer while active so sensitive output never leaks retroactively even after Blindfold is turned off.
   - Users can toggle **User Only** (lock agent writes), **Blindfold**, **Attach Selection**, **# Comment Notes** (persisted to Markdown + viewable in an adjacent Antigravity side-pane tab), **Local History (`Cmd+Shift+R`)**, **Search (`Cmd+F`)**, and **Done — Resume Agent**.
4. **Inline `/btw` + `terminal_suggest` Loop:**
   - Users can press `Cmd+.` inside the terminal to ask the main thread for a command or send inline feedback (`[Terminal /btw]`).
   - The agent responds by staging a **`[▶ Run] [✎ Insert] [✕ Dismiss]`** suggestion banner right inside the terminal via `terminal_suggest`.

## Working Reference Implementation (v0.2.0)

The repository at https://github.com/MichaelDanCurtis/antigravity-terminal ships a complete, working implementation as a zero-dependency Rust binary + single-file `xterm.js` MCP App:
- Passes `agy plugin validate --strict` with zero warnings.
- Verified with 6 integration tests covering PTY execution, macOS slave `termios` `ECHO` detection, `UserOnly` + True Blindfold privacy guards, token-authenticated WebSocket streaming, `terminal_suggest` + `#` selection notes + history search, and MCP App protocol compliance.

## Submission Options for Google Antigravity

- **As a Native Platform Feature:** Expose shared PTY handoff (automatic `ECHO`-off pause + True Blindfold + private user keystroke channel + `/btw` command suggestions) directly in Antigravity's built-in Terminal surface.
- **As an Official Marketplace Plugin:** Publish `antigravity-terminal` so any Antigravity user can install it in one click (`agy plugin install https://github.com/MichaelDanCurtis/antigravity-terminal`).
