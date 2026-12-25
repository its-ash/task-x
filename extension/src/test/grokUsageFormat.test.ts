import assert from 'node:assert/strict';
import { test } from 'node:test';
import { formatGrokGroup, grokLimitSummary, parseGrokModels, parseGrokUsage } from '../grokUsageFormat.js';

const NOW = Date.parse('2026-12-25T16:00:00Z');

test('parseGrokModels parses grok models output and skips default sentinel', () => {
  const stdout = [
    'You are logged in with cursor.com.',
    '',
    'Default model: grok-4.7',
    '',
    'Available models:',
    '  - default',
    '  * grok-4.7 (default)',
    '  - grok-4.6',
    '  - claude-opus-5-6',
    '  - grok-4.7',
  ].join('\n');
  assert.deepEqual(parseGrokModels(stdout), [
    { id: 'grok-4.7', isDefault: true },
    { id: 'grok-4.6', isDefault: false },
    { id: 'claude-opus-5-6', isDefault: false },
  ]);
});

test('parseGrokUsage parses grok usage --json payload', () => {
  const u = parseGrokUsage(
    JSON.stringify({
      status: 'ok',
      plan: 'Premium',
      period: 'weekly',
      usedPercent: 12.4,
      resetsAt: '2027-01-01T16:00:00Z',
      payAsYouGo: { mode: 'unlimited', usedCents: 0 },
      partialFailure: null,
    }),
  );
  assert.deepEqual(u, {
    status: 'ok',
    plan: 'Premium',
    period: 'weekly',
    usedPercent: 12.4,
    resetsAt: '2027-01-01T16:00:00Z',
    payAsYouGo: { mode: 'unlimited', usedCents: 0 },
  });
  assert.equal(parseGrokUsage('not json'), undefined);
});

test('formatGrokGroup and grokLimitSummary format weekly and 5-hour limits', () => {
  const weekly = parseGrokUsage(
    JSON.stringify({
      status: 'ok',
      plan: 'Premium',
      period: 'weekly',
      usedPercent: 22,
      resetsAt: '2027-01-01T16:00:00Z',
      payAsYouGo: { mode: 'unlimited', usedCents: 0 },
    }),
  )!;
  const g = formatGrokGroup(weekly, NOW);
  assert.equal(g.title, 'Grok CLI');
  assert.equal(g.subtitle, 'Plan: Premium');
  assert.equal(g.extra, 'Pay-as-you-go: unlimited');
  assert.equal(g.rows.length, 1);
  assert.equal(g.rows[0].label, '7-day weekly limit');
  assert.equal(g.rows[0].usedPct, 22);
  assert.equal(g.rows[0].remainingPct, 78);
  assert.equal(g.rows[0].reset, '7d 0h');

  assert.deepEqual(grokLimitSummary(weekly, 'today 5k tok', NOW), {
    weekly: { label: 'Week', usedPct: 22, remainingPct: 78, reset: '7d 0h' },
    extra: 'today 5k tok',
  });
});
