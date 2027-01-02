// Publishes benchmark results into docs/index.html so the deployed landing page shows
// the real CLI-alone vs Cortex numbers. Rerunnable: fills between BENCH-RESULTS markers.
//   node agent-test/publish.mjs            # needs agent-test/results.json (from run.mjs)
// The generated sites themselves ship to the server via rsync (make deploy does it).
import { readFileSync, writeFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const INDEX = join(HERE, '..', 'docs', 'index.html');
const BEGIN = '<!-- BENCH-RESULTS -->';
const END = '<!-- /BENCH-RESULTS -->';
const results = JSON.parse(readFileSync(join(HERE, 'results.json'), 'utf8'));

const runsDirOnSite = 'https://cortex.itsash.in/bench'; // each run's site, synced by deploy
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const name = { agy: 'Antigravity CLI', claude: 'Claude Code CLI', codex: 'Codex CLI' };

const rows = results
  .slice()
  .sort((a, b) => a.run.localeCompare(b.run))
  .map((r) => {
    const c = r.checks ?? {};
    const pages = (c.pages ?? []).length;
    const mins = ((r.durationMs ?? 0) / 60000).toFixed(1);
    const checks = c.score10 ?? 0;
    const result = r.error || r.timedOut ? '<td><span class="pill bad">incomplete</span></td>' : `<td><span class="pill ok">delivered</span></td>`;
    const link = r.error || r.timedOut ? `${esc(r.run)}` : `<a href="${runsDirOnSite}/${esc(r.run)}/index.html" rel="noopener">${esc(r.run)}</a>`;
    const how = r.over ? 'Cortex over the CLI' : 'CLI alone, headless';
    return `<tr>
  <td><code>${link}</code><br><span class="muted">${esc(name[r.engine] ?? r.engine)} · ${esc(how)}</span></td>
  <td><b>${pages}/5</b></td>
  <td><b>${checks}/8</b> <span class="muted">checks</span></td>
  <td><b>${mins}</b> <span class="muted">min</span></td>
  ${result}
</tr>`;
  })
  .join('\n');

let html = readFileSync(INDEX, 'utf8');
if (!html.includes(BEGIN) || !html.includes(END)) {
  console.error('Cortex: BENCH-RESULTS markers missing in docs/index.html');
  process.exit(1);
}
const block = new RegExp(`${BEGIN}[\\s\\S]*?${END}`);
html = html.replace(block, `${BEGIN}\n${rows}\n           ${END}`);
writeFileSync(INDEX, html);
console.log(`docs/index.html: filled BENCH-RESULTS with ${results.length} runs.`);
for (const r of results) {
  console.log(`  ${r.run}: pages ${(r.checks?.pages ?? []).length}/5, checks ${r.checks?.score10 ?? 0}/8, ${(r.durationMs / 60000).toFixed(1)} min${r.error ? ', error: ' + r.error : ''}`);
}
