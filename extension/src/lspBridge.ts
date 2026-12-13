/**
 * Zero-overhead bridge from the Rust runtime to VS Code's warm Language Server Protocol (LSP)
 * providers, live Problems diagnostics, open editor buffers, and terminal shell integration.
 */
import * as vscode from 'vscode';
import type {
  EditorDiagnosticsParams,
  EditorDiagnosticsResult,
  EditorLspParams,
  EditorLspResult,
  EditorOpenEditorsParams,
  EditorOpenEditorsResult,
  EditorTerminalOutputResult,
  LspLocation,
} from './protocol.js';
import type { JsonRpcClient } from './rpc.js';
import { lastTerminalRun } from './vscodeFeatures.js';
import { WorkspaceSync } from './workspace.js';

const MAX_DIAGS_PER_FILE = 30;
const MAX_DIAGS_WORKSPACE = 80;
const MAX_LSP_RESULTS = 80;
const DIAG_SETTLE_MS = 150;
const MAX_DIRTY_CHARS = 60_000;

function resolveUri(relOrAbs: string): vscode.Uri | undefined {
  if (relOrAbs.startsWith('/')) return vscode.Uri.file(relOrAbs);
  const root = WorkspaceSync.root();
  return root ? vscode.Uri.joinPath(vscode.Uri.file(root), relOrAbs) : undefined;
}

function toLoc(loc: vscode.Location | vscode.LocationLink): LspLocation {
  const isLink = 'targetUri' in loc;
  const uri = isLink ? loc.targetUri : loc.uri;
  const range = isLink ? (loc.targetSelectionRange ?? loc.targetRange) : loc.range;
  return {
    path: WorkspaceSync.relative(uri) ?? uri.fsPath,
    line: range.start.line + 1,
    col: range.start.character + 1,
  };
}

function severityName(s: vscode.DiagnosticSeverity): 'error' | 'warning' {
  return s === vscode.DiagnosticSeverity.Error ? 'error' : 'warning';
}

function hoverText(hovers: vscode.Hover[]): string {
  const parts: string[] = [];
  for (const h of hovers) {
    for (const c of h.contents) {
      if (typeof c === 'string') parts.push(c);
      else if ('value' in c && typeof c.value === 'string') parts.push(c.value);
    }
  }
  return parts.join('\n\n').trim().slice(0, 4_000);
}

export function registerLspBridge(client: JsonRpcClient): void {
  client.onRequest('editor/diagnostics', async (raw): Promise<EditorDiagnosticsResult> => {
    const p = (raw ?? {}) as EditorDiagnosticsParams;
    const paths = Array.isArray(p.paths) ? p.paths.filter((s): s is string => typeof s === 'string' && s.length > 0) : [];
    const diagnostics: EditorDiagnosticsResult['diagnostics'] = [];
    if (!paths.length) {
      // Workspace-wide Problems query.
      for (const [uri, list] of vscode.languages.getDiagnostics()) {
        const rel = WorkspaceSync.relative(uri);
        if (!rel) continue;
        for (const d of list) {
          if (d.severity > vscode.DiagnosticSeverity.Warning || d.source === 'task-x review') continue;
          diagnostics.push({
            path: rel,
            line: d.range.start.line + 1,
            col: d.range.start.character + 1,
            severity: severityName(d.severity),
            source: d.source ?? '',
            message: d.message.split('\n')[0].slice(0, 240),
          });
          if (diagnostics.length >= MAX_DIAGS_WORKSPACE) return { diagnostics };
        }
      }
      return { diagnostics };
    }
    if (p.settle !== false) {
      await new Promise((r) => setTimeout(r, DIAG_SETTLE_MS));
    }
    for (const rel of paths.slice(0, 12)) {
      const uri = resolveUri(rel);
      if (!uri) continue;
      const list = vscode.languages
        .getDiagnostics(uri)
        .filter((d) => d.severity <= vscode.DiagnosticSeverity.Warning && d.source !== 'task-x review')
        .slice(0, MAX_DIAGS_PER_FILE);
      for (const d of list) {
        diagnostics.push({
          path: WorkspaceSync.relative(uri) ?? rel,
          line: d.range.start.line + 1,
          col: d.range.start.character + 1,
          severity: severityName(d.severity),
          source: d.source ?? '',
          message: d.message.split('\n')[0].slice(0, 240),
        });
      }
    }
    return { diagnostics };
  });

  client.onRequest('editor/lsp', async (raw): Promise<EditorLspResult> => {
    const p = raw as EditorLspParams;
    const uri = typeof p?.path === 'string' ? resolveUri(p.path) : undefined;
    if (!uri) return { locations: [], error: 'workspace path could not be resolved' };
    const pos = new vscode.Position(Math.max(0, Number(p.line) || 0), Math.max(0, Number(p.character) || 0));
    try {
      if (p.kind === 'references') {
        const res = (await vscode.commands.executeCommand<vscode.Location[]>('vscode.executeReferenceProvider', uri, pos)) ?? [];
        return { locations: res.slice(0, MAX_LSP_RESULTS).map(toLoc) };
      }
      if (p.kind === 'definition') {
        const res = (await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>('vscode.executeDefinitionProvider', uri, pos)) ?? [];
        return { locations: res.slice(0, MAX_LSP_RESULTS).map(toLoc) };
      }
      if (p.kind === 'implementation') {
        const res = (await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>('vscode.executeImplementationProvider', uri, pos)) ?? [];
        return { locations: res.slice(0, MAX_LSP_RESULTS).map(toLoc) };
      }
      if (p.kind === 'hover') {
        const res = (await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', uri, pos)) ?? [];
        return { locations: [], hover: hoverText(res) };
      }
      if (p.kind === 'rename') {
        const newName = typeof p.newName === 'string' ? p.newName.trim() : '';
        if (!newName) return { locations: [], error: 'newName is required for rename' };
        const edit = await vscode.commands.executeCommand<vscode.WorkspaceEdit | undefined>('vscode.executeDocumentRenameProvider', uri, pos, newName);
        if (!edit) return { locations: [], error: 'language server returned no rename edits' };
        const entries = edit.entries();
        const files = entries.map(([u, edits]) => ({ path: WorkspaceSync.relative(u) ?? u.fsPath, edits: edits.length }));
        const applied = await vscode.workspace.applyEdit(edit);
        if (applied) {
          for (const [u] of entries) {
            const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === u.toString());
            if (doc?.isDirty) await doc.save();
          }
        }
        return { locations: [], renamed: { applied, files } };
      }
      if (p.kind === 'codeActions') {
        const range = new vscode.Range(pos, pos);
        const actions = (await vscode.commands.executeCommand<(vscode.CodeAction | vscode.Command)[]>('vscode.executeCodeActionProvider', uri, range)) ?? [];
        const titles = actions.map((a) => a.title).slice(0, 30);
        if (typeof p.applyTitle === 'string' && p.applyTitle.trim()) {
          const match = actions.find((a) => a.title === p.applyTitle || a.title.toLowerCase().includes(p.applyTitle!.toLowerCase()));
          if (match && 'edit' in match && match.edit) {
            const applied = await vscode.workspace.applyEdit(match.edit);
            return { locations: [], codeActions: titles, appliedAction: applied ? match.title : undefined };
          }
        }
        return { locations: [], codeActions: titles };
      }
      if (p.kind === 'callHierarchy') {
        const items = (await vscode.commands.executeCommand<vscode.CallHierarchyItem[]>('vscode.prepareCallHierarchy', uri, pos)) ?? [];
        if (!items.length) return { locations: [], callers: [], callees: [] };
        const incoming = (await vscode.commands.executeCommand<vscode.CallHierarchyIncomingCall[]>('vscode.provideIncomingCalls', items[0])) ?? [];
        const outgoing = (await vscode.commands.executeCommand<vscode.CallHierarchyOutgoingCall[]>('vscode.provideOutgoingCalls', items[0])) ?? [];
        const fmt = (item: vscode.CallHierarchyItem) => ({
          name: item.name,
          path: WorkspaceSync.relative(item.uri) ?? item.uri.fsPath,
          line: item.selectionRange.start.line + 1,
        });
        return {
          locations: [],
          callers: incoming.slice(0, MAX_LSP_RESULTS).map((c) => fmt(c.from)),
          callees: outgoing.slice(0, MAX_LSP_RESULTS).map((c) => fmt(c.to)),
        };
      }
      return { locations: [], error: `unknown lsp kind: ${String(p.kind)}` };
    } catch (e) {
      return { locations: [], error: e instanceof Error ? e.message : String(e) };
    }
  });

  client.onRequest('editor/openEditors', async (raw): Promise<EditorOpenEditorsResult> => {
    const p = (raw ?? {}) as EditorOpenEditorsParams;
    const active = vscode.window.activeTextEditor;
    const activeInfo = active
      ? {
          path: WorkspaceSync.relative(active.document.uri) ?? active.document.uri.fsPath,
          line: active.selection.active.line + 1,
          col: active.selection.active.character + 1,
          dirty: active.document.isDirty,
          selection: active.selection.isEmpty ? undefined : active.document.getText(active.selection).slice(0, 4_000),
        }
      : undefined;
    const seen = new Set<string>();
    const tabs: EditorOpenEditorsResult['tabs'] = [];
    for (const group of vscode.window.tabGroups.all) {
      for (const tab of group.tabs) {
        const inp = tab.input;
        if (inp && typeof inp === 'object' && 'uri' in inp && inp.uri instanceof vscode.Uri && inp.uri.scheme === 'file') {
          const tabUri = inp.uri;
          const rel = WorkspaceSync.relative(tabUri);
          if (!rel || seen.has(rel)) continue;
          seen.add(rel);
          const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === tabUri.toString());
          const dirty = Boolean(doc?.isDirty);
          tabs.push({
            path: rel,
            dirty,
            active: tab.isActive && group.isActive,
            unsavedText: p.includeUnsaved && dirty && doc ? doc.getText().slice(0, MAX_DIRTY_CHARS) : undefined,
          });
        }
      }
    }
    return { active: activeInfo, tabs };
  });

  client.onRequest('editor/terminalOutput', async (): Promise<EditorTerminalOutputResult> => {
    const run = lastTerminalRun();
    if (!run) return { available: false };
    return {
      available: true,
      command: run.command,
      cwd: run.cwd,
      exitCode: run.exitCode,
      output: run.output,
    };
  });
}
