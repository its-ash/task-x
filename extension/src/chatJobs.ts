import type { AgentEvent } from './protocol.js';

type JobState = NonNullable<Extract<AgentEvent, { type: 'toolFinished' }>['jobState']> | 'queued' | 'running';

interface Job {
  id: string;
  taskId: string;
  callId: string;
  command: string;
  terminal: boolean;
  startedMs: number;
  endedMs?: number;
  state: JobState;
}

export class ChatJobs {
  private readonly jobs = new Map<string, Job>();

  update(taskId: string, event: AgentEvent): boolean {
    if (event.type === 'subagent') return this.update(event.taskId, event.event);
    if (event.type === 'subagentFinished') {
      let changed = false;
      for (const job of this.jobs.values()) {
        if (job.taskId !== event.taskId || job.endedMs !== undefined) continue;
        job.state = 'cancelled';
        job.endedMs = Date.now();
        changed = true;
      }
      return changed;
    }
    if (event.type !== 'toolBackground' && event.type !== 'toolFinished') return false;
    const callId = event.callId;
    const id = JSON.stringify([taskId, callId]);
    const job = this.jobs.get(id);
    if (event.type === 'toolBackground') {
      const terminal = ['run_command', 'check_build', 'run_tests', 'get_diagnostics', 'run_linter'].includes(event.tool);
      this.jobs.set(id, { id, taskId, callId, command: event.command, terminal, state: event.state, startedMs: job?.startedMs ?? Date.now() });
      return true;
    }
    if (!job || job.endedMs !== undefined) return false;
    job.endedMs = Date.now();
    job.state = event.jobState ?? (event.ok ? 'finished' : 'failed');
    return true;
  }

  count(taskId?: string): number {
    let active = 0;
    for (const j of this.jobs.values()) if (j.endedMs === undefined && (!taskId || j.taskId === taskId)) active++;
    return active;
  }

  list(taskId?: string): Job[] {
    const rows = [...this.jobs.values()].filter(j => !taskId || j.taskId === taskId);
    return [...rows.filter(j => j.endedMs === undefined), ...rows.filter(j => j.endedMs !== undefined).slice(-4)];
  }

  get(id: string) {
    return this.jobs.get(id);
  }
}
