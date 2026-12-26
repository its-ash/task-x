/**
 * Synchronizes task-x MCP server definitions into Gemini (Antigravity / Gemini CLI), Claude Code,
 * and Copilot CLI configs, checks whether remote OAuth MCP servers are authenticated in each CLI,
 * and builds safe launch specifications for CLI-native authentication.
 */
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import type { McpServer } from './mcpImport.js';

export type CliTarget = 'gemini' | 'claude' | 'copilot';

export interface CliAuthStatus {
  cli: CliTarget;
  label: string;
  /** The server key as configured inside that CLI (may differ in casing/alias). */
  serverName: string;
  state: 'ok' | 'needsAuth';
}

export interface SyncResult {
  synced: Record<CliTarget, string[]>;
  errors: string[];
}

export interface CliAuthLaunch {
  title: string;
  executable: string;
  args: string[];
  /** Optional interactive slash command to send after the CLI starts (when `-i` is unavailable). */
  sendCommand?: string;
}

const VALID_NAME = /^[\w.-]{1,64}$/;
const SKIP_NAMES = new Set(['vscode', 'task-x']);
const AUTH_HEADER_RE = /^(authorization|x-api-key|api-key|x-auth-token)$/i;

function normUrl(raw: unknown): string | undefined {
  if (typeof raw !== 'string') return undefined;
  const s = raw.trim();
  if (!/^https?:\/\//i.test(s)) return undefined;
  try {
    const u = new URL(s);
    return `${u.protocol.toLowerCase()}//${u.host.toLowerCase()}${u.pathname.replace(/\/+$/, '')}${u.search}`;
  } catch {
    return s.replace(/\/+$/, '').toLowerCase();
  }
}

function asObj(v: unknown): Record<string, unknown> | undefined {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : undefined;
}

function readJson(file: string): Record<string, unknown> | undefined {
  if (!existsSync(file)) return undefined;
  try {
    const parsed = asObj(JSON.parse(readFileSync(file, 'utf8')));
    if (!parsed) throw new Error('not an object');
    return parsed;
  } catch (e) {
    throw new Error(`${file} could not be read: ${e instanceof Error ? e.message : String(e)}`);
  }
}

function writeJsonAtomic(file: string, data: Record<string, unknown>): void {
  mkdirSync(dirname(file), { recursive: true });
  const tmp = `${file}.task-x.${process.pid}.tmp`;
  writeFileSync(tmp, `${JSON.stringify(data, null, 2)}\n`, { encoding: 'utf8', mode: 0o600 });
  renameSync(tmp, file);
}

function entryUrl(entry: unknown): string | undefined {
  const o = asObj(entry);
  if (!o) return undefined;
  return normUrl(o.url ?? o.serverUrl ?? o.httpUrl);
}

function hasStaticAuthHeader(entry: unknown): boolean {
  const o = asObj(entry);
  const headers = asObj(o?.headers);
  if (!headers) return false;
  return Object.entries(headers).some(([k, v]) => AUTH_HEADER_RE.test(k) && typeof v === 'string' && v.trim().length > 0);
}

function findMatchingEntry(map: Record<string, unknown>, name: string, url?: string): [string, unknown] | undefined {
  if (Object.prototype.hasOwnProperty.call(map, name)) return [name, map[name]];
  const lower = name.toLowerCase();
  for (const [k, v] of Object.entries(map)) {
    if (k.toLowerCase() === lower) return [k, v];
  }
  if (url) {
    for (const [k, v] of Object.entries(map)) {
      if (entryUrl(v) === url) return [k, v];
    }
  }
  return undefined;
}

function buildCliEntry(cli: CliTarget | 'geminiSettings', s: McpServer): Record<string, unknown> | undefined {
  const headers = s.headers && Object.keys(s.headers).length ? { ...s.headers } : undefined;
  const env = s.env && Object.keys(s.env).length ? { ...s.env } : undefined;
  if (s.url && normUrl(s.url)) {
    const type = s.type === 'sse' ? 'sse' : 'http';
    if (cli === 'gemini') {
      return { url: s.url, ...(headers ? { headers } : {}) };
    }
    if (cli === 'copilot') {
      return { type, url: s.url, tools: ['*'], ...(headers ? { headers } : {}) };
    }
    return { type, url: s.url, ...(headers ? { headers } : {}) };
  }
  if (s.command) {
    const args = s.args?.length ? [...s.args] : undefined;
    if (cli === 'copilot') {
      return { type: 'local', command: s.command, ...(args ? { args } : {}), ...(env ? { env } : {}), tools: ['*'] };
    }
    if (cli === 'claude') {
      return { type: 'stdio', command: s.command, ...(args ? { args } : {}), ...(env ? { env } : {}) };
    }
    return { command: s.command, ...(args ? { args } : {}), ...(env ? { env } : {}) };
  }
  return undefined;
}

function sameServerDef(existing: unknown, desired: Record<string, unknown>): boolean {
  const e = asObj(existing);
  if (!e) return false;
  const u1 = entryUrl(e);
  const u2 = entryUrl(desired);
  if (u1 || u2) return u1 === u2 && JSON.stringify(e.headers ?? null) === JSON.stringify(desired.headers ?? null);
  return (
    e.command === desired.command &&
    JSON.stringify(e.args ?? []) === JSON.stringify(desired.args ?? []) &&
    JSON.stringify(e.env ?? null) === JSON.stringify(desired.env ?? null)
  );
}

function syncIntoFile(
  file: string,
  cli: CliTarget | 'geminiSettings',
  servers: [string, McpServer][],
  errors: string[],
): string[] {
  let root: Record<string, unknown>;
  try {
    root = readJson(file) ?? {};
  } catch (e) {
    errors.push(e instanceof Error ? e.message : String(e));
    return [];
  }
  const map = { ...(asObj(root.mcpServers) ?? {}) };
  const addedOrUpdated: string[] = [];
  let changed = false;

  for (const [name, s] of servers) {
    const desired = buildCliEntry(cli, s);
    if (!desired) continue;
    const url = normUrl(s.url);
    const match = findMatchingEntry(map, name, url);
    if (match) {
      const [existingKey, existingVal] = match;
      // Preserve an existing entry under another key/casing if it already points to the same server.
      if (sameServerDef(existingVal, desired)) continue;
      // If it matched only by URL under a different name, keep the user's existing config intact.
      if (existingKey.toLowerCase() !== name.toLowerCase()) continue;
      // Preserve any existing headers/fields not overridden by task-x.
      const prevObj = asObj(existingVal) ?? {};
      map[existingKey] = { ...prevObj, ...desired };
      addedOrUpdated.push(name);
      changed = true;
    } else {
      map[name] = desired;
      addedOrUpdated.push(name);
      changed = true;
    }
  }

  if (changed) {
    try {
      writeJsonAtomic(file, { ...root, mcpServers: map });
    } catch (e) {
      errors.push(`${file}: ${e instanceof Error ? e.message : String(e)}`);
      return [];
    }
  }
  return addedOrUpdated;
}

/**
 * Injects user-configured `task-x.mcpServers` into Gemini (Antigravity `mcp_config.json` and
 * Gemini CLI `settings.json`), Claude (`~/.claude.json`), and Copilot (`~/.copilot/mcp-config.json`)
 * whenever their config directories exist.
 */
export function syncMcpToClis(servers: Record<string, McpServer>, opts?: { home?: string }): SyncResult {
  const home = opts?.home ?? homedir();
  const synced: Record<CliTarget, string[]> = { gemini: [], claude: [], copilot: [] };
  const errors: string[] = [];

  const entries = Object.entries(servers).filter(([name, s]) => VALID_NAME.test(name) && !SKIP_NAMES.has(name) && !s?.disabled && (s.url || s.command));
  if (!entries.length) return { synced, errors };

  const geminiDir = join(home, '.gemini');
  if (existsSync(geminiDir)) {
    const agyCfg = join(geminiDir, 'config', 'mcp_config.json');
    synced.gemini.push(...syncIntoFile(agyCfg, 'gemini', entries, errors));
    const geminiSettings = join(geminiDir, 'settings.json');
    if (existsSync(geminiSettings)) {
      const extra = syncIntoFile(geminiSettings, 'geminiSettings', entries, errors);
      for (const n of extra) if (!synced.gemini.includes(n)) synced.gemini.push(n);
    }
  }

  const claudeJson = join(home, '.claude.json');
  if (existsSync(claudeJson) || existsSync(join(home, '.claude'))) {
    synced.claude.push(...syncIntoFile(claudeJson, 'claude', entries, errors));
  }

  const copilotDir = join(home, '.copilot');
  if (existsSync(copilotDir)) {
    synced.copilot.push(...syncIntoFile(join(copilotDir, 'mcp-config.json'), 'copilot', entries, errors));
  }

  return { synced, errors };
}

function hasJsonFiles(dir: string): boolean {
  if (!existsSync(dir)) return false;
  try {
    return readdirSync(dir).some((f) => f.endsWith('.json'));
  } catch {
    return false;
  }
}

function tokenStoreHasServer(file: string, names: string[], url?: string): boolean {
  const j = readJson(file);
  if (!j) return false;
  const targets = new Set(names.map((n) => n.toLowerCase()));
  const check = (obj: Record<string, unknown>): boolean => {
    for (const [k, v] of Object.entries(obj)) {
      const kl = k.toLowerCase();
      const vo = asObj(v);
      const vUrl = normUrl(vo?.serverUrl ?? vo?.url ?? vo?.resource);
      const matchesKey = targets.has(kl) || [...targets].some((t) => kl.startsWith(`${t}|`) || kl.endsWith(`:${t}`));
      const matchesUrl = Boolean(url && (vUrl === url || (normUrl(k) && normUrl(k) === url)));
      if ((matchesKey || matchesUrl) && v && (typeof v !== 'object' || Object.keys(v as object).length > 0)) {
        return true;
      }
    }
    return false;
  };
  if (check(j)) return true;
  const nested = asObj(j.mcpOAuth ?? j.tokens ?? j.servers);
  return nested ? check(nested) : false;
}

/**
 * Checks per-CLI authentication status for remote HTTP/SSE MCP servers configured in Gemini,
 * Claude, and Copilot. Only remote servers without static Authorization/API-key headers can
 * require OAuth authentication.
 */
export function checkCliMcpAuth(
  servers: Record<string, McpServer>,
  opts?: { home?: string; root?: string },
): Record<string, CliAuthStatus[]> {
  const home = opts?.home ?? homedir();
  const out: Record<string, CliAuthStatus[]> = {};

  const geminiDir = join(home, '.gemini');
  const agyMcpMap = asObj(readJson(join(geminiDir, 'config', 'mcp_config.json'))?.mcpServers) ?? {};
  const geminiSettingsMap = asObj(readJson(join(geminiDir, 'settings.json'))?.mcpServers) ?? {};
  const geminiMerged: Record<string, unknown> = { ...geminiSettingsMap, ...agyMcpMap };
  const geminiPresent = existsSync(geminiDir);

  const claudeJson = readJson(join(home, '.claude.json'));
  const claudeRootMap = asObj(claudeJson?.mcpServers) ?? {};
  const claudeProjectMap = opts?.root ? asObj(asObj(asObj(claudeJson?.projects)?.[opts.root])?.mcpServers) ?? {} : {};
  const claudeMerged: Record<string, unknown> = { ...claudeRootMap, ...claudeProjectMap };
  const claudePresent = Boolean(claudeJson || existsSync(join(home, '.claude')));

  const copilotDir = join(home, '.copilot');
  const copilotMap = asObj(readJson(join(copilotDir, 'mcp-config.json'))?.mcpServers) ?? {};
  const copilotPresent = existsSync(copilotDir);

  const geminiTokenFile = join(geminiDir, 'mcp-oauth-tokens.json');
  const claudeCredsFile = join(home, '.claude', '.credentials.json');
  const copilotTokenFiles = [join(copilotDir, 'mcp-oauth-tokens.json'), join(copilotDir, 'oauth-tokens.json')];

  for (const [name, s] of Object.entries(servers)) {
    if (!VALID_NAME.test(name) || SKIP_NAMES.has(name) || s?.disabled) continue;
    const url = normUrl(s.url);
    if (!url) continue;
    const list: CliAuthStatus[] = [];
    const taskHasStaticAuth = hasStaticAuthHeader(s);

    if (geminiPresent) {
      const m = findMatchingEntry(geminiMerged, name, url);
      if (m) {
        const [cliName, cliEntry] = m;
        const ok =
          taskHasStaticAuth ||
          hasStaticAuthHeader(cliEntry) ||
          hasJsonFiles(join(geminiDir, 'antigravity-cli', 'mcp', cliName)) ||
          hasJsonFiles(join(geminiDir, 'antigravity-cli', 'mcp', name)) ||
          tokenStoreHasServer(geminiTokenFile, [cliName, name], url);
        list.push({ cli: 'gemini', label: 'Gemini', serverName: cliName, state: ok ? 'ok' : 'needsAuth' });
      }
    }

    if (claudePresent) {
      const m = findMatchingEntry(claudeMerged, name, url);
      if (m) {
        const [cliName, cliEntry] = m;
        const ok =
          taskHasStaticAuth ||
          hasStaticAuthHeader(cliEntry) ||
          tokenStoreHasServer(claudeCredsFile, [cliName, name], url);
        list.push({ cli: 'claude', label: 'Claude', serverName: cliName, state: ok ? 'ok' : 'needsAuth' });
      }
    }

    if (copilotPresent) {
      const m = findMatchingEntry(copilotMap, name, url);
      if (m) {
        const [cliName, cliEntry] = m;
        const ok =
          taskHasStaticAuth ||
          hasStaticAuthHeader(cliEntry) ||
          copilotTokenFiles.some((f) => tokenStoreHasServer(f, [cliName, name], url));
        list.push({ cli: 'copilot', label: 'Copilot', serverName: cliName, state: ok ? 'ok' : 'needsAuth' });
      }
    }

    if (list.length) out[name] = list;
  }

  return out;
}

/** Builds a safe terminal launch specification to authenticate an MCP server in the given CLI. */
export function cliAuthLaunch(
  cli: CliTarget,
  serverName: string,
  paths: { agy?: string; gemini?: string; claude?: string; copilot?: string },
): CliAuthLaunch | { error: string } {
  if (!VALID_NAME.test(serverName)) return { error: `invalid server name: ${serverName}` };
  switch (cli) {
    case 'gemini':
      if (paths.agy) {
        return { title: `Gemini Authenticate: ${serverName}`, executable: paths.agy, args: ['-i', '/mcp'] };
      }
      if (paths.gemini) {
        return { title: `Gemini Authenticate: ${serverName}`, executable: paths.gemini, args: ['-i', `/mcp auth ${serverName}`] };
      }
      return { error: 'Neither Antigravity (agy) nor Gemini CLI (gemini) was found.' };
    case 'claude':
      if (paths.claude) {
        return { title: `Claude Authenticate: ${serverName}`, executable: paths.claude, args: [], sendCommand: '/mcp' };
      }
      return { error: 'Claude CLI (claude) was not found.' };
    case 'copilot':
      if (paths.copilot) {
        return { title: `Copilot Authenticate: ${serverName}`, executable: paths.copilot, args: [], sendCommand: '/mcp' };
      }
      return { error: 'Copilot CLI (copilot) was not found.' };
  }
}
