import '@xterm/xterm/css/xterm.css';
import './styles.css';

import {
  App,
  applyDocumentTheme,
  applyHostStyleVariables,
} from '@modelcontextprotocol/ext-apps';
import { FitAddon } from '@xterm/addon-fit';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Terminal, type ITheme } from '@xterm/xterm';

type ControlMode =
  | { kind: 'shared' }
  | { kind: 'user_only' }
  | { kind: 'awaiting_user'; reason: string };

type SessionStatus =
  | { kind: 'running' }
  | { kind: 'exited'; code?: number | null };

interface SessionSummary {
  id: string;
  title: string;
  cwd: string;
  shell: string;
  cols: number;
  rows: number;
  status: SessionStatus;
  controlMode: ControlMode;
  echoDisabled: boolean;
  privacyBlindfold: boolean;
  totalBytes: number;
}

interface BootstrapResult {
  wsUrl: string;
  wsToken: string;
  activeSessionId: string;
  sessions: SessionSummary[];
}

interface AttachResult {
  session: SessionSummary;
  offset: number;
  dataB64: string;
}

interface PollResult {
  session: SessionSummary;
  offset: number;
  dataB64: string;
  timedOut: boolean;
}

const DARK_XTERM_THEME: ITheme = {
  background: '#121417',
  foreground: '#e6edf3',
  cursor: '#58a6ff',
  cursorAccent: '#121417',
  selectionBackground: 'rgba(88, 166, 255, 0.30)',
  black: '#484f58',
  red: '#ff7b72',
  green: '#3fb950',
  yellow: '#d29922',
  blue: '#58a6ff',
  magenta: '#bc8cff',
  cyan: '#39c5cf',
  white: '#b1bac4',
  brightBlack: '#6e7681',
  brightRed: '#ffa198',
  brightGreen: '#56d364',
  brightYellow: '#e3b341',
  brightBlue: '#79c0ff',
  brightMagenta: '#d2a8ff',
  brightCyan: '#56d4dd',
  brightWhite: '#f0f6fc',
};

const LIGHT_XTERM_THEME: ITheme = {
  background: '#ffffff',
  foreground: '#1f2328',
  cursor: '#0969da',
  cursorAccent: '#ffffff',
  selectionBackground: 'rgba(9, 105, 218, 0.22)',
  black: '#24292f',
  red: '#cf222e',
  green: '#116329',
  yellow: '#4d2d00',
  blue: '#0969da',
  magenta: '#8250df',
  cyan: '#1b7c83',
  white: '#6e7781',
  brightBlack: '#57606a',
  brightRed: '#a40e26',
  brightGreen: '#1a7f37',
  brightYellow: '#633c01',
  brightBlue: '#218bff',
  brightMagenta: '#a475f9',
  brightCyan: '#3192aa',
  brightWhite: '#8c959f',
};

function encodeBase64Utf8(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

function decodeBase64Bytes(b64: string): Uint8Array {
  if (!b64) return new Uint8Array(0);
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function normalizeControlMode(raw: unknown): ControlMode {
  if (!raw || typeof raw !== 'object') return { kind: 'shared' };
  const rec = raw as Record<string, unknown>;
  const kind = String(rec.kind ?? 'shared');
  if (kind === 'user_only') return { kind: 'user_only' };
  if (kind === 'awaiting_user') {
    return {
      kind: 'awaiting_user',
      reason: String(rec.reason ?? 'Interactive input requested'),
    };
  }
  return { kind: 'shared' };
}

function normalizeStatus(raw: unknown): SessionStatus {
  if (!raw || typeof raw !== 'object') return { kind: 'running' };
  const rec = raw as Record<string, unknown>;
  if (rec.kind === 'exited') {
    return {
      kind: 'exited',
      code: typeof rec.code === 'number' ? rec.code : null,
    };
  }
  return { kind: 'running' };
}

function normalizeSession(raw: unknown): SessionSummary | null {
  if (!raw || typeof raw !== 'object') return null;
  const rec = raw as Record<string, unknown>;
  if (typeof rec.id !== 'string') return null;
  return {
    id: rec.id,
    title: typeof rec.title === 'string' ? rec.title : rec.id,
    cwd: typeof rec.cwd === 'string' ? rec.cwd : '',
    shell: typeof rec.shell === 'string' ? rec.shell : '',
    cols: typeof rec.cols === 'number' ? rec.cols : 100,
    rows: typeof rec.rows === 'number' ? rec.rows : 30,
    status: normalizeStatus(rec.status),
    controlMode: normalizeControlMode(rec.controlMode),
    echoDisabled: Boolean(rec.echoDisabled),
    privacyBlindfold: Boolean(rec.privacyBlindfold),
    totalBytes: typeof rec.totalBytes === 'number' ? rec.totalBytes : 0,
  };
}

function extractStructured<T>(res: unknown): T | null {
  if (!res || typeof res !== 'object') return null;
  const r = res as Record<string, unknown>;
  if (r.structuredContent && typeof r.structuredContent === 'object') {
    return r.structuredContent as T;
  }
  return null;
}

const appRoot = document.getElementById('app');
if (!appRoot) {
  throw new Error('#app element missing');
}

appRoot.innerHTML = `
  <div class="shell-root">
    <div class="header-bar">
      <div class="tabs-area" id="tabs-area"></div>
      <div class="controls-area">
        <span class="badge mcp" id="transport-badge" title="Transport mode">MCP</span>
        <span class="badge private hidden" id="private-badge" title="Keystrokes hidden from agent">🔒 Private Input</span>
        <button class="icon-btn" id="control-btn" type="button" title="Toggle between Shared and User Only mode">Shared</button>
        <button class="icon-btn" id="blindfold-btn" type="button" title="Redact terminal_read output from the agent">Blindfold</button>
        <button class="icon-btn" id="send-selection-btn" type="button" title="Attach selected terminal text to chat context">Send Selection</button>
        <button class="icon-btn primary" id="resume-btn" type="button" title="Hand control back to the agent and notify chat">Done — Resume Agent</button>
      </div>
    </div>
    <div class="handoff-banner hidden" id="handoff-banner">
      <div class="handoff-text">
        <span id="handoff-label">Waiting for your input in the terminal.</span>
      </div>
      <button class="icon-btn primary" id="banner-resume-btn" type="button">Done — Resume Agent</button>
    </div>
    <div class="terminal-stage" id="terminal-stage">
      <div id="terminal-container"></div>
    </div>
  </div>
`;

const tabsArea = document.getElementById('tabs-area') as HTMLDivElement;
const transportBadge = document.getElementById('transport-badge') as HTMLSpanElement;
const privateBadge = document.getElementById('private-badge') as HTMLSpanElement;
const controlBtn = document.getElementById('control-btn') as HTMLButtonElement;
const blindfoldBtn = document.getElementById('blindfold-btn') as HTMLButtonElement;
const sendSelectionBtn = document.getElementById('send-selection-btn') as HTMLButtonElement;
const resumeBtn = document.getElementById('resume-btn') as HTMLButtonElement;
const handoffBanner = document.getElementById('handoff-banner') as HTMLDivElement;
const handoffLabel = document.getElementById('handoff-label') as HTMLSpanElement;
const bannerResumeBtn = document.getElementById('banner-resume-btn') as HTMLButtonElement;
const terminalStage = document.getElementById('terminal-stage') as HTMLDivElement;
const terminalContainer = document.getElementById('terminal-container') as HTMLDivElement;

const term = new Terminal({
  cursorBlink: true,
  fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
  fontSize: 13,
  lineHeight: 1.25,
  scrollback: 5000,
  theme: DARK_XTERM_THEME,
});

const fitAddon = new FitAddon();
term.loadAddon(fitAddon);
term.loadAddon(new WebLinksAddon());
term.open(terminalContainer);

let sessions: SessionSummary[] = [];
let activeSessionId: string | null = null;
const sessionOffsets = new Map<string, number>();

let wsUrl: string | null = null;
let wsToken: string | null = null;
let ws: WebSocket | null = null;
let wsConnected = false;
let wsReconnectDelay = 400;
let wsReconnectTimer: number | null = null;
let pollLoopRunning = false;
let currentTheme: 'light' | 'dark' = 'dark';

function resolveTheme(themeStr?: string): 'light' | 'dark' {
  return themeStr === 'light' ? 'light' : 'dark';
}

function applyThemeToTerminal(themeStr?: string): void {
  const resolved = resolveTheme(themeStr);
  currentTheme = resolved;
  const isLight = resolved === 'light';
  const baseTheme = isLight ? LIGHT_XTERM_THEME : DARK_XTERM_THEME;
  const computed = getComputedStyle(document.documentElement);
  const bg = computed.getPropertyValue('--color-background-primary').trim();
  const fg = computed.getPropertyValue('--color-text-primary').trim();
  term.options.theme = {
    ...baseTheme,
    background: bg || baseTheme.background,
    foreground: fg || baseTheme.foreground,
  };
}

function currentSession(): SessionSummary | undefined {
  return sessions.find((s) => s.id === activeSessionId);
}

function renderState(): void {
  tabsArea.innerHTML = '';
  for (const s of sessions) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tab-btn${s.id === activeSessionId ? ' active' : ''}`;
    btn.title = s.cwd ? `${s.title} (${s.cwd})` : s.title;
    btn.addEventListener('click', () => {
      void switchSession(s.id);
    });

    const dot = document.createElement('span');
    dot.className = 'tab-dot';
    if (s.status.kind === 'exited') {
      dot.classList.add('exited');
    } else if (s.controlMode.kind === 'awaiting_user' || s.echoDisabled) {
      dot.classList.add('awaiting');
    }

    const label = document.createElement('span');
    label.textContent = s.title || s.id;

    btn.appendChild(dot);
    btn.appendChild(label);

    if (sessions.length > 1) {
      const close = document.createElement('span');
      close.className = 'tab-close';
      close.textContent = '×';
      close.title = 'Close session';
      close.addEventListener('click', (ev) => {
        ev.stopPropagation();
        void closeSession(s.id);
      });
      btn.appendChild(close);
    }

    tabsArea.appendChild(btn);
  }

  const addBtn = document.createElement('button');
  addBtn.type = 'button';
  addBtn.className = 'icon-btn';
  addBtn.textContent = '+';
  addBtn.title = 'New terminal tab';
  addBtn.addEventListener('click', () => {
    void createSession();
  });
  tabsArea.appendChild(addBtn);

  transportBadge.textContent = wsConnected ? 'WS' : 'MCP';
  transportBadge.className = `badge ${wsConnected ? 'ws' : 'mcp'}`;

  const active = currentSession();
  const isPrivate = Boolean(active && (active.echoDisabled || active.privacyBlindfold));
  privateBadge.classList.toggle('hidden', !isPrivate);

  if (!active) {
    controlBtn.textContent = 'Shared';
    controlBtn.className = 'icon-btn';
    blindfoldBtn.className = 'icon-btn';
    handoffBanner.classList.add('hidden');
    return;
  }

  if (active.controlMode.kind === 'user_only') {
    controlBtn.textContent = 'User Only';
    controlBtn.className = 'icon-btn active-warn';
  } else if (active.controlMode.kind === 'awaiting_user') {
    controlBtn.textContent = 'Awaiting You';
    controlBtn.className = 'icon-btn active-warn';
  } else {
    controlBtn.textContent = 'Shared';
    controlBtn.className = 'icon-btn';
  }

  blindfoldBtn.textContent = active.privacyBlindfold ? '🔒 Blindfolded' : 'Blindfold';
  blindfoldBtn.className = active.privacyBlindfold ? 'icon-btn active-danger' : 'icon-btn';

  const showHandoff = active.echoDisabled || active.controlMode.kind === 'awaiting_user';
  handoffBanner.classList.toggle('hidden', !showHandoff);
  if (showHandoff) {
    if (active.echoDisabled) {
      handoffLabel.textContent =
        '🔒 Private input mode (ECHO off — password/secret prompt). Your typing is hidden from the agent.';
    } else if (active.controlMode.kind === 'awaiting_user') {
      handoffLabel.textContent = `⏸ ${active.controlMode.reason}`;
    }
  }
}

function upsertSession(updated: SessionSummary): void {
  const idx = sessions.findIndex((s) => s.id === updated.id);
  if (idx >= 0) {
    sessions[idx] = updated;
  } else {
    sessions.push(updated);
  }
  renderState();
}

function writeReplayOrChunk(sessionId: string, offset: number, dataB64: string, resetTerminal: boolean): void {
  if (sessionId !== activeSessionId) return;
  if (resetTerminal) {
    term.reset();
  }
  const bytes = decodeBase64Bytes(dataB64);
  if (bytes.length > 0) {
    term.write(bytes);
  }
  sessionOffsets.set(sessionId, offset);
}

const app = new App({ name: 'Antigravity Terminal', version: '0.1.0' }, {});

app.ontoolinput = () => {
  // Initial render already shows terminal container cleanly.
};

app.ontoolresult = (result) => {
  const payload = extractStructured<{
    activeSessionId?: string;
    sessions?: unknown[];
  }>(result);
  if (!payload) return;
  if (Array.isArray(payload.sessions)) {
    const parsed = payload.sessions
      .map(normalizeSession)
      .filter((s): s is SessionSummary => s !== null);
    if (parsed.length > 0) {
      sessions = parsed;
    }
  }
  if (typeof payload.activeSessionId === 'string' && payload.activeSessionId !== activeSessionId) {
    void switchSession(payload.activeSessionId);
  } else {
    renderState();
  }
};

app.onhostcontextchanged = (ctx) => {
  if (ctx.theme) {
    applyDocumentTheme(ctx.theme);
  }
  if (ctx.styles?.variables) {
    applyHostStyleVariables(ctx.styles.variables);
  }
  applyThemeToTerminal(ctx.theme ?? currentTheme);
  scheduleFit();
};

async function attachSession(sessionId: string): Promise<void> {
  activeSessionId = sessionId;
  renderState();

  const res = await app.callServerTool({
    name: 'app_pty_attach',
    arguments: { sessionId },
  });
  const payload = extractStructured<AttachResult>(res);
  if (!payload) return;
  const s = normalizeSession(payload.session);
  if (s) upsertSession(s);
  writeReplayOrChunk(sessionId, payload.offset, payload.dataB64, true);

  if (wsConnected && ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: 'attach', sessionId }));
  }

  fitAndNotifyResize();
  term.focus();
}

async function switchSession(sessionId: string): Promise<void> {
  if (activeSessionId === sessionId && sessionOffsets.has(sessionId)) {
    term.focus();
    return;
  }
  await attachSession(sessionId);
}

async function createSession(): Promise<void> {
  const res = await app.callServerTool({
    name: 'app_session_create',
    arguments: { cols: term.cols || 100, rows: term.rows || 30 },
  });
  const payload = extractStructured<{ session?: unknown; sessions?: unknown[] }>(res);
  if (!payload) return;
  if (Array.isArray(payload.sessions)) {
    sessions = payload.sessions
      .map(normalizeSession)
      .filter((s): s is SessionSummary => s !== null);
  }
  const created = normalizeSession(payload.session);
  if (created) {
    upsertSession(created);
    await attachSession(created.id);
  }
}

async function closeSession(sessionId: string): Promise<void> {
  const res = await app.callServerTool({
    name: 'app_session_close',
    arguments: { sessionId },
  });
  const payload = extractStructured<{ sessions?: unknown[]; activeSessionId?: string | null }>(res);
  if (!payload) return;
  if (Array.isArray(payload.sessions)) {
    sessions = payload.sessions
      .map(normalizeSession)
      .filter((s): s is SessionSummary => s !== null);
  }
  sessionOffsets.delete(sessionId);
  if (payload.activeSessionId && payload.activeSessionId !== activeSessionId) {
    await attachSession(payload.activeSessionId);
  } else {
    renderState();
  }
}

async function toggleControlMode(): Promise<void> {
  const active = currentSession();
  if (!active) return;
  const nextMode = active.controlMode.kind === 'user_only' ? 'shared' : 'user_only';
  const res = await app.callServerTool({
    name: 'app_set_control',
    arguments: { sessionId: active.id, mode: nextMode },
  });
  const payload = extractStructured<{ session?: unknown }>(res);
  const updated = normalizeSession(payload?.session);
  if (updated) upsertSession(updated);
}

async function toggleBlindfold(): Promise<void> {
  const active = currentSession();
  if (!active) return;
  const res = await app.callServerTool({
    name: 'app_set_control',
    arguments: {
      sessionId: active.id,
      privacyBlindfold: !active.privacyBlindfold,
    },
  });
  const payload = extractStructured<{ session?: unknown }>(res);
  const updated = normalizeSession(payload?.session);
  if (updated) upsertSession(updated);
}

async function resumeAgent(): Promise<void> {
  const active = currentSession();
  if (!active) return;
  const res = await app.callServerTool({
    name: 'app_set_control',
    arguments: { sessionId: active.id, mode: 'shared' },
  });
  const payload = extractStructured<{ session?: unknown }>(res);
  const updated = normalizeSession(payload?.session);
  if (updated) upsertSession(updated);

  if (app.getHostCapabilities()?.message) {
    await app.sendMessage({
      role: 'user',
      content: [
        {
          type: 'text',
          text: `I've completed the terminal input in session ${active.id}. You can continue.`,
        },
      ],
    });
  }
}

async function sendSelectionToChat(): Promise<void> {
  if (!app.getHostCapabilities()?.updateModelContext) return;
  const sel = term.getSelection().trim();
  if (!sel) return;
  const active = currentSession();
  await app.updateModelContext({
    content: [
      {
        type: 'text',
        text: `Terminal selection (${active?.id ?? 'unknown'}):\n\`\`\`\n${sel}\n\`\`\``,
        _meta: {
          'com.google.antigravity/ui': {
            label: 'Terminal selection',
          },
        },
      } as never,
    ],
  });
}

async function sendInputBytes(data: string): Promise<void> {
  const sid = activeSessionId;
  if (!sid || !data) return;
  const dataB64 = encodeBase64Utf8(data);
  if (wsConnected && ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: 'input', sessionId: sid, dataB64 }));
    return;
  }
  await app.callServerTool({
    name: 'app_pty_write',
    arguments: { sessionId: sid, dataB64 },
  });
}

async function sendResize(cols: number, rows: number): Promise<void> {
  const sid = activeSessionId;
  if (!sid || cols < 10 || rows < 4) return;
  if (wsConnected && ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: 'resize', sessionId: sid, cols, rows }));
    return;
  }
  await app.callServerTool({
    name: 'app_pty_resize',
    arguments: { sessionId: sid, cols, rows },
  });
}

let resizeTimer: number | null = null;
function fitAndNotifyResize(): void {
  fitAddon.fit();
  if (term.cols > 0 && term.rows > 0) {
    void sendResize(term.cols, term.rows);
  }
}

function scheduleFit(): void {
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  resizeTimer = window.setTimeout(() => {
    resizeTimer = null;
    fitAndNotifyResize();
  }, 50);
}

function connectWebSocket(): void {
  if (!wsUrl || !wsToken) return;
  if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) {
    return;
  }
  try {
    const url = `${wsUrl}?token=${encodeURIComponent(wsToken)}`;
    const socket = new WebSocket(url);
    ws = socket;

    socket.addEventListener('open', () => {
      wsConnected = true;
      wsReconnectDelay = 400;
      renderState();
      if (activeSessionId) {
        socket.send(JSON.stringify({ type: 'attach', sessionId: activeSessionId }));
      }
      fitAndNotifyResize();
    });

    socket.addEventListener('message', (ev) => {
      try {
        const msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
        if (msg.type === 'output') {
          const sid = String(msg.sessionId ?? '');
          const offset = Number(msg.offset ?? 0);
          const dataB64 = String(msg.dataB64 ?? '');
          const prevOffset = sessionOffsets.get(sid) ?? 0;
          if (sid === activeSessionId && offset > prevOffset) {
            writeReplayOrChunk(sid, offset, dataB64, false);
          }
        } else if (msg.type === 'session_state') {
          const updated = normalizeSession(msg.session);
          if (updated) upsertSession(updated);
        } else if (msg.type === 'sessions' && Array.isArray(msg.sessions)) {
          sessions = msg.sessions
            .map(normalizeSession)
            .filter((s): s is SessionSummary => s !== null);
          renderState();
        }
      } catch {
        // Ignore malformed WS frames.
      }
    });

    socket.addEventListener('close', () => {
      if (ws === socket) {
        ws = null;
      }
      wsConnected = false;
      renderState();
      startPollFallback();
      scheduleWsReconnect();
    });

    socket.addEventListener('error', () => {
      wsConnected = false;
      renderState();
      startPollFallback();
    });
  } catch {
    wsConnected = false;
    renderState();
    startPollFallback();
    scheduleWsReconnect();
  }
}

function scheduleWsReconnect(): void {
  if (wsReconnectTimer !== null) return;
  const delay = wsReconnectDelay;
  wsReconnectDelay = Math.min(wsReconnectDelay * 2, 5000);
  wsReconnectTimer = window.setTimeout(() => {
    wsReconnectTimer = null;
    connectWebSocket();
  }, delay);
}

function startPollFallback(): void {
  if (pollLoopRunning) return;
  pollLoopRunning = true;
  void (async () => {
    try {
      while (!wsConnected) {
        const sid = activeSessionId;
        if (!sid) {
          await new Promise((r) => setTimeout(r, 250));
          continue;
        }
        const afterOffset = sessionOffsets.get(sid) ?? 0;
        try {
          const res = await app.callServerTool({
            name: 'app_pty_poll',
            arguments: {
              sessionId: sid,
              afterOffset,
              timeoutMs: 12000,
            },
          });
          const payload = extractStructured<PollResult>(res);
          if (payload) {
            const updated = normalizeSession(payload.session);
            if (updated) upsertSession(updated);
            if (payload.dataB64 && payload.offset > (sessionOffsets.get(sid) ?? 0)) {
              writeReplayOrChunk(sid, payload.offset, payload.dataB64, false);
            }
          }
        } catch {
          await new Promise((r) => setTimeout(r, 600));
        }
      }
    } finally {
      pollLoopRunning = false;
    }
  })();
}

term.onData((data) => {
  void sendInputBytes(data);
});

term.attachCustomKeyEventHandler((ev) => {
  if (ev.type !== 'keydown') return true;
  const isMeta = ev.metaKey && !ev.ctrlKey && !ev.altKey;
  if (isMeta && ev.key.toLowerCase() === 'c' && term.hasSelection()) {
    void navigator.clipboard?.writeText(term.getSelection());
    return false;
  }
  if (isMeta && ev.key.toLowerCase() === 'v') {
    void navigator.clipboard?.readText().then((txt) => {
      if (txt) void sendInputBytes(txt);
    });
    return false;
  }
  if (isMeta && ev.key.toLowerCase() === 'k') {
    term.clear();
    return false;
  }
  return true;
});

const resizeObserver = new ResizeObserver(() => {
  scheduleFit();
});
resizeObserver.observe(terminalStage);

controlBtn.addEventListener('click', () => {
  void toggleControlMode();
});
blindfoldBtn.addEventListener('click', () => {
  void toggleBlindfold();
});
sendSelectionBtn.addEventListener('click', () => {
  void sendSelectionToChat();
});
resumeBtn.addEventListener('click', () => {
  void resumeAgent();
});
bannerResumeBtn.addEventListener('click', () => {
  void resumeAgent();
});

async function init(): Promise<void> {
  await app.connect();
  const ctx = app.getHostContext();
  if (ctx?.theme) {
    applyDocumentTheme(ctx.theme);
  }
  if (ctx?.styles?.variables) {
    applyHostStyleVariables(ctx.styles.variables);
  }
  applyThemeToTerminal(ctx?.theme);

  const caps = app.getHostCapabilities();
  const canMessage = Boolean(caps?.message);
  const canContext = Boolean(caps?.updateModelContext);
  resumeBtn.classList.toggle('hidden', !canMessage);
  bannerResumeBtn.classList.toggle('hidden', !canMessage);
  sendSelectionBtn.classList.toggle('hidden', !canContext);

  const bootRes = await app.callServerTool({
    name: 'app_bootstrap',
    arguments: {},
  });
  const boot = extractStructured<BootstrapResult>(bootRes);
  if (boot) {
    wsUrl = boot.wsUrl;
    wsToken = boot.wsToken;
    sessions = Array.isArray(boot.sessions)
      ? boot.sessions.map(normalizeSession).filter((s): s is SessionSummary => s !== null)
      : [];
    const targetId = boot.activeSessionId || sessions[0]?.id;
    if (targetId) {
      await attachSession(targetId);
    }
    connectWebSocket();
    if (!wsConnected) {
      startPollFallback();
    }
  }
  scheduleFit();
}

void init();
