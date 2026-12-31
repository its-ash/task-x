import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ChatJobs } from '../chatJobs.js';
import type { AgentEvent } from '../protocol.js';

test('background job states stay with their owning task and command', () => {
  const jobs = new ChatJobs();
  const pending: AgentEvent = { type: 'toolBackground', tool: 'run_tests', callId: '1', command: 'cargo test', state: 'queued' };
  jobs.update('parent', pending);
  jobs.update('child', pending);
  const start = jobs.list('parent')[0].startedMs;
  jobs.update('parent', { ...pending, state: 'running' });
  assert.equal(jobs.list('parent')[0].startedMs, start);
  assert.equal(jobs.list('parent')[0].state, 'running');
  assert.equal(jobs.list('child')[0].state, 'queued');
  jobs.update('parent', { type: 'toolFinished', callId: '1', tool: 'run_tests', ok: false, output: '', background: true, jobState: 'outdated' });
  assert.equal(jobs.list('parent')[0].state, 'outdated');
  assert.ok(jobs.list('parent')[0].endedMs);
  assert.equal(jobs.list()[0].taskId, 'child');
  assert.equal(jobs.list('child')[0].endedMs, undefined);
  assert.equal(new ChatJobs().list().length, 0);
});

test('ending a subagent clears only its own background count', () => {
  const jobs = new ChatJobs();
  const event: AgentEvent = { type: 'toolBackground', tool: 'multi_search', callId: 'same', command: 'multi_search', state: 'running' };
  jobs.update('main', event);
  jobs.update('main', { type: 'subagent', name: 'scan', taskId: 'sub', event });
  assert.equal(jobs.count(), 2);
  assert.equal(jobs.count('sub'), 1);
  assert.equal(jobs.list('sub')[0].terminal, false);
  jobs.update('main', { type: 'subagentFinished', taskId: 'sub', name: 'scan', role: 'research', status: 'cancelled' });
  assert.equal(jobs.count(), 1);
  assert.equal(jobs.count('sub'), 0);
  assert.equal(jobs.list('sub')[0].state, 'cancelled');
  assert.equal(jobs.list('main')[0].state, 'running');
});
