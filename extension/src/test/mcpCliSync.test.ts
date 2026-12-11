import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { checkCliMcpAuth, cliAuthLaunch, syncMcpToClis } from '../mcpCliSync.js';

function mkHome(): string {
  const h = mkdtempSync(join(tmpdir(), 'task-x-cli-sync-'));
  mkdirSync(join(h, '.gemini', 'config'), { recursive: true });
  mkdirSync(join(h, '.claude'), { recursive: true });
  mkdirSync(join(h, '.copilot'), { recursive: true });
  writeFileSync(join(h, '.gemini', 'settings.json'), JSON.stringify({ theme: 'dark', mcpServers: {} }));
  writeFileSync(join(h, '.claude.json'), JSON.stringify({ numStartups: 5, mcpServers: {} }));
  writeFileSync(join(h, '.copilot', 'mcp-config.json'), JSON.stringify({ mcpServers: {} }));
  return h;
}

test('syncMcpToClis injects remote and stdio servers into Gemini, Claude, and Copilot without clobbering existing keys', () => {
  const home = mkHome();
  try {
    const res = syncMcpToClis(
      {
        sentry: { type: 'http', url: 'https://mcp.sentry.dev/mcp' },
        mytool: { command: 'npx', args: ['-y', 'my-mcp'] },
        vscode: { type: 'http', url: 'http://127.0.0.1:9999/mcp' },
        off: { type: 'http', url: 'https://off.example/mcp', disabled: true },
      },
      { home },
    );
    assert.deepEqual(res.errors, []);
    assert.deepEqual(res.synced.gemini.sort(), ['mytool', 'sentry']);
    assert.deepEqual(res.synced.claude.sort(), ['mytool', 'sentry']);
    assert.deepEqual(res.synced.copilot.sort(), ['mytool', 'sentry']);

    const agy = JSON.parse(readFileSync(join(home, '.gemini', 'config', 'mcp_config.json'), 'utf8'));
    assert.equal(agy.mcpServers.sentry.url, 'https://mcp.sentry.dev/mcp');
    assert.equal(agy.mcpServers.mytool.command, 'npx');
    assert.equal(agy.mcpServers.vscode, undefined);
    assert.equal(agy.mcpServers.off, undefined);

    const gem = JSON.parse(readFileSync(join(home, '.gemini', 'settings.json'), 'utf8'));
    assert.equal(gem.theme, 'dark');
    assert.equal(gem.mcpServers.sentry.type, 'http');

    const claude = JSON.parse(readFileSync(join(home, '.claude.json'), 'utf8'));
    assert.equal(claude.numStartups, 5);
    assert.equal(claude.mcpServers.sentry.url, 'https://mcp.sentry.dev/mcp');
    assert.equal(claude.mcpServers.mytool.type, 'stdio');

    const copilot = JSON.parse(readFileSync(join(home, '.copilot', 'mcp-config.json'), 'utf8'));
    assert.deepEqual(copilot.mcpServers.sentry.tools, ['*']);
    assert.equal(copilot.mcpServers.mytool.type, 'local');

    // Second sync is a no-op.
    const res2 = syncMcpToClis({ sentry: { type: 'http', url: 'https://mcp.sentry.dev/mcp' } }, { home });
    assert.deepEqual(res2.synced.gemini, []);
    assert.deepEqual(res2.synced.claude, []);
    assert.deepEqual(res2.synced.copilot, []);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test('checkCliMcpAuth reports needsAuth vs ok across Gemini, Claude, and Copilot', () => {
  const home = mkHome();
  try {
    const servers = {
      sentry: { type: 'http' as const, url: 'https://mcp.sentry.dev/mcp' },
      neon: { type: 'http' as const, url: 'https://mcp.neon.tech/mcp', headers: { Authorization: 'Bearer tok' } },
      local: { command: 'node', args: ['srv.js'] },
    };
    syncMcpToClis(servers, { home });

    // Before authentication: sentry needs auth in all 3 CLIs, neon has static auth header, local is stdio (ignored).
    const before = checkCliMcpAuth(servers, { home });
    assert.equal(before.local, undefined);
    assert.deepEqual(
      before.sentry.map((x) => [x.cli, x.state]),
      [
        ['gemini', 'needsAuth'],
        ['claude', 'needsAuth'],
        ['copilot', 'needsAuth'],
      ],
    );
    assert.deepEqual(
      before.neon.map((x) => [x.cli, x.state]),
      [
        ['gemini', 'ok'],
        ['claude', 'ok'],
        ['copilot', 'ok'],
      ],
    );

    // Simulate Antigravity authenticating sentry (tool schema cached) + Claude OAuth token saved.
    mkdirSync(join(home, '.gemini', 'antigravity-cli', 'mcp', 'sentry'), { recursive: true });
    writeFileSync(join(home, '.gemini', 'antigravity-cli', 'mcp', 'sentry', 'whoami.json'), '{}');
    writeFileSync(
      join(home, '.claude', '.credentials.json'),
      JSON.stringify({ mcpOAuth: { 'sentry|abc': { accessToken: 'x' } } }),
    );

    const after = checkCliMcpAuth(servers, { home });
    assert.deepEqual(
      after.sentry.map((x) => [x.cli, x.state]),
      [
        ['gemini', 'ok'],
        ['claude', 'ok'],
        ['copilot', 'needsAuth'],
      ],
    );
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test('cliAuthLaunch picks agy then gemini, supports claude and copilot, and rejects unsafe names', () => {
  const g1 = cliAuthLaunch('gemini', 'sentry', { agy: '/usr/local/bin/agy', gemini: '/opt/homebrew/bin/gemini' });
  assert.ok(!('error' in g1));
  assert.equal(g1.executable, '/usr/local/bin/agy');
  assert.deepEqual(g1.args, ['-i', '/mcp']);

  const g2 = cliAuthLaunch('gemini', 'sentry', { gemini: '/opt/homebrew/bin/gemini' });
  assert.ok(!('error' in g2));
  assert.deepEqual(g2.args, ['-i', '/mcp auth sentry']);

  const cl = cliAuthLaunch('claude', 'sentry', { claude: '/usr/local/bin/claude' });
  assert.ok(!('error' in cl));
  assert.equal(cl.sendCommand, '/mcp');

  const bad = cliAuthLaunch('gemini', 'sentry; rm -rf /', { agy: '/usr/local/bin/agy' });
  assert.ok('error' in bad);
});
