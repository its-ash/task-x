import assert from 'node:assert/strict';
import { mkdtemp, rm, symlink, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { mentionsMarkdown, markdownPath, readMarkdown } from '../markdownPreview.js';
import { resolveChoice, type Choice } from '../modelChoice.js';
import { findRuntime } from '../runtime.js';
import { SharedRuntime } from '../sharedRuntime.js';

test('global default follows explicit workspace and conversation choices', () => {
  const global: Choice = { engine: 'codex', model: 'default' };
  const workspace: Choice = { engine: 'anvil', provider: 'ollama', model: 'local' };
  const chat: Choice = { engine: 'claudeCode', model: 'sonnet' };
  assert.deepEqual(resolveChoice(undefined, undefined, global), global);
  assert.equal(resolveChoice(undefined, workspace, global), workspace);
  assert.equal(resolveChoice(chat, workspace, global), chat);
  assert.equal(resolveChoice(undefined, undefined, { engine: 'other', model: 'unknown' }), undefined);
});

test('Markdown links accept workspace files and reject invalid targets', async (t) => {
  const dir = await mkdtemp('/tmp/task-x-md-');
  t.after(() => rm(dir, { recursive: true, force: true }));
  const rel = 'Release Notes.md';
  const items = [
    { kind: 'assistant', text: '[Open](Release%20Notes.md) and docs/design.markdown.' },
    { kind: 'user', text: 'secret.md' },
  ];
  assert.ok(mentionsMarkdown(dir, rel, items));
  assert.ok(mentionsMarkdown(dir, 'docs/design.markdown', items));
  assert.ok(!mentionsMarkdown(dir, 'secret.md', items));
  assert.ok(!mentionsMarkdown(dir, 'private.md', items));
  await writeFile(path.join(dir, rel), '# Notes');
  await symlink(rel, path.join(dir, 'alias.md'));
  assert.equal(markdownPath(dir, 'Release%20Notes.md#abc'), rel);
  assert.equal(markdownPath(dir, path.join(dir, rel)), rel);
  assert.equal(await readMarkdown(dir, rel), '# Notes');
  for (const bad of ['../doc.md', '%2E%2E/doc.md', '/doc.md', 'https://site/doc.md', '.git/doc.md', 'bin.txt', 'alias.md']) {
    await assert.rejects(readMarkdown(dir, bad));
  }
  await writeFile(path.join(dir, rel), 'x'.repeat(262145));
  await assert.rejects(readMarkdown(dir, rel));
});

test('simultaneous clients share a daemon, leases and concurrency slots', async (t) => {
  let bin: string;
  try {
    bin = findRuntime(path.resolve(__dirname, '../..'));
  } catch {
    t.skip('runtime unavailable');
    return;
  }
  const dir = await mkdtemp('/tmp/task-x-shared-');
  const clients = Array.from({ length: 5 }, () => new SharedRuntime());
  let pid: number | undefined;
  t.after(async () => {
    for (const c of clients) c.dispose();
    if (pid) process.kill(pid, 'SIGTERM');
    await rm(dir, { recursive: true, force: true });
  });
  const connections = await Promise.all(clients.map((c) => c.start(bin, 'test', dir)));
  const status = await clients[0].status();
  pid = status?.pid;
  assert.ok(connections.every(Boolean));
  assert.equal(status?.windows, 5);
  const usage = { run: '1'.repeat(64), project: '2'.repeat(64), task: '3'.repeat(64), counts: { input: 7, output: 3, cached: 2, cost: 0.2 } };
  assert.equal(await connections[0]!.request('usage/record', usage), true);
  assert.equal(await connections[0]!.request('usage/record', usage), false);
  await connections[1]!.request('usage/record', { ...usage, run: '4'.repeat(64), counts: { input: 11, output: 9, cached: 4, cost: 0.5 } });
  const ledger = await connections[1]!.request<{ total: { input: number; cost: number; runs: number } }>('usage/summary', usage);
  assert.equal(ledger.total.input, 11);
  assert.equal(ledger.total.runs, 2);
  assert.equal(ledger.total.cost, 0.5);
  let n = 0;
  const models = await Promise.all(
    clients.map((c) =>
      c.cached('models', 60000, false, async () => {
        n++;
        await delay(30);
        return ['abc'];
      }),
    ),
  );
  assert.equal(n, 1);
  assert.deepEqual(
    models,
    clients.map(() => ['abc']),
  );
  const release = await Promise.all(clients.slice(0, 4).map((c) => c.acquire('agent')));
  assert.equal((await clients[4].status())?.jobs, 4);
  const pending = clients[4].acquire('agent');
  await delay(50);
  clients[0].dispose();
  const done = await pending;
  assert.equal((await clients[4].status())?.windows, 4);
  for (const close of release) close();
  done();
});

test('read-only review survives the submitting window and reports to the reconnecting client', async (t) => {
  let bin: string;
  try {
    bin = findRuntime(path.resolve(__dirname, '../..'));
  } catch {
    t.skip('runtime unavailable');
    return;
  }
  const dir = await mkdtemp('/tmp/task-x-review-');
  const a = new SharedRuntime(),
    b = new SharedRuntime();
  const { createServer } = await import('node:http');
  const server = createServer((req, res) => {
    req.resume();
    if (req.method !== 'POST') {
      res.writeHead(404).end();
      return;
    }
    setTimeout(() => {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.end('data: {"choices":[{"index":0,"delta":{"content":"Review complete"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n');
    }, 100);
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const addr = server.address();
  assert.ok(addr && typeof addr === 'object');
  const first = await a.start(bin, 'test', dir);
  const status = await a.status();
  t.after(async () => {
    server.closeAllConnections();
    server.close();
    a.dispose();
    b.dispose();
    if (status?.pid) process.kill(status.pid, 'SIGTERM');
    await rm(dir, { recursive: true, force: true });
  });
  assert.ok(first);
  const key = 'a'.repeat(64);
  await first.request('review/start', {
    key,
    root: dir,
    exclude: [],
    params: {
      prompt: 'Review',
      limits: {},
      policy: { deny: [] },
      provider: { kind: 'openaiCompatible', baseUrl: `http://127.0.0.1:${addr.port}/v1`, apiKey: 'mock', model: 'test' },
    },
  });
  a.dispose();
  const second = await b.start(bin, 'test', dir);
  assert.ok(second);
  for (let n = 0; n < 60; n++) {
    const result = await second.request<{ status: string; text?: string }>('review/status', { key });
    if (result.status !== 'running') {
      assert.equal(result.status, 'completed');
      assert.equal(result.text, 'Review complete');
      await second.request('review/forget', { key });
      return;
    }
    await delay(100);
  }
  assert.fail('review did not finish');
});
