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
  static readonly viewId = 'cortex.limits';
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
          brand: 'cortex',
          vendor: 'cortex',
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
    --card-surface: var(--vscode-chat-requestBubbleBackground, color-mix(in srgb, var(--vscode-foreground) 5%, transparent));
    --card-hover: var(--vscode-chat-requestBubbleHoverBackground, color-mix(in srgb, var(--vscode-foreground) 8%, transparent));
    --inner-surface: color-mix(in srgb, var(--vscode-foreground) 5%, transparent);
    --border: var(--vscode-surface-border, transparent);
    --fg: var(--vscode-foreground);
    --fg-muted: var(--vscode-descriptionForeground, color-mix(in srgb, var(--fg) 68%, transparent));
    --ok: var(--vscode-testing-iconPassed, var(--vscode-charts-green, #73c991));
    --warn: var(--vscode-editorWarning-foreground, var(--vscode-charts-yellow, #cca700));
    --crit: var(--vscode-errorForeground, var(--vscode-charts-red, #f14c4c));
    --radius-card: var(--vscode-cornerRadius-large, 8px);
    --radius-inner: var(--vscode-cornerRadius-medium, 6px);
    --radius-sm: var(--vscode-cornerRadius-small, 4px);
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 8px;
    font-family: var(--vscode-font-family);
    font-size: var(--vscode-font-size, 13px);
    color: var(--fg);
    background: var(--surface);
    -webkit-font-smoothing: antialiased;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 8px;
    padding: 0 2px 4px;
  }
  .head-title {
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--vscode-sideBarSectionHeader-foreground, var(--fg-muted));
  }
  .head-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border-radius: var(--vscode-cornerRadius-circle, 9999px);
    border: 0;
    font-size: 10px;
    font-weight: 500;
    color: var(--fg-muted);
    background: var(--card-surface);
  }
  .head-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
  }

  /* Modern VS Code 2026 borderless tonal cards */
  .card {
    --brand: var(--vscode-progressBar-background, var(--vscode-focusBorder, #0078d4));
    position: relative;
    overflow: hidden;
    border: 0;
    border-radius: var(--radius-card);
    padding: 10px 11px;
    margin-bottom: 8px;
    background: var(--card-surface);
    transition: background-color 120ms ease;
  }
  .card:last-child { margin-bottom: 0; }
  .card:hover { background: var(--card-hover); }

  .card[data-brand="gemini"] { --brand: #4c8df6; }
  .card[data-brand="claude"] { --brand: #d97757; }
  .card[data-brand="codex"]  { --brand: #10a37f; }
  .card[data-brand="grok"]   { --brand: #f59e0b; }

  .card-top {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .brand-tile {
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: var(--radius-inner);
    border: 0;
    display: grid;
    place-items: center;
    color: var(--brand);
    background: color-mix(in srgb, var(--brand) 14%, transparent);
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
    font-weight: 600;
    font-size: 12px;
    line-height: 1.25;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .card-sub {
    font-size: 11px;
    color: var(--fg-muted);
    margin-top: 1px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .vendor-badge {
    flex: none;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    border: 0;
    font-size: 10px;
    font-weight: 500;
    color: var(--fg-muted);
    background: var(--inner-surface);
    white-space: nowrap;
  }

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
    font-weight: 500;
    color: var(--fg);
  }
  .row-pct {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    white-space: nowrap;
    color: var(--fg);
  }
  .row-pct.warn { color: var(--warn); }
  .row-pct.crit { color: var(--crit); }
  .track {
    height: 4px;
    border-radius: 2px;
    background: color-mix(in srgb, var(--fg) 12%, transparent);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    border-radius: 2px;
    background: var(--brand);
    transition: width 180ms cubic-bezier(0.2, 0, 0, 1);
  }
  .fill.warn { background: var(--warn); }
  .fill.crit { background: var(--crit); }
  .meta {
    display: flex;
    justify-content: space-between;
    gap: 6px;
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
    color: var(--fg-muted);
    margin-top: 3px;
  }

  .stats {
    margin-top: 8px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 5px;
  }
  .stat {
    padding: 5px 7px;
    border-radius: var(--radius-inner);
    border: 0;
    background: var(--inner-surface);
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
  }
  .stat-lbl {
    font-size: 10.5px;
    color: var(--fg-muted);
  }
  .stat-val {
    font-size: 11.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    color: var(--fg);
  }

  .extra {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--fg-muted);
    margin-top: 7px;
    padding: 4px 7px;
    border-radius: var(--radius-inner);
    border: 0;
    background: var(--inner-surface);
  }
  .empty {
    font-size: 11px;
    color: var(--fg-muted);
    margin-top: 7px;
    padding: 6px 8px;
    border-radius: var(--radius-inner);
    background: var(--surface);
  }
  .empty-view {
    padding: 14px 10px;
    border-radius: var(--radius-card);
    border: 1px solid var(--border);
    background: var(--card-surface);
    font-size: 12px;
    color: var(--fg-muted);
    text-align: center;
  }

  body.vscode-high-contrast .card,
  body.vscode-high-contrast-light .card,
  body.vscode-high-contrast .empty-view,
  body.vscode-high-contrast-light .empty-view {
    border-color: var(--vscode-contrastBorder, var(--fg));
  }
  @media (prefers-reduced-motion: reduce) {
    .card, .fill { transition: none; }
  }
  @media (forced-colors: active) {
    .card, .brand-tile, .vendor-badge, .stat, .extra, .empty-view {
      border-color: ButtonText;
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
      // cortex 3-bar mark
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
      const brand = g.brand || 'cortex';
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
