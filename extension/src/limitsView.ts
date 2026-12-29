import { service } from './sharedRuntime.js';
import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import type { CliEngineRegistry, CliLimitGroup } from './cliEngines.js';

interface LimitsPayload {
  groups: CliLimitGroup[];
}

const fmtTokens = (n: number): string =>
  n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${(n / 1_000).toFixed(1)}k` : String(Math.round(n));

export class LimitsView implements vscode.WebviewViewProvider, vscode.Disposable {
  static readonly viewId = 'task-x.limits';
  private view?: vscode.WebviewView;
  private readonly subs: vscode.Disposable[] = [];

  constructor(private readonly cliEngines: CliEngineRegistry) {
    this.subs.push(cliEngines.onDidChange(() => this.post()));
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = this.html(view.webview);
    view.webview.onDidReceiveMessage(
      (m: { type?: string }) => {
        if (m.type === 'ready') {
          this.post();
          void service.ready().then((c) => {
            if (!c) {
              for (const e of this.cliEngines.available()) void e.refreshUsage(false);
            }
          });
        }
      },
      undefined,
      this.subs,
    );
    view.onDidChangeVisibility(
      () => {
        if (view.visible) this.post();
      },
      undefined,
      this.subs,
    );
    this.post();
  }

  private snapshot(): LimitsPayload {
    const now = Date.now();
    const groups: CliLimitGroup[] = [];
    for (const engine of this.cliEngines.available()) {
      groups.push(...engine.limitGroups(now));
    }
    const usage = service.totals;
    if (usage) {
      for (const [title, v] of [
        ['This project', usage.project],
        ['All projects', usage.total],
      ] as const) {
        groups.unshift({
          brand: 'taskx',
          vendor: 'task-x',
          title: `Today · ${title}`,
          subtitle: `UTC · ${v.runs} run${v.runs === 1 ? '' : 's'}`,
          rows: [],
          stats: [
            { label: 'Input', value: fmtTokens(v.input) },
            { label: 'Output', value: fmtTokens(v.output) },
            { label: 'Cached', value: fmtTokens(v.cached) },
            { label: 'Subagents', value: fmtTokens(v.subagents) },
          ],
          extra: `Estimated $${v.cost.toFixed(4)}${v.unpriced ? ` · ${fmtTokens(v.unpriced)} unpriced` : ''}`,
        });
      }
    }
    return { groups };
  }

  post(): void {
    if (!this.view) return;
    void this.view.webview.postMessage({ type: 'limits', ...this.snapshot() });
  }

  private html(webview: vscode.Webview): string {
    const nonce = randomBytes(16).toString('hex');
    const csp = `default-src 'none'; style-src ${webview.cspSource} 'nonce-${nonce}'; script-src 'nonce-${nonce}';`;
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width,initial-scale=1">
<style nonce="${nonce}">
  :root {
    --surface: var(--vscode-sideBar-background, var(--vscode-editor-background));
    --fg: var(--vscode-foreground);
    --fg-muted: var(--vscode-descriptionForeground, color-mix(in srgb, var(--fg) 68%, transparent));
    --warn: var(--vscode-charts-yellow, #e3b341);
    --crit: var(--vscode-charts-red, #f14c4c);
    --radius-card: 11px;
    --radius-inner: 7px;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 8px;
    font-family: var(--vscode-font-family);
    font-size: var(--vscode-font-size);
    color: var(--fg);
    background: var(--surface);
  }

  /* Header: compact, borderless alignment */
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 8px;
    padding: 0 2px 2px;
  }
  .head-title {
    font-size: 10.5px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--fg-muted);
  }
  .head-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border-radius: 999px;
    border: none;
    font-size: 9.5px;
    font-weight: 600;
    color: var(--fg-muted);
    background: color-mix(in srgb, var(--fg) 7%, var(--surface));
  }
  .head-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: #10a37f;
  }

  /* =====================================================================
   * Provider-inspired filled card themes (Dark default)
   * Zero borders — depth & brand identity come solely from layered fills.
   * ===================================================================== */

  /* Default / Task-X: refined indigo-slate tonal fill */
  .card {
    --brand: #7b74ff;
    --brand-ink: #b9b5ff;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #7b74ff 17%, var(--surface)) 0%,
      color-mix(in srgb, #524bd6 9%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #7b74ff 22%, var(--surface)) 0%,
      color-mix(in srgb, #524bd6 13%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 92% 10%, color-mix(in srgb, #8e85ff 22%, transparent), transparent 60%);
    --tile-bg: color-mix(in srgb, #7b74ff 24%, var(--surface));
    --badge-bg: color-mix(in srgb, #7b74ff 22%, transparent);
    --well-bg: color-mix(in srgb, var(--fg) 6%, color-mix(in srgb, #7b74ff 10%, var(--surface)));
    --track-bg: color-mix(in srgb, var(--fg) 12%, transparent);
    --bar-fill: linear-gradient(90deg, #645cff 0%, #8e85ff 100%);
    --footer-bg: color-mix(in srgb, var(--fg) 5%, transparent);

    position: relative;
    overflow: hidden;
    border: none;
    border-radius: var(--radius-card);
    padding: 9px 11px;
    margin-bottom: 7px;
    background: var(--card-glow), var(--card-bg);
    transition: background 180ms ease, transform 160ms cubic-bezier(0.2, 0, 0, 1);
  }
  .card:last-child {
    margin-bottom: 0;
  }
  .card:hover {
    background: var(--card-glow), var(--card-bg-hover);
    transform: translateY(-1px);
  }

  /* Gemini: Google Gemini blue -> indigo -> violet luminescence */
  .card[data-brand="gemini"] {
    --brand: #5b9bff;
    --brand-ink: #a6c8ff;
    --card-bg: linear-gradient(
      135deg,
      color-mix(in srgb, #4285f4 20%, var(--surface)) 0%,
      color-mix(in srgb, #7b6cff 14%, var(--surface)) 58%,
      color-mix(in srgb, #9b72ff 11%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      135deg,
      color-mix(in srgb, #4285f4 25%, var(--surface)) 0%,
      color-mix(in srgb, #7b6cff 19%, var(--surface)) 58%,
      color-mix(in srgb, #9b72ff 15%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 90% 8%, color-mix(in srgb, #8e75ff 28%, transparent), transparent 62%);
    --tile-bg: linear-gradient(135deg, color-mix(in srgb, #4285f4 30%, var(--surface)), color-mix(in srgb, #9b72ff 28%, var(--surface)));
    --badge-bg: color-mix(in srgb, #5b9bff 22%, transparent);
    --well-bg: color-mix(in srgb, #4285f4 11%, color-mix(in srgb, var(--fg) 5%, var(--surface)));
    --track-bg: color-mix(in srgb, #4285f4 16%, color-mix(in srgb, var(--fg) 10%, transparent));
    --bar-fill: linear-gradient(90deg, #4285f4 0%, #6d7cff 55%, #9b72ff 100%);
    --footer-bg: color-mix(in srgb, #4285f4 12%, transparent);
  }

  /* Claude: Anthropic warm terracotta, clay & espresso editorial fill */
  .card[data-brand="claude"] {
    --brand: #e28262;
    --brand-ink: #f3b199;
    --card-bg: linear-gradient(
      140deg,
      color-mix(in srgb, #d97757 22%, var(--surface)) 0%,
      color-mix(in srgb, #c15f3c 13%, var(--surface)) 60%,
      color-mix(in srgb, #9e4a2d 10%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      140deg,
      color-mix(in srgb, #d97757 28%, var(--surface)) 0%,
      color-mix(in srgb, #c15f3c 18%, var(--surface)) 60%,
      color-mix(in srgb, #9e4a2d 14%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 12% 6%, color-mix(in srgb, #e89b7b 22%, transparent), transparent 58%);
    --tile-bg: color-mix(in srgb, #d97757 26%, var(--surface));
    --badge-bg: color-mix(in srgb, #d97757 22%, transparent);
    --well-bg: color-mix(in srgb, #d97757 12%, color-mix(in srgb, var(--fg) 4%, var(--surface)));
    --track-bg: color-mix(in srgb, #d97757 16%, color-mix(in srgb, var(--fg) 10%, transparent));
    --bar-fill: linear-gradient(90deg, #c65d3b 0%, #df7e5c 60%, #efa484 100%);
    --footer-bg: color-mix(in srgb, #d97757 13%, transparent);
  }

  /* Codex / OpenAI: crisp emerald-teal & mint precision */
  .card[data-brand="codex"] {
    --brand: #19c399;
    --brand-ink: #7ee8cb;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #10a37f 20%, var(--surface)) 0%,
      color-mix(in srgb, #0d7a5f 11%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #10a37f 26%, var(--surface)) 0%,
      color-mix(in srgb, #0d7a5f 15%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 90% 10%, color-mix(in srgb, #34d399 20%, transparent), transparent 58%);
    --tile-bg: color-mix(in srgb, #10a37f 25%, var(--surface));
    --badge-bg: color-mix(in srgb, #10a37f 22%, transparent);
    --well-bg: color-mix(in srgb, #10a37f 11%, color-mix(in srgb, var(--fg) 4%, var(--surface)));
    --track-bg: color-mix(in srgb, #10a37f 15%, color-mix(in srgb, var(--fg) 10%, transparent));
    --bar-fill: linear-gradient(90deg, #0e8f6f 0%, #10a37f 55%, #34d399 100%);
    --footer-bg: color-mix(in srgb, #10a37f 12%, transparent);
  }

  /* Grok / xAI: sleek carbon-graphite with solar amber accent */
  .card[data-brand="grok"] {
    --brand: #f59e0b;
    --brand-ink: #fcd378;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #f59e0b 16%, color-mix(in srgb, var(--fg) 5%, var(--surface))) 0%,
      color-mix(in srgb, #78716c 10%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #f59e0b 22%, color-mix(in srgb, var(--fg) 6%, var(--surface))) 0%,
      color-mix(in srgb, #78716c 14%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 88% 8%, color-mix(in srgb, #fbbf24 18%, transparent), transparent 56%);
    --tile-bg: color-mix(in srgb, #f59e0b 22%, var(--surface));
    --badge-bg: color-mix(in srgb, #f59e0b 20%, transparent);
    --well-bg: color-mix(in srgb, #f59e0b 9%, color-mix(in srgb, var(--fg) 5%, var(--surface)));
    --track-bg: color-mix(in srgb, #f59e0b 14%, color-mix(in srgb, var(--fg) 10%, transparent));
    --bar-fill: linear-gradient(90deg, #d97706 0%, #f59e0b 60%, #fbbf24 100%);
    --footer-bg: color-mix(in srgb, #f59e0b 11%, transparent);
  }

  /* Light theme overrides: luminous tinted paper fills + WCAG AA dark brand inks */
  body.vscode-light .card,
  body.vscode-high-contrast-light .card {
    --brand: #4f46e5;
    --brand-ink: #3730a3;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #6366f1 13%, var(--surface)) 0%,
      color-mix(in srgb, #4f46e5 7%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #6366f1 18%, var(--surface)) 0%,
      color-mix(in srgb, #4f46e5 11%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 92% 10%, color-mix(in srgb, #818cf8 18%, transparent), transparent 60%);
    --tile-bg: color-mix(in srgb, #6366f1 16%, var(--surface));
    --badge-bg: color-mix(in srgb, #4f46e5 13%, transparent);
    --well-bg: color-mix(in srgb, var(--surface) 64%, color-mix(in srgb, #6366f1 14%, var(--surface)));
    --track-bg: color-mix(in srgb, #4f46e5 14%, transparent);
    --footer-bg: color-mix(in srgb, #4f46e5 8%, transparent);
  }

  body.vscode-light .card[data-brand="gemini"],
  body.vscode-high-contrast-light .card[data-brand="gemini"] {
    --brand: #2b6be6;
    --brand-ink: #1d4ed8;
    --card-bg: linear-gradient(
      135deg,
      color-mix(in srgb, #4285f4 15%, var(--surface)) 0%,
      color-mix(in srgb, #7b6cff 11%, var(--surface)) 60%,
      color-mix(in srgb, #9b72ff 9%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      135deg,
      color-mix(in srgb, #4285f4 20%, var(--surface)) 0%,
      color-mix(in srgb, #7b6cff 15%, var(--surface)) 60%,
      color-mix(in srgb, #9b72ff 13%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 90% 8%, color-mix(in srgb, #7b6cff 20%, transparent), transparent 62%);
    --tile-bg: linear-gradient(135deg, color-mix(in srgb, #4285f4 20%, var(--surface)), color-mix(in srgb, #8e75ff 18%, var(--surface)));
    --badge-bg: color-mix(in srgb, #2b6be6 14%, transparent);
    --well-bg: color-mix(in srgb, var(--surface) 62%, color-mix(in srgb, #4285f4 16%, var(--surface)));
    --track-bg: color-mix(in srgb, #4285f4 16%, transparent);
    --footer-bg: color-mix(in srgb, #4285f4 9%, transparent);
  }

  body.vscode-light .card[data-brand="claude"],
  body.vscode-high-contrast-light .card[data-brand="claude"] {
    --brand: #c15f3c;
    --brand-ink: #9a3f22;
    --card-bg: linear-gradient(
      140deg,
      color-mix(in srgb, #d97757 18%, var(--surface)) 0%,
      color-mix(in srgb, #c15f3c 10%, var(--surface)) 65%,
      color-mix(in srgb, #e8b49a 12%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      140deg,
      color-mix(in srgb, #d97757 23%, var(--surface)) 0%,
      color-mix(in srgb, #c15f3c 14%, var(--surface)) 65%,
      color-mix(in srgb, #e8b49a 16%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 12% 6%, color-mix(in srgb, #d97757 16%, transparent), transparent 58%);
    --tile-bg: color-mix(in srgb, #d97757 20%, var(--surface));
    --badge-bg: color-mix(in srgb, #c15f3c 14%, transparent);
    --well-bg: color-mix(in srgb, var(--surface) 60%, color-mix(in srgb, #d97757 16%, var(--surface)));
    --track-bg: color-mix(in srgb, #c15f3c 16%, transparent);
    --footer-bg: color-mix(in srgb, #c15f3c 9%, transparent);
  }

  body.vscode-light .card[data-brand="codex"],
  body.vscode-high-contrast-light .card[data-brand="codex"] {
    --brand: #0a7a5e;
    --brand-ink: #065f46;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #10a37f 15%, var(--surface)) 0%,
      color-mix(in srgb, #0d9488 9%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #10a37f 20%, var(--surface)) 0%,
      color-mix(in srgb, #0d9488 13%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 90% 10%, color-mix(in srgb, #10a37f 16%, transparent), transparent 58%);
    --tile-bg: color-mix(in srgb, #10a37f 18%, var(--surface));
    --badge-bg: color-mix(in srgb, #0a7a5e 14%, transparent);
    --well-bg: color-mix(in srgb, var(--surface) 62%, color-mix(in srgb, #10a37f 14%, var(--surface)));
    --track-bg: color-mix(in srgb, #0a7a5e 15%, transparent);
    --footer-bg: color-mix(in srgb, #0a7a5e 8%, transparent);
  }

  body.vscode-light .card[data-brand="grok"],
  body.vscode-high-contrast-light .card[data-brand="grok"] {
    --brand: #b45309;
    --brand-ink: #92400e;
    --card-bg: linear-gradient(
      145deg,
      color-mix(in srgb, #f59e0b 15%, var(--surface)) 0%,
      color-mix(in srgb, #a8a29e 11%, var(--surface)) 100%
    );
    --card-bg-hover: linear-gradient(
      145deg,
      color-mix(in srgb, #f59e0b 20%, var(--surface)) 0%,
      color-mix(in srgb, #a8a29e 15%, var(--surface)) 100%
    );
    --card-glow: radial-gradient(circle at 88% 8%, color-mix(in srgb, #f59e0b 15%, transparent), transparent 56%);
    --tile-bg: color-mix(in srgb, #f59e0b 18%, var(--surface));
    --badge-bg: color-mix(in srgb, #b45309 14%, transparent);
    --well-bg: color-mix(in srgb, var(--surface) 62%, color-mix(in srgb, #f59e0b 14%, var(--surface)));
    --track-bg: color-mix(in srgb, #b45309 15%, transparent);
    --footer-bg: color-mix(in srgb, #b45309 8%, transparent);
  }

  /* Card header */
  .card-top {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .brand-tile {
    flex: none;
    width: 26px;
    height: 26px;
    border-radius: var(--radius-inner);
    border: none;
    display: grid;
    place-items: center;
    color: var(--brand);
    background: var(--tile-bg);
  }
  .brand-svg {
    width: 14px;
    height: 14px;
    display: block;
  }
  .card-titles {
    flex: 1;
    min-width: 0;
  }
  .card-title {
    font-weight: 650;
    font-size: 12px;
    line-height: 1.2;
    letter-spacing: -0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .card-sub {
    font-size: 10.5px;
    color: var(--fg-muted);
    margin-top: 1px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .vendor-badge {
    flex: none;
    padding: 2px 7px;
    border-radius: 999px;
    border: none;
    font-size: 9.5px;
    font-weight: 650;
    letter-spacing: 0.02em;
    color: var(--brand-ink);
    background: var(--badge-bg);
    white-space: nowrap;
  }

  /* Quota rows */
  .rows {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .row-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    font-size: 11px;
    margin-bottom: 4px;
    gap: 6px;
  }
  .row-lbl {
    font-weight: 550;
    color: var(--fg);
    opacity: 0.9;
  }
  .row-pct {
    font-variant-numeric: tabular-nums;
    font-weight: 700;
    white-space: nowrap;
    color: var(--brand-ink);
  }
  .row-pct.warn { color: var(--warn); }
  .row-pct.crit { color: var(--crit); }
  .track {
    height: 6px;
    border-radius: 999px;
    border: none;
    background: var(--track-bg);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    border-radius: 999px;
    background: var(--bar-fill);
    transition: width 220ms cubic-bezier(0.2, 0, 0, 1);
  }
  .fill.warn { background: var(--warn); }
  .fill.crit { background: var(--crit); }
  .meta {
    display: flex;
    justify-content: space-between;
    gap: 6px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    color: var(--fg-muted);
    margin-top: 3px;
  }

  /* Daily usage stat wells (compact borderless tonal grid) */
  .stats {
    margin-top: 8px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 5px;
  }
  .stat {
    padding: 5px 8px;
    border-radius: var(--radius-inner);
    border: none;
    background: var(--well-bg);
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
  }
  .stat-lbl {
    font-size: 10px;
    font-weight: 550;
    color: var(--fg-muted);
  }
  .stat-val {
    font-size: 11.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: var(--brand-ink);
  }

  /* Footer metadata strip (compact borderless tonal pill) */
  .extra {
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
    color: var(--fg-muted);
    margin-top: 7px;
    padding: 4px 8px;
    border-radius: var(--radius-inner);
    border: none;
    background: var(--footer-bg);
  }
  .empty {
    font-size: 11px;
    color: var(--fg-muted);
    margin-top: 7px;
    padding: 6px 8px;
    border-radius: var(--radius-inner);
    background: var(--footer-bg);
  }
  .empty-view {
    padding: 12px 10px;
    border-radius: var(--radius-card);
    border: none;
    background: color-mix(in srgb, var(--fg) 6%, var(--surface));
    font-size: 11.5px;
    color: var(--fg-muted);
    text-align: center;
  }

  /* Accessibility: High Contrast & Reduced Motion */
  body.vscode-high-contrast .card,
  body.vscode-high-contrast-light .card,
  body.vscode-high-contrast .empty-view,
  body.vscode-high-contrast-light .empty-view {
    outline: 1px solid var(--vscode-contrastBorder, var(--fg));
    outline-offset: -1px;
  }
  @media (prefers-reduced-motion: reduce) {
    .card, .fill { transition: none; }
    .card:hover { transform: none; }
  }
  @media (forced-colors: active) {
    .card, .brand-tile, .vendor-badge, .stat, .extra, .empty-view {
      outline: 1px solid ButtonText;
      background: ButtonFace;
      color: ButtonText;
    }
    .fill { background: Highlight; }
  }
</style>
</head>
<body>
  <div class="head">
    <span class="head-title">Usage &amp; Quotas</span>
    <span class="head-pill"><span class="head-dot"></span>Auto · 5m</span>
  </div>
  <div id="root"></div>
<script nonce="${nonce}">
  const vscode = acquireVsCodeApi();
  const root = document.getElementById('root');
  const NS = 'http://www.w3.org/2000/svg';
  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  };

  function svgIcon(brand) {
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('class', 'brand-svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    const addPath = (d, attrs = {}) => {
      const p = document.createElementNS(NS, 'path');
      p.setAttribute('d', d);
      for (const [k, v] of Object.entries(attrs)) p.setAttribute(k, v);
      svg.append(p);
    };
    if (brand === 'claude') {
      // Anthropic / Claude radial starburst mark
      addPath(
        'M12 2.5v19M2.5 12h19M5.28 5.28l13.44 13.44M18.72 5.28L5.28 18.72M7.6 3.5l8.8 17M16.4 3.5l-8.8 17M3.5 7.6l17 8.8M3.5 16.4l17-8.8',
        { fill: 'none', stroke: 'currentColor', 'stroke-width': '2.1', 'stroke-linecap': 'round' },
      );
      const c = document.createElementNS(NS, 'circle');
      c.setAttribute('cx', '12');
      c.setAttribute('cy', '12');
      c.setAttribute('r', '2.8');
      c.setAttribute('fill', 'currentColor');
      svg.append(c);
    } else if (brand === 'gemini') {
      // Google Gemini 4-point curved star mark
      addPath('M12 2C12 7.52 16.48 12 22 12C16.48 12 12 16.48 12 22C12 16.48 7.52 12 2 12C7.52 12 12 7.52 12 2Z', {
        fill: 'currentColor',
      });
    } else if (brand === 'codex') {
      // OpenAI / Codex hexagonal knot + prompt chevron
      addPath(
        'M12 2.4l7.8 4.5v9L12 20.4l-7.8-4.5v-9L12 2.4z',
        { fill: 'none', stroke: 'currentColor', 'stroke-width': '1.9', 'stroke-linejoin': 'round' },
      );
      addPath(
        'M8.6 9.5L11.5 12l-2.9 2.5M12.8 14.6h3',
        { fill: 'none', stroke: 'currentColor', 'stroke-width': '2', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' },
      );
    } else if (brand === 'grok') {
      // xAI / Grok orbital ring & slash mark
      const ring = document.createElementNS(NS, 'circle');
      ring.setAttribute('cx', '12');
      ring.setAttribute('cy', '12');
      ring.setAttribute('r', '7.2');
      ring.setAttribute('fill', 'none');
      ring.setAttribute('stroke', 'currentColor');
      ring.setAttribute('stroke-width', '2');
      svg.append(ring);
      addPath('M4.2 19.8L19.8 4.2', {
        fill: 'none',
        stroke: 'currentColor',
        'stroke-width': '2.2',
        'stroke-linecap': 'round',
      });
    } else {
      // task-x 3-bar mark
      addPath('M3.92 4.31C3.28 4.95 3.28 6 3.92 6.64L17.36 20.08C18 20.72 19.05 20.72 19.69 20.08L20.08 19.69C20.72 19.05 20.72 18 20.08 17.36L6.64 3.92C6 3.28 4.95 3.28 4.31 3.92Z', { fill: 'currentColor' });
      addPath('M13.72 7.57C13.5 7.78 13.5 8.13 13.72 8.34L15.66 10.28C15.87 10.5 16.22 10.5 16.43 10.28L20.08 6.64C20.72 6 20.72 4.95 20.08 4.31L19.69 3.92C19.05 3.28 18 3.28 17.36 3.92Z', { fill: 'currentColor', opacity: '0.72' });
      addPath('M3.92 17.36C3.28 18 3.28 19.05 3.92 19.69L4.31 20.08C4.95 20.72 6 20.72 6.64 20.08L10.28 16.43C10.5 16.22 10.5 15.87 10.28 15.66L8.34 13.72C8.13 13.5 7.78 13.5 7.57 13.72Z', { fill: 'currentColor' });
    }
    return svg;
  }

  function render(data) {
    root.replaceChildren();
    if (!data.groups || !data.groups.length) {
      root.append(el('div', 'empty-view', 'No enabled CLI (Claude, Gemini, Codex, or Grok) detected.'));
      return;
    }
    for (const g of data.groups) {
      const brand = g.brand || 'taskx';
      const card = el('div', 'card');
      card.dataset.brand = brand;

      const top = el('div', 'card-top');
      const tile = el('div', 'brand-tile');
      tile.append(svgIcon(brand));
      const titles = el('div', 'card-titles');
      titles.append(el('div', 'card-title', g.title));
      if (g.subtitle) titles.append(el('div', 'card-sub', g.subtitle));
      top.append(tile, titles);
      if (g.vendor) top.append(el('span', 'vendor-badge', g.vendor));
      card.append(top);

      if (Array.isArray(g.stats) && g.stats.length) {
        const grid = el('div', 'stats');
        for (const s of g.stats) {
          const item = el('div', 'stat');
          item.append(el('span', 'stat-lbl', s.label), el('span', 'stat-val', s.value));
          grid.append(item);
        }
        card.append(grid);
      } else if (!g.rows || !g.rows.length) {
        card.append(el('div', 'empty', g.empty || 'No limits reported.'));
      } else {
        const rows = el('div', 'rows');
        for (const r of g.rows) {
          const used = Math.max(0, Math.min(100, Number(r.usedPct) || 0));
          const tone = used >= 90 ? 'crit' : used >= 75 ? 'warn' : '';
          const row = el('div', 'row');
          const head = el('div', 'row-head');
          head.append(
            el('span', 'row-lbl', r.label),
            el('span', 'row-pct' + (tone ? ' ' + tone : ''), used + '% used'),
          );
          const track = el('div', 'track');
          const fill = el('div', 'fill' + (tone ? ' ' + tone : ''));
          fill.style.width = used + '%';
          track.append(fill);

          const meta = el('div', 'meta');
          meta.append(el('span', '', r.remainingPct + '% remaining'));
          const resetParts = [];
          if (r.resetAt) resetParts.push('resets ' + r.resetAt);
          if (r.resetIn) resetParts.push('in ' + r.resetIn);
          if (resetParts.length) meta.append(el('span', '', resetParts.join(' · ')));

          row.append(head, track, meta);
          rows.append(row);
        }
        card.append(rows);
      }

      if (g.extra) card.append(el('div', 'extra', g.extra));
      root.append(card);
    }
  }

  window.addEventListener('message', (e) => {
    if (e.data && e.data.type === 'limits') render(e.data);
  });
  vscode.postMessage({ type: 'ready' });
</script>
</body>
</html>`;
  }

  dispose(): void {
    for (const d of this.subs) d.dispose();
  }
}
