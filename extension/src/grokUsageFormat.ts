// Pure parsers and formatters for Grok CLI (`grok models` and `grok usage --json`).
// No vscode import, so plain Node unit tests can cover them directly.
import { type LimitBarWindow, type LimitSummary, resetAt, resetIn } from './agyUsageFormat.js';

export interface GrokParsedModel {
  id: string;
  isDefault?: boolean;
}

export interface GrokPayAsYouGo {
  mode?: string;
  usedCents?: number;
}

export interface GrokUsageSnapshot {
  status?: string;
  plan?: string;
  period?: string;
  usedPercent?: number;
  resetsAt?: string;
  payAsYouGo?: GrokPayAsYouGo;
}

export interface GrokLimitRow {
  label: string;
  usedPct: number;
  remainingPct: number;
  reset?: string;
  resetAt?: string;
}

export interface GrokLimitGroup {
  title: string;
  subtitle?: string;
  rows: GrokLimitRow[];
  extra?: string;
}

const clampPct = (n: number): number => Math.max(0, Math.min(100, Number.isFinite(n) ? n : 0));

/** Parses `grok models` stdout (`- model-id` / `* model-id (default)`). */
export function parseGrokModels(stdout: string): GrokParsedModel[] {
  const out: GrokParsedModel[] = [];
  const seen = new Set<string>();
  for (const raw of stdout.split(/\r?\n/)) {
    const m = /^\s*([*-])\s+([A-Za-z0-9._:/-]+)(?:\s+\(default\))?\s*$/.exec(raw);
    if (!m) continue;
    const id = m[2].trim();
    if (!id || id === 'default' || seen.has(id)) continue;
    seen.add(id);
    out.push({ id, isDefault: m[1] === '*' || raw.includes('(default)') });
  }
  return out;
}

/** Parses `grok usage --json` stdout. */
export function parseGrokUsage(stdout: string): GrokUsageSnapshot | undefined {
  const trimmed = stdout.trim();
  if (!trimmed) return undefined;
  const start = trimmed.indexOf('{');
  const end = trimmed.lastIndexOf('}');
  if (start < 0 || end <= start) return undefined;
  try {
    const o = JSON.parse(trimmed.slice(start, end + 1)) as Record<string, unknown>;
    const pay = o.payAsYouGo && typeof o.payAsYouGo === 'object' ? (o.payAsYouGo as Record<string, unknown>) : undefined;
    return {
      status: typeof o.status === 'string' ? o.status : undefined,
      plan: typeof o.plan === 'string' && o.plan.trim() ? o.plan.trim() : undefined,
      period: typeof o.period === 'string' && o.period.trim() ? o.period.trim().toLowerCase() : undefined,
      usedPercent: typeof o.usedPercent === 'number' && Number.isFinite(o.usedPercent) ? clampPct(o.usedPercent) : undefined,
      resetsAt: typeof o.resetsAt === 'string' && o.resetsAt.trim() ? o.resetsAt.trim() : undefined,
      payAsYouGo: pay
        ? {
            mode: typeof pay.mode === 'string' ? pay.mode : undefined,
            usedCents: typeof pay.usedCents === 'number' && Number.isFinite(pay.usedCents) ? pay.usedCents : undefined,
          }
        : undefined,
    };
  } catch {
    return undefined;
  }
}

export function grokPeriodLabel(period?: string): string {
  switch (period) {
    case 'weekly':
    case 'week':
    case 'seven_day':
      return '7-day weekly limit';
    case 'daily':
    case 'day':
      return 'Daily limit';
    case 'five_hour':
    case '5h':
      return '5-hour limit';
    case 'hourly':
    case 'hour':
      return 'Hourly limit';
    case 'monthly':
    case 'month':
      return 'Monthly limit';
    default:
      return period ? `${period.charAt(0).toUpperCase()}${period.slice(1)} limit` : 'Usage limit';
  }
}

export function formatGrokGroup(u: GrokUsageSnapshot, now = Date.now()): GrokLimitGroup {
  const rows: GrokLimitRow[] = [];
  if (typeof u.usedPercent === 'number') {
    const usedPct = Math.round(clampPct(u.usedPercent));
    const remainingPct = 100 - usedPct;
    const rIn = resetIn(u.resetsAt, now);
    const isShort = u.period === '5h' || u.period === 'five_hour' || u.period === 'hourly' || u.period === 'hour';
    const rAt = isShort ? resetAt(u.resetsAt, now) : '';
    rows.push({
      label: grokPeriodLabel(u.period),
      usedPct,
      remainingPct,
      ...(rIn ? { reset: rIn } : {}),
      ...(rAt ? { resetAt: rAt } : {}),
    });
  }
  const extraParts: string[] = [];
  if (u.payAsYouGo?.mode === 'unlimited') extraParts.push('Pay-as-you-go: unlimited');
  else if (typeof u.payAsYouGo?.usedCents === 'number' && u.payAsYouGo.usedCents > 0) {
    extraParts.push(`Pay-as-you-go: $${(u.payAsYouGo.usedCents / 100).toFixed(2)}`);
  }
  return {
    title: 'Grok CLI',
    ...(u.plan ? { subtitle: `Plan: ${u.plan}` } : {}),
    rows,
    ...(extraParts.length ? { extra: extraParts.join(' · ') } : {}),
  };
}

export function grokLimitSummary(u: GrokUsageSnapshot | undefined, extra?: string, now = Date.now()): LimitSummary | undefined {
  if (!u || typeof u.usedPercent !== 'number') return undefined;
  const usedPct = Math.round(clampPct(u.usedPercent));
  const remainingPct = 100 - usedPct;
  const r = resetIn(u.resetsAt, now);
  const isShort = u.period === '5h' || u.period === 'five_hour' || u.period === 'hourly' || u.period === 'hour';
  const bar: LimitBarWindow = {
    label: isShort ? '5h' : u.period === 'daily' || u.period === 'day' ? 'Day' : 'Week',
    usedPct,
    remainingPct,
    ...(r ? { reset: r } : {}),
  };
  return isShort
    ? { fiveHour: bar, ...(extra ? { extra } : {}) }
    : { weekly: bar, ...(extra ? { extra } : {}) };
}
