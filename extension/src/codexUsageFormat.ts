// Pure parser and formatter for Codex CLI (`codex app-server` -> `account/rateLimits/read`).
// No vscode import, so plain Node unit tests can cover it directly.
import { type LimitBarWindow, type LimitSummary, resetAt, resetIn } from './agyUsageFormat.js';

export interface CodexRateWindow {
  usedPercent: number;
  windowDurationMins?: number;
  resetsAt?: number;
}

export interface CodexCreditsInfo {
  hasCredits?: boolean;
  unlimited?: boolean;
  balance?: string;
}

export interface CodexRateLimitBucket {
  limitId: string;
  limitName?: string;
  planType?: string;
  primary?: CodexRateWindow;
  secondary?: CodexRateWindow;
  credits?: CodexCreditsInfo;
}

export interface CodexLimitRow {
  key: string;
  label: string;
  usedPct: number;
  remainingPct: number;
  reset?: string;
  resetAt?: string;
}

export interface CodexLimitGroup {
  id: string;
  title: string;
  subtitle?: string;
  rows: CodexLimitRow[];
  extra?: string;
}

const clampPct = (n: number): number => Math.max(0, Math.min(100, Number.isFinite(n) ? n : 0));

function toIso(unix?: number): string | undefined {
  if (typeof unix !== 'number' || !Number.isFinite(unix) || unix <= 0) return undefined;
  return new Date(unix < 1e12 ? unix * 1000 : unix).toISOString();
}

function parseWindow(raw: unknown): CodexRateWindow | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const o = raw as Record<string, unknown>;
  if (typeof o.usedPercent !== 'number' || !Number.isFinite(o.usedPercent)) return undefined;
  return {
    usedPercent: clampPct(o.usedPercent),
    windowDurationMins: typeof o.windowDurationMins === 'number' && Number.isFinite(o.windowDurationMins) ? o.windowDurationMins : undefined,
    resetsAt: typeof o.resetsAt === 'number' && Number.isFinite(o.resetsAt) ? o.resetsAt : undefined,
  };
}

function parseBucket(raw: unknown, fallbackId = 'codex'): CodexRateLimitBucket | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const o = raw as Record<string, unknown>;
  const primary = parseWindow(o.primary);
  const secondary = parseWindow(o.secondary);
  if (!primary && !secondary) return undefined;
  const limitId = typeof o.limitId === 'string' && o.limitId.trim() ? o.limitId.trim() : fallbackId;
  const limitName = typeof o.limitName === 'string' && o.limitName.trim() ? o.limitName.trim() : undefined;
  const planType = typeof o.planType === 'string' && o.planType.trim() ? o.planType.trim() : undefined;
  const c = o.credits && typeof o.credits === 'object' ? (o.credits as Record<string, unknown>) : undefined;
  const credits: CodexCreditsInfo | undefined = c
    ? {
        hasCredits: typeof c.hasCredits === 'boolean' ? c.hasCredits : undefined,
        unlimited: typeof c.unlimited === 'boolean' ? c.unlimited : undefined,
        balance: typeof c.balance === 'string' ? c.balance : undefined,
      }
    : undefined;
  return { limitId, limitName, planType, primary, secondary, credits };
}

/** Parses the `result` object returned by `account/rateLimits/read`. */
export function parseCodexRateLimits(result: unknown): CodexRateLimitBucket[] {
  if (!result || typeof result !== 'object') return [];
  const o = result as Record<string, unknown>;
  const out: CodexRateLimitBucket[] = [];
  if (o.rateLimitsByLimitId && typeof o.rateLimitsByLimitId === 'object' && !Array.isArray(o.rateLimitsByLimitId)) {
    for (const [id, raw] of Object.entries(o.rateLimitsByLimitId as Record<string, unknown>)) {
      const b = parseBucket(raw, id);
      if (b) out.push(b);
    }
  }
  if (!out.length && o.rateLimits) {
    const b = parseBucket(o.rateLimits, 'codex');
    if (b) out.push(b);
  }
  return out.sort((a, b) => (a.limitId === 'codex' ? -1 : b.limitId === 'codex' ? 1 : a.limitId.localeCompare(b.limitId)));
}

export function codexWindowLabel(mins: number | undefined, role: 'primary' | 'secondary'): string {
  if (typeof mins === 'number' && Number.isFinite(mins) && mins > 0) {
    if (mins === 60) return 'Hourly limit';
    if (mins < 60) return `${Math.round(mins)}-min limit`;
    if (mins === 300) return '5-hour limit';
    if (mins < 1440 && mins % 60 === 0) return `${Math.round(mins / 60)}-hour limit`;
    if (mins === 1440) return 'Daily limit';
    if (mins === 10080) return '7-day weekly limit';
    if (mins % 1440 === 0) return `${Math.round(mins / 1440)}-day limit`;
  }
  return role === 'primary' ? '5-hour limit' : '7-day weekly limit';
}

export function codexShortWindowLabel(mins: number | undefined, role: 'primary' | 'secondary'): string {
  if (typeof mins === 'number' && Number.isFinite(mins) && mins > 0) {
    if (mins === 10080) return 'Week';
    if (mins === 1440) return 'Day';
    if (mins < 1440 && mins % 60 === 0) return `${Math.round(mins / 60)}h`;
    if (mins % 1440 === 0) return `${Math.round(mins / 1440)}d`;
  }
  return role === 'primary' ? '5h' : 'Week';
}

const fmtPlan = (plan?: string): string | undefined =>
  plan ? plan.charAt(0).toUpperCase() + plan.slice(1) : undefined;

export function formatCodexGroups(buckets: CodexRateLimitBucket[], now = Date.now()): CodexLimitGroup[] {
  return buckets.map((b) => {
    const rows: CodexLimitRow[] = [];
    const pushWin = (w: CodexRateWindow | undefined, role: 'primary' | 'secondary') => {
      if (!w) return;
      const usedPct = Math.round(clampPct(w.usedPercent));
      const remainingPct = 100 - usedPct;
      const iso = toIso(w.resetsAt);
      const rIn = resetIn(iso, now);
      const isShort = (w.windowDurationMins ?? (role === 'primary' ? 300 : 10080)) < 1440;
      const rAt = isShort ? resetAt(iso, now) : '';
      rows.push({
        key: role,
        label: codexWindowLabel(w.windowDurationMins, role),
        usedPct,
        remainingPct,
        ...(rIn ? { reset: rIn } : {}),
        ...(rAt ? { resetAt: rAt } : {}),
      });
    };
    pushWin(b.primary, 'primary');
    pushWin(b.secondary, 'secondary');

    const isDefault = b.limitId === 'codex' && !b.limitName;
    const title = isDefault ? 'Codex CLI' : (b.limitName || b.limitId);
    const plan = fmtPlan(b.planType);
    const subtitle = isDefault
      ? plan
        ? `Plan: ${plan}`
        : undefined
      : plan
        ? `Codex CLI · ${plan}`
        : 'Codex CLI';
    const extra = b.credits?.unlimited
      ? 'Credits: unlimited'
      : b.credits?.hasCredits && b.credits.balance && b.credits.balance !== '0'
        ? `Credits: ${b.credits.balance}`
        : undefined;
    return { id: b.limitId, title, ...(subtitle ? { subtitle } : {}), rows, ...(extra ? { extra } : {}) };
  });
}

export function codexLimitSummary(buckets: CodexRateLimitBucket[], extra?: string, now = Date.now()): LimitSummary | undefined {
  const main = buckets.find((b) => b.limitId === 'codex') ?? buckets[0];
  if (!main) return undefined;
  const toBar = (w: CodexRateWindow | undefined, role: 'primary' | 'secondary'): LimitBarWindow | undefined => {
    if (!w) return undefined;
    const usedPct = Math.round(clampPct(w.usedPercent));
    const remainingPct = 100 - usedPct;
    const r = resetIn(toIso(w.resetsAt), now);
    return { label: codexShortWindowLabel(w.windowDurationMins, role), usedPct, remainingPct, ...(r ? { reset: r } : {}) };
  };
  const fiveHour = toBar(main.primary, 'primary');
  const weekly = toBar(main.secondary, 'secondary');
  if (!fiveHour && !weekly) return undefined;
  return { ...(fiveHour ? { fiveHour } : {}), ...(weekly ? { weekly } : {}), ...(extra ? { extra } : {}) };
}
