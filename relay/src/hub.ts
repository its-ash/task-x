import { randomBytes } from 'node:crypto';
import type { WebSocket } from 'ws';
import type { DeviceRow } from './db.js';

export interface WindowSummary {
  windowId: string;
  deviceId: string;
  machineName: string;
  workspaceName: string;
  workspacePath?: string;
  engine?: string;
  model?: string;
  busy: boolean;
  pendingApprovals: number;
  pendingQuestions: number;
  runningProcs: number;
  tabs: { id: string; title: string; status: string; active: boolean }[];
  connectedAt: number;
  updatedAt: number;
  readOnly?: boolean;
}

export interface AlertItem {
  id: string;
  windowId: string;
  workspaceName: string;
  tabId?: string;
  kind: 'approval' | 'question' | 'done' | 'error' | 'info';
  title: string;
  body: string;
  ts: number;
}

interface WindowConn {
  ws: WebSocket;
  device: DeviceRow;
  summary: WindowSummary;
}

interface MobileConn {
  id: string;
  ws: WebSocket;
  device: DeviceRow;
  subscribedWindowId?: string;
}

interface GroupState {
  windows: Map<string, WindowConn>;
  mobiles: Map<string, MobileConn>;
  alerts: AlertItem[];
}

const MAX_ALERTS = 50;

export class RelayHub {
  private readonly groups = new Map<string, GroupState>();
  private readonly heartbeat: NodeJS.Timeout;

  constructor() {
    this.heartbeat = setInterval(() => this.pingAll(), 25_000);
    this.heartbeat.unref();
  }

  close(): void {
    clearInterval(this.heartbeat);
    for (const g of this.groups.values()) {
      for (const w of g.windows.values()) w.ws.close(1001, 'Server shutting down');
      for (const m of g.mobiles.values()) m.ws.close(1001, 'Server shutting down');
    }
    this.groups.clear();
  }

  private group(groupId: string): GroupState {
    let g = this.groups.get(groupId);
    if (!g) {
      g = { windows: new Map(), mobiles: new Map(), alerts: [] };
      this.groups.set(groupId, g);
    }
    return g;
  }

  private send(ws: WebSocket, msg: unknown): void {
    if (ws.readyState === ws.OPEN) {
      ws.send(JSON.stringify(msg));
    }
  }

  private broadcastSessions(groupId: string): void {
    const g = this.groups.get(groupId);
    if (!g) return;
    const sessions = [...g.windows.values()].map((w) => w.summary).sort((a, b) => b.updatedAt - a.updatedAt);
    const payload = { type: 'sessions', sessions, ts: Date.now() };
    for (const m of g.mobiles.values()) this.send(m.ws, payload);
  }

  registerWindow(device: DeviceRow, ws: WebSocket, init: Partial<WindowSummary> & { windowId: string }): () => void {
    const g = this.group(device.group_id);
    const prev = g.windows.get(init.windowId);
    if (prev && prev.ws !== ws) prev.ws.close(4001, 'Replaced by new connection');
    const now = Date.now();
    const summary: WindowSummary = {
      windowId: init.windowId,
      deviceId: device.id,
      machineName: init.machineName || device.name,
      workspaceName: init.workspaceName || 'VS Code',
      workspacePath: init.workspacePath,
      engine: init.engine,
      model: init.model,
      busy: Boolean(init.busy),
      pendingApprovals: init.pendingApprovals ?? 0,
      pendingQuestions: init.pendingQuestions ?? 0,
      runningProcs: init.runningProcs ?? 0,
      tabs: Array.isArray(init.tabs) ? init.tabs : [],
      connectedAt: now,
      updatedAt: now,
      readOnly: Boolean(init.readOnly),
    };
    const conn: WindowConn = { ws, device, summary };
    g.windows.set(init.windowId, conn);
    this.send(ws, { type: 'ready', role: 'window', groupId: device.group_id, deviceId: device.id, mobilesOnline: g.mobiles.size });
    this.broadcastSessions(device.group_id);

    return () => {
      const cur = g.windows.get(init.windowId);
      if (cur?.ws === ws) {
        g.windows.delete(init.windowId);
        this.broadcastSessions(device.group_id);
        this.pruneGroup(device.group_id);
      }
    };
  }

  registerMobile(device: DeviceRow, ws: WebSocket): { connId: string; cleanup: () => void } {
    const g = this.group(device.group_id);
    const connId = randomBytes(6).toString('hex');
    const conn: MobileConn = { id: connId, ws, device };
    g.mobiles.set(connId, conn);
    const sessions = [...g.windows.values()].map((w) => w.summary).sort((a, b) => b.updatedAt - a.updatedAt);
    this.send(ws, { type: 'ready', role: 'mobile', groupId: device.group_id, deviceId: device.id, sessions, alerts: g.alerts });
    for (const w of g.windows.values()) {
      this.send(w.ws, { type: 'mobilesOnline', count: g.mobiles.size });
    }
    return {
      connId,
      cleanup: () => {
        if (g.mobiles.delete(connId)) {
          for (const w of g.windows.values()) {
            this.send(w.ws, { type: 'mobilesOnline', count: g.mobiles.size });
          }
          this.pruneGroup(device.group_id);
        }
      },
    };
  }

  handleWindowMessage(groupId: string, windowId: string, msg: Record<string, unknown>): void {
    const g = this.groups.get(groupId);
    const win = g?.windows.get(windowId);
    if (!g || !win) return;

    switch (msg.type) {
      case 'window:update': {
        const patch = (msg.summary ?? msg) as Partial<WindowSummary>;
        win.summary = {
          ...win.summary,
          ...(typeof patch.workspaceName === 'string' ? { workspaceName: patch.workspaceName } : {}),
          ...(typeof patch.machineName === 'string' ? { machineName: patch.machineName } : {}),
          ...(typeof patch.engine === 'string' ? { engine: patch.engine } : {}),
          ...(typeof patch.model === 'string' ? { model: patch.model } : {}),
          ...(typeof patch.busy === 'boolean' ? { busy: patch.busy } : {}),
          ...(typeof patch.pendingApprovals === 'number' ? { pendingApprovals: patch.pendingApprovals } : {}),
          ...(typeof patch.pendingQuestions === 'number' ? { pendingQuestions: patch.pendingQuestions } : {}),
          ...(typeof patch.runningProcs === 'number' ? { runningProcs: patch.runningProcs } : {}),
          ...(typeof patch.readOnly === 'boolean' ? { readOnly: patch.readOnly } : {}),
          ...(Array.isArray(patch.tabs) ? { tabs: patch.tabs } : {}),
          updatedAt: Date.now(),
        };
        this.broadcastSessions(groupId);
        break;
      }
      case 'snapshot': {
        const targetId = typeof msg.mobileId === 'string' ? msg.mobileId : undefined;
        const payload = { ...msg, windowId };
        if (targetId) {
          const m = g.mobiles.get(targetId);
          if (m) this.send(m.ws, payload);
        } else {
          for (const m of g.mobiles.values()) {
            if (m.subscribedWindowId === windowId) this.send(m.ws, payload);
          }
        }
        break;
      }
      case 'event': {
        const payload = { ...msg, windowId };
        for (const m of g.mobiles.values()) {
          if (m.subscribedWindowId === windowId) this.send(m.ws, payload);
        }
        break;
      }
      case 'notify': {
        const alert: AlertItem = {
          id: randomBytes(6).toString('hex'),
          windowId,
          workspaceName: win.summary.workspaceName,
          tabId: typeof msg.tabId === 'string' ? msg.tabId : undefined,
          kind: (['approval', 'question', 'done', 'error', 'info'].includes(String(msg.kind)) ? msg.kind : 'info') as AlertItem['kind'],
          title: String(msg.title ?? win.summary.workspaceName).slice(0, 160),
          body: String(msg.body ?? '').slice(0, 400),
          ts: Date.now(),
        };
        g.alerts.unshift(alert);
        if (g.alerts.length > MAX_ALERTS) g.alerts.length = MAX_ALERTS;
        for (const m of g.mobiles.values()) this.send(m.ws, { type: 'notify', alert });
        break;
      }
      case 'pong':
        break;
    }
  }

  handleMobileMessage(groupId: string, mobileId: string, msg: Record<string, unknown>): void {
    const g = this.groups.get(groupId);
    const mob = g?.mobiles.get(mobileId);
    if (!g || !mob) return;

    switch (msg.type) {
      case 'listSessions': {
        const sessions = [...g.windows.values()].map((w) => w.summary).sort((a, b) => b.updatedAt - a.updatedAt);
        this.send(mob.ws, { type: 'sessions', sessions, ts: Date.now() });
        break;
      }
      case 'subscribe': {
        const windowId = typeof msg.windowId === 'string' ? msg.windowId : '';
        const win = g.windows.get(windowId);
        mob.subscribedWindowId = win ? windowId : undefined;
        if (!win) {
          this.send(mob.ws, { type: 'error', code: 'WINDOW_OFFLINE', message: 'VS Code window is offline.', windowId });
          return;
        }
        this.send(win.ws, { type: 'subscribe', mobileId, tabId: typeof msg.tabId === 'string' ? msg.tabId : undefined });
        break;
      }
      case 'unsubscribe': {
        mob.subscribedWindowId = undefined;
        break;
      }
      case 'cmd': {
        const action = typeof msg.action === 'string' ? msg.action : '';
        if (action === 'cancelAllWindows') {
          for (const w of g.windows.values()) {
            if (!w.summary.readOnly) this.send(w.ws, { type: 'cmd', mobileId, action: 'cancelAll', payload: {} });
          }
          return;
        }
        const windowId = typeof msg.windowId === 'string' ? msg.windowId : mob.subscribedWindowId ?? '';
        const win = g.windows.get(windowId);
        if (!win) {
          this.send(mob.ws, { type: 'error', code: 'WINDOW_OFFLINE', message: 'VS Code window is offline.', windowId });
          return;
        }
        if (win.summary.readOnly) {
          this.send(mob.ws, { type: 'error', code: 'READ_ONLY', message: 'This VS Code window is in read-only mode.', windowId });
          return;
        }
        this.send(win.ws, { type: 'cmd', mobileId, action, payload: msg.payload ?? {} });
        break;
      }
      case 'pong':
        break;
    }
  }

  disconnectDevice(groupId: string, deviceId: string): void {
    const g = this.groups.get(groupId);
    if (!g) return;
    for (const [wid, w] of g.windows) {
      if (w.device.id === deviceId) {
        w.ws.close(4003, 'Device revoked');
        g.windows.delete(wid);
      }
    }
    for (const [mid, m] of g.mobiles) {
      if (m.device.id === deviceId) {
        m.ws.close(4003, 'Device revoked');
        g.mobiles.delete(mid);
      }
    }
    this.broadcastSessions(groupId);
    this.pruneGroup(groupId);
  }

  stats(): { groups: number; windows: number; mobiles: number } {
    let windows = 0;
    let mobiles = 0;
    for (const g of this.groups.values()) {
      windows += g.windows.size;
      mobiles += g.mobiles.size;
    }
    return { groups: this.groups.size, windows, mobiles };
  }

  private pingAll(): void {
    const ping = JSON.stringify({ type: 'ping', ts: Date.now() });
    for (const g of this.groups.values()) {
      for (const w of g.windows.values()) if (w.ws.readyState === w.ws.OPEN) w.ws.send(ping);
      for (const m of g.mobiles.values()) if (m.ws.readyState === m.ws.OPEN) m.ws.send(ping);
    }
  }

  private pruneGroup(groupId: string): void {
    const g = this.groups.get(groupId);
    if (g && g.windows.size === 0 && g.mobiles.size === 0) this.groups.delete(groupId);
  }
}
