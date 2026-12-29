import { randomBytes } from 'node:crypto';
import os from 'node:os';
import path from 'node:path';
import * as vscode from 'vscode';
import { type ChatViewProvider } from './chatView.js';
import { SECTION, isProviderRef, providerConfigWith } from './config.js';
import type { ReviewResult } from './protocol.js';
import { limits, policy } from './runParams.js';
import { service } from './sharedRuntime.js';
import { WorkspaceSync } from './workspace.js';

export async function reviews(ctx: vscode.ExtensionContext, chat: ChatViewProvider) {
  const root = WorkspaceSync.root();
  const client = await service.ready();
  if (!root || !client || !vscode.workspace.isTrusted) {
    void vscode.window.showWarningMessage('Open a trusted project with the shared runtime enabled.');
    return;
  }
  const storageKey = 'task-x.reviews';
  const ids = ctx.workspaceState.get<string[]>(storageKey, []);
  const list = await Promise.all(
    ids.map(async (id) => {
      const key = await ctx.secrets.get(id);
      const review = key ? await client.request<ReviewResult>('review/status', { key }, { timeoutMs: 3000 }) : undefined;
      return { label: new Date(Number(id.split('.')[2])).toLocaleString(), description: review?.status ?? 'unavailable', id, key, review };
    }),
  );
  const pick = await vscode.window.showQuickPick([{ label: '$(add) Start a read-only review' }, ...list], {
    title: 'Background Reviews · results retained for up to 24 hours',
  });
  if (!pick) return;
  const row = list.find((r) => r === pick);
  if (row) {
    if (row.review?.status === 'running') {
      const cancel = await vscode.window.showWarningMessage('Stop this background review?', { modal: true }, 'Stop');
      if (cancel) await client.request('review/cancel', { key: row.key });
      return;
    }
    const action = await vscode.window.showQuickPick(row.review?.text ? ['Open report', 'Remove'] : ['Remove']);
    if (action === 'Open report') {
      const doc = await vscode.workspace.openTextDocument({ language: 'markdown', content: row.review!.text });
      await vscode.window.showTextDocument(doc);
    } else if (action === 'Remove') {
      if (row.review && row.review.status !== 'unavailable') await client.request('review/forget', { key: row.key });
      await ctx.workspaceState.update(
        storageKey,
        ids.filter((id) => id !== row.id),
      );
      await ctx.secrets.delete(row.id);
    }
    return;
  }
  const { engine, provider: ref, model } = chat.currentSelection;
  if (engine !== 'anvil' || !isProviderRef(ref) || !model) {
    void vscode.window.showInformationMessage('Select a task-x API or local model for a detached review.');
    return;
  }
  const prompt = await vscode.window.showInputBox({
    title: `Read-only review · ${model}`,
    prompt: 'Continues after closing VS Code for up to one hour. Paired phones can see its status.',
  });
  if (!prompt?.trim() || WorkspaceSync.root() !== root || !vscode.workspace.isTrusted) return;
  const provider = await providerConfigWith(ctx.secrets, ref, model);
  const key = randomBytes(32).toString('hex');
  const id = `task-x.review.${Date.now()}.${randomBytes(5).toString('hex')}`;
  await ctx.secrets.store(id, key);
  await ctx.workspaceState.update(storageKey, [id, ...ids]);
  const exclude = vscode.workspace.getConfiguration(SECTION).get<string[]>('index.exclude', []);
  await client.request(
    'review/start',
    {
      key,
      project: service.projectId || undefined,
      root,
      name: path.basename(root),
      machine: os.hostname(),
      exclude,
      params: { prompt, provider, limits: limits(), policy: { deny: policy().deny } },
    },
    { timeoutMs: 4000 },
  );
  void vscode.window.showInformationMessage('Review started. Use task-x Background Reviews to check the result or stop it.');
}
