import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { lstat, mkdir, stat } from 'node:fs/promises';
import { connect, type Socket } from 'node:net';
import { homedir } from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { JsonRpcClient } from './rpc.js';
import { runtimeEnv } from './runtime.js';
import { PROTOCOL_VERSION, type CacheClaim, type CliLimitsSnapshot, type RuntimeStatus, type AgentSummary, type UsageTotals } from './protocol.js';

function fingerprint(data: unknown): string {
  return createHash('sha256').update(JSON.stringify(data)).digest('hex');
}

function dial(file: string): Promise<Socket> {
  return new Promise((resolve, reject) => {
    const socket = connect(file);
    socket.once('connect', () => resolve(socket));
    socket.once('error', reject);
  });
}

export class SharedRuntime {
  readonly windowId = 'win_' + randomBytes(16).toString('hex');
  private socket?: Socket;
  private opening?: Promise<JsonRpcClient | undefined>;
  private client?: JsonRpcClient;
  private options?: { binary: string; profile: string; dir: string };
  private retry?: NodeJS.Timeout;
  private unavailableUntil = 0;
  private readonly listeners = new Set<(client?: JsonRpcClient) => void>();
  private readonly watches = new Map<string, () => void>();

  start(binary: string, profile: string, dir = path.join(homedir(), '.cortex', 'service')) {
    this.unavailableUntil = 0;
    this.options = { binary, profile, dir };
    return this.ready();
  }

  watch(fn: (client?: JsonRpcClient) => void) {
    this.listeners.add(fn);
    if (this.client) fn(this.client);
    return {
      dispose: () => {
        this.listeners.delete(fn);
      },
    };
  }

  ready(): Promise<JsonRpcClient | undefined> {
    if (this.client || !this.options || Date.now() < this.unavailableUntil) return Promise.resolve(this.client);
    this.opening ??= this.open()
      .catch(() => undefined)
      .then((client) => {
        if (!client) this.unavailableUntil = Date.now() + 60_000;
        return client;
      })
      .finally(() => {
        this.opening = undefined;
      });
    return this.opening;
  }

  private async open(): Promise<JsonRpcClient | undefined> {
    const { binary, profile, dir } = this.options!;
    await mkdir(dir, { recursive: true, mode: 0o700 });
    const info = await lstat(dir);
    if (!info.isDirectory() || info.uid !== process.getuid?.() || info.mode & 0o077) return;
    const binStat = await stat(binary).catch(() => undefined);
    const binTag = binStat ? `${binStat.size}:${Math.trunc(binStat.mtimeMs)}` : '0';
    const file = path.join(dir, fingerprint([profile, PROTOCOL_VERSION, 1, binTag]).slice(0, 18) + '.sock');
    if (Buffer.byteLength(file) > 102) return;
    let socket: Socket | undefined;
    for (let i = 0; i < 90 && this.options; i++) {
      try {
        socket = await dial(file);
        break;
      } catch {
        if (i === 0) {
          const child = spawn(binary, ['daemon', file], { cwd: homedir(), detached: true, stdio: 'ignore', env: runtimeEnv() });
          child.on('error', () => {});
          child.unref();
        }
        await delay(75);
      }
    }
    if (!socket) return;
    const rpc = new JsonRpcClient(socket, socket);
    try {
      const res = await rpc.request<{ version: number }>(
        'client/attach',
        { protocolVersion: PROTOCOL_VERSION, windowId: this.windowId },
        { timeoutMs: 3000 },
      );
      if (!this.options || res.version !== 1 || socket.destroyed) throw new Error();
    } catch {
      socket.destroy();
      return;
    }
    this.client = rpc;
    this.socket = socket;
    socket.once('close', () => {
      rpc.dispose();
      this.client = undefined;
      for (const fn of this.listeners) fn();
      if (this.options) this.retry = setTimeout(() => void this.ready(), 1000);
    });
    rpc.onNotification('usage/changed', () => void this.updateUsage());
    rpc.onNotification('limits/changed', (p) => {
      if (p && typeof p === 'object') {
        this.cliLimits = p as CliLimitsSnapshot;
        this.onLimits?.(this.cliLimits);
      }
    });
    rpc.onNotification('cache/changed', (p) => this.watches.get((p as { key: string }).key)?.());
    for (const fn of this.listeners) fn(rpc);
    return rpc;
  }

  dispose() {
    this.options = undefined;
    clearTimeout(this.retry);
    this.socket?.destroy();
    this.listeners.clear();
    this.watches.clear();
  }

  private project = '';
  totals?: UsageTotals;
  cliLimits?: CliLimitsSnapshot;
  onUsage?: () => void;
  onLimits?: (snapshot: CliLimitsSnapshot) => void;

  get projectId(): string {
    return this.project;
  }

  async request<T>(method: string, params?: unknown, timeoutMs = 25_000): Promise<T | undefined> {
    const client = await this.ready();
    if (!client) return undefined;
    return client.request<T>(method, params, { timeoutMs });
  }

  async configureLimits(engines: Record<string, string>): Promise<void> {
    const client = await this.ready();
    if (!client) return;
    const snap = await client.request<CliLimitsSnapshot>('limits/configure', { engines }, { timeoutMs: 3000 }).catch(() => undefined);
    if (snap) {
      this.cliLimits = snap;
      this.onLimits?.(snap);
    }
  }

  pollLimits(engine?: string, force = true): void {
    void this.ready().then((client) => {
      client?.notify('limits/poll', { ...(engine ? { engine } : {}), force });
    });
  }

  async setProject(root: string) {
    this.totals = undefined;
    this.project = fingerprint(root);
    await this.updateUsage();
  }

  private async updateUsage() {
    const client = await this.ready();
    if (!client) return;
    const project = this.project;
    const totals = await client.request<UsageTotals>('usage/summary', { project }, { timeoutMs: 3000 }).catch(() => undefined);
    if (this.project !== project) return;
    this.totals = totals;
    this.onUsage?.();
  }

  record(summary: AgentSummary, cumulative: boolean) {
    const u = summary.usage,
      m = summary.metrics;
    this.client?.notify('usage/record', {
      run: fingerprint(randomBytes(24).toString('hex')),
      project: this.project,
      task: cumulative ? fingerprint([this.project, summary.taskId]) : undefined,
      counts: {
        input: u?.inputTokens ?? 0,
        output: u?.outputTokens ?? 0,
        cached: u?.cachedTokens ?? 0,
        unpriced: m?.unpricedTokens ?? 0,
        subagents: m?.subagentTokens ?? 0,
        cost: m?.costUsd ?? 0,
      },
    });
  }

  async status(): Promise<RuntimeStatus | undefined> {
    const client = await this.ready();
    return client?.request<RuntimeStatus>('runtime/status', {}, { timeoutMs: 2000 }).catch(() => undefined);
  }

  async acquire(kind: 'agent' | 'index', signal?: AbortSignal, queued?: (waiting: boolean) => void): Promise<() => void> {
    const client = await this.ready();
    if (!client) return () => {};
    const key = randomBytes(12).toString('hex');
    const release = () => client.notify('jobs/release', { key });
    let waiting = false;
    try {
      while (!(await client.request<boolean>('jobs/acquire', { kind, key }, { timeoutMs: 2500, signal }))) {
        if (!waiting) queued?.(true);
        waiting = true;
        await delay(300, undefined, { signal });
      }
      return release;
    } catch (e) {
      release();
      if (signal?.aborted) throw e;
      return () => {};
    } finally {
      if (waiting) queued?.(false);
    }
  }

  async cached<T>(identity: unknown, ttl: number, force: boolean, load: () => Promise<T>, changed?: () => void): Promise<T> {
    const client = await this.ready();
    if (!client) return load();
    const key = fingerprint(identity);
    if (changed) this.watches.set(key, changed);
    for (let i = 0; i < 410; i++) {
      const claim = await client
        .request<CacheClaim<T>>('cache/acquire', { key, ttl, force: force && !i }, { timeoutMs: 2000 })
        .catch(() => undefined);
      if (!claim) break;
      if (claim.value !== undefined) {
        if (claim.lease) {
          const lease = claim.lease;
          void load()
            .then((fresh) => client.notify('cache/publish', { key, lease, value: fresh }))
            .catch(() => client.notify('cache/publish', { key, lease, value: null }));
        }
        return claim.value;
      }
      if (claim.lease) {
        let value: T | undefined;
        try {
          value = await load();
          return value;
        } finally {
          client.notify('cache/publish', { key, lease: claim.lease, value });
        }
      }
      if (!claim.wait) break;
      await delay(250);
    }
    return load();
  }
}

export const service = new SharedRuntime();

export function sharedLookup<T>(resource: string, binary: string, ttl: number, force: boolean, load: () => Promise<T>, refresh: () => void) {
  const env = runtimeEnv();
  return service.cached(
    [
      resource,
      binary,
      env.HOME,
      env.XDG_CONFIG_HOME,
      env.CLAUDE_CONFIG_DIR,
      env.CLAUDE_CODE_USE_VERTEX,
      env.CLAUDE_CODE_USE_BEDROCK,
      env.ANTHROPIC_VERTEX_PROJECT_ID,
      env.GOOGLE_CLOUD_PROJECT,
      env.GOOGLE_APPLICATION_CREDENTIALS,
    ],
    ttl,
    force,
    load,
    refresh,
  );
}
