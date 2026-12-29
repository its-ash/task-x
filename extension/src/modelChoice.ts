export interface Choice {
  engine: 'anvil' | 'claudeCode' | 'antigravity' | 'codex' | 'grok';
  provider?: string;
  model: string;
}

export function resolveChoice(tab: Choice | undefined, workspace: Choice | undefined, global: unknown): Choice | undefined {
  if (tab || workspace) return tab ?? workspace;
  const c = global as Partial<Choice> | null;
  if (!c || typeof c.model !== 'string' || !c.model.trim() || c.model.length > 256) return;
  if (c.engine === 'anvil' && typeof c.provider === 'string' && c.provider) return { engine: c.engine, provider: c.provider, model: c.model };
  if (c.engine === 'claudeCode' || c.engine === 'antigravity' || c.engine === 'codex' || c.engine === 'grok')
    return { engine: c.engine, model: c.model };
  return;
}
