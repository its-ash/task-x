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

const cols = columns
  .map((r) => {
    const c = r.checks ?? {};
    const who = `${esc(label[r.engine] ?? r.engine)}${r.over ? ' + Cortex' : ' alone'}`;
    const missing = PAGES.filter((p) => !(c.pages ?? []).some((f) => f.endsWith(p)));
    return `      <section class="col" data-run="${esc(r.run)}">
        <header><strong>${esc(r.run)}</strong><span>${who}</span><code>${c.score10 ?? 0}/8 · ${(r.durationMs / 60000).toFixed(1)} min</code></header>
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
         border-radius: 10px; overflow: hidden; background: light-dark(#fff, #1d2026); }
  .col header { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; padding: 8px 12px;
                border-bottom: 1px solid light-dark(#ddd, #2a2d34); font-size: 13px; }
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

  var queued = false;
  function mirror(source) {
    if (!syncing || queued) return;
    queued = true;
    requestAnimationFrame(function () {
      queued = false;
      var y = source.contentWindow.scrollY;
      frames.forEach(function (f) {
        if (f === source || !f.contentWindow) return;
        try { f.contentWindow.scrollTo(0, y); } catch (e) { /* not ready yet */ }
      });
    });
  }
  frames.forEach(function (f) {
    f.addEventListener('load', function () {
      var doc = f.contentDocument;
      if (!doc) return;
      // The site's own scroll chain mirrors wheel, keyboard, and touch alike.
      doc.addEventListener('scroll', function () { mirror(f); }, { passive: true });
    });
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
