# Feature Proposal: Built-In Shared Interactive Terminal with Private Password Handoff for Google Antigravity

**Reference Implementation & Plugin:** https://github.com/MichaelDanCurtis/antigravity-terminal

## Summary

Add a native **Shared Interactive Terminal** experience to Google Antigravity (or distribute **Antigravity Terminal** as an official Marketplace plugin) so agents and users share a persistent, interactive PTY directly inside the auxiliary side pane (`aux_pane`) with OS-level private password/MFA handoff.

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
   - Clean virtual screen state (`vt100`) for agent reads alongside raw ANSI replay for seamless pane reloads.
2. **OS-Level Secret Prompt Detection (`termios`):**
   - Monitors the PTY slave's `termios` flags (`ICANON != 0 && ECHO == 0`, e.g., via `TIOCPTYGNAME` on macOS and `ptsname_r` on Linux) plus prompt heuristics.
   - Automatically pauses agent input when `sudo` / `ssh` / `passwd` enters canonical no-echo mode, avoiding false positives on shell line editors (`zle`/`libedit`/`readline`) and raw-mode TUIs.
3. **Private Input Channel:**
   - User keystrokes go strictly through an authenticated localhost WebSocket or app-only MCP tools (`visibility: ["app"]`) and are never exposed to the model.
   - Users can toggle **User Only** (lock agent writes), **Blindfold** (redact screen reads from the model), **Send Selection** (`app.updateModelContext`), and **Done — Resume Agent** (`app.sendMessage`).

## Working Reference Implementation

The repository at https://github.com/MichaelDanCurtis/antigravity-terminal ships a complete, working implementation as a zero-dependency Rust binary + single-file `xterm.js` MCP App:
- Passes `agy plugin validate --strict` with zero warnings.
- Verified with integration tests covering PTY execution, macOS slave `termios` `ECHO` detection, `UserOnly` + `Blindfold` privacy guards, token-authenticated WebSocket streaming, and MCP App protocol compliance.

## Submission Options for Google Antigravity

- **As a Native Platform Feature:** Expose shared PTY handoff (automatic `ECHO`-off pause + private user keystroke channel + "Resume Agent") directly in Antigravity's built-in Terminal surface.
- **As an Official Marketplace Plugin:** Publish `antigravity-terminal` so any Antigravity user can install it in one click (`agy plugin install https://github.com/MichaelDanCurtis/antigravity-terminal`).
