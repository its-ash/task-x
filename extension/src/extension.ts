import { createHash } from 'node:crypto';
import { constants } from 'node:fs';
import { copyFile, mkdir, realpath } from 'node:fs/promises';
import {reviews} from './reviews.js';
import {service} from './sharedRuntime.js';
import {RuntimeView} from './runtimeView.js';
import path from 'node:path';
import * as vscode from 'vscode';
import { AgentsView } from './agentsView.js';
import { BackgroundTasks } from './background.js';
import { LimitsView } from './limitsView.js';
import { SymbolLens } from './codeLens.js';
import { ChatViewProvider, ORIGINAL_SCHEME, OriginalContent, describeError } from './chatView.js';
import { runBestOf } from './compareView.js';
import { parseFindings } from './findings.js';
import { DiagramPanel } from './diagramView.js';
import { GraphPanel } from './graphView.js';
import { limits } from './runParams.js';
import { claudeSignIn, claudeSignOut } from './claudeCode.js';
import { LogView, levelOf } from './logView.js';
import { registerLspBridge } from './lspBridge.js';
import { agyDisabledMcp, mcpImportSources, runtimeMcpServers, setExtensionServers } from './mcpSources.js';
import { syncMcpToClis } from './mcpCliSync.js';
import { type LmToolsHost, lmToolsServer, startLmToolsHost } from './lmToolsMcp.js';
import { addMarketplace, installPlugin, plugins, setLocalPluginMcp } from './catalog.js';
import { type McpServerStatus, signIn, signOut, wireMcpAuth, withTokens } from './mcpAuth.js';
import { InlineReview } from './inlineReview.js';
import { registerVscodeFeatures } from './vscodeFeatures.js';
import { addDocs, removeDocs } from './docs.js';
import { registerEditorCommands } from './editorCommands.js';
import { exportHtml, manageApprovals, showActiveAgents, showTimeline } from './sessionTools.js';
import { PortsView } from './ports.js';
import { TerminalsView } from './terminalsView.js';
import { RemoteBridge } from './remoteBridge.js';
import { SECTION, type ProviderRef, activeRef, deleteApiKey, hasApiKey, initChoice, isProviderRef, migrateSettings, modelFor, providerConfig, providerRefs, refLabel, refNeedsKey, sandboxOn, setProvider, settings, storeApiKey } from './config.js';
import { ProviderDialog } from './providerDialog.js';
import type { PluginInfo, TestReport } from './protocol.js';
import type { McpServer } from './mcpImport.js';
import type { JsonRpcClient } from './rpc.js';
import { RuntimeProcess, findRuntime } from './runtime.js';
import { DEFAULT_CDP_ENDPOINT, findBrowser, launchBrowser, normalizeCdpEndpoint } from './browserBridge.js';
import { type BrowserHost, startBrowserHost } from './vscodeBrowser.js';
import { WorkspaceSync, renderRetrieval, renderSummary } from './workspace.js';

let runtime: RuntimeProcess | undefined;
let starting: Promise<RuntimeProcess> | undefined;
let browserHost: BrowserHost | undefined;

async function taskScope(ctx:vscode.ExtensionContext) {
  const root=WorkspaceSync.root();
  if(!root)return undefined;
  const scope=createHash('sha256').update(await realpath(root)).digest('hex');
  const marker='cortex.scoped.'+scope;
  if(!ctx.workspaceState.get(marker)){
    const folder=ctx.globalStorageUri.fsPath;
    const dir=path.join(folder,'tasks-'+scope);
    await mkdir(dir,{recursive:true,mode:0o700});
    const tabs=ctx.workspaceState.get<{tabs?:{taskId?:string}[]}>('cortex.tabs')?.tabs ?? [];
    const history=ctx.workspaceState.get<{id?:string}[]>('cortex.chats',[]);
    const ids=new Set([ctx.workspaceState.get<string>('cortex.taskId'),...tabs.map(t=>t.taskId),...history.map(h=>h.id)]);
    for(const id of ids){
      if(!id || !/^[a-zA-Z0-9_-]{1,64}$/.test(id))continue;
      try {await copyFile(path.join(folder,'tasks',id+'.json'),path.join(dir,id+'.json'),constants.COPYFILE_EXCL);}
      catch(e){if(!['ENOENT','EEXIST'].includes((e as NodeJS.ErrnoException).code ?? ''))throw e;}
    }
    await ctx.workspaceState.update(marker,true);
  }
  return scope;
}

export function activate(ctx: vscode.ExtensionContext): void {
  initChoice(ctx.workspaceState);
  const settingKeys = Object.keys(ctx.extension.packageJSON.contributes?.configuration?.properties ?? {}).map((k) => k.slice(SECTION.length + 1));
  void migrateSettings(settingKeys).then((n) => {
    if (n) void vscode.window.showInformationMessage(`cortex moved ${n} setting(s) from "cortex." to "cortex.".`);
  });
  const raw = vscode.window.createOutputChannel('cortex', { log: true });
  const logs = new LogView(ctx, () => raw.show(true));
  // Every Output channel line also goes to the Logs panel.
  const out = new Proxy(raw, {
    get(target, key, recv) {
      const v = Reflect.get(target, key, recv);
      if (typeof key !== 'string' || !['trace', 'debug', 'info', 'warn', 'error'].includes(key)) return typeof v === 'function' ? v.bind(target) : v;
      return (msg: string | Error, ...args: unknown[]) => {
        logs.add(key as 'info', 'extension', [msg instanceof Error ? msg.message : String(msg), ...args.map(String)].join(' '));
        return (v as (...a: unknown[]) => void).call(target, msg, ...args);
      };
    },
  });
  const version = String(ctx.extension.packageJSON.version ?? '0.0.0');
  if (vscode.workspace.getConfiguration(SECTION).get<string>('runtime.mode') !== 'standalone') {
    try {
      void service.start(findRuntime(ctx.extensionPath, vscode.workspace.getConfiguration(SECTION).get<string>('runtimePath')), ctx.globalStorageUri.toString());
      ctx.subscriptions.push(service);
    } catch {
      out.warn('Shared service unavailable. Using standalone mode.');
    }
  }
  const sync = new WorkspaceSync(out);
  // Extensions (hooks, MCP) load after the workspace so `.anvil/*.json` can be read when trusted.
  let lmHost: LmToolsHost | undefined;
  const configureExtensions = async (rt: RuntimeProcess, eagerMcp = false) => {
    const c = vscode.workspace.getConfiguration(SECTION);
    const workspaceTrusted = vscode.workspace.isTrusted;
    try {
      // Only the user's own hooks may approve a call; hooks from workspace settings run but never grant.
      const ins = c.inspect<unknown[]>('hooks');
      const own = ins?.globalValue ?? [];
      const fromWorkspace = [...(ins?.workspaceValue ?? []), ...(ins?.workspaceFolderValue ?? [])];
      const h = await rt.client.request<{ hooks: number; workspaceHooks: number }>('config/hooks', { hooks: own, workspaceSettingHooks: fromWorkspace, workspaceTrusted });
      if (h.hooks) out.info(`hooks: ${h.hooks} (${h.workspaceHooks} from .anvil/hooks.json)`);
    } catch (e) {
      vscode.window.showErrorMessage(`cortex hooks: ${describeError(e)}`);
    }
    try {
      // Plugin folders from settings (absolute paths only) and the plugins turned off.
      const dirs = c.get<string[]>('plugins.dirs', []).filter((d) => typeof d === 'string' && path.isAbsolute(d));
      const disabled = c.get<string[]>('plugins.disabled', []).filter((d) => typeof d === 'string' && /^[\w.@-]{1,128}$/.test(d));
      const pl = await rt.client.request<{ plugins: number; enabled: number }>('plugins/configure', { dirs, disabled, workspaceTrusted });
      if (pl.plugins) out.info(`plugins: ${pl.enabled} of ${pl.plugins} enabled`);
      setLocalPluginMcp(await rt.client.request<PluginInfo[]>('plugins/list'), workspaceTrusted);
    } catch (e) {
      out.warn(`plugins/configure failed: ${describeError(e)}`);
    }
    try {
      // #14: other extensions' language-model tools, as the `vscode` MCP server.
      if (!lmHost) {
        lmHost = await startLmToolsHost((l) => out.warn(l)).catch((e) => {
          out.warn(`VS Code tools server not started: ${describeError(e)}`);
          return undefined;
        });
        if (lmHost) ctx.subscriptions.push(lmHost);
      }
      setExtensionServers(lmToolsServer(lmHost));
      // Refreshes the MCP servers of installed Claude Code plugins (empty without the CLI).
      await plugins();
      // Inject only user-global cortex.mcpServers into Gemini (Antigravity/Gemini CLI), Claude, and Copilot;
      // workspace settings must never be persisted into global CLI configs.
      const ownMcp = c.inspect<Record<string, McpServer>>('mcpServers')?.globalValue ?? {};
      const cliSync = syncMcpToClis(ownMcp);
      for (const [cli, list] of Object.entries(cliSync.synced)) {
        if (list.length) out.info(`MCP sync → ${cli}: ${list.join(', ')}`);
      }
      for (const err of cliSync.errors) out.warn(`MCP sync failed: ${err}`);
      const { servers: found, notes } = runtimeMcpServers(ctx);
      for (const n of notes) out.info(`MCP import: ${n}`);
      // Remote servers get the tokens of earlier OAuth sign-ins (kept in SecretStorage).
      wireMcpAuth(rt.client, ctx.secrets, (m) => out.info(m));
      const servers = await withTokens(found as Record<string, { url?: string }>, ctx.secrets);
      const m = await rt.client.request<{ servers: McpServerStatus[] }>('mcp/configure', {
        servers,
        disabled: agyDisabledMcp(ctx),
        workspaceTrusted,
        lazy: !eagerMcp,
        import: mcpImportSources(),
      });
      for (const sv of m.servers) {
        if (sv.error) out.warn(`MCP ${sv.name}: ${sv.error}`);
        else if (sv.onDemand && !sv.running) out.info(`MCP ${sv.name}: standby (starts on demand)`);
        else out.info(`MCP ${sv.name}: ${sv.tools.length} tools`);
      }
      const locked = m.servers.filter((s) => s.authRequired).map((s) => s.name);
      // No pop-up: the tools chip shows "Needs sign-in", and the user signs in from there.
      if (locked.length) out.info(`MCP ${locked.join(', ')}: ${locked.length > 1 ? 'need' : 'needs'} sign-in`);
    } catch (e) {
      vscode.window.showErrorMessage(`cortex MCP: ${describeError(e)}`);
    }
  };
  // Settles once the current runtime has the workspace open (or opening it failed). Requests wait
  // for it, so the first prompt after a (re)start never reaches a runtime with no workspace.
  let workspaceReady: Promise<unknown> = Promise.resolve();
  let workspaceOpenedFor: RuntimeProcess | undefined;
  const openWorkspace = (rt: RuntimeProcess) => {
    const opened = service.acquire('index').then(release => sync.open(rt.client).finally(release))
      .then((res) => {
        if (runtime === rt) workspaceOpenedFor = rt;
        return res;
      })
      .catch((e) => {
        out.error(`workspace indexing failed: ${describeError(e)}`);
        return undefined;
      });
    // Configure safety hooks, plugins, and MCP before the first request runs on this runtime.
    const ready = opened.then(() => configureExtensions(rt));
    workspaceReady = ready;
    return ready;
  };

  // The Terminals view and ChatViewProvider follow each runtime that starts (assigned once created).
  let terminals: TerminalsView | undefined;
  let chatRef: ChatViewProvider | undefined;
  // The last time anything used the runtime; an idle runtime is stopped (see below).
  let lastUse = Date.now();
  const ensureRuntime = (): Promise<RuntimeProcess> => {
    lastUse = Date.now();
    if (runtime?.running) return Promise.resolve(runtime);
    starting ??= (async () => {
      const bin = findRuntime(ctx.extensionPath, settings().runtimePath);
      out.info(`starting runtime: ${bin}`);
      if (!browserHost) {
        browserHost = await startBrowserHost((l) => out.warn(l)).catch((e) => {
          out.warn(`VS Code browser bridge not started: ${describeError(e)}`);
          return undefined;
        });
        if (browserHost) ctx.subscriptions.push(browserHost);
      }
      const { runtime: rt, info } = await RuntimeProcess.start(bin, {
        vscodeBrowser: browserHost && { url: browserHost.url, token: browserHost.token },
        clientVersion: version,
        dataDir: ctx.globalStorageUri.fsPath,
        taskScope: await taskScope(ctx),
        // Commands run in the OS sandbox unless the user turned it off: writes stay inside the workspace.
        sandbox: sandboxOn(),
        cdpEndpoint: settings().cdpEndpoint || process.env.CORTEX_CDP_ENDPOINT,
        log: (l) => {
          raw.info(l);
          logs.add(levelOf(l), 'runtime', l);
        },
        onExit: (code, signal) => {
          out.warn(`runtime exited (code=${code}, signal=${signal})`);
          if (runtime === rt) {
            runtime = undefined;
            workspaceOpenedFor = undefined;
          }
          terminals?.detach(rt.client);
          chatRef?.cancelAll();
        },
      });
      out.info(`runtime ready: ${info.serverInfo.name} ${info.serverInfo.version}, protocol ${info.protocolVersion}`);
      runtime = rt;
      registerLspBridge(rt.client);
      chatRef?.wireClient(rt.client);
      terminals?.attach(rt.client);
      void openWorkspace(rt);
      return rt;
    })().finally(() => (starting = undefined));
    return starting;
  };
  const client = async (): Promise<JsonRpcClient> => {
    const rt = await ensureRuntime();
    const waited = workspaceReady;
    await waited;
    // The open failed (or the runtime restarted without it): try once more before the request.
    // Only the first caller retries; the others wait on that same attempt.
    if (workspaceReady !== waited) await workspaceReady;
    else if (WorkspaceSync.root() && workspaceOpenedFor !== rt && rt.running) {
      await openWorkspace(rt);
    }
    return rt.client;
  };

  const peekClient = () => (runtime?.running ? runtime.client : undefined);
  const originals = new OriginalContent();
  const chat = new ChatViewProvider(ctx, client, () => ProviderDialog.show(ctx, client), originals, (level, msg) => logs.add(level, 'agent', msg), peekClient);
  const remote = new RemoteBridge(ctx, chat, (m) => out.info(m));
  service.onUsage = () => {
    chat.refreshStatus();
    remote.pushSummaryNow();
  };
  service.onLimits = (snap) => {
    chat.cliEngines.applyDaemonLimits(snap);
    remote.pushSummaryNow();
  };
  ctx.subscriptions.push(
    service.watch((c) => {
      if (c) {
        void service.setProject(WorkspaceSync.root() ?? service.windowId);
        void service.configureLimits(chat.cliEngines.enabledPaths());
        chat.prefetch();
      }
    }),
  );
  chatRef = chat;
  if (runtime?.running) chat.wireClient(runtime.client);
  const bg = new BackgroundTasks(ctx, client, chat, (level, msg) => logs.add(level, 'agent', msg));
  // Ports taken by what cortex started: polled from a runtime that runs, never starting one.
  const portsView = new PortsView(() => (runtime?.running ? runtime.client : undefined), client, (m) => out.info(m));
  // The agent's commands, each one a terminal opened from the Terminals view.
  terminals = new TerminalsView(client, (taskId) => chat.chatTitleForTask(taskId), chat.onDidChangeLanes, (m) => out.info(m));
  if (runtime?.running) terminals.attach(runtime.client);
  ctx.subscriptions.push(terminals);
  const syncActivityBadge = () => {
    const chats = chat.agentChats();
    const agents = chats.filter((c) => c.running).length + chats.flatMap((c) => c.lanes).filter((l) => l.status === 'running').length;
    chat.setActivityCount(agents, terminals?.runningCount ?? 0);
  };
  ctx.subscriptions.push(
    chat.onDidChangeLanes(syncActivityBadge),
    terminals.onDidChangeCount(syncActivityBadge),
    vscode.commands.registerCommand('cortex.openActivity', () => vscode.commands.executeCommand('cortex.agents.focus')),
  );
  chat.onOpenActivity = () => void vscode.commands.executeCommand('cortex.agents.focus');
  chat.onOpenTerminal = (taskId, cmd) => terminals?.openForTask(taskId, cmd) ?? false;
  chat.foreignApproval = (req) => bg.approve(req);
  chat.onBusyChange = (busy) => {
    lastUse = Date.now();
    bg.setChatBusy(busy);
  };
  // cortex.runtime.idleStopMinutes: with no task, Loop Mode wait, or call for that long, the runtime
  // stops (and with it its MCP servers and model sessions); the next request starts it again.
  const idleCheck = setInterval(() => {
    const mins = vscode.workspace.getConfiguration(SECTION).get<number>('runtime.idleStopMinutes', 30);
    if (!runtime?.running || chat.busy || chat.loopPending || bg.busy) return void (lastUse = Date.now());
    if (!(typeof mins === 'number' && mins > 0) || Date.now() - lastUse < mins * 60_000) return;
    out.info(`runtime idle for ${mins} min: stopping it (cortex.runtime.idleStopMinutes); the next request starts it again`);
    const rt = runtime;
    runtime = undefined;
    void rt.stop();
  }, 60_000);
  ctx.subscriptions.push({ dispose: () => clearInterval(idleCheck) });
  // Review findings (a cortex-findings or anvil-findings block in the answer) appear in the Problems panel.
  const findings = vscode.languages.createDiagnosticCollection('cortex-review');
  // #4: the pending edits inside the editor, scoped strictly to the active chat tab.
  const review = new InlineReview({ keep: (rel) => chat.settle('keep', [rel]), undoFile: (rel) => chat.settle('revert', [rel]), diff: (rel) => chat.diffFile(rel) });
  chat.onPending = (files) => review.update(files);
  ctx.subscriptions.push(review);
  // #5, #6, #8, #13, #16, #17: quick fixes, commit messages, terminal, tests, review comments, GitHub.
  const features = registerVscodeFeatures(ctx, chat, client);
  ctx.subscriptions.push(...features.disposables);
  const findingsByTask = new Map<string, Set<string>>();
  chat.onSummary = (s) => {
    const root = WorkspaceSync.root();
    if (!root || !/```(?:cortex|anvil)-findings/.test(s.text)) return;
    // Replace only this task's prior diagnostics so concurrent review agents do not wipe each other.
    for (const prev of findingsByTask.get(s.taskId) ?? []) findings.delete(vscode.Uri.parse(prev));
    const byFile = new Map<string, vscode.Diagnostic[]>();
    const found = parseFindings(s.text);
    features.showFindings(root, found);
    for (const f of found) {
      const sev = { error: vscode.DiagnosticSeverity.Error, warning: vscode.DiagnosticSeverity.Warning, info: vscode.DiagnosticSeverity.Information }[f.severity];
      const d = new vscode.Diagnostic(new vscode.Range(f.line - 1, 0, f.line - 1, Number.MAX_SAFE_INTEGER), f.message, sev);
      d.source = 'cortex review';
      byFile.set(f.path, [...(byFile.get(f.path) ?? []), d]);
    }
    const uris = new Set<string>();
    for (const [path, list] of byFile) {
      const uri = vscode.Uri.joinPath(vscode.Uri.file(root), ...path.split('/'));
      uris.add(uri.toString());
      findings.set(uri, list);
    }
    findingsByTask.set(s.taskId, uris);
    if (byFile.size) out.info(`review: ${[...byFile.values()].flat().length} findings in ${byFile.size} files`);
  };
  // Indexing status: a status bar item and the chat's index button; both open the project graph.
  const indexItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  indexItem.command = 'cortex.showGraph';
  const showIndex = (st: typeof sync.state) => {
    chat.setIndexState(st);
    if (st.state === 'none') return void indexItem.hide();
    if (st.state === 'indexing') {
      indexItem.text = st.phase === 'graph' ? '$(sync~spin) cortex: building graph' : `$(sync~spin) cortex: indexing ${st.files.toLocaleString()} files`;
      indexItem.tooltip = `Indexing: ${st.files} files seen, ${st.parsed} parsed (${(st.elapsedMs / 1000).toFixed(1)} s)`;
    } else if (st.state === 'ready') {
      indexItem.text = `$(type-hierarchy) ${st.files.toLocaleString()} files`;
      const g = st.graph;
      indexItem.tooltip = new vscode.MarkdownString(
        [`**cortex index**: ${st.files.toLocaleString()} files, ${st.symbols.toLocaleString()} symbols`, g ? `Graph: ${g.modules} modules, ${g.importEdges} imports, ${g.referenceEdges} symbol links, ${g.cycles} import cycles` : '', 'Click to open the project graph.']
          .filter(Boolean)
          .join('\n\n'),
      );
    } else {
      indexItem.text = '$(warning) cortex: index failed';
      indexItem.tooltip = st.error;
    }
    indexItem.show();
  };
  sync.onState(showIndex);
  chat.onShowGraph = () => GraphPanel.show(ctx, client, sync);
  const sendFromDiagram = (text: string, submit = false) => {
    if (submit) void chat.submit(text);
    else chat.insertPrompt(text);
  };
  chat.onEditDiagram = (code) => DiagramPanel.show(ctx, client, sendFromDiagram, code);
  // The chips in the chat input follow the active editor and selection.
  let editorTimer: NodeJS.Timeout | undefined;
  const editorChanged = () => {
    clearTimeout(editorTimer);
    editorTimer = setTimeout(() => chat.postEditor(), 120);
  };
  const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
  status.command = 'cortex.selectProvider';
  const displayModel = () => {
    status.text = `$(cortex) ${chat.modelLabel}`;
    status.tooltip = 'cortex · ' + chat.modelSource + ' · Select provider or model';
    status.show();
  };
  ctx.subscriptions.push(chat.modelChanged.event(displayModel));
  const refresh = () => chat.refreshStatus();
  refresh();
  // Start early when a folder is open so the index is ready before the first request.
  if (WorkspaceSync.root()) ensureRuntime().catch((e) => out.warn(`runtime not started: ${describeError(e)}`));

  const pickKind = async (title: string, preferred = activeRef()): Promise<ProviderRef | undefined> => {
    const items = providerRefs().map((k) => ({ label: refLabel(k), description: k === preferred ? 'current' : undefined, value: k }));
    return (await vscode.window.showQuickPick(items, { title, placeHolder: 'Provider' }))?.value;
  };

  const withCancel = <T>(title: string, fn: (signal: AbortSignal) => Promise<T>) =>
    vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title, cancellable: true }, (_p, token) => {
      const ac = new AbortController();
      token.onCancellationRequested(() => ac.abort());
      return fn(ac.signal);
    });

  const selectProvider = async () => {
    const kind = await pickKind('cortex: Select Provider');
    if (!kind) return;
    let models: string[] = [];
    try {
      const provider = await providerConfig(ctx.secrets, kind, 'probe');
      const rpc = await client();
      models = (await withCancel(`Listing ${refLabel(kind)} models…`, (signal) => rpc.request<{ models: string[] }>('provider/listModels', { provider }, { signal }))).models;
    } catch (e) {
      out.warn(`model listing failed: ${describeError(e)}`);
    }
    const current = modelFor(kind);
    let model: string | undefined;
    if (models.length) {
      const custom = '$(edit) Enter a model id…';
      const pick = await vscode.window.showQuickPick([...models.map((m) => ({ label: m, description: m === current ? 'current' : undefined })), { label: custom }], {
        title: `cortex: ${refLabel(kind)} model`,
        placeHolder: current || 'Model',
      });
      model = pick?.label === custom ? undefined : pick?.label;
      if (!pick) return;
    }
    model ??= await vscode.window.showInputBox({
      title: `cortex: ${refLabel(kind)} model`,
      value: current,
      prompt: models.length ? undefined : 'Could not list models from the endpoint; enter the model id.',
      validateInput: (v) => (v.trim() ? undefined : 'Model id is required'),
    });
    if (!model?.trim()) return;
    await setProvider(kind, model.trim());
    await chat.chooseModel(kind, model.trim());
    if (refNeedsKey(kind) && !(await hasApiKey(ctx.secrets, kind))) {
      const set = await vscode.window.showInformationMessage(`${refLabel(kind)} needs an API key.`, 'Set API Key');
      if (set) await vscode.commands.executeCommand('cortex.setApiKey', kind);
    }
  };

  const setApiKey = async (arg?: unknown) => {
    const kind = isProviderRef(arg) ? arg : await pickKind('cortex: Set API Key');
    if (!kind) return;
    const key = await vscode.window.showInputBox({
      title: `API key for ${refLabel(kind)}`,
      password: true,
      ignoreFocusOut: true,
      prompt: 'Stored in the operating system keychain via VS Code SecretStorage.',
      validateInput: (v) => (!v.trim() ? 'Key is required' : /\s/.test(v.trim()) ? 'Key must not contain whitespace' : undefined),
    });
    if (!key) return;
    await storeApiKey(ctx.secrets, kind, key.trim());
    vscode.window.showInformationMessage(`Saved API key for ${refLabel(kind)}.`);
  };

  const clearApiKey = async () => {
    const kind = await pickKind('cortex: Clear API Key');
    if (!kind) return;
    await deleteApiKey(ctx.secrets, kind);
    vscode.window.showInformationMessage(`Removed API key for ${refLabel(kind)}.`);
  };

  const testConnection = async () => {
    const kind = activeRef();
    try {
      const provider = await providerConfig(ctx.secrets, kind);
      const rpc = await client();
      const r = await withCancel(`Testing ${refLabel(kind)} (${provider.model})…`, (signal) => rpc.request<TestReport>('provider/test', { provider }, { signal }));
      const avail = r.modelAvailable === false ? ` Model "${provider.model}" was not found in ${r.models.length} listed models.` : '';
      const tools = r.capabilities.toolCalling ? 'tool calling supported' : 'no tool calling';
      const msg = `${refLabel(kind)} reachable in ${r.latencyMs} ms; ${tools}.${avail}`;
      out.info(msg);
      (r.modelAvailable === false ? vscode.window.showWarningMessage : vscode.window.showInformationMessage)(msg);
    } catch (e) {
      vscode.window.showErrorMessage(`cortex connection test failed: ${describeError(e)}`);
    }
  };

  const restartRuntime = async () => {
    chat.cancelAll();
    await runtime?.stop();
    runtime = undefined;
    try {
      await ensureRuntime();
      vscode.window.showInformationMessage('cortex runtime restarted.');
    } catch (e) {
      vscode.window.showErrorMessage(`cortex runtime failed to start: ${describeError(e)}`);
    }
  };

  const showMarkdown = async (content: string) => {
    const doc = await vscode.workspace.openTextDocument({ language: 'markdown', content });
    await vscode.commands.executeCommand('markdown.showPreview', doc.uri).then(undefined, () => vscode.window.showTextDocument(doc));
  };

  const inspectContext = async () => {
    try {
      const rt = await ensureRuntime();
      const summary = sync.summary ?? (await sync.open(rt.client));
      if (!summary) return void vscode.window.showWarningMessage('Open a folder to inspect its context.');
      await showMarkdown(renderSummary(summary));
    } catch (e) {
      vscode.window.showErrorMessage(`cortex: ${describeError(e)}`);
    }
  };

  const previewContext = async () => {
    const query = await vscode.window.showInputBox({ title: 'cortex: Preview Context', prompt: 'Describe a coding request. cortex shows the files and instructions it would use.' });
    if (!query?.trim()) return;
    try {
      const rt = await ensureRuntime();
      if (!sync.summary) await sync.open(rt.client);
      const active = vscode.window.activeTextEditor?.document.uri;
      const focus = active ? [WorkspaceSync.relative(active)].filter((p): p is string => !!p) : [];
      await showMarkdown(renderRetrieval(query, await sync.retrieve(query.trim(), focus, limits().contextBudgetTokens)));
    } catch (e) {
      vscode.window.showErrorMessage(`cortex: ${describeError(e)}`);
    }
  };

  const reindex = async () => {
    try {
      const rt = await ensureRuntime();
      const s = await vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: 'cortex: indexing' }, () => sync.open(rt.client));
      if (s) vscode.window.showInformationMessage(`cortex indexed ${s.stats.files} files and ${s.stats.symbols} symbols.`);
    } catch (e) {
      vscode.window.showErrorMessage(`cortex: ${describeError(e)}`);
    }
  };

  ctx.subscriptions.push(
    out,
    sync,
    vscode.workspace.registerTextDocumentContentProvider(ORIGINAL_SCHEME, originals),
    vscode.commands.registerCommand('cortex.keepAll', () => chat.settle('keep')),
    vscode.commands.registerCommand('cortex.undoAll', () => chat.settle('revert')),
    vscode.commands.registerCommand('cortex.inspectContext', inspectContext),
    vscode.commands.registerCommand('cortex.previewContext', previewContext),
    vscode.commands.registerCommand('cortex.reindex', reindex),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      void service.setProject(WorkspaceSync.root() ?? service.windowId);
      if(runtime) void restartRuntime();
    }),
    vscode.workspace.onDidGrantWorkspaceTrust(() => runtime && void configureExtensions(runtime)),
    (() => {
      const w = vscode.workspace.createFileSystemWatcher('**/{.cortex/hooks.json,.cortex/mcp.json,.anvil/hooks.json,.anvil/mcp.json,.mcp.json,.vscode/mcp.json}');
      const again = () => runtime && void configureExtensions(runtime);
      w.onDidChange(again);
      w.onDidCreate(again);
      w.onDidDelete(again);
      return w;
    })(),
    // Reads every MCP source again (Claude, its plugins, VS Code, Copilot CLI) and starts the servers.
    vscode.commands.registerCommand('cortex.reloadMcp', async () => configureExtensions(await ensureRuntime(), true)),
    vscode.commands.registerCommand('cortex.mcpStatus', async () => {
      try {
        const rt = await ensureRuntime();
        const st = await rt.client.request<{ servers: { name: string; running: boolean; onDemand?: boolean; tools: string[]; error?: string; command: string }[] }>('mcp/status');
        if (!st.servers.length) return void vscode.window.showInformationMessage('cortex: no MCP servers found. Add them in Claude, VS Code (mcp.json), the setting cortex.mcpServers, or .cortex/mcp.json.');
        await vscode.window.showQuickPick(
          st.servers.map((sv) => ({
            label: `${sv.running ? '$(pass-filled)' : sv.onDemand ? '$(circle-outline)' : '$(error)'} ${sv.name}`,
            description: sv.command,
            detail: sv.error ?? (sv.running || sv.tools.length ? sv.tools.join(', ') || 'no tools' : sv.onDemand ? 'standby (starts on demand)' : 'no tools'),
          })),
          { title: 'cortex: MCP Servers' },
        );
      } catch (e) {
        vscode.window.showErrorMessage(`cortex: ${describeError(e)}`);
      }
    }),
    vscode.commands.registerCommand('cortex.mcpSignIn', async (server?: unknown) => signIn((await ensureRuntime()).client, typeof server === 'string' ? server : undefined)),
    vscode.commands.registerCommand('cortex.mcpSignOut', async (server?: unknown) => {
      const rt = await ensureRuntime();
      await signOut(rt.client, ctx.secrets, () => configureExtensions(rt), typeof server === 'string' ? server : undefined);
    }),
    vscode.commands.registerCommand('cortex.installPlugin', async () => {
      const rt = await ensureRuntime();
      // A new plugin can bring MCP servers and hooks: the runtime reads them again.
      if (await installPlugin(rt.client, WorkspaceSync.root())) await configureExtensions(rt);
    }),
    vscode.commands.registerCommand('cortex.addMarketplace', async () => {
      if (await addMarketplace((await ensureRuntime()).client)) await vscode.commands.executeCommand('cortex.installPlugin');
    }),
    vscode.commands.registerCommand('cortex.searchMemory', async () => {
      const rt = await ensureRuntime();
      const query = await vscode.window.showInputBox({ title: 'cortex: Search the memory of earlier tasks', prompt: 'Words from the request, the answer, or a file name' });
      if (!query?.trim()) return;
      const r = await rt.client.request<{ results: { id: string; kind: string; title: string; text: string; files: string[] }[] }>('memory/search', { query, limit: 20 });
      if (!r.results.length) return void vscode.window.showInformationMessage('cortex: nothing in the memory matches.');
      const pick = await vscode.window.showQuickPick(
        r.results.map((x) => ({ label: x.title || x.id, description: x.kind, detail: [x.text.slice(0, 200), x.files.slice(0, 5).join(', ')].filter(Boolean).join(' · '), id: x.id, entry: x.kind })),
        { title: 'cortex: Memory', matchOnDetail: true },
      );
      if (pick?.entry === 'task') await chat.openTask(pick.id).catch(() => undefined);
    }),
    vscode.commands.registerCommand('cortex.listSkills', async () => {
      try {
        const rt = await ensureRuntime();
        const skills = await rt.client.request<{ name: string; description: string; source: string; triggers: string[] }[]>('skills/list');
        if (!skills.length) return void vscode.window.showInformationMessage('cortex: no skills found. Add Markdown files under .anvil/skills/ or ~/.anvil/skills/.');
        const pick = await vscode.window.showQuickPick(
          skills.map((sk) => ({ label: `/${sk.name}`, description: sk.description, detail: sk.triggers.length ? `triggers: ${sk.triggers.join(', ')}` : sk.source, source: sk.source })),
          { title: 'cortex: Skills (type /name in chat to use one)' },
        );
        if (pick) await vscode.window.showTextDocument(vscode.Uri.file(pick.source));
      } catch (e) {
        vscode.window.showErrorMessage(`cortex: ${describeError(e)}`);
      }
    }),
    status,
    chat,
    vscode.window.registerWebviewViewProvider(ChatViewProvider.viewId, chat, { webviewOptions: { retainContextWhenHidden: true } }),
    new AgentsView(chat),
    new RuntimeView(),
    (() => {
      const limitsView = new LimitsView(chat.cliEngines);
      service.onUsage = () => {
        limitsView.post();
        chat.refreshStatus();
        remote.pushSummaryNow();
      };
      service.onLimits = (snap) => {
        chat.cliEngines.applyDaemonLimits(snap);
        limitsView.post();
        chat.refreshStatus();
        remote.pushSummaryNow();
      };
      if (service.cliLimits) {
        chat.cliEngines.applyDaemonLimits(service.cliLimits);
        limitsView.post();
        remote.pushSummaryNow();
      }
      const reg = vscode.window.registerWebviewViewProvider(LimitsView.viewId, limitsView, { webviewOptions: { retainContextWhenHidden: true } });
      return vscode.Disposable.from(reg, limitsView);
    })(),
    new SymbolLens((text, mode) => chat.submit(text, mode)),
    vscode.commands.registerCommand('cortex.openChat', () => vscode.commands.executeCommand(`${ChatViewProvider.viewId}.focus`)),
    vscode.commands.registerCommand('cortex.selectProvider', selectProvider),
    vscode.window.registerWebviewViewProvider(LogView.viewId, logs),
    vscode.commands.registerCommand('cortex.showLogs', () => vscode.commands.executeCommand(`${LogView.viewId}.focus`)),
    vscode.commands.registerCommand('cortex.clearLogs', () => logs.clear()),
    vscode.commands.registerCommand('cortex.copySelection', () => chat.copySelection()),
    vscode.commands.registerCommand('cortex.signIn', () => claudeSignIn(() => chat.refreshStatus())),
    vscode.commands.registerCommand('cortex.signOut', () => claudeSignOut(() => chat.refreshStatus())),
    vscode.commands.registerCommand('cortex.addProvider', (kind?: unknown) => ProviderDialog.show(ctx, client, isProviderRef(kind) ? kind : undefined)),
    vscode.commands.registerCommand('cortex.setApiKey', setApiKey),
    vscode.commands.registerCommand('cortex.clearApiKey', clearApiKey),
    vscode.commands.registerCommand('cortex.testConnection', testConnection),
    vscode.commands.registerCommand('cortex.cancel', () => chat.cancel()),
    vscode.commands.registerCommand('cortex.clearChat', () => chat.clear()),
    vscode.commands.registerCommand('cortex.newChat', () => chat.newChat()),
    vscode.commands.registerCommand('cortex.exportChat', () => chat.exportChat()),
    vscode.commands.registerCommand('cortex.exportHtml', () => {
      const id = chat.currentTaskId;
      if (!id) return void vscode.window.showInformationMessage('cortex: there is no conversation in this chat to export yet.');
      return exportHtml(client, id);
    }),
    vscode.commands.registerCommand('cortex.showTimeline', () => showTimeline(client)),
    vscode.commands.registerCommand('cortex.manageApprovals', () => manageApprovals(client)),
    vscode.commands.registerCommand('cortex.showActiveAgents', () => showActiveAgents(client, (id) => chat.openTask(id))),
    vscode.commands.registerCommand('cortex.addDocs', async () => addDocs(await client(), ctx.secrets)),
    vscode.commands.registerCommand('cortex.removeDocs', async () => removeDocs(await client())),
    vscode.commands.registerCommand('cortex.undoLast', () => chat.undoLast()),
    ...registerEditorCommands(chat, client),
    vscode.commands.registerCommand('cortex.restartRuntime', restartRuntime),
    vscode.commands.registerCommand('cortex.openBrowser', async () => {
      // The agent's browser tool drives a Chrome/Edge over CDP. This starts one with a debug port;
      // the endpoint then comes through the environment to the runtime (config.ts exposes it).
      const configured = normalizeCdpEndpoint(settings().cdpEndpoint || DEFAULT_CDP_ENDPOINT);
      const port = Number(new URL(configured).port) || 9222;
      const chrome = findBrowser({ existsSync: (p) => require('node:fs').existsSync(p) });
      if (!chrome) throw new Error('No Chrome, Edge, or Chromium found. Install one, or start it yourself with --remote-debugging-port.');
      launchBrowser(chrome, port);
      void vscode.window.showInformationMessage(`cortex: browser started with a debugging port on ${configured}`);
    }),
    bg,
    findings,
    remote,
    vscode.commands.registerCommand('cortex.backgroundReviews', () => reviews(ctx,chat).catch(()=>vscode.window.showErrorMessage('Review unavailable. Check the Runtime view and available job slots.'))),
    vscode.commands.registerCommand('cortex.joinMachine', () => remote.joinMachine()),
    vscode.commands.registerCommand('cortex.remotePair', () => remote.showPairPanel()),
    vscode.commands.registerCommand('cortex.remoteToggle', () => remote.toggleMode()),
    vscode.commands.registerCommand('cortex.runInBackground', () => bg.start()),
    vscode.commands.registerCommand('cortex.showTasks', () => bg.show()),
    portsView,
    vscode.commands.registerCommand('cortex.showPorts', () => portsView.show()),
    vscode.commands.registerCommand('cortex.agyUsage', () => chat.agy.show()),
    vscode.commands.registerCommand('cortex.claudeUsage', () => chat.claudeUsage.show()),
    vscode.commands.registerCommand('cortex.codexUsage', () => chat.codexUsage.show()),
    vscode.commands.registerCommand('cortex.grokUsage', () => chat.grok.show()),
    vscode.commands.registerCommand('cortex.bestOf', () => runBestOf(ctx, client, chat, bg)),
    vscode.commands.registerCommand('cortex.clearFindings', () => findings.clear()),
    indexItem,
    vscode.window.onDidChangeActiveTextEditor(editorChanged),
    vscode.window.onDidChangeTextEditorSelection(editorChanged),
    vscode.commands.registerCommand('cortex.showGraph', () => GraphPanel.show(ctx, client, sync)),
    vscode.commands.registerCommand('cortex.openDiagram', async (uri?: vscode.Uri) => {
      if (uri instanceof vscode.Uri) {
        try {
          const text = Buffer.from(await vscode.workspace.fs.readFile(uri)).toString('utf8');
          DiagramPanel.show(ctx, client, sendFromDiagram, text, false, uri);
          return;
        } catch {
          // Fall through to active editor.
        }
      }
      const ed = vscode.window.activeTextEditor;
      const selected = ed && !ed.selection.isEmpty ? ed.document.getText(ed.selection) : '';
      const isMmd = !!(ed && /\.(?:mmd|mermaid)$/i.test(ed.document.fileName));
      const fromDoc = isMmd ? ed.document.getText() : '';
      DiagramPanel.show(ctx, client, sendFromDiagram, selected || fromDoc || undefined, false, !selected && isMmd ? ed.document.uri : undefined);
    }),
    vscode.commands.registerCommand('cortex.generateFlow', () => DiagramPanel.show(ctx, client, sendFromDiagram, undefined, true)),
    vscode.commands.registerCommand('cortex.showFileGraph', (uri?: vscode.Uri) => {
      const target = uri instanceof vscode.Uri ? uri : vscode.window.activeTextEditor?.document.uri;
      const rel = target && WorkspaceSync.relative(target);
      GraphPanel.show(ctx, client, sync, rel);
    }),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('cortex.engine') || e.affectsConfiguration('cortex.claudeCode') || e.affectsConfiguration('cortex.agy') || e.affectsConfiguration('cortex.codex') || e.affectsConfiguration('cortex.sandbox.enabled') || e.affectsConfiguration('cortex.agent.editMode') || e.affectsConfiguration('cortex.agent.allowOutsideEdit')) chat.refreshStatus();
      if (e.affectsConfiguration(SECTION)) {
        if (e.affectsConfiguration(`${SECTION}.customProviders`) || providerRefs().some((k) => e.affectsConfiguration(`${SECTION}.${k}.baseUrl`))) chat.invalidateModels();
        refresh();
      }
      // The sandbox switch applies to the next command at once, without a restart.
      if (e.affectsConfiguration('cortex.sandbox.enabled') && runtime) void runtime.client.request('config/sandbox', { enabled: sandboxOn() }).catch((err) => out.warn(`config/sandbox failed: ${describeError(err)}`));
      if (e.affectsConfiguration('cortex.runtimePath') && runtime) void restartRuntime();
      else if (e.affectsConfiguration('cortex.index.exclude') && runtime) void openWorkspace(runtime);
      else if (['cortex.mcpServers', 'cortex.mcp.import', 'cortex.mcp.disabled', 'cortex.hooks', 'cortex.plugins', 'mcp.servers'].some((k) => e.affectsConfiguration(k)) && runtime) void configureExtensions(runtime);
    }),
    ctx.secrets.onDidChange(() => {
      chat.invalidateModels();
      chat.refreshStatus();
    }),
  );
}

export async function deactivate(): Promise<void> {
  await runtime?.stop();
  runtime = undefined;
}
