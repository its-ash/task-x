/**
 * Zero-overhead bridge from the Rust runtime to VS Code's warm Language Server Protocol (LSP)
 * providers and live Problems diagnostics. Avoids spawning duplicate language servers.
 */
import * as vscode from 'vscode';
import type { EditorDiagnosticsParams, EditorDiagnosticsResult, EditorLspParams, EditorLspResult, LspLocation } from './protocol.js';
import type { JsonRpcClient } from './rpc.js';
import { WorkspaceSync } from './workspace.js';

const MAX_DIAGS_PER_FILE = 30;
const MAX_LSP_RESULTS = 80;
const DIAG_SETTLE_MS = 150;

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

export function registerLspBridge(client: JsonRpcClient): void {
  client.onRequest('editor/diagnostics', async (raw): Promise<EditorDiagnosticsResult> => {
    const p = raw as EditorDiagnosticsParams;
    const paths = Array.isArray(p?.paths) ? p.paths.filter((s): s is string => typeof s === 'string') : [];
    if (!paths.length) return { diagnostics: [] };
    // Give the active language server a brief moment to refresh after disk write.
    await new Promise((r) => setTimeout(r, DIAG_SETTLE_MS));
    const diagnostics: EditorDiagnosticsResult['diagnostics'] = [];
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
}
