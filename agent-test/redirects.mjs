// Adds a small redirect stub index.html into run folders whose site lives in a subfolder
// (codex builds into public/), so /bench/<run>/ resolves on both domains and the report
// links work. Root-level sites need nothing (their real index.html is already there).
//   node agent-test/redirects.mjs    (part of bench-publish via run.mjs checks)
import { existsSync, readFileSync, writeFileSync, mkdirSync, readdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = dirname(fileURLToPath(import.meta.url));
const RESULTS = JSON.parse(readFileSync(join(ROOT, 'results.json'), 'utf8'));

const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
let written = 0;
for (const r of RESULTS) {
  const dir = join(ROOT, 'runs', r.run);
  if (!existsSync(dir)) continue;
  const pages = r.checks?.pages ?? [];
  if (!pages.length || pages.includes('index.html')) continue;
  // The site is nested: find where index.html actually lives.
  const actual = pages.find((p) => p === 'index.html' || p.endsWith('/index.html'));
  if (!actual) continue;
  mkdirSync(dir, { recursive: true });
  const target = actual.slice(0, -'index.html'.length); // e.g. "public/"
  writeFileSync(
    join(dir, 'index.html'),
    `<!doctype html><meta charset="utf-8"><title>${esc(r.run)}</title>` +
      `<p>Cortex benchmark run <strong>${esc(r.run)}</strong> built its site inside <code>${esc(target)}</code>.</p>` +
      `<p><a href="${esc(target)}index.html">Open the site →</a> · <a href="../compare/">Compare all runs →</a></p>` +
      `<script>location.replace('${target}index.html');</script>\n`,
  );
  written++;
}
console.log(`redirects written: ${written}`);
