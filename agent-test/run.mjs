// Nova Studio website benchmark: one canonical prompt, 6 isolated runs.
// Baselines: each CLI's own headless mode (flags mirroring what Cortex passes in Auto mode,
// per runtime/src/{claude_cli,agy_cli,codex_cli}.rs). Then the same prompt through the Cortex
// runtime daemon over the same CLI binary. Each run writes meta.json; verification runs after.
import { spawn, execFileSync } from 'node:child_process';
import { mkdirSync, writeFileSync, existsSync, readFileSync, rmSync, readdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = dirname(fileURLToPath(import.meta.url));
const PROJECT = dirname(ROOT); // the Cortex repo root
const PROMPT = readFileSync(join(ROOT, 'prompt.txt'), 'utf8').trim();
const WALL_BUDGET_MS = 2.5 * 60 * 60 * 1000;

const RUNS = [
  { id: '01-agy-only', engine: 'agy' },
  { id: '02-claude-only', engine: 'claude' },
  { id: '03-codex-only', engine: 'codex' },
  { id: '04-taskx-over-agy', engine: 'agy', over: true },
  { id: '05-taskx-over-claude', engine: 'claude', over: true },
  { id: '06-taskx-over-codex', engine: 'codex', over: true },
];
const PAGES = ['index.html', 'about.html', 'services.html', 'portfolio.html', 'contact.html'];

const which = (name) => {
  try {
    return execFileSync('which', [name], { encoding: 'utf8' }).trim();
  } catch {
    return null;
  }
};
const PATHS = { agy: which('agy'), claude: which('claude'), codex: which('codex') };
for (const [name, p] of Object.entries(PATHS)) {
  if (!p) {
    console.error(`Cortex: ${name} CLI not found on PATH; aborting.`);
    process.exit(2);
  }
}

// ---- page checks ------------------------------------------------------------

const walk = (dir, depth = 2) => {
  let out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (e.name.startsWith('.') || e.name === 'node_modules') continue;
    const p = join(dir, e.name);
    if (e.isDirectory()) out = out.concat(depth > 0 ? walk(p, depth - 1) : []);
    else out.push(p);
  }
  return out;
};

const html = (dir, name) => {
  const f = join(dir, name);
  return existsSync(f) ? readFileSync(f, 'utf8') : null;
};

function verify(dir) {
  const files = walk(dir, 4).map((f) => f.slice(dir.length + 1));
  // Pages count wherever the engine put them (root, public/, site/, ...): match on the basename.
  const name = (f) => f.slice(f.lastIndexOf('/') + 1);
  const pages = files.filter((f) => PAGES.includes(name(f)));
  const css = files.filter((f) => f.endsWith('.css'));
  const js = files.filter((f) => f.endsWith('.js'));
  const read = (pageName) => {
    const f = files.find((x) => name(x) === pageName);
    return f ? readFileSync(join(dir, f), 'utf8') : '';
  };
  const idx = read('index.html');
  const contact = read('contact.html');
  const portfolio = read('portfolio.html');
  const about = read('about.html');
  const services = read('services.html');
  const cssText = css.map((f) => readFileSync(join(dir, f), 'utf8')).join('\n');
  const images = (idx + contact + portfolio + about + services).match(/<img\b/g)?.length ?? 0;
  const nav = idx.includes('<nav');
  const footer = idx.includes('<footer');
  const navLinks = PAGES.filter((p) => p !== 'index.html').every((p) => idx.includes(p));
  const form = contact.includes('<form');
  const validation = contact.includes('required') || contact.includes('novalidate');
  const filters = portfolio.includes('filter');
  const media = cssText.includes('@media');
  const score = [pages.length === 5, nav, footer, navLinks, form, validation, filters, media].filter(Boolean).length;
  return { files: files.length, pages, css: css.length, js: js.length, images, nav, footer, navLinks, form, validation, filters, media, score10: score };
}

const meta = (run, extra) => ({ run: run.id, engine: run.engine, over: Boolean(run.over), promptChars: PROMPT.length, ...extra });

// ---- CLI-alone runs ---------------------------------------------------------

function spawnCli(run, args, stdinLine) {
  const dir = join(ROOT, 'runs', run.id);
  const child = spawn(PATHS[run.engine], args, { cwd: dir, env: process.env, stdio: ['pipe', 'pipe', 'pipe'] });
  const out = [];
  const err = [];
  child.stdout.on('data', (d) => out.push(d));
  child.stderr.on('data', (d) => err.push(d));
  child.stdin.on('error', () => {}); // CLIs may close stdin before we finish writing
  const wall = setTimeout(() => {
    timedOut = true;
    child.kill('SIGKILL');
  }, WALL_BUDGET_MS);
  let timedOut = false;
  return new Promise((resolve) => {
    let settled = false;
    const done = (code) => {
      if (settled) return;
      settled = true;
      clearTimeout(wall);
      resolve({
        code, stdout: Buffer.concat(out).toString('utf8'),
        stderr: Buffer.concat(err).toString('utf8'),
        timedOut, startedAt: startIso, durationMs: Date.now() - startMs,
      });
    };
    const startIso = new Date().toISOString();
    const startMs = Date.now();
    child.on('error', (e) => { timedOut = true; done(-1); writeFileSync(join(dir, 'spawn-error.txt'), String(e)); });
    child.on('close', done);
    if (stdinLine) {
      child.stdin.end(stdinLine);
    } else {
      child.stdin.end();
    }
  });
}

async function runCliAlone(run) {
  const dir = join(ROOT, 'runs', run.id);
  mkdirSync(dir, { recursive: true });
  if (run.engine === 'agy') {
    // Cortex Auto equivalent: --mode auto (agy approves its own edits), sandbox on; no bypass flag.
    const r = await spawnCli(run, ['--input-format', 'stream-json', '--output-format', 'stream-json', '--mode', 'auto', '--sandbox=true', '-p='],
      JSON.stringify({ event: 'user', message: { role: 'user', content: PROMPT } }) + '\n');
    writeFileSync(join(dir, 'raw.jsonl'), r.stdout);
    writeFileSync(join(dir, 'stderr.txt'), r.stderr);
    return meta(run, { startedAt: r.startedAt, durationMs: r.durationMs, exitCode: r.code, timedOut: r.timedOut });
  }
  if (run.engine === 'claude') {
    // Cortex Auto equivalent: acceptEdits, sandboxed Bash, no --dangerously-skip-permissions.
    const settings = JSON.stringify({ sandbox: { enabled: true, autoAllowBashIfSandboxed: true, allowUnsandboxedCommands: false } });
    const r = await spawnCli(run, ['-p', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose',
      '--include-partial-messages', '--permission-mode', 'acceptEdits', '--settings', settings],
      JSON.stringify({ type: 'user', message: { role: 'user', content: PROMPT }, parent_tool_use_id: null, session_id: '' }) + '\n');
    writeFileSync(join(dir, 'raw.jsonl'), r.stdout);
    writeFileSync(join(dir, 'stderr.txt'), r.stderr);
    return meta(run, { startedAt: r.startedAt, durationMs: r.durationMs, exitCode: r.code, timedOut: r.timedOut });
  }
  // codex: Cortex Auto equivalent: approval_policy=never with the workspace-write sandbox.
  const r = await spawnCli(run, ['exec', '--json', '--skip-git-repo-check', '-s', 'workspace-write', '-c', 'approval_policy="never"', '-'], PROMPT);
  writeFileSync(join(dir, 'raw.jsonl'), r.stdout);
  writeFileSync(join(dir, 'stderr.txt'), r.stderr);
  return meta(run, { startedAt: r.startedAt, durationMs: r.durationMs, exitCode: r.code, timedOut: r.timedOut });
}

// ---- taskx-over runs (runtime daemon over the same CLI) ---------------------

async function runTaskxOver(run) {
  const dir = join(ROOT, 'runs', run.id);
  mkdirSync(dir, { recursive: true });
  const { RuntimeProcess } = await import(join(PROJECT, 'extension', 'out', 'runtime.js'));
  const dataDir = join(ROOT, '.data', run.id);
  mkdirSync(dataDir, { recursive: true });
  const stderrLines = [];
  // The binary is cortex-runtime after the rename; older builds are Cortex-runtime.
  const binary = ['cortex-runtime', 'Cortex-runtime'].map((b) => join(PROJECT, 'extension', 'bin', b)).find(existsSync);
  const { runtime, info } = await RuntimeProcess.start(binary, {
    clientVersion: 'agent-test-benchmark', dataDir,
    log: (line) => stderrLines.push(line),
    onExit: () => {},
  });
  // The engines run the CLI with cwd = the run folder; the runtime needs its workspace opened first.
  await runtime.client.request('workspace/open', { root: dir }, { timeoutMs: 120000 });
  const startedAt = new Date().toISOString();
  const startMs = Date.now();
  // Nothing can approve prompts unattended: answer every approval/ask with an error so the run ends instead of hanging.
  runtime.client.onRequest('agent/requestApproval', async () => { throw new Error('benchmark: no approver present'); });
  runtime.client.onRequest('agent/askUser', async () => { throw new Error('benchmark: no approver present'); });
  runtime.client.onRequest('mcp/elicit', async () => { throw new Error('benchmark: no approver present'); });
  const taskId = `bench-${run.id}`;
  let result;
  let error = null;
  try {
    const req = runtime.client.request.bind(runtime.client);
    if (run.engine === 'claude') {
      result = await req('claude/run', {
        prompt: PROMPT, taskId, cliPath: PATHS.claude, permissionMode: 'acceptEdits', approveAll: true, allowTools: ['Bash'],
      }, { timeoutMs: WALL_BUDGET_MS });
    } else if (run.engine === 'agy') {
      result = await req('agy/run', {
        prompt: PROMPT, taskId, cliPath: PATHS.agy, permissionMode: 'auto', skipPermissions: false, sandbox: true,
      }, { timeoutMs: WALL_BUDGET_MS });
    } else {
      result = await req('codex/run', {
        prompt: PROMPT, taskId, cliPath: PATHS.codex, chatMode: 'agent', sandboxMode: 'workspace-write', autoApprove: true, skipPermissions: false,
      }, { timeoutMs: WALL_BUDGET_MS });
    }
  } catch (e) {
    error = String(e && e.message ? e.message : e);
  }
  const durationMs = Date.now() - startMs;
  let summary = result ?? null;
  if (error && !summary) {
    // One retry-shaped detail: keep the daemon events we saw for diagnosis.
    summary = null;
  }
  try {
    await runtime.stop();
  } catch {
    runtime.kill();
  }
  writeFileSync(join(dir, 'daemon-stderr.log'), stderrLines.join('\n'));
  return meta(run, { protocolVersion: info?.protocolVersion, startedAt, durationMs, error, summary, exitCode: error ? 1 : 0 });
}

// ---- main --------------------------------------------------------------------

const only = process.argv[2]; // run one id: node run.mjs 05-taskx-over-claude
let results = [];
try {
  results = JSON.parse(readFileSync(join(ROOT, 'results.json'), 'utf8'));
} catch {
  // first (or interrupted) invocation: recover per-run meta.json files so finished runs are not lost
}
try {
  for (const entry of readdirSync(join(ROOT, 'runs'), { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const f = join(ROOT, 'runs', entry.name, 'meta.json');
    if (!existsSync(f)) continue;
    const m = JSON.parse(readFileSync(f, 'utf8'));
    if (!results.some((r) => r.run === m.run)) results.push(m);
  }
} catch {
  // no runs folder yet
}
for (const run of RUNS) {
  if (only && run.id !== only) continue;
  const dir = join(ROOT, 'runs', run.id);
  // A finished run keeps its folder; rerun one by passing its id: node run.mjs 02-claude-only
  if (existsSync(join(dir, 'meta.json'))) continue;
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  console.log(`\n=== ${run.id} (${run.over ? 'Cortex over ' + run.engine : run.engine + ' CLI alone'}) ===`);
  let m;
  try {
    m = run.over ? await runTaskxOver(run) : await runCliAlone(run);
  } catch (e) {
    console.error(`run failed: ${e?.stack ?? e}`);
    m = meta(run, { error: String(e?.message ?? e), exitCode: 1 });
  }
  m.checks = existsSync(dir) ? verify(dir) : { files: 0, pages: [], score10: 0 };
  // Only the generated site counts; benchmark artifacts do not.
  m.checks.artifacts = ['raw.jsonl', 'stderr.txt', 'daemon-stderr.log', 'meta.json', 'spawn-error.txt'].filter((f) => existsSync(join(dir, f)));
  writeFileSync(join(dir, 'meta.json'), JSON.stringify(m, null, 2));
  results = results.filter((r) => r.run !== run.id).concat(m);
  console.log(`  pages ${m.checks.pages.length}/5  score ${m.checks.score10}/8  ${(m.durationMs / 60000).toFixed(1)} min${m.error ? `  error: ${m.error}` : ''}`);
}
writeFileSync(join(ROOT, 'results.json'), JSON.stringify(results, null, 2));
console.log('\nDone. results.json updated.');
