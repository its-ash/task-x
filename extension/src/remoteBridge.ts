import { randomBytes } from 'node:crypto';
import os from 'node:os';
import * as vscode from 'vscode';
import { SECTION } from './config.js';
import { qrSvg } from './qrSvg.js';

const SECRET_KEY = 'task-x.remote.auth';
const DEFAULT_RELAY_URL = 'https://agent.itsash.in';

interface StoredAuth {
  serverUrl: string;
  token: string;
  deviceId: string;
  groupId: string;
}

export interface RemoteHost {
  getRemoteSummary(): Record<string, unknown>;
  getRemoteSnapshot(tabId?: string): Record<string, unknown>;
  remoteCommand(action: string, payload: Record<string, unknown>): Promise<void>;
  setRemoteHooks(
    onEvent: (msg: Record<string, unknown>) => void,
    onNotify: (n: { kind: 'approval' | 'question' | 'done' | 'error' | 'info'; title: string; body: string; tabId?: string }) => void,
  ): void;
}

interface DeviceInfo {
  id: string;
  kind: 'machine' | 'mobile';
  name: string;
  created_at: number;
  last_seen: number;
}

/**
 * Connects this VS Code window to the task-x relay server so the Flutter mobile app can monitor
 * all open VS Code windows, receive alerts, approve tools, and send commands.
 * Auth token lives in VS Code SecretStorage (shared across all windows on the same machine).
 */
export class RemoteBridge implements vscode.Disposable {
  private readonly windowId = `win_${randomBytes(6).toString('hex')}`;
  private readonly statusBar: vscode.StatusBarItem;
  private ws?: WebSocket;
  private auth?: StoredAuth;
  private connected = false;
  private mobilesOnline = 0;
  private readOnly = false;
  private enabled = true;
  private reconnectAttempt = 0;
  private reconnectTimer?: NodeJS.Timeout;
  private summaryTimer?: NodeJS.Timeout;
  private disposed = false;
  private panel?: vscode.WebviewPanel;

  constructor(
    private readonly ctx: vscode.ExtensionContext,
    private readonly host: RemoteHost,
    private readonly log: (msg: string) => void,
  ) {
    this.statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 98);
    this.statusBar.command = 'task-x.remotePair';
    this.updateStatusBar();
    this.statusBar.show();

    this.host.setRemoteHooks(
      (msg) => this.onChatEvent(msg),
      (n) => this.sendNotify(n),
    );

    void this.init();
  }

  dispose(): void {
    this.disposed = true;
    clearTimeout(this.reconnectTimer);
    clearTimeout(this.summaryTimer);
    this.ws?.close();
    this.panel?.dispose();
    this.statusBar.dispose();
  }

  private serverUrl(): string {
    const cfg = vscode.workspace.getConfiguration(SECTION).get<string>('remote.serverUrl', DEFAULT_RELAY_URL).trim();
    return (cfg || DEFAULT_RELAY_URL).replace(/\/+$/, '');
  }

  private wsUrl(base: string): string {
    return `${base.replace(/^http/, 'ws')}/ws`;
  }

  private async loadAuth(): Promise<StoredAuth | undefined> {
    const raw = await this.ctx.secrets.get(SECRET_KEY);
    if (!raw) return undefined;
    try {
      const parsed = JSON.parse(raw) as StoredAuth;
      if (parsed?.token && parsed?.deviceId && parsed?.groupId) return parsed;
    } catch {
      // ignore corrupted secret
    }
    return undefined;
  }

  private async saveAuth(auth: StoredAuth | undefined): Promise<void> {
    this.auth = auth;
    if (auth) await this.ctx.secrets.store(SECRET_KEY, JSON.stringify(auth));
    else await this.ctx.secrets.delete(SECRET_KEY);
  }

  private async init(): Promise<void> {
    const cfg = vscode.workspace.getConfiguration(SECTION);
    this.enabled = cfg.get<boolean>('remote.enabled', true);
    this.readOnly = cfg.get<boolean>('remote.readOnly', false);
    this.auth = await this.loadAuth();
    if (this.enabled && this.auth) this.connect();
    this.updateStatusBar();
  }

  private async ensureRegistered(): Promise<StoredAuth> {
    const url = this.serverUrl();
    const existing = await this.loadAuth();
    if (existing && existing.serverUrl === url) {
      this.auth = existing;
      return existing;
    }
    const res = await fetch(`${url}/api/machine/register`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: os.hostname() }),
    });
    if (!res.ok) throw new Error(`Relay registration failed (${res.status})`);
    const data = (await res.json()) as { token: string; deviceId: string; groupId: string };
    const auth: StoredAuth = { serverUrl: url, ...data };
    await this.saveAuth(auth);
    return auth;
  }

  private connect(): void {
    if (this.disposed || !this.enabled || !this.auth) return;
    if (this.ws && (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)) return;
    clearTimeout(this.reconnectTimer);
    const auth = this.auth;
    const url = this.wsUrl(auth.serverUrl || this.serverUrl());

    try {
      const ws = new WebSocket(url);
      this.ws = ws;
      ws.addEventListener('open', () => {
        if (this.ws !== ws) return;
        this.reconnectAttempt = 0;
        const summary = this.host.getRemoteSummary();
        ws.send(
          JSON.stringify({
            type: 'hello',
            role: 'window',
            token: auth.token,
            windowId: this.windowId,
            machineName: os.hostname(),
            readOnly: this.readOnly,
            ...summary,
          }),
        );
      });

      ws.addEventListener('message', (ev) => {
        let msg: Record<string, unknown>;
        try {
          msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
        } catch {
          return;
        }
        this.onServerMessage(ws, msg);
      });

      ws.addEventListener('close', (ev) => {
        if (this.ws === ws) this.ws = undefined;
        this.connected = false;
        this.mobilesOnline = 0;
        this.updateStatusBar();
        if (ev.code === 4003) {
          this.log('remote: device token was revoked or invalid.');
          void this.saveAuth(undefined);
          return;
        }
        this.scheduleReconnect();
      });

      ws.addEventListener('error', () => {
        // close event will trigger reconnect
      });
    } catch (e) {
      this.log(`remote: connect error: ${e instanceof Error ? e.message : String(e)}`);
      this.scheduleReconnect();
    }
  }

  private scheduleReconnect(): void {
    if (this.disposed || !this.enabled || !this.auth) return;
    const base = Math.min(30_000, 1000 * 2 ** Math.min(this.reconnectAttempt, 5));
    const delay = Math.round(Math.random() * base);
    this.reconnectAttempt += 1;
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = setTimeout(() => this.connect(), Math.max(500, delay));
  }

  private onServerMessage(ws: WebSocket, msg: Record<string, unknown>): void {
    switch (msg.type) {
      case 'ready':
        this.connected = true;
        this.mobilesOnline = typeof msg.mobilesOnline === 'number' ? msg.mobilesOnline : 0;
        this.updateStatusBar();
        this.pushSummary();
        break;
      case 'mobilesOnline':
        this.mobilesOnline = typeof msg.count === 'number' ? msg.count : 0;
        this.updateStatusBar();
        break;
      case 'ping':
        this.send({ type: 'pong', ts: Date.now() });
        break;
      case 'subscribe': {
        const mobileId = typeof msg.mobileId === 'string' ? msg.mobileId : undefined;
        const tabId = typeof msg.tabId === 'string' ? msg.tabId : undefined;
        const snap = this.host.getRemoteSnapshot(tabId);
        this.send({ type: 'snapshot', mobileId, ...snap });
        break;
      }
      case 'cmd': {
        if (this.readOnly) return;
        const action = typeof msg.action === 'string' ? msg.action : '';
        const payload = (msg.payload && typeof msg.payload === 'object' ? msg.payload : {}) as Record<string, unknown>;
        void this.host.remoteCommand(action, payload).catch((e) => {
          this.log(`remote cmd ${action} failed: ${e instanceof Error ? e.message : String(e)}`);
        });
        break;
      }
    }
    void ws;
  }

  private send(msg: Record<string, unknown>): void {
    if (this.ws?.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  private onChatEvent(msg: Record<string, unknown>): void {
    if (!this.connected) return;
    const t = String(msg.type ?? '');
    if (['delta', 'item', 'itemUpdate', 'status', 'tabs', 'models', 'skills', 'approval', 'approvalDone', 'questions', 'questionsDone', 'changes', 'remoteData'].includes(t)) {
      this.send({ type: 'event', event: msg });
    }
    if ((t === 'approvalDone' || t === 'questionsDone') && typeof msg.callId === 'string') {
      this.send({ type: 'notifyDismiss', callId: msg.callId });
    }
    if (['status', 'tabs', 'approval', 'approvalDone', 'questions', 'questionsDone'].includes(t)) {
      this.scheduleSummary();
    }
  }

  private sendNotify(n: { kind: 'approval' | 'question' | 'done' | 'error' | 'info'; title: string; body: string; tabId?: string }): void {
    if (!this.connected) return;
    this.send({ type: 'notify', ...n });
  }

  private scheduleSummary(): void {
    if (this.summaryTimer) return;
    this.summaryTimer = setTimeout(() => {
      this.summaryTimer = undefined;
      this.pushSummary();
    }, 250);
  }

  private pushSummary(): void {
    if (!this.connected) return;
    this.send({
      type: 'window:update',
      summary: {
        machineName: os.hostname(),
        readOnly: this.readOnly,
        ...this.host.getRemoteSummary(),
      },
    });
  }

  private updateStatusBar(): void {
    if (!this.enabled) {
      this.statusBar.text = '$(device-mobile) Remote: Off';
      this.statusBar.tooltip = 'task-x Mobile Remote is off. Click to configure or pair.';
      return;
    }
    if (!this.auth) {
      this.statusBar.text = '$(device-mobile) Pair Mobile';
      this.statusBar.tooltip = 'Connect the task-x mobile app to control this VS Code window.';
      return;
    }
    if (!this.connected) {
      this.statusBar.text = '$(sync~spin) Remote…';
      this.statusBar.tooltip = `Reconnecting to ${this.auth.serverUrl}`;
      return;
    }
    const mode = this.readOnly ? ' (RO)' : '';
    const mob = this.mobilesOnline > 0 ? ` · ${this.mobilesOnline}` : '';
    this.statusBar.text = `$(device-mobile) Remote${mode}${mob}`;
    this.statusBar.tooltip = `Connected to ${this.auth.serverUrl} (${this.mobilesOnline} mobile connected). Click to manage pairing.`;
  }

  async toggleMode(): Promise<void> {
    const pick = await vscode.window.showQuickPick(
      [
        { label: 'On (Full Control)', value: 'on' },
        { label: 'On (Read-Only)', value: 'ro' },
        { label: 'Off (Disconnect)', value: 'off' },
        { label: 'Pair Mobile App / Manage Devices…', value: 'pair' },
      ],
      { title: 'task-x Mobile Remote' },
    );
    if (!pick) return;
    if (pick.value === 'pair') return this.showPairPanel();
    const cfg = vscode.workspace.getConfiguration(SECTION);
    if (pick.value === 'off') {
      this.enabled = false;
      await cfg.update('remote.enabled', false, vscode.ConfigurationTarget.Global);
      this.ws?.close();
      this.connected = false;
    } else {
      this.enabled = true;
      this.readOnly = pick.value === 'ro';
      await cfg.update('remote.enabled', true, vscode.ConfigurationTarget.Global);
      await cfg.update('remote.readOnly', this.readOnly, vscode.ConfigurationTarget.Global);
      if (this.connected) this.pushSummary();
      else if (this.auth) this.connect();
    }
    this.updateStatusBar();
  }

  async showPairPanel(): Promise<void> {
    try {
      const auth = await this.ensureRegistered();
      if (this.enabled && !this.connected) this.connect();
      const pairRes = await fetch(`${auth.serverUrl}/api/pair/create`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${auth.token}` },
      });
      if (!pairRes.ok) throw new Error(`Could not create pairing code (${pairRes.status})`);
      const pair = (await pairRes.json()) as { code: string; expiresAt: number };
      const devices = await this.fetchDevices(auth);

      if (!this.panel) {
        this.panel = vscode.window.createWebviewPanel('taskXRemotePair', 'task-x Mobile Pairing', vscode.ViewColumn.Beside, {
          enableScripts: true,
        });
        this.panel.onDidDispose(() => (this.panel = undefined));
        this.panel.webview.onDidReceiveMessage(async (m: { type: string; deviceId?: string }) => {
          if (m.type === 'refresh') await this.showPairPanel();
          else if (m.type === 'toggle') await this.toggleMode();
          else if (m.type === 'revoke' && m.deviceId && this.auth) {
            await fetch(`${this.auth.serverUrl}/api/devices/${encodeURIComponent(m.deviceId)}/revoke`, {
              method: 'POST',
              headers: { Authorization: `Bearer ${this.auth.token}` },
            });
            await this.showPairPanel();
          }
        });
      }
      this.panel.reveal();
      const qrPayload = JSON.stringify({ url: auth.serverUrl, code: pair.code });
      this.panel.webview.html = this.pairHtml(auth.serverUrl, pair.code, qrSvg(qrPayload, 220), devices, auth.deviceId, this.panel.webview.cspSource);
    } catch (e) {
      void vscode.window.showErrorMessage(`task-x Mobile Pairing failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  private async fetchDevices(auth: StoredAuth): Promise<DeviceInfo[]> {
    try {
      const res = await fetch(`${auth.serverUrl}/api/devices`, {
        headers: { Authorization: `Bearer ${auth.token}` },
      });
      if (!res.ok) return [];
      const data = (await res.json()) as { devices?: DeviceInfo[] };
      return Array.isArray(data.devices) ? data.devices : [];
    } catch {
      return [];
    }
  }

  private pairHtml(serverUrl: string, code: string, svg: string, devices: DeviceInfo[], selfId: string, csp: string): string {
    const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
    const nonce = randomBytes(16).toString('hex');
    const rows = devices
      .map(
        (d) => `<div class="dev">
          <div><strong>${esc(d.name)}</strong> <span class="badge">${esc(d.kind)}</span>${d.id === selfId ? ' <span class="badge">this machine</span>' : ''}</div>
          ${d.id !== selfId ? `<button class="danger" data-revoke="${esc(d.id)}">Revoke</button>` : ''}
        </div>`,
      )
      .join('');
    return `<!doctype html>
<html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${csp} data:; style-src ${csp} 'unsafe-inline'; script-src 'nonce-${nonce}';"><style>
body{font-family:var(--vscode-font-family);color:var(--vscode-foreground);padding:20px;max-width:520px;margin:0 auto;line-height:1.5}
.card{background:var(--vscode-editorWidget-background);border:1px solid var(--vscode-widget-border);border-radius:12px;padding:20px;margin-bottom:16px}
.qr{display:flex;justify-content:center;margin:16px 0}
.code{font-size:28px;letter-spacing:6px;font-weight:700;text-align:center;font-family:monospace;padding:10px;border-radius:8px;background:var(--vscode-textBlockQuote-background)}
.muted{opacity:.75;font-size:12px;word-break:break-all}
.row{display:flex;gap:8px;margin-top:12px;justify-content:center}
button{background:var(--vscode-button-background);color:var(--vscode-button-foreground);border:0;border-radius:6px;padding:7px 14px;cursor:pointer}
button.danger{background:#c62828;color:#fff;padding:4px 10px;font-size:12px}
.dev{display:flex;justify-content:space-between;align-items:center;padding:8px 0;border-bottom:1px solid var(--vscode-widget-border)}
.badge{font-size:11px;padding:2px 6px;border-radius:99px;background:var(--vscode-badge-background);color:var(--vscode-badge-foreground)}
</style></head><body>
<h2>Pair task-x Mobile</h2>
<div class="card">
  <p>Scan this QR code in the <strong>task-x Mobile</strong> app (or enter the 6-character code). You only need to pair once — all VS Code windows on this computer share this connection.</p>
  <div class="qr">${svg}</div>
  <div class="code">${esc(code)}</div>
  <p class="muted" style="text-align:center;margin-top:10px">Relay: ${esc(serverUrl)} · Code expires in 5 min</p>
  <div class="row">
    <button data-post="refresh">New Code</button>
    <button data-post="toggle">Mode (${this.enabled ? (this.readOnly ? 'Read-Only' : 'Full Control') : 'Off'})</button>
  </div>
</div>
<div class="card">
  <h3>Paired Devices (${devices.length})</h3>
  ${rows || '<p class="muted">No devices yet.</p>'}
</div>
<script nonce="${nonce}">const vscode=acquireVsCodeApi();function post(type,deviceId){vscode.postMessage({type,deviceId});}document.querySelectorAll('[data-post]').forEach((b)=>b.addEventListener('click',()=>post(b.getAttribute('data-post'))));document.querySelectorAll('[data-revoke]').forEach((b)=>b.addEventListener('click',()=>post('revoke',b.getAttribute('data-revoke'))));</script>
</body></html>`;
  }
}
