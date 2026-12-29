import { service, sharedLookup } from './sharedRuntime.js';
// Grok CLI (`grok --output-format stream-json`) as a chat engine: discovery, dynamic model list,
// permission mapping, and live plan usage limits (`grok usage --json`).
// The runtime side lives in runtime/src/grok_cli.rs.
import { execFile } from 'node:child_process';
import { accessSync, constants, statSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import * as vscode from 'vscode';
import type { LimitSummary } from './agyUsageFormat.js';
import { type EditMode, SECTION, chosenGrokModel, editMode, sandboxOn, setWindowChoice } from './config.js';
import {
  type GrokLimitGroup,
  type GrokUsageSnapshot,
  formatGrokGroup,
  grokLimitSummary,
  parseGrokModels,
  parseGrokUsage,
} from './grokUsageFormat.js';
import type { AgentSummary, ChatMode, CliLimitEntry, GrokRunParams, ModelInfo } from './protocol.js';
import { runtimeEnv } from './runtime.js';

export const GROK_KIND = 'grok';
export const GROK_LABEL = 'Grok CLI';
/** workspaceState: Grok session UUID per task-x task, so follow-ups resume the same session. */
export const GROK_SESSIONS_KEY = 'task-x.grokSessions';

const STORAGE_KEY = 'task-x.grokDailyUsage';
const MODELS_TTL_MS = 5 * 60_000;
const USAGE_TTL_MS = 5 * 60_000;
const CLI_TIMEOUT_MS = 15_000;

export const GROK_FALLBACK_MODELS: ModelInfo[] = [
  { id: 'default', capabilities: [], details: "Grok CLI's configured default model" },
  { id: 'grok-4.7', capabilities: ['reasoning'], details: 'Default Grok model' },
  { id: 'grok-4.6', capabilities: ['reasoning'], details: 'Grok 4.6' },
  { id: 'grok-4.5', capabilities: ['reasoning'], details: 'Grok 4.5' },
];

const isExec = (p: string) => {
  try {
    if (!statSync(p).isFile()) return false;
    accessSync(p, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/** Resolves the `grok` executable: the setting, then PATH, then common install folders. */
export function findGrok(): string | undefined {
  const configured = vscode.workspace.getConfiguration(SECTION).get<string>('grok.path', '').trim();
  if (configured) return path.isAbsolute(configured) && isExec(configured) ? configured : undefined;
  const home = homedir();
  const dirs = [...(process.env.PATH ?? '').split(path.delimiter), path.join(home, '.local', 'bin'), '/opt/homebrew/bin', '/usr/local/bin'];
  for (const d of dirs.filter(Boolean)) if (isExec(path.join(d, 'grok'))) return path.join(d, 'grok');
  return undefined;
}

export const grokModel = () => (chosenGrokModel() ?? vscode.workspace.getConfiguration(SECTION).get<string>('grok.model', '')).trim() || 'default';

export async function useGrok(model: string): Promise<void> {
  await setWindowChoice({ engine: GROK_KIND, grokModel: model === 'default' ? '' : model });
}

/**
 * Maps task-x's chat mode, edit mode, and sandbox setting onto `grok` permission flags:
 * - Ask / Plan modes -> `--permission-mode plan`
 * - Agent mode + Ask -> `--permission-mode default`
 * - Agent mode + Edit -> `--permission-mode acceptEdits`
 * - Agent mode + Auto + Sandbox off -> `--permission-mode bypassPermissions --always-approve`
 * - Agent mode + Auto + Sandbox on -> `--permission-mode auto --sandbox enabled`
 */
export function grokPermissions(
  mode: ChatMode,
  em: EditMode = editMode(),
  sandbox = sandboxOn(),
): Pick<GrokRunParams, 'permissionMode' | 'alwaysApprove' | 'sandbox'> {
  if (mode !== 'agent') return { permissionMode: 'plan', alwaysApprove: false, sandbox };
  if (em === 'ask') return { permissionMode: 'default', alwaysApprove: false, sandbox };
  if (em === 'auto') return { permissionMode: 'bypassPermissions', alwaysApprove: true, sandbox };
  return { permissionMode: 'acceptEdits', alwaysApprove: false, sandbox };
}

interface DailyBucket {
  day: string;
  runs: number;
  inputTokens: number;
  outputTokens: number;
  costUsd: number;
}

interface StoredGrokUsage {
  daily: DailyBucket;
  usage?: GrokUsageSnapshot;
  models?: ModelInfo[];
}

const todayKey = () => new Date().toISOString().slice(0, 10);
const fmtTokens = (n: number) =>
  n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${(n / 1_000).toFixed(1)}k` : String(Math.round(n));

export class GrokCli implements vscode.Disposable {
  private readonly changedEmitter = new vscode.EventEmitter<void>();
  readonly onDidChange = this.changedEmitter.event;
  private data: StoredGrokUsage;
  private modelsAt = 0;
  private modelsLoad?: Promise<void>;
  private usageAt = 0;
  private usageLoad?: Promise<void>;
  models: ModelInfo[] = [];
  usageError?: string;

  constructor(private readonly state: vscode.Memento) {
    this.data = this.load();
    if (Array.isArray(this.data.models) && this.data.models.length) {
      this.models = this.data.models;
    }
  }

  private load(): StoredGrokUsage {
    const saved = this.state.get<StoredGrokUsage>(STORAGE_KEY);
    const day = todayKey();
    const daily: DailyBucket =
      saved?.daily && saved.daily.day === day
        ? saved.daily
        : { day, runs: 0, inputTokens: 0, outputTokens: 0, costUsd: 0 };
    return { daily, usage: saved?.usage, models: saved?.models };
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

  /** Lists available models from `grok models` (cached for 5 minutes). */
  loadModels(force = false): void {
    const cliPath = findGrok();
    if (!cliPath) return;
    if (this.modelsLoad) return;
    if (!force && this.models.length && Date.now() - this.modelsAt < MODELS_TTL_MS) return;
    this.modelsLoad = sharedLookup(
      'grok/models',
      cliPath,
      MODELS_TTL_MS,
      force,
      async () => {
        const remote = await service.request<{ stdout?: string }>('grok/models', { cliPath }, CLI_TIMEOUT_MS).catch(() => undefined);
        if (remote && typeof remote.stdout === 'string') return parseGrokModels(remote.stdout);
        return new Promise<ReturnType<typeof parseGrokModels>>((resolve) => {
          execFile(cliPath, ['models'], { timeout: CLI_TIMEOUT_MS, maxBuffer: 2 << 20, env: runtimeEnv() }, (_err, stdout) =>
            resolve(stdout ? parseGrokModels(stdout) : []),
          );
        });
      },
      () => {
        this.modelsAt = 0;
        this.loadModels();
      },
    ).then((parsed) => {
      if (parsed.length) {
        this.models = parsed.map((m) => ({ id: m.id, capabilities: ['reasoning'], details: m.isDefault ? 'Default model' : undefined }));
        this.data.models = this.models;
        this.save();
      }
      this.modelsAt = Date.now();
      this.modelsLoad = undefined;
      this.changedEmitter.fire();
    });
  }

  applyDaemonLimit(entry: CliLimitEntry | undefined): void {
    if (!entry) return;
    const parsed = entry.data ? parseGrokUsage(JSON.stringify(entry.data)) : undefined;
    if (parsed?.usedPercent !== undefined) {
      this.ensureToday();
      this.data.usage = parsed;
      this.usageError = undefined;
      this.usageAt = entry.updatedMs || Date.now();
      this.save();
      this.changedEmitter.fire();
    } else if (entry.error && !this.data.usage) {
      this.usageError = entry.error;
      this.changedEmitter.fire();
    }
  }

  /** Fetches live plan usage limit via `grok usage --json`. */
  refreshUsage(force = false): Promise<void> {
    const cliPath = findGrok();
    if (!cliPath) return Promise.resolve();
    if (this.usageLoad) return this.usageLoad;
    if (!force && Date.now() - this.usageAt < USAGE_TTL_MS) return Promise.resolve();
    this.usageLoad = (async () => {
      if (await service.ready()) {
        if (force || !this.data.usage) service.pollLimits('grok', force);
        this.usageAt = Date.now();
        this.usageLoad = undefined;
        return;
      }
      const parsed = await new Promise<GrokUsageSnapshot | undefined>((resolve) => {
        execFile(cliPath, ['usage', '--json'], { timeout: CLI_TIMEOUT_MS, maxBuffer: 1 << 20, env: runtimeEnv() }, (_err, stdout) =>
          resolve(stdout ? parseGrokUsage(stdout) : undefined),
        );
      });
      if (parsed?.usedPercent !== undefined) {
        this.ensureToday();
        this.data.usage = parsed;
        this.usageError = undefined;
        this.save();
      } else {
        this.usageError = 'No usage data returned by Grok CLI.';
      }
      this.usageAt = Date.now();
      this.usageLoad = undefined;
      this.changedEmitter.fire();
    })();
    return this.usageLoad;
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

  dailySummary(): string | undefined {
    this.ensureToday();
    const d = this.data.daily;
    const totalTok = d.inputTokens + d.outputTokens;
    if (!d.runs && !totalTok && !d.costUsd) return undefined;
    return `Today (${d.day}): ${d.runs} run${d.runs === 1 ? '' : 's'} · ${fmtTokens(totalTok)} tokens${d.costUsd > 0 ? ` · $${d.costUsd.toFixed(4)}` : ''}`;
  }

  group(now = Date.now()): GrokLimitGroup | undefined {
    this.ensureToday();
    if (!this.data.usage) return undefined;
    const g = formatGrokGroup(this.data.usage, now);
    const daily = this.dailySummary();
    if (daily) g.extra = g.extra ? `${g.extra} · ${daily}` : daily;
    return g;
  }

  get limitSummary(): LimitSummary | undefined {
    if (!findGrok()) return undefined;
    this.ensureToday();
    const d = this.data.daily;
    const extra =
      d.costUsd > 0
        ? `today $${d.costUsd.toFixed(2)}`
        : d.inputTokens + d.outputTokens > 0
          ? `today ${fmtTokens(d.inputTokens + d.outputTokens)} tok`
          : undefined;
    return grokLimitSummary(this.data.usage, extra);
  }

  get note(): string | undefined {
    return undefined;
  }

  lines(): string[] {
    this.ensureToday();
    const out: string[] = [];
    if (this.data.usage) {
      const g = formatGrokGroup(this.data.usage);
      if (g.subtitle) out.push(g.subtitle);
      for (const r of g.rows) {
        out.push(`${r.label}: ${r.remainingPct}% left${r.reset ? ` (resets in ${r.reset})` : ''}`);
      }
      if (g.extra) out.push(g.extra);
    }
    const d = this.data.daily;
    const totalTok = d.inputTokens + d.outputTokens;
    out.push(`Today (${d.day}): ${d.runs} run${d.runs === 1 ? '' : 's'} · ${fmtTokens(totalTok)} tokens${d.costUsd > 0 ? ` · $${d.costUsd.toFixed(4)}` : ''}`);
    return out;
  }

  async show(): Promise<void> {
    if (!findGrok()) {
      void vscode.window.showErrorMessage('Grok CLI (grok) not found. Install it, or set task-x.grok.path.');
      return;
    }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: 'Grok CLI limits' }, () => this.refreshUsage(true));
    const items: vscode.QuickPickItem[] = this.lines().map((label) => ({ label }));
    await vscode.window.showQuickPick(items, { title: `${GROK_LABEL} limits`, placeHolder: 'Plan usage & daily stats' });
  }

  dispose(): void {
    this.changedEmitter.dispose();
  }
}
