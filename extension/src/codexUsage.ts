import { service } from './sharedRuntime.js';
// Tracks and fetches OpenAI Codex CLI models (`model/list` + `~/.codex/models_cache.json`),
// daily usage, and live rate-limit windows (`account/rateLimits/read`) via `codex app-server`.
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import * as vscode from 'vscode';
import type { LimitSummary } from './agyUsageFormat.js';
import { CODEX_LABEL, findCodex } from './codexCli.js';
import {
  type CodexLimitGroup,
  type CodexRateLimitBucket,
  codexLimitSummary,
  formatCodexGroups,
  mergeCodexContextWindows,
  parseCodexModelsCache,
  parseCodexModelsRpc,
  parseCodexRateLimits,
} from './codexUsageFormat.js';
import type { AgentSummary, CliLimitEntry, ModelInfo } from './protocol.js';
import { runtimeEnv } from './runtime.js';

const STORAGE_KEY = 'cortex.codexDailyUsage';
const MODELS_TTL_MS = 5 * 60_000;
const USAGE_TTL_MS = 5 * 60_000;
const USAGE_TIMEOUT_MS = 15_000;

interface DailyBucket {
  day: string;
  runs: number;
  inputTokens: number;
  outputTokens: number;
  costUsd: number;
}

interface StoredCodexUsage {
  daily: DailyBucket;
  buckets: CodexRateLimitBucket[];
  models?: ModelInfo[];
}

function readCodexModelsCache(): ModelInfo[] {
  try {
    const codexHome = process.env.CODEX_HOME?.trim() || path.join(homedir(), '.codex');
    const raw = JSON.parse(readFileSync(path.join(codexHome, 'models_cache.json'), 'utf8')) as unknown;
    return parseCodexModelsCache(raw);
  } catch {
    return [];
  }
}

function codexAppServerRequest(cliPath: string, method: string): Promise<{ result?: unknown; error?: string }> {
  return new Promise((resolve) => {
    let settled = false;
    let buf = '';
    const child = spawn(cliPath, ['app-server'], { env: runtimeEnv(), stdio: ['pipe', 'pipe', 'ignore'] });

    const done = (res: { result?: unknown; error?: string }) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try {
        child.kill();
      } catch {
        // Ignore already-exited process.
      }
      resolve(res);
    };

    const timer = setTimeout(() => done({ error: `Timed out waiting for Codex ${method}.` }), USAGE_TIMEOUT_MS);

    child.on('error', (err) => done({ error: err.message }));
    child.on('exit', () => done({ error: `Codex app-server exited before answering ${method}.` }));

    child.stdout?.setEncoding('utf8');
    child.stdout?.on('data', (chunk: string) => {
      buf += chunk;
      let nl: number;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line.startsWith('{')) continue;
        try {
          const msg = JSON.parse(line) as { id?: number; result?: unknown; error?: { message?: string } };
          if (msg.id !== 2) continue;
          if (msg.error) return done({ error: msg.error.message || `Codex ${method} failed.` });
          return done({ result: msg.result });
        } catch {
          // Ignore non-JSON or unrelated lines.
        }
      }
    });

    try {
      child.stdin?.write(
        `${JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { clientInfo: { name: 'cortex', version: '0.1.0' } } })}\n` +
          `${JSON.stringify({ jsonrpc: '2.0', method: 'initialized', params: {} })}\n` +
          `${JSON.stringify({ jsonrpc: '2.0', id: 2, method, params: {} })}\n`,
      );
    } catch (err) {
      done({ error: err instanceof Error ? err.message : String(err) });
    }
  });
}

async function fetchCodexRateLimits(cliPath: string): Promise<{ buckets?: CodexRateLimitBucket[]; error?: string }> {
  const res = await codexAppServerRequest(cliPath, 'account/rateLimits/read');
  if (res.error) return { error: res.error };
  const buckets = parseCodexRateLimits(res.result);
  return buckets.length ? { buckets } : { error: 'No rate limits returned by Codex CLI.' };
}

async function fetchCodexModels(cliPath: string): Promise<ModelInfo[]> {
  const res = await codexAppServerRequest(cliPath, 'model/list');
  if (res.error) return [];
  return mergeCodexContextWindows(parseCodexModelsRpc(res.result), readCodexModelsCache());
}

const todayKey = () => new Date().toISOString().slice(0, 10);
const fmtTokens = (n: number) =>
  n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${(n / 1_000).toFixed(1)}k` : String(Math.round(n));

export class CodexUsage implements vscode.Disposable {
  private readonly changedEmitter = new vscode.EventEmitter<void>();
  readonly onDidChange = this.changedEmitter.event;
  private data: StoredCodexUsage;
  private modelsAt = 0;
  private modelsLoad?: Promise<void>;
  private usageAt = 0;
  private usageLoad?: Promise<void>;
  models: ModelInfo[] = [];
  usageError?: string;

  constructor(private readonly state: vscode.Memento) {
    this.data = this.load();
    const cached = readCodexModelsCache();
    if (cached.length) {
      this.models = cached;
    } else if (Array.isArray(this.data.models) && this.data.models.length) {
      this.models = this.data.models;
    }
  }

  private load(): StoredCodexUsage {
    const saved = this.state.get<StoredCodexUsage>(STORAGE_KEY);
    const day = todayKey();
    const daily: DailyBucket =
      saved?.daily && saved.daily.day === day
        ? saved.daily
        : { day, runs: 0, inputTokens: 0, outputTokens: 0, costUsd: 0 };
    return {
      daily,
      buckets: Array.isArray(saved?.buckets) ? saved.buckets : [],
      models: Array.isArray(saved?.models) ? saved.models : undefined,
    };
  }

  refreshModels(force = false): Promise<void> {
    const cliPath = findCodex();
    if (!cliPath) return Promise.resolve();
    if (this.modelsLoad) return this.modelsLoad;
    if (!force && this.models.length && Date.now() - this.modelsAt < MODELS_TTL_MS) return Promise.resolve();
    this.modelsLoad = (async () => {
      const live = await fetchCodexModels(cliPath);
      const next = live.length ? live : readCodexModelsCache();
      if (next.length) {
        this.models = next;
        this.data.models = next;
        this.save();
        this.changedEmitter.fire();
      }
      this.modelsAt = Date.now();
      this.modelsLoad = undefined;
    })();
    return this.modelsLoad;
  }

  private ensureToday(): void {
    const day = todayKey();
    if (this.data.daily.day !== day) {
      this.data.daily = { day, runs: 0, inputTokens: 0, outputTokens: 0, costUsd: 0 };
    }
  }

  private save(): void {
    void this.state.update(STORAGE_KEY, this.data);
  }

  recordRun(summary: AgentSummary): void {
    this.ensureToday();
    this.data.daily.runs += 1;
    this.data.daily.inputTokens += summary.usage?.inputTokens ?? 0;
    this.data.daily.outputTokens += summary.usage?.outputTokens ?? 0;
    if (typeof summary.metrics?.costUsd === 'number' && Number.isFinite(summary.metrics.costUsd)) {
      this.data.daily.costUsd += summary.metrics.costUsd;
    }
    this.save();
    this.changedEmitter.fire();
  }

  applyDaemonLimit(entry: CliLimitEntry | undefined): void {
    if (!entry) return;
    const buckets = entry.data ? parseCodexRateLimits(entry.data) : [];
    if (buckets.length) {
      this.ensureToday();
      this.data.buckets = buckets;
      this.usageError = undefined;
      this.usageAt = entry.updatedMs || Date.now();
      this.save();
      this.changedEmitter.fire();
    } else if (entry.error && !this.data.buckets.length) {
      this.usageError = entry.error;
      this.changedEmitter.fire();
    }
  }

  refreshUsage(force = false): Promise<void> {
    const cliPath = findCodex();
    if (!cliPath) return Promise.resolve();
    if (this.usageLoad) return this.usageLoad;
    if (!force && Date.now() - this.usageAt < USAGE_TTL_MS) return Promise.resolve();
    this.usageLoad = (async () => {
      if (await service.ready()) {
        if (force || !this.data.buckets.length) service.pollLimits('codex', force);
        this.usageAt = Date.now();
        this.usageLoad = undefined;
        return;
      }
      const res = await fetchCodexRateLimits(cliPath);
      if (res.buckets?.length) {
        this.ensureToday();
        this.data.buckets = res.buckets;
        this.usageError = undefined;
        this.save();
      } else if (res.error) {
        this.usageError = res.error;
      }
      this.usageAt = Date.now();
      this.usageLoad = undefined;
      this.changedEmitter.fire();
    })();
    return this.usageLoad;
  }

  dailySummary(): string | undefined {
    this.ensureToday();
    const d = this.data.daily;
    const totalTok = d.inputTokens + d.outputTokens;
    if (!d.runs && !totalTok && !d.costUsd) return undefined;
    return `Today (${d.day}): ${d.runs} run${d.runs === 1 ? '' : 's'} · ${fmtTokens(totalTok)} tokens${d.costUsd > 0 ? ` · $${d.costUsd.toFixed(4)}` : ''}`;
  }

  groups(now = Date.now()): CodexLimitGroup[] {
    this.ensureToday();
    const groups = formatCodexGroups(this.data.buckets, now);
    const daily = this.dailySummary();
    if (daily && groups.length) {
      const last = groups[groups.length - 1];
      last.extra = last.extra ? `${last.extra} · ${daily}` : daily;
    }
    return groups;
  }

  get limitSummary(): LimitSummary | undefined {
    if (!findCodex()) return undefined;
    this.ensureToday();
    const d = this.data.daily;
    const extra =
      d.costUsd > 0
        ? `today $${d.costUsd.toFixed(2)}`
        : d.inputTokens + d.outputTokens > 0
          ? `today ${fmtTokens(d.inputTokens + d.outputTokens)} tok`
          : undefined;
    return codexLimitSummary(this.data.buckets, extra);
  }

  get note(): string | undefined {
    return undefined;
  }

  lines(): string[] {
    this.ensureToday();
    const out: string[] = [];
    for (const g of formatCodexGroups(this.data.buckets)) {
      const prefix = this.data.buckets.length > 1 ? `${g.title} — ` : '';
      for (const r of g.rows) {
        out.push(`${prefix}${r.label}: ${r.remainingPct}% left${r.reset ? ` (resets in ${r.reset})` : ''}`);
      }
    }
    const d = this.data.daily;
    const totalTok = d.inputTokens + d.outputTokens;
    out.push(`Today (${d.day}): ${d.runs} run${d.runs === 1 ? '' : 's'} · ${fmtTokens(totalTok)} tokens${d.costUsd > 0 ? ` · $${d.costUsd.toFixed(4)}` : ''}`);
    return out;
  }

  async show(): Promise<void> {
    if (!findCodex()) {
      void vscode.window.showErrorMessage('Codex CLI (codex) not found. Install @openai/codex or set cortex.codex.path.');
      return;
    }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: 'Codex CLI limits' }, () => this.refreshUsage(true));
    const items: vscode.QuickPickItem[] = [
      ...this.lines().map((label) => ({ label })),
      { label: '$(link-external) Open Codex usage dashboard', detail: 'https://chatgpt.com/codex/settings/usage' },
    ];
    const pick = await vscode.window.showQuickPick(items, { title: `${CODEX_LABEL} limits`, placeHolder: 'Hourly & weekly rate-limit windows' });
    if (pick?.detail) await vscode.env.openExternal(vscode.Uri.parse(pick.detail));
  }

  dispose(): void {
    this.changedEmitter.dispose();
  }
}
