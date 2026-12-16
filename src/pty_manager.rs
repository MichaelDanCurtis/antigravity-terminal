use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, Notify, RwLock};
use tracing::{debug, warn};
use uuid::Uuid;
use vt100::Parser as VtParser;

const MAX_RING_BYTES: usize = 512 * 1024;
const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 30;
const DEFAULT_SCROLLBACK: usize = 5000;

/// Who currently owns write access to the PTY session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlMode {
    Shared,
    UserOnly,
    AwaitingUser { reason: String },
}

/// Lifecycle state of the underlying child shell process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionStatus {
    Running,
    Exited { code: Option<i32> },
}

/// A pending command suggested by the agent for one-click user approval in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSuggestion {
    pub id: String,
    pub session_id: String,
    pub command: String,
    pub explanation: String,
}

/// Serializable metadata describing a terminal session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub status: SessionStatus,
    pub control_mode: ControlMode,
    pub echo_disabled: bool,
    pub echo_just_resumed: bool,
    pub privacy_blindfold: bool,
    pub pending_suggestion: Option<PendingSuggestion>,
    pub total_bytes: u64,
}

/// Real-time events broadcast from PTY sessions to WebSocket clients.
#[derive(Debug, Clone)]
pub enum ServerEvent {
    Output {
        session_id: String,
        offset: u64,
        data_b64: String,
    },
    StateChanged {
        session: SessionSummary,
    },
    SessionsChanged {
        sessions: Vec<SessionSummary>,
        active_session_id: Option<String>,
    },
}

/// Options for spawning a new PTY session.
#[derive(Debug, Clone, Default)]
pub struct CreateSessionOpts {
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub shell: Option<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

/// Result returned by `exec_command`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecResult {
    pub session_id: String,
    pub status: String,
    pub screen: String,
    pub new_output: String,
    pub echo_disabled: bool,
    pub awaiting_user: bool,
    pub reason: Option<String>,
    pub session: SessionSummary,
}

/// Result returned by `read_screen`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadScreenResult {
    pub session_id: String,
    pub screen: String,
    pub redacted: bool,
    pub session: SessionSummary,
}

/// Replay / poll chunk returned to the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyChunk {
    pub session: SessionSummary,
    pub offset: u64,
    pub data_b64: String,
    pub timed_out: bool,
}

struct PtySession {
    id: String,
    title: String,
    cwd: String,
    shell: String,
    cols: u16,
    rows: u16,
    master: Box<dyn MasterPty + Send>,
    slave_path: Option<CString>,
    writer: Box<dyn Write + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
    vt: VtParser,
    raw_ring: VecDeque<u8>,
    total_bytes: u64,
    status: SessionStatus,
    control_mode: ControlMode,
    echo_disabled: bool,
    echo_just_resumed: bool,
    privacy_blindfold: bool,
    blindfold_marker_written: bool,
    blindfold_end_offset: u64,
    pending_suggestion: Option<PendingSuggestion>,
    last_activity_ms: u64,
    notify: Arc<Notify>,
}

impl PtySession {
    fn summary(&self) -> SessionSummary {
        SessionSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            cwd: self.cwd.clone(),
            shell: self.shell.clone(),
            cols: self.cols,
            rows: self.rows,
            status: self.status.clone(),
            control_mode: self.control_mode.clone(),
            echo_disabled: self.echo_disabled,
            echo_just_resumed: self.echo_just_resumed,
            privacy_blindfold: self.privacy_blindfold,
            pending_suggestion: self.pending_suggestion.clone(),
            total_bytes: self.total_bytes,
        }
    }

    fn append_output(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.raw_ring.len() == MAX_RING_BYTES {
                self.raw_ring.pop_front();
            }
            self.raw_ring.push_back(b);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len() as u64);
        if self.privacy_blindfold {
            // True Blindfold: never feed blindfolded bytes into the agent's vt100 buffer.
            self.blindfold_end_offset = self.total_bytes;
            if !self.blindfold_marker_written {
                self.vt
                    .process(b"\r\n[... output hidden during privacy blindfold ...]\r\n");
                self.blindfold_marker_written = true;
            }
        } else {
            self.vt.process(bytes);
        }
        self.last_activity_ms = now_ms();
    }

    /// Refreshes `echo_disabled` from the slave PTY `termios` and returns `true` if changed.
    fn refresh_echo_state(&mut self) -> bool {
        if matches!(self.status, SessionStatus::Exited { .. }) {
            return false;
        }
        let new_echo = detect_echo_disabled(self.slave_path.as_deref());
        if new_echo == self.echo_disabled {
            return false;
        }
        self.echo_disabled = new_echo;
        if new_echo {
            self.echo_just_resumed = false;
            if matches!(self.control_mode, ControlMode::Shared) {
                self.control_mode = ControlMode::AwaitingUser {
                    reason: "Password or secret input detected (ECHO off)".to_string(),
                };
            }
        } else if matches!(self.control_mode, ControlMode::AwaitingUser { .. }) {
            self.echo_just_resumed = true;
            self.control_mode = ControlMode::AwaitingUser {
                reason: "Input received — click 'Done — Resume Agent' when ready".to_string(),
            };
        }
        true
    }

    fn slice_since(&self, after_offset: u64) -> (u64, Vec<u8>) {
        if after_offset >= self.total_bytes {
            return (self.total_bytes, Vec::new());
        }
        let available = self.raw_ring.len() as u64;
        let ring_start = self.total_bytes.saturating_sub(available);
        let effective_start = after_offset.max(ring_start);
        let skip = (effective_start - ring_start) as usize;
        let bytes: Vec<u8> = self.raw_ring.iter().skip(skip).copied().collect();
        (self.total_bytes, bytes)
    }

    fn visible_screen(&self) -> String {
        self.vt.screen().contents()
    }
}

/// Manages multiple live PTY sessions and coordinates user/agent handoff.
#[derive(Clone)]
pub struct PtyManager {
    inner: Arc<PtyManagerInner>,
}

struct PtyManagerInner {
    sessions: RwLock<HashMap<String, Arc<Mutex<PtySession>>>>,
    order: RwLock<Vec<String>>,
    active_session_id: RwLock<Option<String>>,
    next_num: Mutex<u64>,
    broadcast_tx: broadcast::Sender<ServerEvent>,
}

impl PtyManager {
    /// Creates a new `PtyManager` with an internal broadcast channel.
    pub fn new() -> Self {
        let (broadcast_tx, _) = broadcast::channel(512);
        Self {
            inner: Arc::new(PtyManagerInner {
                sessions: RwLock::new(HashMap::new()),
                order: RwLock::new(Vec::new()),
                active_session_id: RwLock::new(None),
                next_num: Mutex::new(1),
                broadcast_tx,
            }),
        }
    }

    /// Subscribes to live output and session-state events.
    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.inner.broadcast_tx.subscribe()
    }

    /// Ensures at least one session exists and returns the active session ID.
    pub async fn ensure_default_session(&self) -> Result<String> {
        if let Some(id) = self.inner.active_session_id.read().await.clone() {
            if self.inner.sessions.read().await.contains_key(&id) {
                return Ok(id);
            }
        }
        let list = self.list_sessions().await;
        if let Some(first) = list.first() {
            *self.inner.active_session_id.write().await = Some(first.id.clone());
            return Ok(first.id.clone());
        }
        let created = self.create_session(CreateSessionOpts::default()).await?;
        Ok(created.id)
    }

    /// Returns summaries of all open sessions in creation order.
    pub async fn list_sessions(&self) -> Vec<SessionSummary> {
        let order = self.inner.order.read().await.clone();
        let sessions = self.inner.sessions.read().await;
        let mut out = Vec::with_capacity(order.len());
        for id in order {
            if let Some(arc) = sessions.get(&id) {
                if let Ok(mut guard) = arc.lock() {
                    guard.refresh_echo_state();
                    out.push(guard.summary());
                }
            }
        }
        out
    }

    /// Returns the currently active session ID, if any.
    pub async fn active_session_id(&self) -> Option<String> {
        self.inner.active_session_id.read().await.clone()
    }

    /// Sets the active session ID if it exists.
    pub async fn set_active_session(&self, session_id: &str) -> Result<SessionSummary> {
        let arc = self.get_session_arc(session_id).await?;
        let summary = arc
            .lock()
            .map_err(|_| anyhow!("session lock poisoned"))?
            .summary();
        *self.inner.active_session_id.write().await = Some(session_id.to_string());
        self.emit_sessions_changed().await;
        Ok(summary)
    }

    /// Spawns a new PTY session and starts its background reader thread.
    pub async fn create_session(&self, opts: CreateSessionOpts) -> Result<SessionSummary> {
        let num = {
            let mut n = self
                .inner
                .next_num
                .lock()
                .map_err(|_| anyhow!("counter lock poisoned"))?;
            let cur = *n;
            *n += 1;
            cur
        };
        let id = format!("term-{num}");
        let title = opts
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Terminal {num}"));
        let cols = opts.cols.unwrap_or(DEFAULT_COLS).max(20);
        let rows = opts.rows.unwrap_or(DEFAULT_ROWS).max(6);
        let shell = opts
            .shell
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(default_shell);
        let cwd = resolve_cwd(opts.cwd.as_deref());

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open PTY pair")?;

        let mut cmd = CommandBuilder::new(&shell);
        if shell.ends_with("zsh") || shell.ends_with("bash") {
            cmd.arg("-l");
        }
        cmd.cwd(&cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("ANTIGRAVITY_TERMINAL", "1");
        cmd.env("ANTIGRAVITY_TERMINAL_SESSION", &id);

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn shell `{shell}`"))?;
        // Drop slave immediately so child exit sends EOF to master reader.
        drop(pair.slave);

        let slave_path = resolve_slave_path(&*pair.master);
        let reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;

        let notify = Arc::new(Notify::new());
        let session = PtySession {
            id: id.clone(),
            title,
            cwd,
            shell,
            cols,
            rows,
            master: pair.master,
            slave_path,
            writer,
            child: Some(child),
            vt: VtParser::new(rows, cols, DEFAULT_SCROLLBACK),
            raw_ring: VecDeque::with_capacity(MAX_RING_BYTES.min(64 * 1024)),
            total_bytes: 0,
            status: SessionStatus::Running,
            control_mode: ControlMode::Shared,
            echo_disabled: false,
            echo_just_resumed: false,
            privacy_blindfold: false,
            blindfold_marker_written: false,
            blindfold_end_offset: 0,
            pending_suggestion: None,
            last_activity_ms: now_ms(),
            notify: Arc::clone(&notify),
        };
        let summary = session.summary();
        let session_arc = Arc::new(Mutex::new(session));

        {
            let mut sessions = self.inner.sessions.write().await;
            sessions.insert(id.clone(), Arc::clone(&session_arc));
        }
        {
            let mut order = self.inner.order.write().await;
            order.push(id.clone());
        }
        *self.inner.active_session_id.write().await = Some(id.clone());

        self.spawn_reader_thread(id.clone(), reader, session_arc, notify);
        self.emit_sessions_changed().await;

        Ok(summary)
    }

    fn spawn_reader_thread(
        &self,
        session_id: String,
        mut reader: Box<dyn Read + Send>,
        session_arc: Arc<Mutex<PtySession>>,
        notify: Arc<Notify>,
    ) {
        let tx = self.inner.broadcast_tx.clone();
        std::thread::Builder::new()
            .name(format!("pty-reader-{session_id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = &buf[..n];
                            let mut state_changed: Option<SessionSummary> = None;
                            let offset = {
                                let Ok(mut guard) = session_arc.lock() else {
                                    break;
                                };
                                guard.append_output(chunk);
                                if guard.refresh_echo_state() {
                                    state_changed = Some(guard.summary());
                                }
                                guard.total_bytes
                            };
                            notify.notify_waiters();
                            let _ = tx.send(ServerEvent::Output {
                                session_id: session_id.clone(),
                                offset,
                                data_b64: BASE64.encode(chunk),
                            });
                            if let Some(summary) = state_changed {
                                let _ = tx.send(ServerEvent::StateChanged { session: summary });
                            }
                        }
                        Err(err) => {
                            debug!(%session_id, error = %err, "PTY reader stopped");
                            break;
                        }
                    }
                }

                // Reap child exit code and broadcast Exited state.
                let summary = if let Ok(mut guard) = session_arc.lock() {
                    let exit_code = guard
                        .child
                        .as_mut()
                        .and_then(|c| c.wait().ok())
                        .map(|s| s.exit_code() as i32);
                    guard.status = SessionStatus::Exited { code: exit_code };
                    guard.echo_disabled = false;
                    Some(guard.summary())
                } else {
                    None
                };
                notify.notify_waiters();
                if let Some(summary) = summary {
                    let _ = tx.send(ServerEvent::StateChanged { session: summary });
                }
            })
            .ok();
    }

    /// Writes raw user keystrokes directly to the PTY, bypassing `UserOnly` and never logging bytes.
    pub async fn write_user_bytes(&self, session_id: &str, bytes: &[u8]) -> Result<()> {
        let arc = self.get_session_arc(session_id).await?;
        let state_event = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            if matches!(guard.status, SessionStatus::Exited { .. }) {
                bail!("session `{session_id}` has exited");
            }
            guard.writer.write_all(bytes)?;
            guard.writer.flush()?;
            guard.last_activity_ms = now_ms();
            if guard.refresh_echo_state() {
                Some(guard.summary())
            } else {
                None
            }
        };
        if let Some(summary) = state_event {
            let _ = self
                .inner
                .broadcast_tx
                .send(ServerEvent::StateChanged { session: summary });
        }
        Ok(())
    }

    /// Writes agent input if the session is in `Shared` mode and not currently in `ECHO`-off state.
    pub async fn write_agent_bytes(&self, session_id: &str, bytes: &[u8]) -> Result<()> {
        let arc = self.get_session_arc(session_id).await?;
        let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
        if matches!(guard.status, SessionStatus::Exited { .. }) {
            bail!("session `{session_id}` has exited");
        }
        match &guard.control_mode {
            ControlMode::UserOnly => {
                bail!("session `{session_id}` is locked in user_only mode")
            }
            ControlMode::AwaitingUser { reason } => {
                bail!("session `{session_id}` is awaiting user input: {reason}")
            }
            ControlMode::Shared => {}
        }
        if detect_echo_disabled(guard.slave_path.as_deref()) {
            guard.echo_disabled = true;
            guard.control_mode = ControlMode::AwaitingUser {
                reason: "PTY ECHO is disabled (password/secret prompt)".to_string(),
            };
            let summary = guard.summary();
            let _ = self
                .inner
                .broadcast_tx
                .send(ServerEvent::StateChanged { session: summary });
            bail!("PTY ECHO is disabled; waiting for user input");
        }
        guard.writer.write_all(bytes)?;
        guard.writer.flush()?;
        guard.last_activity_ms = now_ms();
        Ok(())
    }

    /// Resizes the PTY and its virtual terminal screen.
    pub async fn resize_session(&self, session_id: &str, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.clamp(10, 400);
        let rows = rows.clamp(4, 200);
        let arc = self.get_session_arc(session_id).await?;
        let summary = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
            guard.vt.set_size(rows, cols);
            guard.cols = cols;
            guard.rows = rows;
            guard.summary()
        };
        let _ = self
            .inner
            .broadcast_tx
            .send(ServerEvent::StateChanged { session: summary });
        Ok(())
    }

    /// Returns buffered bytes for initial UI attach from `after_offset` (or full ring if 0).
    pub async fn get_replay(&self, session_id: &str, after_offset: u64) -> Result<PtyChunk> {
        let arc = self.get_session_arc(session_id).await?;
        let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
        let (offset, bytes) = guard.slice_since(after_offset);
        Ok(PtyChunk {
            session: guard.summary(),
            offset,
            data_b64: BASE64.encode(&bytes),
            timed_out: false,
        })
    }

    /// Long-polls for new PTY bytes beyond `after_offset` up to `timeout_ms`.
    pub async fn poll_output(
        &self,
        session_id: &str,
        after_offset: u64,
        timeout_ms: u64,
    ) -> Result<PtyChunk> {
        let arc = self.get_session_arc(session_id).await?;
        let notify = {
            let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            if guard.total_bytes > after_offset || matches!(guard.status, SessionStatus::Exited { .. })
            {
                let (offset, bytes) = guard.slice_since(after_offset);
                return Ok(PtyChunk {
                    session: guard.summary(),
                    offset,
                    data_b64: BASE64.encode(&bytes),
                    timed_out: false,
                });
            }
            Arc::clone(&guard.notify)
        };

        let wait_dur = Duration::from_millis(timeout_ms.clamp(200, 30_000));
        let notified = tokio::time::timeout(wait_dur, notify.notified()).await;

        let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
        let (offset, bytes) = guard.slice_since(after_offset);
        Ok(PtyChunk {
            session: guard.summary(),
            offset,
            data_b64: BASE64.encode(&bytes),
            timed_out: notified.is_err() && bytes.is_empty(),
        })
    }

    /// Reads the clean parsed VT100 screen, redacting if `privacy_blindfold` is enabled.
    pub async fn read_screen(&self, session_id: &str) -> Result<ReadScreenResult> {
        let arc = self.get_session_arc(session_id).await?;
        let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
        guard.refresh_echo_state();
        let summary = guard.summary();
        if guard.privacy_blindfold {
            return Ok(ReadScreenResult {
                session_id: session_id.to_string(),
                screen: "[REDACTED — session privacy blindfold is enabled by user]".to_string(),
                redacted: true,
                session: summary,
            });
        }
        Ok(ReadScreenResult {
            session_id: session_id.to_string(),
            screen: guard.visible_screen(),
            redacted: false,
            session: summary,
        })
    }

    /// Executes a command in the session and waits for idle settle, prompt detection, or timeout.
    pub async fn exec_command(
        &self,
        session_id: &str,
        command: &str,
        timeout_ms: u64,
        idle_ms: u64,
        expect_pattern: Option<&str>,
    ) -> Result<ExecResult> {
        let arc = self.get_session_arc(session_id).await?;
        let start_offset = {
            let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.total_bytes
        };

        let mut payload = command.as_bytes().to_vec();
        if !payload.ends_with(b"\r") && !payload.ends_with(b"\n") {
            payload.push(b'\r');
        }
        self.write_agent_bytes(session_id, &payload).await?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(250, 120_000));
        let settle = Duration::from_millis(idle_ms.clamp(150, 10_000));
        let mut last_seen_bytes = start_offset;
        let mut last_change = Instant::now();

        loop {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let mut state_event: Option<SessionSummary> = None;
            let decision = {
                let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
                let prev_echo = guard.echo_disabled;
                if guard.refresh_echo_state() {
                    state_event = Some(guard.summary());
                }
                let echo_off = guard.echo_disabled;
                let _ = prev_echo;

                if guard.total_bytes > last_seen_bytes {
                    last_seen_bytes = guard.total_bytes;
                    last_change = Instant::now();
                }

                let screen = if guard.privacy_blindfold {
                    "[REDACTED — privacy blindfold active]".to_string()
                } else {
                    guard.visible_screen()
                };
                let safe_start = start_offset.max(guard.blindfold_end_offset);
                let (_, raw_delta) = guard.slice_since(safe_start);
                let delta_text = if guard.privacy_blindfold {
                    "[REDACTED]".to_string()
                } else {
                    strip_ansi_basic(&raw_delta)
                };

                if echo_off || (!guard.privacy_blindfold && looks_like_password_prompt(&screen)) {
                    let reason = if echo_off {
                        "Password or secret input detected (PTY ECHO disabled)".to_string()
                    } else {
                        "Interactive password/passphrase prompt detected".to_string()
                    };
                    guard.control_mode = ControlMode::AwaitingUser {
                        reason: reason.clone(),
                    };
                    let summary = guard.summary();
                    state_event = Some(summary.clone());
                    Some(ExecResult {
                        session_id: session_id.to_string(),
                        status: "awaiting_user".to_string(),
                        screen,
                        new_output: delta_text,
                        echo_disabled: echo_off,
                        awaiting_user: true,
                        reason: Some(reason),
                        session: summary,
                    })
                } else if matches!(guard.status, SessionStatus::Exited { .. }) {
                    Some(ExecResult {
                        session_id: session_id.to_string(),
                        status: "exited".to_string(),
                        screen,
                        new_output: delta_text,
                        echo_disabled: echo_off,
                        awaiting_user: false,
                        reason: None,
                        session: guard.summary(),
                    })
                } else if let Some(pat) = expect_pattern {
                    if !pat.is_empty() && (screen.contains(pat) || delta_text.contains(pat)) {
                        Some(ExecResult {
                            session_id: session_id.to_string(),
                            status: "matched".to_string(),
                            screen,
                            new_output: delta_text,
                            echo_disabled: echo_off,
                            awaiting_user: false,
                            reason: None,
                            session: guard.summary(),
                        })
                    } else {
                        None
                    }
                } else if guard.total_bytes > start_offset && last_change.elapsed() >= settle {
                    Some(ExecResult {
                        session_id: session_id.to_string(),
                        status: "settled".to_string(),
                        screen,
                        new_output: delta_text,
                        echo_disabled: echo_off,
                        awaiting_user: false,
                        reason: None,
                        session: guard.summary(),
                    })
                } else if Instant::now() >= deadline {
                    Some(ExecResult {
                        session_id: session_id.to_string(),
                        status: "timeout".to_string(),
                        screen,
                        new_output: delta_text,
                        echo_disabled: echo_off,
                        awaiting_user: false,
                        reason: Some("Command still running or waiting for input".to_string()),
                        session: guard.summary(),
                    })
                } else {
                    None
                }
            };

            if let Some(summary) = state_event {
                let _ = self
                    .inner
                    .broadcast_tx
                    .send(ServerEvent::StateChanged { session: summary });
            }
            if let Some(res) = decision {
                return Ok(res);
            }
        }
    }

    /// Pauses agent writes and marks the session as awaiting user interaction.
    pub async fn request_user(&self, session_id: &str, reason: &str) -> Result<SessionSummary> {
        let arc = self.get_session_arc(session_id).await?;
        let summary = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.control_mode = ControlMode::AwaitingUser {
                reason: reason.to_string(),
            };
            guard.summary()
        };
        *self.inner.active_session_id.write().await = Some(session_id.to_string());
        let _ = self.inner.broadcast_tx.send(ServerEvent::StateChanged {
            session: summary.clone(),
        });
        self.emit_sessions_changed().await;
        Ok(summary)
    }

    /// Updates control mode (`shared` / `user_only`) and/or `privacy_blindfold`.
    pub async fn set_control(
        &self,
        session_id: &str,
        mode: Option<&str>,
        privacy_blindfold: Option<bool>,
    ) -> Result<SessionSummary> {
        let arc = self.get_session_arc(session_id).await?;
        let summary = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            if let Some(m) = mode {
                match m {
                    "shared" => {
                        guard.control_mode = ControlMode::Shared;
                        guard.echo_just_resumed = false;
                    }
                    "user_only" => {
                        guard.control_mode = ControlMode::UserOnly;
                        guard.echo_just_resumed = false;
                    }
                    other => bail!("unsupported control mode: {other}"),
                }
            }
            if let Some(blindfold) = privacy_blindfold {
                if blindfold != guard.privacy_blindfold {
                    guard.privacy_blindfold = blindfold;
                    guard.blindfold_marker_written = false;
                    guard.blindfold_end_offset = guard.total_bytes;
                }
            }
            guard.summary()
        };
        let _ = self.inner.broadcast_tx.send(ServerEvent::StateChanged {
            session: summary.clone(),
        });
        Ok(summary)
    }

    /// Stages a suggested command banner on the session for user Run/Insert/Dismiss approval.
    pub async fn suggest_command(
        &self,
        session_id: &str,
        command: &str,
        explanation: Option<&str>,
    ) -> Result<SessionSummary> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            bail!("command cannot be empty");
        }
        let arc = self.get_session_arc(session_id).await?;
        let summary = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.pending_suggestion = Some(PendingSuggestion {
                id: Uuid::new_v4().simple().to_string()[..10].to_string(),
                session_id: session_id.to_string(),
                command: trimmed.to_string(),
                explanation: explanation.unwrap_or("").trim().to_string(),
            });
            guard.summary()
        };
        *self.inner.active_session_id.write().await = Some(session_id.to_string());
        let _ = self.inner.broadcast_tx.send(ServerEvent::StateChanged {
            session: summary.clone(),
        });
        Ok(summary)
    }

    /// Accepts the pending suggestion, clearing it and optionally executing (`\r`) or inserting.
    pub async fn accept_suggestion(
        &self,
        session_id: &str,
        execute: bool,
    ) -> Result<(SessionSummary, Option<String>)> {
        let arc = self.get_session_arc(session_id).await?;
        let suggestion = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.pending_suggestion.take()
        };
        let Some(sugg) = suggestion else {
            let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            return Ok((guard.summary(), None));
        };

        let mut payload = sugg.command.as_bytes().to_vec();
        if execute && !payload.ends_with(b"\r") && !payload.ends_with(b"\n") {
            payload.push(b'\r');
        }
        self.write_user_bytes(session_id, &payload).await?;

        let summary = {
            let guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.summary()
        };
        let _ = self.inner.broadcast_tx.send(ServerEvent::StateChanged {
            session: summary.clone(),
        });
        Ok((summary, Some(sugg.command)))
    }

    /// Clears any pending suggested command without sending bytes to the PTY.
    pub async fn dismiss_suggestion(&self, session_id: &str) -> Result<SessionSummary> {
        let arc = self.get_session_arc(session_id).await?;
        let summary = {
            let mut guard = arc.lock().map_err(|_| anyhow!("session lock poisoned"))?;
            guard.pending_suggestion = None;
            guard.summary()
        };
        let _ = self.inner.broadcast_tx.send(ServerEvent::StateChanged {
            session: summary.clone(),
        });
        Ok(summary)
    }

    /// Closes a session, kills its child process if still running, and updates active tab.
    pub async fn close_session(&self, session_id: &str) -> Result<Option<String>> {
        let removed = {
            let mut sessions = self.inner.sessions.write().await;
            sessions.remove(session_id)
        };
        let Some(arc) = removed else {
            bail!("session `{session_id}` not found");
        };

        if let Ok(mut guard) = arc.lock() {
            if let Some(child) = guard.child.as_mut() {
                if let Err(err) = child.kill() {
                    warn!(%session_id, error = %err, "failed to kill child process");
                }
            }
        }

        {
            let mut order = self.inner.order.write().await;
            order.retain(|id| id != session_id);
        }

        let remaining_first = self.inner.order.read().await.first().cloned();
        {
            let mut active = self.inner.active_session_id.write().await;
            if active.as_deref() == Some(session_id) {
                *active = remaining_first.clone();
            }
        }
        let new_active = self.inner.active_session_id.read().await.clone();
        self.emit_sessions_changed().await;
        Ok(new_active)
    }

    /// Terminates all open PTY child processes cleanly (used on server shutdown).
    pub async fn shutdown_all(&self) {
        let arcs: Vec<Arc<Mutex<PtySession>>> = {
            let mut sessions = self.inner.sessions.write().await;
            sessions.drain().map(|(_, v)| v).collect()
        };
        self.inner.order.write().await.clear();
        *self.inner.active_session_id.write().await = None;
        for arc in arcs {
            if let Ok(mut guard) = arc.lock() {
                if let Some(child) = guard.child.as_mut() {
                    let _ = child.kill();
                }
            }
        }
    }

    async fn get_session_arc(&self, session_id: &str) -> Result<Arc<Mutex<PtySession>>> {
        self.inner
            .sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| anyhow!("session `{session_id}` not found"))
    }

    async fn emit_sessions_changed(&self) {
        let sessions = self.list_sessions().await;
        let active_session_id = self.active_session_id().await;
        let _ = self.inner.broadcast_tx.send(ServerEvent::SessionsChanged {
            sessions,
            active_session_id,
        });
    }
}

/// Resolves the slave TTY device path from the PTY master fd.
#[cfg(target_os = "macos")]
fn resolve_slave_path(master: &dyn MasterPty) -> Option<CString> {
    let fd = master.as_raw_fd()?;
    let mut buf = [0 as libc::c_char; 128];
    // SAFETY: `fd` is a valid PTY master descriptor and `buf` is 128 bytes as required by `TIOCPTYGNAME`.
    let rc = unsafe { libc::ioctl(fd, libc::TIOCPTYGNAME as libc::c_ulong, buf.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `TIOCPTYGNAME` writes a NUL-terminated slave TTY path into `buf`.
    Some(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_owned())
}

/// Resolves the slave TTY device path from the PTY master fd on non-macOS Unix.
#[cfg(all(unix, not(target_os = "macos")))]
fn resolve_slave_path(master: &dyn MasterPty) -> Option<CString> {
    let fd = master.as_raw_fd()?;
    let mut buf = [0 as libc::c_char; 128];
    // SAFETY: `fd` is a valid PTY master descriptor and `buf` is `buf.len()` bytes.
    let rc = unsafe { libc::ptsname_r(fd, buf.as_mut_ptr(), buf.len()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `ptsname_r` writes a NUL-terminated slave TTY path into `buf`.
    Some(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_owned())
}

#[cfg(not(unix))]
fn resolve_slave_path(_master: &dyn MasterPty) -> Option<CString> {
    None
}

/// Checks OS-level slave `termios` `ECHO` and `ICANON` flags to detect password/secret prompts.
///
/// Checking `ICANON != 0 && ECHO == 0` avoids false positives from interactive shell line
/// editors (`libedit`/`readline`/`zle`) and full-screen TUIs, which run in raw mode (`ICANON == 0`).
#[cfg(unix)]
fn detect_echo_disabled(slave_path: Option<&CStr>) -> bool {
    let Some(path) = slave_path else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated device path; opened transiently with `O_NONBLOCK`
    // and closed immediately so slave EOF semantics on child exit are preserved.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_NOCTTY | libc::O_NONBLOCK) };
    if fd < 0 {
        return false;
    }
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `fd` is a valid open TTY file descriptor.
    let rc = unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) };
    // SAFETY: close `fd` immediately regardless of `tcgetattr` outcome.
    unsafe { libc::close(fd) };
    if rc != 0 {
        return false;
    }
    // SAFETY: `tcgetattr` succeeded and initialized `termios`.
    let termios = unsafe { termios.assume_init() };
    (termios.c_lflag & libc::ECHO) == 0 && (termios.c_lflag & libc::ICANON) != 0
}

#[cfg(not(unix))]
fn detect_echo_disabled(_slave_path: Option<&CStr>) -> bool {
    false
}

/// Heuristic fallback for prompts that request secrets before toggling `ECHO`.
pub fn looks_like_password_prompt(screen_text: &str) -> bool {
    let Some(last_line) = screen_text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
    else {
        return false;
    };
    let lower = last_line.to_ascii_lowercase();
    let patterns = [
        "password:",
        "password for",
        "[sudo] password",
        "enter passphrase",
        "passphrase for",
        "enter pin",
        "verification code:",
        "one-time password",
        "otp:",
    ];
    patterns.iter().any(|p| lower.contains(p))
}

fn strip_ansi_basic(bytes: &[u8]) -> String {
    let mut parser = VtParser::new(80, 160, 1000);
    parser.process(bytes);
    parser.screen().contents()
}

fn default_shell() -> String {
    if let Ok(sh) = std::env::var("SHELL") {
        if !sh.trim().is_empty() && Path::new(&sh).exists() {
            return sh;
        }
    }
    for candidate in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
        if Path::new(candidate).exists() {
            return candidate.to_string();
        }
    }
    "/bin/sh".to_string()
}

fn resolve_cwd(requested: Option<&str>) -> String {
    if let Some(dir) = requested {
        let p = Path::new(dir);
        if p.is_dir() {
            return p.to_string_lossy().into_owned();
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if Path::new(&home).is_dir() {
            return home;
        }
    }
    if let Ok(cur) = std::env::current_dir() {
        return cur.to_string_lossy().into_owned();
    }
    "/".to_string()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
