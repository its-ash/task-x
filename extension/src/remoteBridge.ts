import type { WindowSummary } from './protocol.js';
import { service } from './sharedRuntime.js';
import type { JsonRpcClient } from './rpc.js';
import { randomBytes } from 'node:crypto';
import os from 'node:os';
import * as vscode from 'vscode';
import { SECTION } from './config.js';
import { qrSvg } from './qrSvg.js';
import { RemoteViewers, remoteEvent } from './remoteItems.js';

const SECRET_KEY = 'cortex.remote.auth';
const DEFAULT_RELAY_URL = 'https://cortex.itsash.in';

interface StoredAuth {
  serverUrl: string;
  token: string;
  deviceId: string;
  groupId: string;
}

export interface RemoteHost {
  getRemoteSummary(): WindowSummary;
  getRemoteSnapshot(tabId?: string): Record<string, unknown>;
  getRemoteTool(tabId: string, id: string): object | undefined;
  isTabBusy(tabId: string): boolean;
  previewMarkdown(payload: Record<string, unknown>): Promise<Record<string, unknown>>;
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
 * Connects this VS Code window to the cortex relay server so the Flutter mobile app can monitor
 * all open VS Code windows, receive alerts, approve tools, and send commands.
 * Auth token lives in VS Code SecretStorage (shared across all windows on the same machine).
 */
export class RemoteBridge implements vscode.Disposable {
  private readonly windowId = `win_${randomBytes(6).toString('hex')}`;
  private readonly statusBar: vscode.StatusBarItem;
  private ws?: WebSocket;
  private shared?: JsonRpcClient;
  private joining = false;
  private standalone = false;
  private readonly hooks: (()=>void)[] = [];
  private readonly listener = service.watch(client=>{
    if(!client && this.shared) this.lost(1006);
    if(client) this.scheduleSummary();
  });
  private auth?: StoredAuth;
  private connected = false;
  private mobilesOnline = 0;
  private readonly viewers = new RemoteViewers();
  private readOnly = false;
  private enabled = true;
  private reconnectAttempt = 0;
  private reconnectTimer?: NodeJS.Timeout;
  private summaryTimer?: NodeJS.Timeout;
  private readonly heartbeat = setInterval(() => {
    if (this.connected && this.enabled) this.pushSummary();
  }, 30_000);
  private disposed = false;
  private panel?: vscode.WebviewPanel;

  constructor(
    private readonly ctx: vscode.ExtensionContext,
    private readonly host: RemoteHost,
    private readonly log: (msg: string) => void,
  ) {
    this.statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 98);
    this.statusBar.command = 'cortex.remotePair';
    this.updateStatusBar();
    this.statusBar.show();

    this.host.setRemoteHooks(
      (msg) => this.onChatEvent(msg),
      (n) => this.sendNotify(n),
    );

    ctx.subscriptions.push(vscode.workspace.onDidChangeConfiguration(e=>{
      if (e.affectsConfiguration('cortex.runtime.showProjects')) this.scheduleSummary();
      if(e.affectsConfiguration('cortex.remote.readOnly') || e.affectsConfiguration('cortex.remote.enabled')){
        const cfg=vscode.workspace.getConfiguration(SECTION);
        this.enabled=cfg.inspect<boolean>('remote.enabled')?.globalValue ?? true;
        this.readOnly=cfg.inspect<boolean>('remote.readOnly')?.globalValue ?? false;
        if(!this.enabled){this.leave();this.ws?.close();this.connected=false;}
        else if(!this.connected)this.connect();
        else this.pushSummary();
        this.updateStatusBar();
      }
    }),ctx.secrets.onDidChange(e=>{
      if(e.key===SECRET_KEY) void this.loadAuth().then(auth=>{
        if(auth?.token===this.auth?.token)return;
        this.leave();this.ws?.close();this.connected=false;
        this.auth=auth;
        if(this.enabled && auth)this.connect();
        this.updateStatusBar();
      });
    }));
    void this.init();
  }

  dispose(): void {
    this.disposed = true;
    this.listener.dispose();
    this.leave();
    clearTimeout(this.reconnectTimer);
    clearTimeout(this.summaryTimer);
    clearInterval(this.heartbeat);
    this.ws?.close();
    this.panel?.dispose();
    this.statusBar.dispose();
  }

  private serverUrl(): string {
    const cfg = (vscode.workspace.getConfiguration(SECTION).inspect<string>('remote.serverUrl')?.globalValue ?? DEFAULT_RELAY_URL).trim();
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
    this.enabled = cfg.inspect<boolean>('remote.enabled')?.globalValue ?? true;
    this.readOnly = cfg.inspect<boolean>('remote.readOnly')?.globalValue ?? false;
    this.auth = await this.loadAuth();
    if (this.auth && this.auth.serverUrl !== this.serverUrl()) {
      await this.saveAuth(undefined);
    }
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

  private leave():void {
    this.shared?.notify('relay/detach');
    this.shared=undefined;
    for(const remove of this.hooks.splice(0)) remove();
  }

  private lost(code:number) {
    this.leave();
    this.connected=false;
    this.mobilesOnline=0;
    this.updateStatusBar();
    if(code===4003 && !this.standalone) this.standalone=true;
    if(code===4002) this.standalone=true;
    this.scheduleReconnect();
  }

  private connect(): void {
    if(this.joining || this.shared || this.ws || this.disposed || !this.enabled || !this.auth) return;
    this.joining=true;
    void service.ready().then(async client=>{
      if(this.disposed || !this.enabled || !this.auth) return;
      if(!client || this.standalone){this.direct();return;}
      this.shared=client;
      this.hooks.push(client.onNotification('relay/message',msg=>this.onServerMessage(msg as Record<string,unknown>)),
        client.onNotification('relay/closed',msg=>this.lost((msg as {code:number}).code)));
      await client.request('relay/attach',{url:this.wsUrl(this.auth.serverUrl),token:this.auth.token,
        summary:{machineName:os.hostname(),readOnly:this.readOnly,...this.host.getRemoteSummary()}},{timeoutMs:4000});
    }).catch(()=>this.lost(1006)).finally(()=>{this.joining=false;});
  }

  private direct(): void {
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
        if (this.ws !== ws || this.auth?.token !== auth.token || !this.enabled || this.disposed) return;
        let msg: Record<string, unknown>;
        try {
          msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
        } catch {
          return;
        }
        this.onServerMessage(msg);
      });

      ws.addEventListener('close', (ev) => {
        if (this.ws === ws) this.ws = undefined;
        this.connected = false;
        this.mobilesOnline = 0;
        this.updateStatusBar();
        if (ev.code === 4003 && this.auth?.token === auth.token) {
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

  private onServerMessage(msg: Record<string, unknown>): void {
    switch (msg.type) {
      case 'ready':
        this.reconnectAttempt=0;
        this.connected = true;
        this.mobilesOnline = typeof msg.mobilesOnline === 'number' ? msg.mobilesOnline : 0;
        this.updateStatusBar();
        this.pushSummary();
        this.viewers.trim(this.mobilesOnline);
        if(this.mobilesOnline>0) void this.host.remoteCommand('refreshUsage',{force:false});
        break;
      case 'mobilesOnline':
        this.mobilesOnline = typeof msg.count === 'number' ? msg.count : 0;
        this.viewers.trim(this.mobilesOnline);
        if(this.mobilesOnline>0) void this.host.remoteCommand('refreshUsage',{force:false});
        this.updateStatusBar();
        break;
      case 'ping':
        this.send({ type: 'pong', ts: Date.now() });
        break;
      case 'subscribe': {
        const mobileId = typeof msg.mobileId === 'string' ? msg.mobileId : undefined;
        const tabId = typeof msg.tabId === 'string' ? msg.tabId : undefined;
        this.sendSnapshot(mobileId, tabId);
        break;
      }
      case 'cmd': {
        if (!this.enabled || this.disposed) return;

        const action = typeof msg.action === 'string' ? msg.action : '';
        const payload = (msg.payload && typeof msg.payload === 'object' ? msg.payload : {}) as Record<string, unknown>;
        if (action === 'openMarkdown' && typeof msg.mobileId === 'string') {
          void this.host.previewMarkdown(payload).then(result => this.send({type:'document', mobileId:msg.mobileId, ...result}));
          return;
        }
        if (this.readOnly && action !== 'refreshUsage') return;
        void this.host.remoteCommand(action, payload).then(() => {
          if (action === 'newTab' && typeof msg.mobileId === 'string') this.sendSnapshot(msg.mobileId);
        }).catch(() => {
          this.log('Remote command failed.');
        });
        break;
      }
    }

  }

  private sendSnapshot(mobileId?: string, tabId?: string): void {
    const snap = this.host.getRemoteSnapshot(tabId);
    if (mobileId) {
      this.viewers.show(mobileId, String(snap.tabId));
      if (this.mobilesOnline > 0) this.viewers.trim(this.mobilesOnline);
    }
    this.send({ type: 'snapshot', mobileId, ...snap });
  }

  private send(msg: Record<string, unknown>): void {
    if(this.shared){this.shared.notify('relay/send',msg);return;}
    if (this.ws?.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  private onChatEvent(msg: Record<string, unknown>): void {
    const t = String(msg.type ?? '');
    const event = this.connected && this.mobilesOnline > 0 ? remoteEvent(msg, this.viewers, (tabId, id) => this.host.getRemoteTool(tabId, id)) : undefined;
    if (event && t === 'history') {
      const tabId = String(event.tabId);
      for (const id of this.viewers.of(tabId)) this.sendSnapshot(id, tabId);
    } else if (event) {
      const shown = t === 'status' ? this.viewers.only : undefined;
      this.send({ type: 'event', event: shown ? { ...event, busy: this.host.isTabBusy(shown) } : event });
    }
    if (this.connected && (t === 'approvalDone' || t === 'questionsDone') && typeof msg.callId === 'string') {
      this.send({ type: 'notifyDismiss', callId: msg.callId });
    }
    if (['delta', 'toolDone', 'activityCount', 'laneUpdate', 'models', 'usage', 'item', 'status', 'tabs', 'approval', 'approvalDone', 'questions', 'questionsDone'].includes(t)) {
      this.scheduleSummary();
    }
  }

  private sendNotify(n: { kind: 'approval' | 'question' | 'done' | 'error' | 'info'; title: string; body: string; tabId?: string }): void {
    if (!this.connected) return;
    this.send({ type: 'notify', ...n });
  }

  pushSummaryNow(): void {
    this.scheduleSummary();
  }

  private scheduleSummary(): void {
    if (this.summaryTimer) return;
    this.summaryTimer = setTimeout(() => {
      this.summaryTimer = undefined;
      this.pushSummary();
    }, 250);
  }

  private pushSummary(): void {
    const summary=this.host.getRemoteSummary();
    const tabs = summary.tabs;
    void service.ready().then(c=>c?.notify('window/update',{
      name:vscode.workspace.getConfiguration(SECTION).get('runtime.showProjects',false)?summary.workspaceName:'',
      running:tabs.filter(t=>t.status==='running').length,waiting:tabs.filter(t=>t.status==='attention').length,
      queued:tabs.filter(t=>t.status==='queued').length,subagents:summary.runningSubagents,
    }));
    if (!this.connected) return;
    this.send({
      type: 'window:update',
      summary: {
        machineName: os.hostname(),
        readOnly: this.readOnly,
        ...summary,
      },
    });
  }

  private updateStatusBar(): void {
    if (!this.enabled) {
      this.statusBar.text = '$(device-mobile) Remote: Off';
      this.statusBar.tooltip = 'cortex Mobile Remote is off. Click to configure or pair.';
      return;
    }
    if (!this.auth) {
      this.statusBar.text = '$(device-mobile) Pair Mobile';
      this.statusBar.tooltip = 'Connect the cortex mobile app to control this VS Code window.';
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
      { title: 'cortex Mobile Remote' },
    );
    if (!pick) return;
    if (pick.value === 'pair') return this.showPairPanel();
    const cfg = vscode.workspace.getConfiguration(SECTION);
    if (pick.value === 'off') {
      this.enabled = false;
      await cfg.update('remote.enabled', false, vscode.ConfigurationTarget.Global);
      this.leave();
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

  async joinMachine(): Promise<void> {
    const serverUrl=this.serverUrl();
    if(!serverUrl.startsWith('https://') && !/^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(serverUrl)) {
      void vscode.window.showErrorMessage('Use an HTTPS relay or localhost.');
      return;
    }
    const code=await vscode.window.showInputBox({title:'Join another machine’s pairing group',password:true,
      prompt:`Enter the code from the other machine on ${serverUrl}. Paired phones will gain this machine’s configured remote access.`,
      validateInput:v=>/^[a-z0-9]{6}$/i.test(v.trim())?undefined:'Enter the six-character pairing code.'});
    if(!code)return;
    if(this.auth && !await vscode.window.showWarningMessage('Replace this machine’s current pairing?',{modal:true},'Replace'))return;
    try {
      const res=await fetch(serverUrl+'/api/pair/claim',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({code:code.trim(),deviceName:os.hostname(),kind:'machine'})});
      if(!res.ok)throw new Error();
      const {token,deviceId,groupId}=await res.json() as StoredAuth;
      if(!token || !deviceId || !groupId)throw new Error();
      this.leave();
      this.ws?.close();
      this.connected=false;
      await this.saveAuth({token,deviceId,groupId,serverUrl});
      if(this.enabled)this.connect();
      this.updateStatusBar();
      void vscode.window.showInformationMessage('Machine joined the pairing group.');
    } catch {void vscode.window.showErrorMessage('Could not join. Check the relay and use a fresh pairing code.');}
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
        this.panel = vscode.window.createWebviewPanel('cortexRemotePair', 'cortex Mobile Pairing', vscode.ViewColumn.Beside, {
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
      const msg = e instanceof Error ? e.message : String(e);
      const cause = e instanceof Error && e.cause instanceof Error ? ` (${e.cause.message})` : '';
      void vscode.window.showErrorMessage(`Cortex Mobile Pairing failed: ${msg}${cause}`);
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
.dev{display:flex;justify-content:space-between;align-items:center;gap:8px;margin-top:6px;padding:8px 10px;border-radius:8px;background:color-mix(in srgb,var(--vscode-foreground) 6%,transparent);overflow-wrap:anywhere}
.badge{font-size:11px;padding:2px 6px;border-radius:99px;background:var(--vscode-badge-background);color:var(--vscode-badge-foreground)}
</style></head><body>
<h2>Pair cortex Mobile</h2>
<div class="card">
  <p>Scan this QR code in the <strong>cortex Mobile</strong> app (or enter the 6-character code). You only need to pair once — all VS Code windows on this computer share this connection.</p>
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
