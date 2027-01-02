// Builds runs/compare/index.html: each engine gets one row — the CLI's own site on the left,
// Cortex driving that same CLI on the right. Scrolling either side mirrors the other within
// the row (rAF-gated, wheel + keyboard + scrollbar events). Page tabs switch both panes of
// every row to the same page of its own run.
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

const ICON = {
  agy: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17.5 19a4.5 4.5 0 1 0-.42-8.98A6 6 0 1 0 6 19h11.5z"/></svg>',
  claude: '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><path d="M11 2h2v8.2l5.8-5.8 1.4 1.4L14.4 11H22v2h-7.6l5.8 5.8-1.4 1.4L13 14.4V22h-2v-7.6l-5.8 5.8-1.4-1.4L9.6 12H2v-2h7.6L3.8 4.2l1.4-1.4L11 8.6V2z"/></svg>',
  codex: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>',
  cortex: '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M9.5 2a2.5 2.5 0 0 0-2.4 3.2A3.5 3.5 0 0 0 5 8.5c0 .9.3 1.7.9 2.3A3.5 3.5 0 0 0 4 14a3.5 3.5 0 0 0 2.5 3.4A3 3 0 0 0 9.5 21c1.2 0 2.1-.7 2.5-1.6.4.9 1.3 1.6 2.5 1.6a3 3 0 0 0 3-2.6A3.5 3.5 0 0 0 20 14a3.5 3.5 0 0 0-1.9-3.2c.6-.6.9-1.4.9-2.3a3.5 3.5 0 0 0-2.1-3.3A2.5 2.5 0 0 0 14.5 2c-1 0-2 .5-2.5 1.3A2.9 2.9 0 0 0 9.5 2z"/></svg>',
};
const COLORS = { agy: '#4285f4', claude: '#d97757', codex: '#8e9bab', cortex: '#b8860b' };

// One row per engine: left = the CLI alone, right = Cortex over that CLI.
const ENGINES = ['agy', 'claude', 'codex'];
const byEngine = Object.fromEntries(ENGINES.map((e) => [e, RESULTS.filter((r) => r.engine === e)]));
const pairOf = (engine) => {
  const alone = byEngine[engine].find((r) => !r.over) ?? null;
  const over = byEngine[engine].find((r) => r.over) ?? null;
  return { engine, alone, over };
};
const pairs = ENGINES.map(pairOf).filter((p) => p.alone || p.over);

// A run may nest its site (codex builds into public/): map page name → the run's actual path.
function pathOf(run, page) {
  const pages = run?.checks?.pages ?? [];
  const hit = pages.find((f) => f === page || f.endsWith(`/${page}`));
  return hit ?? page;
}
const pagePaths = {};
for (const pair of pairs) {
  for (const r of [pair.alone, pair.over]) {
    if (!r) continue;
    pagePaths[r.run] = {};
    for (const p of PAGES) pagePaths[r.run][p] = pathOf(r, p);
  }
}

const pane = (r, side, engine) => {
  const head = side === 'left'
    ? '<span class="tag">CLI alone</span>'
    : `<span class="tag cortex">${ICON.cortex} Cortex on top</span>`;
  if (!r) {
    return `        <div class="pane ${side}">
          <div class="panehead">${head}</div>
          <div class="empty">Cortex-over-CLI run pending (rate limit).<br><a href="../report/index.html">See the numbers →</a></div>
        </div>`;
  }
  const c = r.checks ?? {};
  const who = `${esc(label[engine] ?? engine)}${side === 'right' ? ' + Cortex' : ' alone'}`;
  const src = `../${esc(r.run)}/${esc(pathOf(r, 'index.html'))}`;
  return `        <div class="pane ${side}">
          <div class="panehead">${head}<code>${esc(r.run)} · ${c.score10 ?? 0}/8 · ${((r.durationMs ?? 0) / 60000).toFixed(1)} min</code></div>
          <div class="frame"><iframe data-run="${esc(r.run)}" src="${src}" title="${esc(r.run)} preview" loading="lazy"></iframe></div>
        </div>`;
};

const rows = pairs
  .map(({ engine, alone, over }) => {
    const accent = COLORS[engine] ?? '#888';
    const overScore = over?.checks?.score10 ?? null;
    const aloneScore = alone?.checks?.score10 ?? null;
    const verdict = overScore != null && aloneScore != null
      ? overScore > aloneScore
        ? `<span class="pill win">Cortex +${overScore - aloneScore} checks</span>`
        : overScore === aloneScore
          ? '<span class="pill tie">same checks</span>'
          : `<span class="pill lose">CLI ahead by ${aloneScore - overScore}</span>`
      : '';
    return `    <section class="row" style="--accent:${accent}" data-engine="${engine}">
      <header class="rowhead">
        <span class="id" style="color:${accent}" title="${esc(label[engine])}">${ICON[engine] ?? ''}</span>
        <strong>${esc(label[engine] ?? engine)}</strong>
        ${verdict}
        <code>${esc(alone?.run ?? '—')} vs ${esc(over?.run ?? 'pending')}</code>
      </header>
      <div class="pair">
${pane(alone, 'left', engine)}
${pane(over, 'right', engine)}
      </div>
    </section>`;
  })
  .join('\n');

const tabs = PAGES.map((p) => `<button type="button" data-page="${p}" ${p === 'index.html' ? 'class="on" aria-pressed="true"' : 'aria-pressed="false"'}>${p.replace('.html', '')}</button>`).join('\n      ');

const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Nova Studio benchmark — CLI alone vs Cortex, one scroll per row</title>
<style>
  :root { color-scheme: light dark; }
  body { margin: 0; font: 14px/1.5 -apple-system, system-ui, sans-serif;
         background: light-dark(#fafafa, #16181d); color: light-dark(#222, #e8e8ea); }
  header.bar { position: sticky; top: 0; z-index: 20; display: flex; flex-wrap: wrap; align-items: center;
               gap: 10px 16px; padding: 10px 16px; border-bottom: 1px solid light-dark(#ddd, #2a2d34);
               background: light-dark(#fff, #1d2026); }
  header.bar .tabs { display: flex; gap: 4px; flex-wrap: wrap; }
  header.bar button { font: inherit; font-size: 13px; padding: 4px 12px; border-radius: 999px; cursor: pointer;
                      border: 1px solid light-dark(#ccc, #3a3f48); background: transparent; color: inherit; }
  header.bar button.on { background: light-dark(#2b62d9, #7ea2f5); color: #fff; border-color: transparent; }
  header.bar a { color: inherit; font-size: 13px; }
  header.bar label { font-size: 12.5px; display: inline-flex; align-items: center; gap: 6px; cursor: pointer; color: light-dark(#555, #aab); }

  .row { margin: 14px 14px 6px; border: 1px solid light-dark(#ddd, #2a2d34);
         border-top: 3px solid var(--accent, #888); border-radius: 12px; overflow: hidden;
         background: light-dark(#fff, #1d2026); }
  .rowhead { display: flex; align-items: center; gap: 10px; padding: 9px 14px; font-size: 14px;
             border-bottom: 1px solid light-dark(#ddd, #2a2d34); }
  .rowhead .id { display: inline-flex; }
  .rowhead code { margin-inline-start: auto; font-size: 12px; color: light-dark(#666, #9aa); }
  .pill { font-size: 12px; font-weight: 600; padding: 2px 10px; border-radius: 999px; border: 1px solid; }
  .pill.win { color: #2b8; border-color: color-mix(in oklab, #2b8 45%, transparent); }
  .pill.tie { color: light-dark(#666, #9aa); border-color: light-dark(#bbb, #444); }
  .pill.lose { color: #c33; border-color: color-mix(in oklab, #c33 45%, transparent); }

  .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 1px; background: light-dark(#ddd, #2a2d34); }
  .pane { display: flex; flex-direction: column; min-width: 0; background: inherit; }
  .panehead { display: flex; align-items: center; gap: 8px; padding: 6px 12px; font-size: 12.5px;
              color: light-dark(#666, #9aa); border-bottom: 1px dashed light-dark(#e2e2e2, #26292f); }
  .panehead code { margin-inline-start: auto; font-size: 11.5px; }
  .tag { font-weight: 600; font-size: 12.5px; color: light-dark(#444, #ccd); }
  .tag.cortex { color: ${COLORS.cortex}; display: inline-flex; align-items: center; gap: 5px; }
  .frame { height: min(72vh, 820px); }
  .pane iframe { width: 100%; height: 100%; border: 0; display: block; background: #fff; }
  .empty { height: min(72vh, 820px); display: grid; place-content: center; text-align: center;
           color: light-dark(#8a8a8a, #99a); font-size: 13px; gap: 8px; }
  @media (max-width: 860px) { .pair { grid-template-columns: 1fr; } .frame, .empty { height: 60vh; } }
</style>
</head>
<body>
  <header class="bar">
    <strong>Same prompt · CLI alone vs Cortex</strong>
    <nav class="tabs" aria-label="Site page">
      ${tabs}
    </nav>
    <label><input type="checkbox" id="syncTgl" checked> synced scrolling</label>
    <a href="../report/index.html">← the numbers</a>
  </header>
  <main>
${rows}
  </main>
<script>
(function () {
  'use strict';
  var paths = ${JSON.stringify(pagePaths)};
  var syncing = true;
  var tgl = document.getElementById('syncTgl');
  tgl.addEventListener('change', function () { syncing = tgl.checked; });

  // A pair = the two iframes of one row. Events on either side position the other side.
  var pairs = Array.prototype.slice.call(document.querySelectorAll('.pair')).map(function (p) {
    var iframes = Array.prototype.slice.call(p.querySelectorAll('iframe'));
    var frames = iframes.map(function (f) { return { f: f, el: null, bound: false }; });
    return { frames: frames, queued: false, feeding: false };
  });

  function findScroller(win) {
    try {
      var doc = win.document;
      var se = doc.scrollingElement;
      // The document scroller wins whenever it truly scrolls; nested-height layouts fall
      // through to their largest scrollable container (codex generates one).
      if (se && se.scrollHeight - se.clientHeight > 120) return se;
      var best = null, bestRange = 0;
      var els = doc.querySelectorAll('div, main, section, article');
      for (var i = 0; i < els.length; i++) {
        var el = els[i];
        if (el.clientHeight < 200) continue;
        var range = el.scrollHeight - el.clientHeight;
        if (range > bestRange + 120 && /^(auto|scroll)\$/.test(getComputedStyle(el).overflowY)) { best = el; bestRange = range; }
      }
      return best;
    } catch (e) { return null; }
  }

  function write(pair, target, y) {
    try {
      if (target.el) {
        target.el.style.scrollBehavior = 'auto';
        target.el.scrollTop = y;
        target.el.style.scrollBehavior = '';
      } else if (target.f.contentWindow) {
        target.f.contentWindow.scrollTo(0, y);
      }
    } catch (e) { /* frame gone */ }
  }
  function maxY(target) {
    try { return Math.max(0, target.el.scrollHeight - target.el.clientHeight); } catch (e) { return 0; }
  }
  function mirrorFrom(pair, i) {
    if (!syncing || pair.queued) return;
    pair.queued = true;
    requestAnimationFrame(function () {
      pair.queued = false;
      var src = pair.frames[i];
      if (!src || !src.el) return;
      var y = src.el.scrollTop;
      pair.feeding = true;
      pair.frames.forEach(function (t, j) {
        if (j === i || !t.el) return;
        var vy = Math.min(y, maxY(t)); // shorter sites clamp instead of rubber-banding
        write(pair, t, vy);
      });
      requestAnimationFrame(function () { pair.feeding = false; });
    });
  }
  function bind(pair, i) {
    var rec = pair.frames[i];
    var win = rec.f.contentWindow;
    if (!win || rec.bound) return;
    var el = findScroller(win);
    if (!el) return;            // keep probing until layout is final
    rec.el = el;
    rec.bound = true;
    // Chrome fires these sites' smooth scrolls so that only a CAPTURE listener on the
    // document sees them — a listener pinned on the scrollingElement itself stays silent.
    win.document.addEventListener('scroll', function () {
      if (pair.feeding) return; // our own write bounced back; ignore
      mirrorFrom(pair, i);
    }, { passive: true, capture: true });
  }
  function arm(pair, i) {
    bind(pair, i);
    var rec = pair.frames[i];
    // Real wheel/key events land on the frame's inner document; forward them explicitly so
    // the other pane moves on the very first tick (its own scroll event may lag behind).
    rec.f.addEventListener('wheel', function (ev) {
      if (!syncing || pair.feeding || !rec.el) return;
      mirrorFrom(pair, i);
    }, { passive: true });
    rec.f.addEventListener('keydown', function (ev) {
      if (!rec.el) return;
      var step = ev.key === 'ArrowDown' ? 120 : ev.key === 'ArrowUp' ? -120 : ev.key === 'PageDown' ? 800 : ev.key === 'PageUp' ? -800 : ev.key === 'Home' ? -1 : ev.key === 'End' ? -2 : 0;
      if (step === -1) { pair.frames.forEach(function (t, j) { if (j !== i && t.el) { pair.feeding = true; write(pair, t, 0); requestAnimationFrame(function () { pair.feeding = false; }); } }); }
      else if (step === -2) { pair.frames.forEach(function (t, j) { if (j !== i && t.el) { pair.feeding = true; write(pair, t, maxY(t)); requestAnimationFrame(function () { pair.feeding = false; }); } }); }
      else if (step) { mirrorFrom(pair, i); }
    });
    // Keep probing until the scroller binds (fonts/images can change layout late).
    var tries = 0;
    var t = setInterval(function () {
      tries++;
      if ((rec.el && rec.el.scrollHeight - rec.el.clientHeight > 0) || tries > 40) { clearInterval(t); return; }
      if (rec.f.contentWindow) bind(pair, i);
    }, 400);
  }
  pairs.forEach(function (pair) {
    pair.frames.forEach(function (rec, i) {
      if (rec.f.contentDocument && rec.f.contentDocument.readyState !== 'loading') arm(pair, i);
      rec.f.addEventListener('load', function () {
        pair.frames.forEach(function (r) { r.bound = false; r.el = null; }); // fresh document
        arm(pair, i);
        // bind the other side too if its load event already fired earlier
        pair.frames.forEach(function (_, j) { if (j !== i) bind(pair, j); });
      });
    });
  });

  // Page tabs: switch both panes of every row to the same page of its own run.
  var tabs = document.querySelectorAll('.tabs button');
  tabs.forEach(function (t) {
    t.addEventListener('click', function () {
      tabs.forEach(function (b) { b.classList.remove('on'); b.setAttribute('aria-pressed', 'false'); });
      t.classList.add('on');
      t.setAttribute('aria-pressed', 'true');
      var page = t.getAttribute('data-page');
      document.querySelectorAll('.pair iframe').forEach(function (f) {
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
console.log(`compare page written: ${pairs.length} engine rows (CLI alone | Cortex over CLI).`);
for (const p of pairs) {
  console.log(`  ${p.engine}: ${p.alone?.run ?? '—'} (${p.alone?.checks?.score10 ?? '?'}/8) | ${p.over?.run ?? 'pending'} (${p.over?.checks?.score10 ?? '?'}/8)`);
}
