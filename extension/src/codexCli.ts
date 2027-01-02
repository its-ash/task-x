// OpenAI Codex CLI (`codex exec --json`) as a chat engine: discovery, models, and sandbox permissions.
// The runtime side lives in runtime/src/codex_cli.rs.
import { accessSync, constants, statSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import * as vscode from 'vscode';
import { type EditMode, SECTION, chosenCodexModel, editMode, sandboxOn, setWindowChoice } from './config.js';
import type { ChatMode, CodexRunParams, ModelInfo } from './protocol.js';

export const CODEX_KIND = 'codex';
export const CODEX_LABEL = 'Codex CLI';
/** workspaceState: Codex thread_id per cortex task, so follow-ups resume the same thread. */
export const CODEX_SESSIONS_KEY = 'cortex.codexSessions';

export const CODEX_MODEL_INFO: ModelInfo[] = [
  { id: 'default', capabilities: [], details: "Codex CLI's configured default model" },
  { id: 'gpt-5.3-codex', capabilities: ['reasoning'], details: 'Flagship Codex coding model' },
  { id: 'gpt-5.2-codex', capabilities: ['reasoning'], details: 'Fast Codex coding model' },
  { id: 'gpt-5.1-codex-mini', capabilities: ['reasoning'], details: 'Lightweight fast Codex model' },
  { id: 'o3', capabilities: ['reasoning'], details: 'OpenAI o3 reasoning model' },
  { id: 'o4-mini', capabilities: ['reasoning'], details: 'Fast OpenAI reasoning model' },
];

const isExec = (p: string) => {
  try {
    if (!statSync(p).isFile()) return false;
    accessSync(p, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/** Resolves the `codex` executable: the setting, then PATH, then common install folders. */
export function findCodex(): string | undefined {
  const configured = vscode.workspace.getConfiguration(SECTION).get<string>('codex.path', '').trim();
  if (configured) return path.isAbsolute(configured) && isExec(configured) ? configured : undefined;
  const home = homedir();
  const dirs = [...(process.env.PATH ?? '').split(path.delimiter), path.join(home, '.local', 'bin'), '/opt/homebrew/bin', '/usr/local/bin'];
  for (const d of dirs.filter(Boolean)) if (isExec(path.join(d, 'codex'))) return path.join(d, 'codex');
  return undefined;
}

export const codexModel = () => (chosenCodexModel() ?? vscode.workspace.getConfiguration(SECTION).get<string>('codex.model', '')).trim() || 'default';

export async function useCodex(model: string): Promise<void> {
  await setWindowChoice({ engine: CODEX_KIND, codexModel: model === 'default' ? '' : model });
}

/**
 * Maps cortex's chat mode, edit mode, and sandbox setting onto `codex exec` flags:
 * - Ask / Plan modes -> `read-only` sandbox
 * - Agent mode + Auto + Sandbox off -> `--dangerously-bypass-approvals-and-sandbox`
 * - Agent mode + Sandbox on -> `workspace-write`
 */
export function codexPermissions(
  mode: ChatMode,
  em: EditMode = editMode(),
  sandbox = sandboxOn(),
): Pick<CodexRunParams, 'sandboxMode' | 'skipPermissions' | 'autoApprove'> {
  if (mode !== 'agent' || em === 'ask') return { sandboxMode: 'read-only', skipPermissions: false, autoApprove: false };
  if (em === 'auto' && !sandbox) return { sandboxMode: 'danger-full-access', skipPermissions: true, autoApprove: true };
  return { sandboxMode: 'workspace-write', skipPermissions: false, autoApprove: em === 'auto' };
}
