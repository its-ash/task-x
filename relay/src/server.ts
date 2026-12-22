import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { WebSocketServer, type WebSocket } from 'ws';
import { RelayDb, type DeviceRow } from './db.js';
import { RelayHub, type WindowSummary } from './hub.js';

const MAX_BODY_BYTES = 64 * 1024;
const MAX_WS_PAYLOAD = 10 * 1024 * 1024;
const AUTH_TIMEOUT_MS = 10_000;

interface RateEntry {
  count: number;
  resetAt: number;
}

export interface RelayServerOptions {
  dbPath: string;
}

export interface RelayServerHandle {
  server: Server;
  db: RelayDb;
  hub: RelayHub;
  close: () => Promise<void>;
}

function sendJson(res: ServerResponse, status: number, body: unknown): void {
  const data = JSON.stringify(body);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': Buffer.byteLength(data),
    'Cache-Control': 'no-store',
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Headers': 'Authorization, Content-Type',
    'Access-Control-Allow-Methods': 'GET, POST, DELETE, OPTIONS',
  });
  res.end(data);
}

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.length;
    if (total > MAX_BODY_BYTES) throw new Error('BODY_TOO_LARGE');
    chunks.push(buf);
  }
  if (!chunks.length) return {};
  const parsed = JSON.parse(Buffer.concat(chunks).toString('utf8'));
  return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : {};
}

function bearer(req: IncomingMessage): string {
  const h = req.headers.authorization ?? '';
  return h.startsWith('Bearer ') ? h.slice(7).trim() : '';
}

function clientIp(req: IncomingMessage): string {
  const fwd = req.headers['x-forwarded-for'];
  if (typeof fwd === 'string' && fwd.trim()) return fwd.split(',')[0].trim();
  return req.socket.remoteAddress ?? 'unknown';
}

export function createRelayServer(opts: RelayServerOptions): RelayServerHandle {
  const db = new RelayDb(opts.dbPath);
  const hub = new RelayHub();
  const claimRates = new Map<string, RateEntry>();

  const checkRate = (ip: string): boolean => {
    const now = Date.now();
    const cur = claimRates.get(ip);
    if (!cur || cur.resetAt < now) {
      claimRates.set(ip, { count: 1, resetAt: now + 60_000 });
      return true;
    }
    if (cur.count >= 12) return false;
    cur.count += 1;
    return true;
  };

  const server = createServer(async (req, res) => {
    if (req.method === 'OPTIONS') {
      sendJson(res, 204, {});
      return;
    }
    const url = new URL(req.url ?? '/', 'http://localhost');
    const pathname = url.pathname;

    try {
      if (req.method === 'GET' && pathname === '/health') {
        sendJson(res, 200, { ok: true, ...hub.stats(), ts: Date.now() });
        return;
      }

      if (req.method === 'POST' && pathname === '/api/machine/register') {
        const body = await readJson(req);
        const name = typeof body.name === 'string' && body.name.trim() ? body.name.trim() : 'VS Code';
        const reg = db.registerMachine(name);
        sendJson(res, 201, reg);
        return;
      }

      if (req.method === 'POST' && pathname === '/api/pair/create') {
        const dev = db.authToken(bearer(req));
        if (!dev) return sendJson(res, 401, { error: 'Unauthorized' });
        const pair = db.createPairing(dev.group_id, dev.id);
        sendJson(res, 201, pair);
        return;
      }

      if (req.method === 'POST' && pathname === '/api/pair/claim') {
        if (!checkRate(clientIp(req))) return sendJson(res, 429, { error: 'Too many pairing attempts. Wait a minute.' });
        const body = await readJson(req);
        const code = typeof body.code === 'string' ? body.code : '';
        const deviceName = typeof body.deviceName === 'string' && body.deviceName.trim() ? body.deviceName.trim() : 'Mobile App';
        const kind = body.kind === 'machine' ? 'machine' : 'mobile';
        const claimed = db.claimPairing(code, deviceName, kind);
        if (!claimed) return sendJson(res, 400, { error: 'Invalid or expired pairing code.' });
        sendJson(res, 201, claimed);
        return;
      }

      if (req.method === 'GET' && pathname === '/api/devices') {
        const dev = db.authToken(bearer(req));
        if (!dev) return sendJson(res, 401, { error: 'Unauthorized' });
        sendJson(res, 200, { selfId: dev.id, groupId: dev.group_id, devices: db.listDevices(dev.group_id) });
        return;
      }

      const revokeMatch = /^\/api\/devices\/([^/]+)\/revoke$/.exec(pathname);
      if (req.method === 'POST' && revokeMatch) {
        const dev = db.authToken(bearer(req));
        if (!dev) return sendJson(res, 401, { error: 'Unauthorized' });
        const targetId = decodeURIComponent(revokeMatch[1]);
        const ok = db.revokeDevice(dev.group_id, targetId);
        if (!ok) return sendJson(res, 404, { error: 'Device not found' });
        hub.disconnectDevice(dev.group_id, targetId);
        sendJson(res, 200, { ok: true, revokedId: targetId });
        return;
      }

      if (req.method === 'POST' && pathname === '/api/push/register') {
        const dev = db.authToken(bearer(req));
        if (!dev) return sendJson(res, 401, { error: 'Unauthorized' });
        const body = await readJson(req);
        const token = typeof body.pushToken === 'string' && body.pushToken.trim() ? body.pushToken.trim().slice(0, 512) : null;
        db.setPushToken(dev.id, token);
        sendJson(res, 200, { ok: true });
        return;
      }

      sendJson(res, 404, { error: 'Not found' });
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Bad request';
      sendJson(res, msg === 'BODY_TOO_LARGE' ? 413 : 400, { error: msg });
    }
  });

  const wss = new WebSocketServer({ noServer: true, maxPayload: MAX_WS_PAYLOAD });

  server.on('upgrade', (req, socket, head) => {
    const url = new URL(req.url ?? '/', 'http://localhost');
    if (url.pathname !== '/ws') {
      socket.write('HTTP/1.1 404 Not Found\r\n\r\n');
      socket.destroy();
      return;
    }
    wss.handleUpgrade(req, socket, head, (ws) => {
      wss.emit('connection', ws, req);
    });
  });

  wss.on('connection', (ws: WebSocket, req: IncomingMessage) => {
    const headerToken = bearer(req);
    let device: DeviceRow | undefined = headerToken ? db.authToken(headerToken) : undefined;
    let role: 'window' | 'mobile' | undefined;
    let windowId: string | undefined;
    let mobileId: string | undefined;
    let cleanup: (() => void) | undefined;

    const authTimer = setTimeout(() => {
      if (!role) ws.close(4001, 'Auth timeout');
    }, AUTH_TIMEOUT_MS);

    ws.on('message', (raw) => {
      let msg: Record<string, unknown>;
      try {
        const parsed = JSON.parse(raw.toString('utf8'));
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return;
        msg = parsed as Record<string, unknown>;
      } catch {
        return;
      }

      if (!role) {
        if (msg.type !== 'hello') {
          ws.close(4001, 'Expected hello frame');
          return;
        }
        if (!device && typeof msg.token === 'string') {
          device = db.authToken(msg.token);
        }
        if (!device) {
          ws.close(4003, 'Invalid token');
          return;
        }
        clearTimeout(authTimer);
        if (msg.role === 'window' && device.kind === 'machine') {
          const wid = typeof msg.windowId === 'string' && msg.windowId.trim() ? msg.windowId.trim().slice(0, 128) : '';
          if (!wid) {
            ws.close(4002, 'Missing windowId');
            return;
          }
          role = 'window';
          windowId = wid;
          cleanup = hub.registerWindow(device, ws, { ...(msg as Partial<WindowSummary>), windowId: wid });
          return;
        }
        if (msg.role === 'mobile' && device.kind === 'mobile') {
          role = 'mobile';
          const reg = hub.registerMobile(device, ws);
          mobileId = reg.connId;
          cleanup = reg.cleanup;
          return;
        }
        ws.close(4003, 'Role mismatch');
        return;
      }

      if (role === 'window' && windowId && device) {
        hub.handleWindowMessage(device.group_id, windowId, msg);
      } else if (role === 'mobile' && mobileId && device) {
        hub.handleMobileMessage(device.group_id, mobileId, msg);
      }
    });

    ws.on('close', () => {
      clearTimeout(authTimer);
      cleanup?.();
    });
  });

  const close = () =>
    new Promise<void>((resolve) => {
      hub.close();
      wss.close(() => {
        server.close(() => {
          db.close();
          resolve();
        });
      });
    });

  return { server, db, hub, close };
}
