import { execFile } from 'node:child_process';
import { MODEL_LIST_TTL_MS } from './models.js';
import type { ModelInfo } from './protocol.js';
import { runtimeEnv } from './runtime.js';

const REQUEST_ID = 'task-x-models';
const REQUEST = JSON.stringify({ type: 'control_request', request_id: REQUEST_ID, request: { subtype: 'initialize' } });
const ARGS = [
  '-p', '--verbose', '--input-format', 'stream-json', '--output-format', 'stream-json',
  '--no-session-persistence', '--strict-mcp-config', '--tools', '', '--settings', '{"disableAllHooks":true}',
];

export interface ClaudeModel extends ModelInfo {
  displayName: string;
  resolvedModel?: string;
}

export function parseClaudeModels(stdout: string): ClaudeModel[] {
  for (const line of stdout.split('\n')) {
    let event: { type?: unknown; response?: { request_id?: unknown; subtype?: unknown; response?: { models?: unknown } } };
    try {
      event = JSON.parse(line);
    } catch {
      continue;
    }
    const reply = event?.response;
    if (event?.type !== 'control_response' || reply?.request_id !== REQUEST_ID || reply.subtype !== 'success') continue;
    const rows = reply.response?.models;
    if (!Array.isArray(rows)) return [];
    const models = new Map<string, ClaudeModel>();
    for (const row of rows) {
      const id = row?.value;
      if (typeof id !== 'string' || !/^(?!-)[a-zA-Z0-9_.:()*/ -]{1,128}$/.test(id) || id.trim() !== id || models.has(id)) continue;
      models.set(id, {
        id,
        displayName: (typeof row.displayName === 'string' && row.displayName.trim()) || id,
        resolvedModel: typeof row.resolvedModel === 'string' ? row.resolvedModel : undefined,
        details: typeof row.description === 'string' ? row.description.trim() : undefined,
        capabilities: row.supportsAdaptiveThinking === true || row.supportsThinkingOff === true ? ['thinking'] : [],
      });
    }
    return [...models.values()];
  }
  return [];
}

export function fetchClaudeModels(cliPath: string, cwd?: string): Promise<ClaudeModel[]> {
  return new Promise((resolve) => {
    const child = execFile(cliPath, ARGS, { cwd, env: runtimeEnv(), timeout: 15_000, maxBuffer: 4 << 20 }, (err, stdout) =>
      resolve(err ? [] : parseClaudeModels(stdout)),
    );
    child.stdin?.on('error', () => resolve([]));
    child.stdin?.end(REQUEST + '\n');
  });
}

export class ClaudeModels {
  list: ClaudeModel[] = [];
  private source?: string;
  private pending?: Promise<void>;
  private expires = 0;

  constructor(private readonly changed: () => void) {}

  get unavailable(): boolean {
    return this.expires > 0 && !this.loading && this.list.length === 0;
  }

  get loading(): boolean {
    return !!this.pending;
  }

  has(model: string): boolean {
    return this.list.some((m) => m.id === model);
  }

  find(model: string | undefined): ClaudeModel | undefined {
    if (!model) return;
    return this.list.find((m) => m.id === model) ?? this.list.find((m) => m.id !== 'default' && m.resolvedModel === model);
  }

  override(model: string | undefined): string | undefined {
    const id = this.find(model)?.id;
    return id === 'default' ? undefined : id;
  }

  async refresh(cliPath: string | undefined, cwd: string | undefined, force = false): Promise<void> {
    const source = JSON.stringify([cliPath, cwd]);
    if (this.source !== source) {
      this.source = source;
      this.list = [];
      this.pending = undefined;
      this.expires = 0;
    }
    if (this.pending) return this.pending;
    if (!cliPath || (!force && Date.now() < this.expires)) return;
    const load = fetchClaudeModels(cliPath, cwd).catch(() => []).then((models) => {
      if (this.pending !== load) return;
      this.list = models;
      this.expires = Date.now() + (models.length ? MODEL_LIST_TTL_MS : 10_000);
      this.pending = undefined;
      this.changed();
    });
    this.pending = load;
    this.changed();
    return load;
  }
}
