// Builds runs/compare/index.html: the delivered benchmark sites side by side in same-origin
// iframes. Scrolling one column scrolls the others (rAF scroll mirroring); the page tabs
// switch every column to the same page of its own run.
//   node agent-test/compare.mjs   (after report.mjs; runs/ ships to /bench/ on both domains)
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = dirname(fileURLToPath(import.meta.url));
const RESULTS = JSON.parse(readFileSync(join(ROOT, 'results.json'), 'utf8'));
mkdirSync(join(ROOT, 'runs', 'compare'), { recursive: true });

const label = { agy: 'Antigravity CLI', claude: 'Claude Code CLI', codex: 'Codex CLI' };
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const PAGES = ['index.html', 'about.html', 'services.html', 'portfolio.html', 'contact.html'];

// Columns: runs that delivered a five-page site (the others would be blank frames).
const columns = RESULTS
  .slice()
  .sort((a, b) => a.run.localeCompare(b.run))
  .filter((r) => (r.checks?.pages ?? []).length >= 5);
if (columns.length < 2) {
  console.error('compare: fewer than two delivered runs; nothing to compare yet.');
  process.exit(1);
}

const tabs = PAGES.map((p) => `<button type="button" data-page="${p}" ${p === 'index.html' ? 'class="on" aria-pressed="true"' : 'aria-pressed="false"'}>${p.replace('.html', '')}</button>`).join('\n      ');

// Per-engine identity: a color accent + a small inline icon (cloud for Antigravity,
// asterisk for Claude, terminal prompt for Codex) and a brain mark on Cortex-driven runs.
const ICON = {
  agy: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17.5 19a4.5 4.5 0 1 0-.42-8.98A6 6 0 1 0 6 19h11.5z"/></svg>',
  claude: '<svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor" aria-hidden="true"><path d="M11 2h2v8.2l5.8-5.8 1.4 1.4L14.4 11H22v2h-7.6l5.8 5.8-1.4 1.4L13 14.4V22h-2v-7.6l-5.8 5.8-1.4-1.4L9.6 12H2v-2h7.6L3.8 4.2l1.4-1.4L11 8.6V2z"/></svg>',
  codex: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>',
  cortex: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M9.5 2a2.5 2.5 0 0 0-2.4 3.2A3.5 3.5 0 0 0 5 8.5c0 .9.3 1.7.9 2.3A3.5 3.5 0 0 0 4 14a3.5 3.5 0 0 0 2.5 3.4A3 3 0 0 0 9.5 21c1.2 0 2.1-.7 2.5-1.6.4.9 1.3 1.6 2.5 1.6a3 3 0 0 0 3-2.6A3.5 3.5 0 0 0 20 14a3.5 3.5 0 0 0-1.9-3.2c.6-.6.9-1.4.9-2.3a3.5 3.5 0 0 0-2.1-3.3A2.5 2.5 0 0 0 14.5 2c-1 0-2 .5-2.5 1.3A2.9 2.9 0 0 0 9.5 2z"/></svg>',
};
const COLORS = { agy: '#4285f4', claude: '#d97757', codex: '#8e9bab', cortex: '#b8860b' };
const identity = (r) => {
  const base = COLORS[r.engine] ?? '#888';
  const icon = ICON[r.engine] ?? '';
  const cortex = r.over ? `<span class="mark" style="color:${COLORS.cortex}" title="driven by Cortex">${ICON.cortex}</span>` : '';
  return `<span class="id" style="color:${base}" title="${esc(label[r.engine] ?? r.engine)}">${icon}</span>${cortex}`;
};

const cols = columns
  .map((r) => {
    const c = r.checks ?? {};
    const who = `${esc(label[r.engine] ?? r.engine)}${r.over ? ' + Cortex' : ' alone'}`;
    const missing = PAGES.filter((p) => !(c.pages ?? []).some((f) => f.endsWith(p)));
    const accent = r.over ? COLORS.cortex : COLORS[r.engine] ?? '#888';
    return `      <section class="col" data-run="${esc(r.run)}" style="--accent:${accent}">
        <header>${identity(r)}<strong>${esc(r.run)}</strong><span>${who}</span><code>${c.score10 ?? 0}/8 · ${(r.durationMs / 60000).toFixed(1)} min</code></header>
        ${missing.length ? `<div class="gap">missing: ${esc(missing.join(', '))}</div>` : ''}
        <div class="frame"><iframe data-run="${esc(r.run)}" src="../${esc(r.run)}/${esc(pathOf(c, 'index.html'))}" title="${esc(r.run)} preview" loading="lazy"></iframe></div>
      </section>`;
  })
  .join('\n');

// A run may nest its site (codex builds into public/): map page name → the run's actual path.
function pathOf(c, page) {
  const hit = (c.pages ?? []).find((f) => f === page || f.endsWith(`/${page}`));
  return hit ?? page;
}
const pagePaths = {};
for (const r of columns) {
  pagePaths[r.run] = {};
  for (const p of PAGES) pagePaths[r.run][p] = pathOf(r.checks ?? {}, p);
}

const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Nova Studio benchmark — the sites, one scroll</title>
<style>
  :root { color-scheme: light dark; }
  html, body { height: 100%; }
  body { margin: 0; display: flex; flex-direction: column; height: 100vh;
         font: 14px/1.5 -apple-system, system-ui, sans-serif; background: light-dark(#fafafa, #16181d); color: light-dark(#222, #e8e8ea); }
  header.bar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px 16px; padding: 10px 16px;
               border-bottom: 1px solid light-dark(#ddd, #2a2d34); background: light-dark(#fff, #1d2026); }
  header.bar .tabs { display: flex; gap: 4px; flex-wrap: wrap; }
  header.bar button { font: inherit; font-size: 13px; padding: 4px 12px; border-radius: 999px; cursor: pointer;
                      border: 1px solid light-dark(#ccc, #3a3f48); background: transparent; color: inherit; }
  header.bar button.on { background: light-dark(#2b62d9, #7ea2f5); color: #fff; border-color: transparent; }
  header.bar a { color: inherit; font-size: 13px; }
  header.bar label { font-size: 12.5px; display: inline-flex; align-items: center; gap: 6px; color: light-dark(#555, #aab); cursor: pointer; }
  main { flex: 1; min-height: 0; display: grid; grid-auto-flow: column; grid-auto-columns: minmax(340px, 1fr);
         gap: 10px; padding: 10px; overflow-x: auto; }
  .col { display: flex; flex-direction: column; min-width: 340px; border: 1px solid light-dark(#ddd, #2a2d34);
         border-top: 3px solid var(--accent, #888); border-radius: 10px; overflow: hidden; background: light-dark(#fff, #1d2026); }
  .col header { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 10px; padding: 8px 12px;
                border-bottom: 1px solid light-dark(#ddd, #2a2d34); font-size: 13px; }
  .col header .id, .col header .mark { display: inline-flex; flex: none; }
  .col header .mark { margin-left: -4px; }
  .col header span { color: light-dark(#666, #9aa); }
  .col header code { margin-inline-start: auto; font-size: 12px; color: light-dark(#666, #9aa); }
  .col .gap { padding: 4px 12px; font-size: 12px; color: #c22; }
  .col .frame { flex: 1; min-height: 0; }
  .col iframe { width: 100%; height: 100%; border: 0; display: block; background: #fff; }
</style>
</head>
<body>
  <header class="bar">
    <strong>Same prompt · ${columns.length} agents</strong>
    <nav class="tabs" aria-label="Site page">
      ${tabs}
    </nav>
    <label><input type="checkbox" id="syncTgl" checked> synced scrolling</label>
    <a href="../report/index.html">← the numbers</a>
  </header>
  <main id="grid">
${cols}
  </main>
<script>
(function () {
  'use strict';
  // Same-origin iframes: ../<run>/... sits under the same /bench/ path on both live domains.
  var frames = Array.prototype.slice.call(document.querySelectorAll('.col iframe'));
  var syncing = true;
  var tgl = document.getElementById('syncTgl');
  tgl.addEventListener('change', function () { syncing = tgl.checked; });

  // Per-frame state: the element whose scrolling matters. Sites either scroll the document
  // (default) or a fixed-height container (codex generated one); detect it after each load.
  var state = frames.map(function () { return { el: null, win: null }; });
  function findScroller(win) {
    try {
      var doc = win.document;
      // The document scroller wins whenever it truly scrolls; only nested-height layouts
      // (e.g. codex's fixed-height body) fall through to their largest scrollable container.
      var se = doc.scrollingElement;
      if (se && se.scrollHeight - se.clientHeight > 120) return se;
      var best = null;
      var bestRange = 0;
      var els = doc.querySelectorAll('div, main, section, article');
      for (var i = 0; i < els.length; i++) {
        var el = els[i];
        if (el.clientHeight < 200) continue;
        var range = el.scrollHeight - el.clientHeight;
        if (range > bestRange + 120 && /^(auto|scroll)$/.test(getComputedStyle(el).overflowY)) {
          best = el;
          bestRange = range;
        }
      }
      return best;
    } catch (e) { /* not ready or cross-origin */ }
    return null;
  }
  function bind(frame, i) {
    var win = frame.contentWindow;
    if (!win) return;
    state[i] = { el: findScroller(win), win: win };
    var el = state[i].el || null;
    if (el) {
      el.addEventListener('scroll', function () { mirror(i); }, { passive: true });
    } else {
      try { win.document.addEventListener('scroll', function () { mirror(i); }, { passive: true, capture: true }); } catch (e) {}
    }
  }
  var queued = false;
  var feeding = false; // true while we programmatically position frames (their scroll events are ours)
  function mirror(i) {
    if (!syncing || feeding || queued) return;
    queued = true;
    requestAnimationFrame(function () {
      queued = false;
      var src = state[i];
      if (!src) return;
      var y = src.el ? src.el.scrollTop : (src.win ? src.win.scrollY : 0);
      feeding = true;
      frames.forEach(function (f, j) {
        if (j === i) return;
        var dst = state[j];
        try {
          // 'instant' beats the sites' own CSS scroll-behavior: smooth, which lags the mirror.
          if (dst && dst.el) {
            dst.el.style.scrollBehavior = 'auto';
            dst.el.scrollTop = y;
            dst.el.style.scrollBehavior = '';
          } else if (dst && dst.win) {
            try { dst.win.scrollTo({ top: y, behavior: 'instant' }); }
            catch (e2) { dst.win.scrollTo(0, y); }
          }
        } catch (e) { /* frame not ready */ }
      });
      // Let the induced scroll events flush before listening again.
      requestAnimationFrame(function () { feeding = false; });
    });
  }
  function arm(i) {
    bind(i);
    // User input over an iframe scrolls that frame's window directly; mirror on wheel and
    // keys aimed at the frame too (the document scroll listener catches the rest).
    var frame = frames[i];
    frame.addEventListener('wheel', function (ev) { mirrorWheel(i, ev); }, { passive: true });
    frame.addEventListener('keydown', function (ev) {
      var step = ev.key === 'ArrowDown' ? 120 : ev.key === 'ArrowUp' ? -120 : ev.key === 'PageDown' ? 800 : ev.key === 'PageUp' ? -800 : ev.key === 'Home' ? -1e9 : ev.key === 'End' ? 1e9 : 0;
      if (step) mirrorKey(i, step);
    });
    // Frames may finish layout after load; re-probe if nothing scrollable was found yet.
    var tries = 0;
    var t = setInterval(function () {
      tries++;
      if ((state[i] && state[i].el) || tries > 20) { clearInterval(t); return; }
      bind(i);
    }, 500);
  }
  function mirrorWheel(i, ev) {
    if (!syncing || feeding) return;
    var src = state[i];
    var el = src && src.el;
    if (!el) return;
    var y = Math.max(0, Math.min(el.scrollTop + ev.deltaY, el.scrollHeight - el.clientHeight));
    if (y === el.scrollTop) return;
    queued = true; // swallow this tick's own scroll event; the explicit write below leads
    requestAnimationFrame(function () {
      queued = false;
      feeding = true;
      frames.forEach(function (f, j) {
        if (j === i) return;
        var dst = state[j];
        try {
          if (dst && dst.el) {
            dst.el.style.scrollBehavior = 'auto';
            dst.el.scrollTop = y;
            dst.el.style.scrollBehavior = '';
          } else if (dst && dst.win) dst.win.scrollTo(0, y);
        } catch (e) {}
      });
      requestAnimationFrame(function () { feeding = false; });
    });
  }
  function mirrorKey(i, step) {
    if (!syncing || feeding) return;
    var src = state[i];
    var el = src && src.el;
    if (!el) return;
    var y = step === -1e9 ? 0 : step === 1e9 ? el.scrollHeight : el.scrollTop + step;
    y = Math.max(0, Math.min(y, el.scrollHeight - el.clientHeight));
    if (y === el.scrollTop) return;
    feeding = true;
    frames.forEach(function (f, j) {
      if (j === i) return;
      var dst = state[j];
      try {
        if (dst && dst.el) {
          dst.el.style.scrollBehavior = 'auto';
          dst.el.scrollTop = y;
          dst.el.style.scrollBehavior = '';
        } else if (dst && dst.win) dst.win.scrollTo(0, y);
      } catch (e) {}
    });
    requestAnimationFrame(function () { feeding = false; });
  }
  frames.forEach(function (f, i) {
    f.addEventListener('load', function () { arm(i); });
    try { if (f.contentDocument && f.contentDocument.readyState !== 'loading') arm(i); } catch (e) {}
  });

  // Page tabs: switch every column to the same page of its own run (some runs nest their site).
  var paths = ${JSON.stringify(pagePaths)};
  var tabs = document.querySelectorAll('.tabs button');
  tabs.forEach(function (t) {
    t.addEventListener('click', function () {
      tabs.forEach(function (b) { b.classList.remove('on'); b.setAttribute('aria-pressed', 'false'); });
      t.classList.add('on');
      t.setAttribute('aria-pressed', 'true');
      var page = t.getAttribute('data-page');
      frames.forEach(function (f) {
        var run = f.getAttribute('data-run');
        f.src = '../' + run + '/' + (paths[run] && paths[run][page] || page);
      });
    });
  });
})();
</script>
</body>
</html>`;
writeFileSync(join(ROOT, 'runs', 'compare', 'index.html'), page);
console.log(`compare page written for ${columns.length} columns: ${columns.map((r) => r.run).join(', ')}`);
