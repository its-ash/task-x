import * as vscode from 'vscode';
import { service } from './sharedRuntime.js';
import { SECTION } from './config.js';

export class RuntimeView implements vscode.TreeDataProvider<vscode.TreeItem>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<void>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly view = vscode.window.createTreeView('cortex.runtime', { treeDataProvider: this });
  private readonly timer = setInterval(() => {
    if (this.view.visible) this.changed.fire();
  }, 5000);
  getTreeItem(item: vscode.TreeItem) {
    return item;
  }
  async getChildren() {
    const status = await service.status();
    if (!status) return [new vscode.TreeItem('Standalone')];
    const rows = [
      new vscode.TreeItem(`Online · PID ${status.pid}`),
      new vscode.TreeItem(`${status.windows} windows · ${status.jobs} jobs · ${status.relays} relay connections`),
    ];
    if (vscode.workspace.getConfiguration(SECTION).get('runtime.showProjects', false)) {
      for (const w of status.workspaces) {
        const item = new vscode.TreeItem(w.name || 'VS Code');
        item.description = `${w.running ?? 0} running · ${w.subagents ?? 0} subagents · ${w.waiting ?? 0} waiting · ${w.queued ?? 0} queued`;
        rows.push(item);
      }
    }
    return rows;
  }
  dispose() {
    clearInterval(this.timer);
    this.changed.dispose();
    this.view.dispose();
  }
}
