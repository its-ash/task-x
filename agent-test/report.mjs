// Builds runs/report/index.html from results.json: the numbers behind the comparison.
// Run after run.mjs finishes: node agent-test/report.mjs (then compare.mjs for the previews).
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = dirname(fileURLToPath(import.meta.url));
const RESULTS = JSON.parse(readFileSync(join(ROOT, 'results.json'), 'utf8'));
mkdirSync(join(ROOT, 'runs', 'report'), { recursive: true });

const engineLabel = { agy: 'Antigravity CLI (agy)', claude: 'Claude Code CLI (claude)', codex: 'Codex CLI (codex)' };
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const rows = RESULTS
  .slice()
  .sort((a, b) => a.run.localeCompare(b.run))
  .map((r) => {
    const c = r.checks ?? {};
    const mins = (r.durationMs ?? 0) / 60000;
    const status = r.error ? `error: ${esc(r.error).slice(0, 80)}` : r.timedOut ? 'timed out (wall budget)' : `exit ${r.exitCode ?? '?'}`;
    const badge = (ok, label) => `<span class="badge ${ok ? 'ok' : 'no'}">${ok ? '✓' : '✗'} ${label}</span>`;
    const badges = [
      badge((c.pages?.length ?? 0) === 5, `5 pages (${c.pages?.length ?? 0})`),
      badge(c.nav, 'nav'), badge(c.footer, 'footer'), badge(c.navLinks, 'nav links'),
      badge(c.form, 'contact form'), badge(c.validation, 'validation'),
      badge(c.filters, 'filters'), badge(c.media, 'responsive'),
    ].join(' ');
    return `<tr>
  <td><code>${esc(r.run)}</code></td>
  <td>${esc(engineLabel[r.engine] ?? r.engine)}<br><small>${r.over ? 'Cortex harness driving the CLI' : 'CLI alone (headless)'}</small></td>
  <td>${c.score10 ?? 0}/8</td>
  <td>${mins.toFixed(1)} min</td>
  <td>${esc(status)}</td>
  <td>${badges}</td>
  <td>
    <a href="../${esc(r.run)}/${esc((c.pages ?? [])[0] ?? 'index.html')}">open site</a> ·
    <a href="../${esc(r.run)}/">folder</a>
  </td>
</tr>`;
  })
  .join('\n');

const cards = RESULTS
  .slice()
  .sort((a, b) => a.run.localeCompare(b.run))
  .map((r) => {
    const c = r.checks ?? {};
    const metaText = JSON.stringify({ engine: r.engine, over: r.over, durationMs: r.durationMs, exitCode: r.exitCode, error: r.error ?? null }, null, 2);
    const files = (c.pages ?? []).map((p) => `<li><a href="../${esc(r.run)}/${esc(p)}">${esc(p)}</a></li>`).join('');
    return `<section class="card">
  <h2><code>${esc(r.run)}</code> — ${esc(engineLabel[r.engine] ?? r.engine)}${r.over ? ' + Cortex' : ''}</h2>
  <p>Score ${c.score10 ?? 0}/8 · ${c.files ?? 0} files · ${c.images ?? 0} images · ${c.css ?? 0} css · ${c.js ?? 0} js ·
     ${((r.durationMs ?? 0) / 60000).toFixed(1)} min${r.error ? ` · <strong class="no">error</strong>` : ''}</p>
  <ul>${files || '<li><em>no pages detected</em></li>'}</ul>
  <details><summary>meta</summary><pre>${esc(metaText)}</pre></details>
</section>`;
  })
  .join('\n');

const totalMin = RESULTS.reduce((s, r) => s + (r.durationMs ?? 0), 0) / 60000;
const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Nova Studio benchmark — CLI alone vs Cortex over CLI</title>
<style>
  :root { color-scheme: light dark; }
  body { font: 15px/1.6 -apple-system, system-ui, sans-serif; margin: 0 auto; max-width: 1240px; padding: 24px; }
  h1 { font-size: 24px; margin: 0 0 4px; }
  .sub { margin: 0 0 20px; }
  table { border-collapse: collapse; width: 100%; margin: 12px 0 28px; font-size: 14px; }
  th, td { border: 1px solid color-mix(in oklab, currentColor 18%, transparent); padding: 8px 10px; text-align: left; vertical-align: top; }
  th { position: sticky; top: 0; background: inherit; }
  .badge { display: inline-block; border: 1px solid; border-radius: 10px; padding: 0 8px; margin: 2px 2px 0 0; font-size: 12px; }
  .ok { border-color: #2b8; color: #2b8; }
  .no { border-color: #d33; color: #d33; }
  .card { border: 1px solid color-mix(in oklab, currentColor 18%, transparent); border-radius: 10px; padding: 14px 18px; margin: 14px 0; }
  pre { overflow: auto; font-size: 12px; }
  a { color: inherit; }
  small { opacity: 0.75; }
</style>
</head>
<body>
<h1>Nova Studio website benchmark</h1>
<p class="sub">One identical prompt (<code>agent-test/prompt.txt</code>) · 6 isolated runs · total ${totalMin.toFixed(1)} min of engine time.<br>
Baselines run each CLI's own headless mode with the same permission posture Cortex uses in Auto mode (from <code>runtime/src/*_cli.rs</code>; no bypass flags on either side).
"Cortex over X" runs the same CLI binary through the Cortex runtime daemon RPC. Nothing else differs: same prompt, same fresh folder, same shell.</p>
<p><a href="../compare/index.html"><strong>Side-by-side previews with synced scrolling →</strong></a></p>
<table>
<thead><tr><th>Run</th><th>Engine</th><th>Score</th><th>Time</th><th>Status</th><th>Checks</th><th>Look</th></tr></thead>
<tbody>
${rows}
</tbody>
</table>
${cards}
<section class="card">
  <h2>Reproduce</h2>
  <pre><code>node agent-test/run.mjs          # all six runs (uses prompt.txt)
node agent-test/run.mjs 02-claude-only   # rerun one folder
node agent-test/report.mjs &amp;&amp; node agent-test/compare.mjs   # rebuild these pages</code></pre>
  <p>Checks are shallow by design (files exist, nav/footer/forms/filters/media present); open each site and judge visually.
  Cost numbers are not compared here — different CLIs meter usage differently; engine transcripts live in each folder's <code>raw.jsonl</code>.</p>
</section>
</body>
</html>`;
writeFileSync(join(ROOT, 'runs', 'report', 'index.html'), page);
console.log(`runs/report/index.html written (${RESULTS.length} runs, ${totalMin.toFixed(1)} min total).`);
for (const r of RESULTS) console.log(`  ${r.run}: score ${(r.checks?.score10 ?? 0)}/8, ${(r.durationMs / 60000).toFixed(1)} min${r.error ? ', error: ' + r.error : ''}`);
