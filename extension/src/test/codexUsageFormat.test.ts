import assert from 'node:assert/strict';
import { test } from 'node:test';
import { codexLimitSummary, formatCodexGroups, parseCodexRateLimits } from '../codexUsageFormat.js';

const NOW = Date.parse('2026-12-23T12:00:00Z');
const IN_3H = Math.floor((NOW + 3 * 3600 * 1000) / 1000);
const IN_5D = Math.floor((NOW + 5 * 86400 * 1000) / 1000);

test('parseCodexRateLimits parses rateLimitsByLimitId and sorts codex first', () => {
  const buckets = parseCodexRateLimits({
    rateLimitsByLimitId: {
      codex_spark: {
        limitId: 'codex_spark',
        limitName: 'GPT-5.3-Codex-Spark',
        planType: 'pro',
        primary: { usedPercent: 42, windowDurationMins: 300, resetsAt: IN_3H },
        secondary: { usedPercent: 18, windowDurationMins: 10080, resetsAt: IN_5D },
      },
      codex: {
        limitId: 'codex',
        limitName: null,
        planType: 'plus',
        primary: { usedPercent: 25, windowDurationMins: 300, resetsAt: IN_3H },
        secondary: { usedPercent: 60, windowDurationMins: 10080, resetsAt: IN_5D },
        credits: { hasCredits: true, unlimited: false, balance: '12.50' },
      },
    },
  });
  assert.equal(buckets.length, 2);
  assert.equal(buckets[0].limitId, 'codex');
  assert.equal(buckets[1].limitId, 'codex_spark');
  assert.equal(buckets[0].primary?.usedPercent, 25);
  assert.equal(buckets[0].secondary?.usedPercent, 60);
});

test('parseCodexRateLimits falls back to rateLimits when map is absent', () => {
  const buckets = parseCodexRateLimits({
    rateLimits: {
      limitId: 'codex',
      primary: { usedPercent: 10, windowDurationMins: 60, resetsAt: IN_3H },
    },
  });
  assert.equal(buckets.length, 1);
  assert.equal(buckets[0].primary?.windowDurationMins, 60);
  assert.deepEqual(parseCodexRateLimits(null), []);
});

test('formatCodexGroups formats 5-hour and 7-day weekly rows with remaining percent and resets', () => {
  const buckets = parseCodexRateLimits({
    rateLimits: {
      limitId: 'codex',
      planType: 'plus',
      primary: { usedPercent: 20, windowDurationMins: 300, resetsAt: IN_3H },
      secondary: { usedPercent: 75, windowDurationMins: 10080, resetsAt: IN_5D },
      credits: { hasCredits: true, unlimited: false, balance: '42' },
    },
  });
  const groups = formatCodexGroups(buckets, NOW);
  assert.equal(groups.length, 1);
  assert.equal(groups[0].title, 'Codex CLI');
  assert.equal(groups[0].subtitle, 'Plan: Plus');
  assert.equal(groups[0].extra, 'Credits: 42');
  assert.equal(groups[0].rows.length, 2);
  assert.equal(groups[0].rows[0].label, '5-hour limit');
  assert.equal(groups[0].rows[0].usedPct, 20);
  assert.equal(groups[0].rows[0].remainingPct, 80);
  assert.equal(groups[0].rows[0].reset, '3h 0m');
  assert.ok(groups[0].rows[0].resetAt);
  assert.equal(groups[0].rows[1].label, '7-day weekly limit');
  assert.equal(groups[0].rows[1].usedPct, 75);
  assert.equal(groups[0].rows[1].remainingPct, 25);
  assert.equal(groups[0].rows[1].reset, '5d 0h');
  assert.equal(groups[0].rows[1].resetAt, undefined);
});

test('codexLimitSummary builds fiveHour and weekly bars for the model picker', () => {
  const buckets = parseCodexRateLimits({
    rateLimits: {
      limitId: 'codex',
      primary: { usedPercent: 15, windowDurationMins: 300, resetsAt: IN_3H },
      secondary: { usedPercent: 40, windowDurationMins: 10080, resetsAt: IN_5D },
    },
  });
  const summary = codexLimitSummary(buckets, 'today 2k tok', NOW);
  assert.deepEqual(summary, {
    fiveHour: { label: '5h', usedPct: 15, remainingPct: 85, reset: '3h 0m' },
    weekly: { label: 'Week', usedPct: 40, remainingPct: 60, reset: '5d 0h' },
    extra: 'today 2k tok',
  });
});
