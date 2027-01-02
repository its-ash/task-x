// Unified CLI engine adapter & registry: one contract for Claude Code, Antigravity (Gemini),
// Codex, and Grok CLIs. Each adapter can be turned on or off globally in VS Code settings so
// disabled CLIs are never probed for binaries, models, or usage limits in any window.
import * as vscode from 'vscode';
import { AGY_CONVERSATIONS_KEY, AGY_KIND, AGY_LABEL, type AgyCli, agyModel, agyPermissions, findAgy } from './agyCli.js';
import { type LimitSummary, formatCredits, resetAt, resetIn } from './agyUsageFormat.js';
import { CLAUDE_KIND, CLAUDE_LABEL, CLAUDE_SESSIONS_KEY, claudeAuth, claudeModel, claudePermissions, claudeSignIn, claudeSubagentModel, findClaude, onDidChangeClaudeAuth } from './claudeCode.js';
import type { ClaudeUsage } from './claudeUsage.js';
import { CODEX_KIND, CODEX_LABEL, CODEX_MODEL_INFO, CODEX_SESSIONS_KEY, codexModel, codexPermissions, findCodex } from './codexCli.js';
import type { CodexUsage } from './codexUsage.js';
import { SECTION, effort, useCortexTools, windowChoice } from './config.js';
import { policy } from './runParams.js';
import { GROK_FALLBACK_MODELS, GROK_KIND, GROK_LABEL, GROK_SESSIONS_KEY, type GrokCli, findGrok, grokModel, grokPermissions } from './grokCli.js';
import { agyDisabledMcp, claudeDisabledMcp, claudeMcpServers } from './mcpSources.js';
import { ClaudeModels } from './claudeModels.js';
import { WorkspaceSync } from './workspace.js';
import type { AgentSummary, ChatMode, CliLimitsSnapshot, ImageInput, ModelInfo } from './protocol.js';
import { service } from './sharedRuntime.js';

export type CliEngineId = 'claudeCode' | 'antigravity' | 'codex' | 'grok';

export const CLI_ENGINE_IDS: readonly CliEngineId[] = [CLAUDE_KIND, AGY_KIND, CODEX_KIND, GROK_KIND];

export const CLI_ENABLED_KEYS: Record<CliEngineId, string> = {
  claudeCode: 'claudeCode.enabled',
  antigravity: 'agy.enabled',
  codex: 'codex.enabled',
  grok: 'grok.enabled',
};

export interface CliLimitRow {
  label: string;
  usedPct: number;
  remainingPct: number;
  resetAt?: string;
  resetIn?: string;
}

export type LimitBrand = 'claude' | 'gemini' | 'codex' | 'grok' | 'cortex';

export interface CliLimitStat {
  label: string;
  value: string;
}

export interface CliLimitGroup {
  brand: LimitBrand;
  vendor: string;
  title: string;
  subtitle?: string;
  rows: CliLimitRow[];
  stats?: CliLimitStat[];
  extra?: string;
  empty?: string;
}

export interface CliToggleState {
  id: CliEngineId;
  label: string;
  icon: string;
  enabled: boolean;
}

export interface CliRunContext {
  extensionCtx: vscode.ExtensionContext;
  mode: ChatMode;
  chromeOn: boolean;
  chromePromptNote: () => string;
  withCortexHints: (prompt: string, opts: { useTaskTools: boolean; chrome: boolean }) => string;
  onStatusChanged: () => void;
}

export interface CliRunInput extends CliRunContext {
  prompt: string;
  taskId: string;
  cliPath: string;
  model: string;
  sessionId?: string;
  images: ImageInput[];
}

export interface CliEngineAdapter {
  readonly id: CliEngineId;
  readonly label: string;
  readonly brand: string;
  readonly icon: string;
  readonly settingKey: string;
  readonly rpcMethod: 'claude/run' | 'agy/run' | 'codex/run' | 'grok/run';
  readonly sessionsKey: string;
  readonly sessionField: 'sessionId' | 'conversationId';
  readonly taskIdPrefix: string;
  readonly refreshOnFinally?: boolean;
  readonly onDidChange: vscode.Event<void>;
  isEnabled(): boolean;
  /** Resolves the CLI executable, returning undefined immediately when disabled. */
  findPath(): string | undefined;
  selectedModel(): string;
  models(): ModelInfo[];
  limitSummary(): LimitSummary | undefined;
  note(): string | undefined;
  refreshModels(force?: boolean): void;
  refreshUsage(force?: boolean): Promise<void>;
  limitGroups(now: number): CliLimitGroup[];
  recordRun(summary: AgentSummary): void;
  showUsage(): Promise<void>;
  beforeRun?(ctx: CliRunContext): Promise<void>;
  decoratePrompt?(prompt: string, ctx: CliRunContext): string;
  buildParams(input: CliRunInput): Record<string, unknown> | Promise<Record<string, unknown>>;
}

export function isCliEngineId(id: string | undefined): id is CliEngineId {
  return id === CLAUDE_KIND || id === AGY_KIND || id === CODEX_KIND || id === GROK_KIND;
}

export function isCliEnabled(id: CliEngineId): boolean {
  return vscode.workspace.getConfiguration(SECTION).get<boolean>(CLI_ENABLED_KEYS[id], true) !== false;
}

export async function setCliEnabled(id: CliEngineId, enabled: boolean): Promise<void> {
  await vscode.workspace.getConfiguration(SECTION).update(CLI_ENABLED_KEYS[id], enabled, vscode.ConfigurationTarget.Global);
}

export class CliEngineRegistry implements vscode.Disposable {
  private readonly changedEmitter = new vscode.EventEmitter<void>();
  readonly onDidChange = this.changedEmitter.event;
  readonly claudeModels = new ClaudeModels(() => this.changedEmitter.fire());
  private readonly adapters: readonly CliEngineAdapter[];
  private readonly subs: vscode.Disposable[] = [];

  constructor(
    readonly agy: AgyCli,
    readonly claude: ClaudeUsage,
    readonly codex: CodexUsage,
    readonly grok: GrokCli,
  ) {
    const claudeAdapter: CliEngineAdapter = {
      id: CLAUDE_KIND,
      label: CLAUDE_LABEL,
      brand: CLAUDE_KIND,
      icon: 'sparkle',
      settingKey: CLI_ENABLED_KEYS.claudeCode,
      rpcMethod: 'claude/run',
      sessionsKey: CLAUDE_SESSIONS_KEY,
      sessionField: 'sessionId',
      taskIdPrefix: 'c',
      onDidChange: claude.onDidChange,
      isEnabled: () => isCliEnabled(CLAUDE_KIND),
      findPath: () => (isCliEnabled(CLAUDE_KIND) ? findClaude() : undefined),
      selectedModel: () => claudeModel(),
      models: () => this.claudeModels.list,
      limitSummary: () => (isCliEnabled(CLAUDE_KIND) ? claude.limitSummary : undefined),
      note: () => claude.note,
      refreshModels: (force) => this.claudeModels.refresh(claudeAdapter.findPath(), WorkspaceSync.root(), force),
      refreshUsage: (force = false) => (isCliEnabled(CLAUDE_KIND) && findClaude() ? claude.refreshUsage(force) : Promise.resolve()),
      limitGroups: () => {
        const rows: CliLimitRow[] = claude.allLimits().map((l) => ({
          label: l.label,
          usedPct: l.usedPct,
          remainingPct: l.remainingPct,
          ...(l.resetAt ? { resetAt: l.resetAt } : {}),
          ...(l.reset ? { resetIn: l.reset } : {}),
        }));
        return [{
          brand: 'claude',
          vendor: 'Claude',
          title: CLAUDE_LABEL,
          subtitle: 'Anthropic Claude Code',
          rows,
          extra: claude.dailySummary(),
          empty: rows.length ? undefined : 'Waiting for usage snapshot…',
        }];
      },
      recordRun: (summary) => {
        claude.recordRun(summary);
        void claude.refreshUsage(true);
      },
      showUsage: () => claude.show(),
      beforeRun: async ({ onStatusChanged }) => {
        if (!(await claudeAuth()).loggedIn) {
          void vscode.window.showWarningMessage('Sign in to your Anthropic account to use Claude Code.', 'Sign In').then((pick) => pick && claudeSignIn(onStatusChanged));
          throw new Error('Not signed in to Anthropic. Run "cortex: Sign In with Anthropic".');
        }
      },
      decoratePrompt: (prompt, { chromeOn, chromePromptNote }) => (chromeOn ? prompt + chromePromptNote() : prompt),
      buildParams: async ({ extensionCtx, prompt, taskId, cliPath, mode, model, sessionId, images, chromeOn }) => {
        await this.claudeModels.refresh(cliPath, WorkspaceSync.root());
        const budget = vscode.workspace.getConfiguration(SECTION).get<number>('claudeCode.maxBudgetUsd', 0);
        return {
          prompt,
          taskId,
          cliPath,
          chatMode: mode,
          model: this.claudeModels.override(model),
          subagentModel: this.claudeModels.override(claudeSubagentModel()),
          sessionId,
          maxBudgetUsd: budget > 0 ? budget : undefined,
          useTaskTools: useCortexTools(),
          images,
          mcpServers: claudeMcpServers(extensionCtx),
          disabledMcp: [...claudeDisabledMcp(extensionCtx), ...(windowChoice().offTools ?? []).map((t) => `cortex__${t}`)],
          effort: effort(),
          ...(chromeOn ? { chrome: true } : {}),
          ...claudePermissions(mode),
          denyTools: policy().deny,
          allowTools: policy().allow,
          allowOutsideEdit: policy().allowOutsideEdit === true,
        };
      },
    };

    const agyAdapter: CliEngineAdapter = {
      id: AGY_KIND,
      label: AGY_LABEL,
      brand: AGY_KIND,
      icon: 'rocket',
      settingKey: CLI_ENABLED_KEYS.antigravity,
      rpcMethod: 'agy/run',
      sessionsKey: AGY_CONVERSATIONS_KEY,
      sessionField: 'conversationId',
      taskIdPrefix: 'c',
      refreshOnFinally: true,
      onDidChange: agy.onDidChange,
      isEnabled: () => isCliEnabled(AGY_KIND),
      findPath: () => (isCliEnabled(AGY_KIND) ? findAgy() : undefined),
      selectedModel: () => agyModel(),
      models: () => [{ id: 'default', capabilities: [], details: "agy's default model" }, ...agy.models.map((m) => ({ id: m.id, capabilities: [], details: m.label }))],
      limitSummary: () => (isCliEnabled(AGY_KIND) ? agy.limitSummary : undefined),
      note: () => agy.note,
      refreshModels: (force = false) => {
        if (isCliEnabled(AGY_KIND) && findAgy()) agy.loadModels(force);
      },
      refreshUsage: (force = false) => (isCliEnabled(AGY_KIND) && findAgy() ? agy.refreshUsage(force) : Promise.resolve()),
      limitGroups: (now) => {
        const u = agy.usage;
        if (!u || !u.groups.length) {
          return [{
            brand: 'gemini',
            vendor: 'Gemini',
            title: 'Gemini / Antigravity CLI',
            subtitle: 'Google Gemini',
            rows: [],
            empty: agy.usageError ? `Unavailable: ${agy.usageError}` : 'Waiting for usage snapshot…',
          }];
        }
        const groups: CliLimitGroup[] = u.groups.map((g) => {
          const buckets = [...g.buckets].sort((a, b) => (a.window === '5h' ? -1 : b.window === '5h' ? 1 : 0));
          const rows: CliLimitRow[] = buckets.map((b) => {
            const rem = Math.max(0, Math.min(1, Number.isFinite(b.remainingFraction) ? b.remainingFraction : 0));
            const remainingPct = Math.round(rem * 100);
            const is5h = b.window === '5h';
            const rIn = resetIn(b.resetTime, now);
            const rAt = is5h ? resetAt(b.resetTime, now) : '';
            return {
              label: is5h ? '5-hour limit' : b.window === 'weekly' ? '7-day weekly limit' : b.name || b.window,
              usedPct: 100 - remainingPct,
              remainingPct,
              ...(rAt ? { resetAt: rAt } : {}),
              ...(rIn ? { resetIn: rIn } : {}),
            };
          });
          const isClaudeGroup = /claude|opus|sonnet|haiku/i.test(g.name);
          return {
            brand: isClaudeGroup ? 'claude' : 'gemini',
            vendor: isClaudeGroup ? 'Claude · Antigravity' : 'Gemini',
            title: g.name,
            subtitle: isClaudeGroup ? 'Anthropic via Antigravity CLI' : 'Google Gemini · Antigravity CLI',
            rows,
          };
        });
        if (u.credits && groups.length) {
          groups[groups.length - 1].extra = `AI credits: ${formatCredits(u.credits.remaining)}`;
        }
        return groups;
      },
      recordRun: () => {
        void agy.refreshUsage(true);
      },
      showUsage: () => agy.show(),
      decoratePrompt: (prompt, { mode, chromeOn, withCortexHints }) => {
        const perms = agyPermissions(mode);
        let out = prompt;
        if (perms.sandbox === false) out += '\n\n(Terminal sandbox is disabled for this session; run commands directly without passing BypassSandbox.)';
        return withCortexHints(out, { useTaskTools: useCortexTools(), chrome: chromeOn });
      },
      buildParams: ({ extensionCtx, prompt, taskId, cliPath, mode, model, sessionId, images, chromeOn }) => {
        const perms = agyPermissions(mode);
        const offTools = (windowChoice().offTools ?? []).filter((t) => /^[\w.-]{1,64}$/.test(t));
        const offMcp = agyDisabledMcp(extensionCtx);
        return {
          prompt,
          taskId,
          cliPath,
          chatMode: mode,
          model: model === 'default' ? undefined : model,
          conversationId: sessionId,
          effort: effort(),
          useTaskTools: useCortexTools(),
          ...(offTools.length ? { disabledTools: offTools } : {}),
          ...(offMcp.length ? { disabledMcp: offMcp } : {}),
          ...(chromeOn ? { chrome: true } : {}),
          images,
          ...perms,
          denyTools: policy().deny,
          allowTools: policy().allow,
          allowOutsideEdit: policy().allowOutsideEdit === true,
        };
      },
    };

    const codexAdapter: CliEngineAdapter = {
      id: CODEX_KIND,
      label: CODEX_LABEL,
      brand: 'openai',
      icon: 'terminal',
      settingKey: CLI_ENABLED_KEYS.codex,
      rpcMethod: 'codex/run',
      sessionsKey: CODEX_SESSIONS_KEY,
      sessionField: 'sessionId',
      taskIdPrefix: 'c',
      onDidChange: codex.onDidChange,
      isEnabled: () => isCliEnabled(CODEX_KIND),
      findPath: () => (isCliEnabled(CODEX_KIND) ? findCodex() : undefined),
      selectedModel: () => codexModel(),
      models: () => (codex.models.length ? codex.models : CODEX_MODEL_INFO),
      limitSummary: () => (isCliEnabled(CODEX_KIND) ? codex.limitSummary : undefined),
      note: () => codex.note,
      refreshModels: (force = false) => (isCliEnabled(CODEX_KIND) && findCodex() ? codex.refreshModels(force) : Promise.resolve()),
      refreshUsage: (force = false) => (isCliEnabled(CODEX_KIND) && findCodex() ? codex.refreshUsage(force) : Promise.resolve()),
      limitGroups: (now) => {
        const list = codex.groups(now);
        if (!list.length) {
          return [{
            brand: 'codex',
            vendor: 'Codex · ChatGPT',
            title: CODEX_LABEL,
            subtitle: 'OpenAI Codex',
            rows: [],
            extra: codex.dailySummary(),
            empty: codex.usageError ? `Unavailable: ${codex.usageError}` : 'Waiting for usage snapshot…',
          }];
        }
        return list.map((g) => ({
          brand: 'codex',
          vendor: 'Codex · ChatGPT',
          title: g.title,
          subtitle: g.subtitle ?? 'OpenAI Codex',
          rows: g.rows.map((r) => ({
            label: r.label,
            usedPct: r.usedPct,
            remainingPct: r.remainingPct,
            ...(r.resetAt ? { resetAt: r.resetAt } : {}),
            ...(r.reset ? { resetIn: r.reset } : {}),
          })),
          ...(g.extra ? { extra: g.extra } : {}),
        }));
      },
      recordRun: (summary) => {
        codex.recordRun(summary);
        void codex.refreshUsage(true);
      },
      showUsage: () => codex.show(),
      buildParams: ({ prompt, taskId, cliPath, mode, model, sessionId, images }) => ({
        prompt,
        taskId,
        cliPath,
        chatMode: mode,
        model: model === 'default' ? undefined : model,
        sessionId,
        effort: effort(),
        images,
        ...codexPermissions(mode),
        denyTools: policy().deny,
        allowTools: policy().allow,
      }),
    };

    const grokAdapter: CliEngineAdapter = {
      id: GROK_KIND,
      label: GROK_LABEL,
      brand: GROK_KIND,
      icon: 'zap',
      settingKey: CLI_ENABLED_KEYS.grok,
      rpcMethod: 'grok/run',
      sessionsKey: GROK_SESSIONS_KEY,
      sessionField: 'sessionId',
      taskIdPrefix: 'g',
      onDidChange: grok.onDidChange,
      isEnabled: () => isCliEnabled(GROK_KIND),
      findPath: () => (isCliEnabled(GROK_KIND) ? findGrok() : undefined),
      selectedModel: () => grokModel(),
      models: () =>
        grok.models.length
          ? [{ id: 'default', capabilities: [], details: "Grok CLI's configured default model" }, ...grok.models]
          : GROK_FALLBACK_MODELS,
      limitSummary: () => (isCliEnabled(GROK_KIND) ? grok.limitSummary : undefined),
      note: () => grok.note,
      refreshModels: (force = false) => {
        if (isCliEnabled(GROK_KIND) && findGrok()) grok.loadModels(force);
      },
      refreshUsage: (force = false) => (isCliEnabled(GROK_KIND) && findGrok() ? grok.refreshUsage(force) : Promise.resolve()),
      limitGroups: (now) => {
        const g = grok.group(now);
        if (!g || !g.rows.length) {
          return [{
            brand: 'grok',
            vendor: 'Grok',
            title: GROK_LABEL,
            subtitle: 'xAI Grok',
            rows: [],
            extra: grok.dailySummary(),
            empty: grok.usageError ? `Unavailable: ${grok.usageError}` : 'Waiting for usage snapshot…',
          }];
        }
        return [{
          brand: 'grok',
          vendor: 'Grok',
          title: g.title,
          subtitle: g.subtitle ?? 'xAI Grok',
          rows: g.rows.map((r) => ({
            label: r.label,
            usedPct: r.usedPct,
            remainingPct: r.remainingPct,
            ...(r.resetAt ? { resetAt: r.resetAt } : {}),
            ...(r.reset ? { resetIn: r.reset } : {}),
          })),
          ...(g.extra ? { extra: g.extra } : {}),
        }];
      },
      recordRun: (summary) => {
        grok.recordRun(summary);
        void grok.refreshUsage(true);
      },
      showUsage: () => grok.show(),
      buildParams: ({ prompt, taskId, cliPath, mode, model, sessionId, images }) => ({
        prompt,
        taskId,
        cliPath,
        chatMode: mode,
        model: model === 'default' ? undefined : model,
        sessionId,
        effort: effort(),
        images,
        ...grokPermissions(mode),
        denyTools: policy().deny,
        allowTools: policy().allow,
      }),
    };

    this.adapters = [claudeAdapter, agyAdapter, codexAdapter, grokAdapter];
    for (const a of this.adapters) {
      this.subs.push(a.onDidChange(() => this.changedEmitter.fire()));
    }
    this.subs.push(
      onDidChangeClaudeAuth(() => claudeAdapter.refreshModels(true)),
      vscode.workspace.onDidChangeConfiguration((e) => {
        if (e.affectsConfiguration('cortex.claudeCode.path') || e.affectsConfiguration('cortex.claudeCode.enabled')) claudeAdapter.refreshModels(true);
        const pathKeys = ['claudeCode.path', 'agy.path', 'codex.path', 'grok.path'];
        if ([...Object.values(CLI_ENABLED_KEYS), ...pathKeys].some((k) => e.affectsConfiguration(`${SECTION}.${k}`))) {
          void service.configureLimits(this.enabledPaths());
          this.changedEmitter.fire();
        }
      }),
    );
  }

  /** Map of currently ON and installed CLI engines (`engineId -> absolutePath`), sent to the central daemon. */
  enabledPaths(): Record<string, string> {
    const out: Record<string, string> = {};
    for (const a of this.adapters) {
      const p = a.findPath();
      if (p) out[a.id] = p;
    }
    return out;
  }

  /** Applies a centralized 5-minute usage snapshot bubbled from the daemon. */
  applyDaemonLimits(snap: CliLimitsSnapshot): void {
    const entries = snap?.entries;
    if (!entries || typeof entries !== 'object') return;
    if (isCliEnabled(CLAUDE_KIND)) this.claude.applyDaemonLimit(entries[CLAUDE_KIND]);
    if (isCliEnabled(AGY_KIND)) this.agy.applyDaemonLimit(entries[AGY_KIND]);
    if (isCliEnabled(CODEX_KIND)) this.codex.applyDaemonLimit(entries[CODEX_KIND]);
    if (isCliEnabled(GROK_KIND)) this.grok.applyDaemonLimit(entries[GROK_KIND]);
  }

  all(): readonly CliEngineAdapter[] {
    return this.adapters;
  }

  enabled(): CliEngineAdapter[] {
    return this.adapters.filter((a) => a.isEnabled());
  }

  available(): CliEngineAdapter[] {
    return this.adapters.filter((a) => a.isEnabled() && !!a.findPath());
  }

  byId(id: string | undefined): CliEngineAdapter | undefined {
    return id ? this.adapters.find((a) => a.id === id) : undefined;
  }

  toggles(): CliToggleState[] {
    return this.adapters.map((a) => ({
      id: a.id,
      label: a.label,
      icon: a.icon,
      enabled: a.isEnabled(),
    }));
  }

  async setEnabled(id: CliEngineId, enabled: boolean): Promise<void> {
    await setCliEnabled(id, enabled);
    void service.configureLimits(this.enabledPaths());
    if (enabled) {
      const adapter = this.byId(id);
      if (adapter?.findPath()) {
        adapter.refreshModels(false);
      }
    }
    this.changedEmitter.fire();
  }

  dispose(): void {
    for (const s of this.subs) s.dispose();
    this.changedEmitter.dispose();
  }
}
