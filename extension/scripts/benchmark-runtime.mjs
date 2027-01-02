import { strict as assert } from 'node:assert';
import { execFileSync } from 'node:child_process';
import { copyFileSync, lstatSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { RuntimeProcess, findRuntime } from '../out/runtime.js';

const extension = fileURLToPath(new URL('..', import.meta.url));
const project = resolve(extension, '..');
const dir = mkdtempSync(join(tmpdir(), 'cortex-bench-'));
const root = join(dir, 'workspace');
const patterns = ['run_calls', 'toolFinished', 'take_steers', 'BackgroundJob', 'run_tests'];
const query = 'parallel background commands tool execution search agent';
const samples = 21;

async function benchmark(binary, label) {
  const { runtime } = await RuntimeProcess.start(binary, {
    clientVersion: 'benchmark', dataDir: join(dir, label), log() {}, onExit() {},
  });
  const rpc = (method, params) => runtime.client.request(method, params, { timeoutMs: 60000 });
  const tool = (name, input) => rpc('tools/call', { name, input });
  try {
    const rows = [];
    for (const operation of ['Open', 'Reopen']) {
      const start = performance.now();
      const { stats } = await rpc('workspace/open', { root });
      rows.push({ operation, ms: +(performance.now() - start).toFixed(2), files: stats.files, reparsed: stats.reparsed });
    }
    for (const [operation, fn] of [
      ['Definition', () => tool('find_definition', { name: patterns[0] })],
      ['References', () => tool('find_references', { name: patterns[0] })],
      ['Five patterns', () => tool('multi_search', { searches: patterns.map(pattern => ({ pattern })) })],
      ['Repeated context', () => rpc('context/retrieve', { query, budgetTokens: 2500 })],
    ]) {
      const first = await fn();
      if (first.results) assert.ok(first.results.every(result => result.total > 0));
      if (first.retrieval) assert.ok(first.retrieval.snippets.length > 0);
      const times = [];
      for (let i = 0; i < samples; i++) {
        const start = performance.now();
        const result = await fn();
        times.push(performance.now() - start);
        assert.deepEqual(result, first);
      }
      times.sort((a, b) => a - b);
      const percentile = p => +times[Math.ceil(samples * p) - 1].toFixed(2);
      const coverage = first.retrieval ? {
        files: new Set(first.retrieval.snippets.map((s) => s.path)).size,
        excerpts: first.retrieval.snippets.length,
        sourceBytes: first.retrieval.snippets.reduce((sum, s) => sum + Buffer.byteLength(s.text), 0),
        estimatedTokens: first.retrieval.usedTokens,
      } : {};
      rows.push({ operation, medianMs: percentile(0.5), p95Ms: percentile(0.95), ...coverage });
    }
    console.log(label);
    console.table(rows);
  } finally {
    await runtime.stop();
  }
}

try {
  const files = execFileSync('git', ['ls-files', '-z', '--', '*.rs', '*.ts', '*.js', '*.css', '*.dart', '*.md', '*.html', '*.toml', '*/package.json'], { cwd: project, encoding: 'utf8' });
  for (const file of files.split('\0')) {
    if (!file || !lstatSync(join(project, file), { throwIfNoEntry: false })?.isFile()) continue;
    mkdirSync(dirname(join(root, file)), { recursive: true });
    copyFileSync(join(project, file), join(root, file));
  }
  if (process.argv[2]) await benchmark(resolve(process.argv[2]), 'Baseline');
  await benchmark(findRuntime(extension), 'Bundled');
} finally {
  rmSync(dir, { recursive: true, force: true });
}
