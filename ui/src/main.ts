import '@xterm/xterm/css/xterm.css';
import './styles.css';

import {
  App,
  applyDocumentTheme,
  applyHostStyleVariables,
} from '@modelcontextprotocol/ext-apps';
import { FitAddon } from '@xterm/addon-fit';
import { SearchAddon } from '@xterm/addon-search';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Terminal, type ITheme } from '@xterm/xterm';
import { z } from 'zod';

type ControlMode =
  | { kind: 'shared' }
  | { kind: 'user_only' }
  | { kind: 'awaiting_user'; reason: string };

type SessionStatus =
  | { kind: 'running' }
  | { kind: 'exited'; code?: number | null };

interface PendingSuggestion {
  id: string;
  sessionId: string;
  command: string;
  explanation: string;
}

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
  echoJustResumed: boolean;
  privacyBlindfold: boolean;
  pendingSuggestion: PendingSuggestion | null;
  totalBytes: number;
}

interface BootstrapResult {
  wsUrl: string;
  wsToken: string;
  activeSessionId: string;
  sessions: SessionSummary[];
  notesFileUri?: string;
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

interface NoteResult {
  note?: {
    id: string;
    commentLines: string[];
  };
  notesFileUri?: string;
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

const NERD_FONT_STACK = [
  "'0xProto Nerd Font Mono'",
  "'0xProto Nerd Font'",
  "'MesloLGS NF'",
  "'MesloLGS Nerd Font Mono'",
  "'JetBrainsMono Nerd Font Mono'",
  "'FiraCode Nerd Font Mono'",
  "'Hack Nerd Font Mono'",
  "'CaskaydiaCove Nerd Font Mono'",
  "'Symbols Nerd Font Mono'",
  'ui-monospace',
  'SFMono-Regular',
  'Menlo',
  'Monaco',
  'Consolas',
  'monospace',
].join(', ');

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

function normalizeSuggestion(raw: unknown): PendingSuggestion | null {
  if (!raw || typeof raw !== 'object') return null;
  const rec = raw as Record<string, unknown>;
  if (typeof rec.command !== 'string' || !rec.command) return null;
  return {
    id: typeof rec.id === 'string' ? rec.id : 'sugg',
    sessionId: typeof rec.sessionId === 'string' ? rec.sessionId : '',
    command: rec.command,
    explanation: typeof rec.explanation === 'string' ? rec.explanation : '',
  };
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
    echoJustResumed: Boolean(rec.echoJustResumed),
    privacyBlindfold: Boolean(rec.privacyBlindfold),
    pendingSuggestion: normalizeSuggestion(rec.pendingSuggestion),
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
        <button class="icon-btn" id="search-toggle-btn" type="button" title="Search terminal (Cmd+F)">🔍</button>
        <button class="icon-btn" id="history-toggle-btn" type="button" title="Local shell history (Cmd+Shift+R)">History</button>
        <button class="icon-btn" id="control-btn" type="button" title="Toggle Shared vs User Only mode">Shared</button>
        <button class="icon-btn" id="blindfold-btn" type="button" title="True Blindfold: hide PTY output from agent">Blindfold</button>
        <button class="icon-btn" id="comment-btn" type="button" title="Annotate selected terminal lines with # comment" disabled>Comment</button>
        <button class="icon-btn" id="notes-btn" type="button" title="Open terminal notes Markdown file">Notes</button>
        <button class="icon-btn" id="send-selection-btn" type="button" title="Attach selected terminal text to your next chat message" disabled>Attach Selection</button>
        <button class="icon-btn" id="btw-toggle-btn" type="button" title="Ask or send feedback to the main thread (Cmd+.)">Ask /btw</button>
        <button class="icon-btn primary" id="resume-btn" type="button" title="Hand control back to the agent and notify chat">Done — Resume Agent</button>
      </div>
    </div>

    <div class="banner handoff-banner hidden" id="handoff-banner">
      <div class="handoff-text">
        <span id="handoff-label">Waiting for your input in the terminal.</span>
      </div>
      <button class="icon-btn primary" id="banner-resume-btn" type="button">Done — Resume Agent</button>
    </div>

    <div class="banner suggest-banner hidden" id="suggest-banner">
      <div class="suggest-main">
        <span>💡</span>
        <code class="suggest-cmd" id="suggest-cmd"></code>
        <span class="suggest-desc" id="suggest-desc"></span>
      </div>
      <div class="suggest-actions">
        <button class="icon-btn active-success" id="suggest-run-btn" type="button" title="Execute command in active terminal">▶ Run</button>
        <button class="icon-btn primary" id="suggest-insert-btn" type="button" title="Insert onto prompt without pressing Enter">✎ Insert</button>
        <button class="icon-btn" id="suggest-dismiss-btn" type="button" title="Dismiss suggestion">✕ Dismiss</button>
      </div>
    </div>

    <div class="sub-bar hidden" id="search-bar">
      <input class="text-input" id="search-input" type="text" placeholder="Find in terminal… (Enter: next, Shift+Enter: prev, Esc: close)" />
      <button class="icon-btn" id="search-prev-btn" type="button">↑ Prev</button>
      <button class="icon-btn" id="search-next-btn" type="button">↓ Next</button>
      <button class="icon-btn" id="search-close-btn" type="button">✕</button>
    </div>

    <div class="sub-bar comment-bar hidden" id="comment-bar">
      <div class="comment-preview" id="comment-preview"></div>
      <div class="comment-row">
        <input class="text-input" id="comment-input" type="text" placeholder="Write # comment on selection…" />
        <button class="icon-btn" id="comment-save-btn" type="button">Save # Note</button>
        <button class="icon-btn primary" id="comment-attach-btn" type="button">Save + Attach</button>
        <button class="icon-btn active-success" id="comment-send-btn" type="button">Save + Ask Agent</button>
        <button class="icon-btn" id="comment-cancel-btn" type="button">✕</button>
      </div>
    </div>

    <div class="terminal-stage" id="terminal-stage">
      <div id="terminal-container"></div>

      <div class="history-popover hidden" id="history-popover">
        <div class="history-head">
          <input class="text-input" id="history-input" type="text" placeholder="Filter local shell history (Enter: insert, Shift+Enter: run, Esc: close)" />
          <button class="icon-btn" id="history-close-btn" type="button">✕</button>
        </div>
        <div class="history-list" id="history-list"></div>
      </div>

      <div class="toast hidden" id="toast"></div>
    </div>

    <div class="sub-bar bottom hidden" id="btw-bar">
      <div class="btw-row">
        <input class="text-input" id="btw-input" type="text" placeholder="/btw ask for a command or give feedback to the main thread… (Enter to send, Esc to close)" />
        <label class="check-pill hidden" id="btw-sel-wrap">
          <input type="checkbox" id="btw-include-sel" checked />
          <span>Include selection</span>
        </label>
        <button class="icon-btn primary" id="btw-send-btn" type="button">Send</button>
        <button class="icon-btn" id="btw-close-btn" type="button">✕</button>
      </div>
    </div>
  </div>
`;

const tabsArea = document.getElementById('tabs-area') as HTMLDivElement;
const transportBadge = document.getElementById('transport-badge') as HTMLSpanElement;
const privateBadge = document.getElementById('private-badge') as HTMLSpanElement;
const searchToggleBtn = document.getElementById('search-toggle-btn') as HTMLButtonElement;
const historyToggleBtn = document.getElementById('history-toggle-btn') as HTMLButtonElement;
const controlBtn = document.getElementById('control-btn') as HTMLButtonElement;
const blindfoldBtn = document.getElementById('blindfold-btn') as HTMLButtonElement;
const commentBtn = document.getElementById('comment-btn') as HTMLButtonElement;
const notesBtn = document.getElementById('notes-btn') as HTMLButtonElement;
const sendSelectionBtn = document.getElementById('send-selection-btn') as HTMLButtonElement;
const btwToggleBtn = document.getElementById('btw-toggle-btn') as HTMLButtonElement;
const resumeBtn = document.getElementById('resume-btn') as HTMLButtonElement;

const handoffBanner = document.getElementById('handoff-banner') as HTMLDivElement;
const handoffLabel = document.getElementById('handoff-label') as HTMLSpanElement;
const bannerResumeBtn = document.getElementById('banner-resume-btn') as HTMLButtonElement;

const suggestBanner = document.getElementById('suggest-banner') as HTMLDivElement;
const suggestCmd = document.getElementById('suggest-cmd') as HTMLElement;
const suggestDesc = document.getElementById('suggest-desc') as HTMLSpanElement;
const suggestRunBtn = document.getElementById('suggest-run-btn') as HTMLButtonElement;
const suggestInsertBtn = document.getElementById('suggest-insert-btn') as HTMLButtonElement;
const suggestDismissBtn = document.getElementById('suggest-dismiss-btn') as HTMLButtonElement;

const searchBar = document.getElementById('search-bar') as HTMLDivElement;
const searchInput = document.getElementById('search-input') as HTMLInputElement;
const searchPrevBtn = document.getElementById('search-prev-btn') as HTMLButtonElement;
const searchNextBtn = document.getElementById('search-next-btn') as HTMLButtonElement;
const searchCloseBtn = document.getElementById('search-close-btn') as HTMLButtonElement;

const commentBar = document.getElementById('comment-bar') as HTMLDivElement;
const commentPreview = document.getElementById('comment-preview') as HTMLDivElement;
const commentInput = document.getElementById('comment-input') as HTMLInputElement;
const commentSaveBtn = document.getElementById('comment-save-btn') as HTMLButtonElement;
const commentAttachBtn = document.getElementById('comment-attach-btn') as HTMLButtonElement;
const commentSendBtn = document.getElementById('comment-send-btn') as HTMLButtonElement;
const commentCancelBtn = document.getElementById('comment-cancel-btn') as HTMLButtonElement;

const historyPopover = document.getElementById('history-popover') as HTMLDivElement;
const historyInput = document.getElementById('history-input') as HTMLInputElement;
const historyList = document.getElementById('history-list') as HTMLDivElement;
const historyCloseBtn = document.getElementById('history-close-btn') as HTMLButtonElement;

const btwBar = document.getElementById('btw-bar') as HTMLDivElement;
const btwInput = document.getElementById('btw-input') as HTMLInputElement;
const btwSelWrap = document.getElementById('btw-sel-wrap') as HTMLLabelElement;
const btwIncludeSel = document.getElementById('btw-include-sel') as HTMLInputElement;
const btwSendBtn = document.getElementById('btw-send-btn') as HTMLButtonElement;
const btwCloseBtn = document.getElementById('btw-close-btn') as HTMLButtonElement;

const toastEl = document.getElementById('toast') as HTMLDivElement;
const terminalStage = document.getElementById('terminal-stage') as HTMLDivElement;
const terminalContainer = document.getElementById('terminal-container') as HTMLDivElement;

const term = new Terminal({
  allowProposedApi: true,
  cursorBlink: true,
  customGlyphs: true,
  fontFamily: NERD_FONT_STACK,
  fontSize: 13,
  lineHeight: 1.0,
  scrollback: 5000,
  theme: DARK_XTERM_THEME,
});

const fitAddon = new FitAddon();
const searchAddon = new SearchAddon();
term.loadAddon(fitAddon);
term.loadAddon(searchAddon);
term.loadAddon(new WebLinksAddon());
term.open(terminalContainer);

let sessions: SessionSummary[] = [];
let activeSessionId: string | null = null;
const sessionOffsets = new Map<string, number>();

let wsUrl: string | null = null;
let wsToken: string | null = null;
let notesFileUri: string | null = null;
let ws: WebSocket | null = null;
let wsConnected = false;
let wsReconnectDelay = 400;
let wsReconnectTimer: number | null = null;
let pollLoopRunning = false;
let currentTheme: 'light' | 'dark' = 'dark';
let pendingCommentSelection = '';
let historyItems: string[] = [];
let historySelectedIdx = 0;
let historyTimer: number | null = null;
let toastTimer: number | null = null;

function showToast(msg: string): void {
  toastEl.textContent = msg;
  toastEl.classList.remove('hidden');
  if (toastTimer !== null) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toastEl.classList.add('hidden');
    toastTimer = null;
  }, 2400);
}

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

function updateSelectionButtons(): void {
  const hasSel = term.getSelection().trim().length > 0;
  const canCtx = Boolean(app.getHostCapabilities()?.updateModelContext);
  sendSelectionBtn.disabled = !hasSel || !canCtx;
  commentBtn.disabled = !hasSel;
  btwSelWrap.classList.toggle('hidden', !hasSel);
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
    suggestBanner.classList.add('hidden');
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

  const showHandoff =
    active.echoDisabled || active.echoJustResumed || active.controlMode.kind === 'awaiting_user';
  handoffBanner.classList.toggle('hidden', !showHandoff);
  handoffBanner.classList.toggle('resumed', Boolean(active.echoJustResumed && !active.echoDisabled));
  if (showHandoff) {
    if (active.echoDisabled) {
      handoffLabel.textContent =
        '🔒 Private input mode (ECHO off — password/secret prompt). Your typing is hidden from the agent.';
    } else if (active.echoJustResumed) {
      handoffLabel.textContent = "✓ Input received — click 'Done — Resume Agent' when ready.";
    } else if (active.controlMode.kind === 'awaiting_user') {
      handoffLabel.textContent = `⏸ ${active.controlMode.reason}`;
    }
  }

  const sugg = active.pendingSuggestion;
  suggestBanner.classList.toggle('hidden', !sugg);
  if (sugg) {
    suggestCmd.textContent = sugg.command;
    suggestDesc.textContent = sugg.explanation ? `— ${sugg.explanation}` : '';
  }

  scheduleFit();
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

function writeReplayOrChunk(
  sessionId: string,
  offset: number,
  dataB64: string,
  resetTerminal: boolean,
): void {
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

const app = new App({ name: 'Antigravity Terminal', version: '0.2.0' }, {});

app.ontoolinput = () => {
  // Initial render already shows terminal container cleanly.
};

app.ontoolresult = (result) => {
  const payload = extractStructured<{
    activeSessionId?: string;
    sessions?: unknown[];
    session?: unknown;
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
  const single = normalizeSession(payload.session);
  if (single) {
    upsertSession(single);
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
  if (!sel) {
    showToast('Select text in the terminal first');
    return;
  }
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
  const prev = sendSelectionBtn.textContent;
  sendSelectionBtn.textContent = '✓ Attached';
  sendSelectionBtn.classList.add('active-success');
  showToast('Attached selection to your next chat message');
  window.setTimeout(() => {
    sendSelectionBtn.textContent = prev || 'Attach Selection';
    sendSelectionBtn.classList.remove('active-success');
  }, 1800);
}

function openCommentBar(): void {
  const sel = term.getSelection().trim();
  if (!sel) {
    showToast('Select lines in the terminal to comment on');
    return;
  }
  pendingCommentSelection = sel;
  const lines = sel.split('\n');
  commentPreview.textContent =
    lines.length > 4 ? `${lines.slice(0, 4).join('\n')}\n… (+${lines.length - 4} lines)` : sel;
  commentBar.classList.remove('hidden');
  commentInput.value = '';
  scheduleFit();
  commentInput.focus();
}

function closeCommentBar(): void {
  commentBar.classList.add('hidden');
  pendingCommentSelection = '';
  scheduleFit();
  term.focus();
}

async function saveComment(action: 'save' | 'attach' | 'send'): Promise<void> {
  const active = currentSession();
  const comment = commentInput.value.trim();
  if (!active || !comment) return;

  const res = await app.callServerTool({
    name: 'app_add_note',
    arguments: {
      sessionId: active.id,
      selection: pendingCommentSelection,
      comment,
    },
  });
  const payload = extractStructured<NoteResult>(res);
  if (payload?.notesFileUri) {
    notesFileUri = payload.notesFileUri;
  }

  // Write dimmed `#` lines visually in the terminal display without touching shell stdin.
  const lines = payload?.note?.commentLines ??
    comment
      .split('\n')
      .map((l) => l.trimEnd())
      .filter((l) => l.trim().length > 0)
      .map((l) => (l.startsWith('#') ? l : `# ${l}`));
  if (lines.length > 0) {
    const rendered = lines.map((l) => `\x1b[2;36m${l}\x1b[0m`).join('\r\n');
    term.write(`\r\n${rendered}\r\n`);
  }

  const formattedBlock = `${lines.join('\n')}\n\`\`\`\n${pendingCommentSelection}\n\`\`\``;
  if (action === 'attach' && app.getHostCapabilities()?.updateModelContext) {
    await app.updateModelContext({
      content: [
        {
          type: 'text',
          text: `Terminal note (${active.id}):\n${formattedBlock}`,
          _meta: {
            'com.google.antigravity/ui': {
              label: 'Terminal note',
            },
          },
        } as never,
      ],
    });
    showToast('Saved # note & attached to next message');
  } else if (action === 'send' && app.getHostCapabilities()?.message) {
    await app.sendMessage({
      role: 'user',
      content: [
        {
          type: 'text',
          text: `[Terminal Note · ${active.id}]\n${formattedBlock}`,
        },
      ],
    });
    showToast('Saved # note & sent to chat');
  } else {
    showToast('Saved # note to terminal-notes.md');
  }

  closeCommentBar();
}

async function openNotesFile(): Promise<void> {
  if (!notesFileUri) {
    const res = await app.callServerTool({ name: 'app_get_notes', arguments: {} });
    const payload = extractStructured<{ notesFileUri?: string }>(res);
    if (payload?.notesFileUri) {
      notesFileUri = payload.notesFileUri;
    }
  }
  if (!notesFileUri) {
    showToast('Notes file path unavailable');
    return;
  }
  try {
    const result = await app.request(
      {
        method: 'com.google.antigravity/toggle-aux-pane',
        params: { tabType: 'fileView', uri: notesFileUri },
      } as never,
      z.object({ isError: z.boolean().optional() }).passthrough(),
    );
    if (result?.isError) {
      showToast(`Notes saved at ${notesFileUri.replace('file://', '')}`);
    }
  } catch {
    showToast(`Notes saved at ${notesFileUri.replace('file://', '')}`);
  }
}

function toggleBtwBar(forceOpen?: boolean): void {
  if (!app.getHostCapabilities()?.message) return;
  const open = forceOpen !== undefined ? forceOpen : btwBar.classList.contains('hidden');
  btwBar.classList.toggle('hidden', !open);
  updateSelectionButtons();
  scheduleFit();
  if (open) {
    btwInput.focus();
  } else {
    term.focus();
  }
}

async function sendBtwMessage(): Promise<void> {
  if (!app.getHostCapabilities()?.message) return;
  const prompt = btwInput.value.trim();
  if (!prompt) return;
  const active = currentSession();
  const sel = btwIncludeSel.checked ? term.getSelection().trim() : '';
  const body = sel
    ? `[Terminal /btw · ${active?.id ?? 'unknown'}] ${prompt}\n\`\`\`\n${sel}\n\`\`\``
    : `[Terminal /btw · ${active?.id ?? 'unknown'}] ${prompt}`;

  await app.sendMessage({
    role: 'user',
    content: [{ type: 'text', text: body }],
  });
  btwInput.value = '';
  showToast('✓ Sent /btw to main thread');
  toggleBtwBar(false);
}

async function acceptSuggestion(execute: boolean): Promise<void> {
  const active = currentSession();
  if (!active) return;
  const res = await app.callServerTool({
    name: 'app_accept_suggestion',
    arguments: { sessionId: active.id, execute },
  });
  const payload = extractStructured<{ session?: unknown }>(res);
  const updated = normalizeSession(payload?.session);
  if (updated) upsertSession(updated);
  term.focus();
}

async function dismissSuggestion(): Promise<void> {
  const active = currentSession();
  if (!active) return;
  const res = await app.callServerTool({
    name: 'app_dismiss_suggestion',
    arguments: { sessionId: active.id },
  });
  const payload = extractStructured<{ session?: unknown }>(res);
  const updated = normalizeSession(payload?.session);
  if (updated) upsertSession(updated);
  term.focus();
}

function toggleSearchBar(forceOpen?: boolean): void {
  const open = forceOpen !== undefined ? forceOpen : searchBar.classList.contains('hidden');
  searchBar.classList.toggle('hidden', !open);
  scheduleFit();
  if (open) {
    searchInput.focus();
    searchInput.select();
  } else {
    searchAddon.clearDecorations();
    term.focus();
  }
}

function toggleHistoryPopover(forceOpen?: boolean): void {
  const open = forceOpen !== undefined ? forceOpen : historyPopover.classList.contains('hidden');
  historyPopover.classList.toggle('hidden', !open);
  if (open) {
    historyInput.value = '';
    historySelectedIdx = 0;
    void fetchHistory('');
    historyInput.focus();
  } else {
    term.focus();
  }
}

async function fetchHistory(query: string): Promise<void> {
  const res = await app.callServerTool({
    name: 'app_search_history',
    arguments: { query, limit: 35 },
  });
  const payload = extractStructured<{ commands?: unknown[] }>(res);
  historyItems = Array.isArray(payload?.commands)
    ? payload.commands.filter((c): c is string => typeof c === 'string')
    : [];
  historySelectedIdx = 0;
  renderHistoryList();
}

function renderHistoryList(): void {
  historyList.innerHTML = '';
  if (historyItems.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'history-empty';
    empty.textContent = 'No matching commands in local shell history.';
    historyList.appendChild(empty);
    return;
  }
  historyItems.forEach((cmd, idx) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `history-item${idx === historySelectedIdx ? ' selected' : ''}`;
    btn.textContent = cmd;
    btn.title = cmd;
    btn.addEventListener('click', (ev) => {
      void pickHistoryItem(cmd, ev.shiftKey);
    });
    historyList.appendChild(btn);
  });
}

async function pickHistoryItem(cmd: string, execute: boolean): Promise<void> {
  const text = execute ? `${cmd}\r` : cmd;
  await sendInputBytes(text);
  toggleHistoryPopover(false);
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

term.onSelectionChange(() => {
  updateSelectionButtons();
});

term.attachCustomKeyEventHandler((ev) => {
  if (ev.type !== 'keydown') return true;
  const isMeta = ev.metaKey && !ev.ctrlKey && !ev.altKey;
  if (isMeta && !ev.shiftKey && ev.key.toLowerCase() === 'c' && term.hasSelection()) {
    void navigator.clipboard?.writeText(term.getSelection());
    return false;
  }
  if (isMeta && !ev.shiftKey && ev.key.toLowerCase() === 'v') {
    void navigator.clipboard?.readText().then((txt) => {
      if (txt) void sendInputBytes(txt);
    });
    return false;
  }
  if (isMeta && !ev.shiftKey && ev.key.toLowerCase() === 'k') {
    term.clear();
    return false;
  }
  if (isMeta && !ev.shiftKey && ev.key.toLowerCase() === 'f') {
    toggleSearchBar(true);
    return false;
  }
  if (isMeta && ev.shiftKey && ev.key.toLowerCase() === 'r') {
    toggleHistoryPopover(true);
    return false;
  }
  if (isMeta && !ev.shiftKey && ev.key === '.') {
    toggleBtwBar(true);
    return false;
  }
  return true;
});

window.addEventListener('keydown', (ev) => {
  if (ev.metaKey && !ev.ctrlKey && !ev.altKey && !ev.shiftKey && ev.key.toLowerCase() === 'f') {
    ev.preventDefault();
    toggleSearchBar(true);
  } else if (ev.metaKey && ev.shiftKey && !ev.ctrlKey && !ev.altKey && ev.key.toLowerCase() === 'r') {
    ev.preventDefault();
    toggleHistoryPopover(true);
  } else if (ev.metaKey && !ev.ctrlKey && !ev.altKey && !ev.shiftKey && ev.key === '.') {
    ev.preventDefault();
    toggleBtwBar(true);
  }
});

// Keep terminal selection intact when clicking selection-dependent buttons.
for (const btn of [sendSelectionBtn, commentBtn, btwToggleBtn]) {
  btn.addEventListener('mousedown', (ev) => ev.preventDefault());
}

const resizeObserver = new ResizeObserver(() => {
  scheduleFit();
});
resizeObserver.observe(terminalStage);

searchToggleBtn.addEventListener('click', () => toggleSearchBar());
historyToggleBtn.addEventListener('click', () => toggleHistoryPopover());
controlBtn.addEventListener('click', () => void toggleControlMode());
blindfoldBtn.addEventListener('click', () => void toggleBlindfold());
commentBtn.addEventListener('click', () => openCommentBar());
notesBtn.addEventListener('click', () => void openNotesFile());
sendSelectionBtn.addEventListener('click', () => void sendSelectionToChat());
btwToggleBtn.addEventListener('click', () => toggleBtwBar());
resumeBtn.addEventListener('click', () => void resumeAgent());
bannerResumeBtn.addEventListener('click', () => void resumeAgent());

suggestRunBtn.addEventListener('click', () => void acceptSuggestion(true));
suggestInsertBtn.addEventListener('click', () => void acceptSuggestion(false));
suggestDismissBtn.addEventListener('click', () => void dismissSuggestion());

searchInput.addEventListener('input', () => {
  const q = searchInput.value;
  if (q) searchAddon.findNext(q);
  else searchAddon.clearDecorations();
});
searchInput.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter') {
    ev.preventDefault();
    if (searchInput.value) {
      if (ev.shiftKey) searchAddon.findPrevious(searchInput.value);
      else searchAddon.findNext(searchInput.value);
    }
  } else if (ev.key === 'Escape') {
    toggleSearchBar(false);
  }
});
searchNextBtn.addEventListener('click', () => {
  if (searchInput.value) searchAddon.findNext(searchInput.value);
});
searchPrevBtn.addEventListener('click', () => {
  if (searchInput.value) searchAddon.findPrevious(searchInput.value);
});
searchCloseBtn.addEventListener('click', () => toggleSearchBar(false));

commentSaveBtn.addEventListener('click', () => void saveComment('save'));
commentAttachBtn.addEventListener('click', () => void saveComment('attach'));
commentSendBtn.addEventListener('click', () => void saveComment('send'));
commentCancelBtn.addEventListener('click', () => closeCommentBar());
commentInput.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey)) {
    ev.preventDefault();
    void saveComment(app.getHostCapabilities()?.message ? 'send' : 'save');
  } else if (ev.key === 'Enter') {
    ev.preventDefault();
    void saveComment('save');
  } else if (ev.key === 'Escape') {
    closeCommentBar();
  }
});

btwSendBtn.addEventListener('click', () => void sendBtwMessage());
btwCloseBtn.addEventListener('click', () => toggleBtwBar(false));
btwInput.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter') {
    ev.preventDefault();
    void sendBtwMessage();
  } else if (ev.key === 'Escape') {
    toggleBtwBar(false);
  }
});

historyCloseBtn.addEventListener('click', () => toggleHistoryPopover(false));
historyInput.addEventListener('input', () => {
  if (historyTimer !== null) window.clearTimeout(historyTimer);
  historyTimer = window.setTimeout(() => {
    historyTimer = null;
    void fetchHistory(historyInput.value);
  }, 80);
});
historyInput.addEventListener('keydown', (ev) => {
  if (ev.key === 'ArrowDown') {
    ev.preventDefault();
    if (historyItems.length > 0) {
      historySelectedIdx = Math.min(historySelectedIdx + 1, historyItems.length - 1);
      renderHistoryList();
    }
  } else if (ev.key === 'ArrowUp') {
    ev.preventDefault();
    if (historyItems.length > 0) {
      historySelectedIdx = Math.max(historySelectedIdx - 1, 0);
      renderHistoryList();
    }
  } else if (ev.key === 'Enter') {
    ev.preventDefault();
    const chosen = historyItems[historySelectedIdx];
    if (chosen) void pickHistoryItem(chosen, ev.shiftKey);
  } else if (ev.key === 'Escape') {
    toggleHistoryPopover(false);
  }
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
  btwToggleBtn.classList.toggle('hidden', !canMessage);
  commentSendBtn.classList.toggle('hidden', !canMessage);
  commentAttachBtn.classList.toggle('hidden', !canContext);
  sendSelectionBtn.classList.toggle('hidden', !canContext);

  const bootRes = await app.callServerTool({
    name: 'app_bootstrap',
    arguments: {},
  });
  const boot = extractStructured<BootstrapResult>(bootRes);
  if (boot) {
    wsUrl = boot.wsUrl;
    wsToken = boot.wsToken;
    notesFileUri = boot.notesFileUri ?? null;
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
  updateSelectionButtons();
  scheduleFit();
}

void init();
