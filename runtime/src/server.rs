use crate::agent::{self, ApprovalDecision, ApprovalRequest, AskRequest, Host, RunParams, agents, hooks, plugins, skills, store::Store};
use crate::context::{Workspace, retrieve};
use crate::mcp;
use crate::provider::{self, ChatRequest, ContentPart, ErrorKind, Message, ProviderConfig, ProviderError, Providers, Role};
use crate::rpc::{self, Incoming, RpcError};
use crate::tools::{self, EditLog, ToolCtx};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use tokio::sync::{mpsc::UnboundedSender, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Exit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams {
    protocol_version: u32,
    #[serde(default)]
    client_info: Option<Value>,
    #[serde(default)]
    data_dir: Option<PathBuf>,
    #[serde(default)]
    task_scope: Option<String>,
    /// Run project commands in the OS sandbox when available (default true).
    #[serde(default)]
    sandbox: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PortStopParams {
    pid: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProcIdParams {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskIdParams {
    task_id: String,
}

/// `timeline/list`, `timeline/diff`, and `timeline/restore`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TimelineParams {
    task_id: String,
    #[serde(default)]
    snapshot: Option<String>,
    /// diff only: compare with this snapshot instead of the one before.
    #[serde(default)]
    against: Option<String>,
}

/// The error of `agent/turns` and `agent/export` for a task with no saved record.
const NOT_SAVED: &str = "unknown task: this chat has no saved conversation yet. Send a message in it, then try again.";

/// `agent/export`: the task, where to write the page (default `.cortex/exports/…`), and which
/// turns (1-based, inclusive; default all). `agent/turns` takes only `taskId`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportParams {
    task_id: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    from: Option<usize>,
    #[serde(default)]
    to: Option<usize>,
}

/// `tools/approvals { policy }` and `tools/setApproval { policy, tool, choice }`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApprovalParams {
    #[serde(default)]
    policy: agent::policy::PolicyConfig,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    choice: Option<agent::approvals::Choice>,
}

/// `plugins/install`, `plugins/uninstall`, `plugins/update`, and the marketplace methods.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PluginOpParams {
    /// install: `name@marketplace`, a git URL, `owner/repo`, or an absolute folder.
    #[serde(default)]
    spec: Option<String>,
    /// uninstall, update, and marketplace update and remove.
    #[serde(default)]
    name: Option<String>,
    /// marketplace add: a git URL, `owner/repo`, or an absolute folder.
    #[serde(default)]
    source: Option<String>,
    /// `user` (default) or `workspace`.
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    force: bool,
}

/// `mcp/authorize`: the server to sign in to.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerNameParams {
    server: String,
}

/// `memory/search` and `memory/forget`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryParams {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    id: Option<String>,
}

/// `agent/fork` and `agent/rewind`: a task and a checkpoint index (from `agent/checkpoints`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckpointParams {
    task_id: String,
    #[serde(default)]
    checkpoint: Option<usize>,
    /// Rewind only: also undo the edits made since the checkpoint (default true).
    #[serde(default)]
    restore_code: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompleteParams {
    #[serde(default)]
    provider: Option<ProviderConfig>,
    #[serde(default)]
    cli_fallback: Option<crate::cli_common::CliFallback>,
    #[serde(default)]
    system: Option<String>,
    prompt: String,
    #[serde(default)]
    max_tokens: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RefineParams {
    prompt: String,
    #[serde(default)]
    provider: Option<ProviderConfig>,
    #[serde(default)]
    cli_fallback: Option<crate::cli_common::CliFallback>,
    #[serde(default)]
    routes: Vec<agent::Route>,
    #[serde(default)]
    #[allow(dead_code)]
    focus_paths: Vec<String>,
}

const MAX_REFINE_CHARS: usize = 100_000;
const REFINE_SYSTEM: &str = "You are a senior software developer rewriting a user's raw prompt into a clear, professional, well-structured engineering request for a coding agent. Preserve the user's exact intent, language, and every concrete detail they provided (names, paths, errors, values). Use the provided technology stack context only to apply accurate terminology, idioms, and relevant verification expectations for those technologies. Do not invent new requirements, do not assume unseen code details, do not answer or perform the request, and do not add a preamble or explanation. Reply with the rewritten prompt only, as plain text.";

/// Concise technology stack summary for `prompt/refine` (no source code excerpts).
fn tech_stack_context(p: &crate::context::project::ProjectInfo) -> String {
    let mut lines = Vec::new();
    if !p.languages.is_empty() {
        let langs = p.languages.iter().take(6).map(|l| l.language.as_str()).collect::<Vec<_>>().join(", ");
        lines.push(format!("Languages: {langs}"));
    }
    if !p.frameworks.is_empty() {
        lines.push(format!("Frameworks: {}", p.frameworks.join(", ")));
    }
    if !p.build_systems.is_empty() {
        lines.push(format!("Build systems: {}", p.build_systems.join(", ")));
    }
    if !p.package_managers.is_empty() {
        lines.push(format!("Package managers: {}", p.package_managers.join(", ")));
    }
    if !p.test_frameworks.is_empty() {
        lines.push(format!("Test frameworks: {}", p.test_frameworks.join(", ")));
    }
    lines.join("\n")
}

/// The model for `prompt/refine`: the route for the request's task kind, else the given provider.
fn refine_provider(
    routes: &[agent::Route],
    provider: Option<&ProviderConfig>,
    kind: agent::prompt::TaskKind,
) -> Option<(ProviderConfig, bool)> {
    match routes.iter().find(|r| r.kinds.contains(&kind) && r.provider.resolve().is_ok()) {
        Some(r) => Some((r.provider.clone(), true)),
        None => provider.map(|p| (p.clone(), false)),
    }
}

/// The rewritten request without reasoning, code fences, or the request tags a model may echo.
fn clean_refined(s: &str) -> String {
    let s = s.rfind("</think>").map_or(s, |i| &s[i + "</think>".len()..]).trim();
    let s = s.strip_prefix("```").and_then(|r| r.strip_suffix("```")).map_or(s, |r| r.split_once('\n').map_or(r, |(_, body)| body)).trim();
    s.strip_prefix("<request>").and_then(|r| r.strip_suffix("</request>")).unwrap_or(s).trim().to_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelToolParams {
    task_id: String,
    call_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SteerParams {
    task_id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocsAddParams {
    name: String,
    url: String,
    #[serde(default)]
    max_pages: Option<usize>,
    /// An embedding model; without one the docs are searched by keywords.
    #[serde(default)]
    embeddings: Option<ProviderConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocsNameParams {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct McpPromptParams {
    server: String,
    name: String,
    #[serde(default)]
    arguments: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct McpResourceParams {
    server: String,
    uri: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SandboxParams {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditSteerParams {
    task_id: String,
    old: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SkillsResolveParams {
    prompt: String,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HooksParams {
    /// The user's own hooks: trusted, so they may approve a call.
    #[serde(default)]
    hooks: Vec<hooks::Hook>,
    /// Hooks a workspace set (its settings): they run in a trusted workspace but never approve.
    #[serde(default)]
    workspace_setting_hooks: Vec<hooks::Hook>,
    #[serde(default)]
    workspace_trusted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct McpParams {
    #[serde(default)]
    servers: std::collections::BTreeMap<String, mcp::ServerConfig>,
    #[serde(default)]
    workspace_trusted: bool,
    /// Also start the servers set up for these: `claude`, `vscode`, `copilotCli`, `cursor`. Left
    /// out, every source fills in only what `servers` lacks (for clients with their own, older
    /// import); `[]` imports nothing.
    #[serde(default)]
    import: Option<Vec<String>>,
    /// Server names not to start, whatever file has them.
    #[serde(default)]
    disabled: Vec<String>,
    /// Keep stdio MCP servers in standby until an `agent/run`, `tools/approvals`, or `mcp/start` call needs them.
    #[serde(default)]
    lazy: bool,
}

/// The home folder, for reading other tools' MCP settings.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct PathsParams {
    #[serde(default)]
    paths: Option<Vec<String>>,
    /// Only this task's changes (its own and its subagents'); unset: every pending change.
    #[serde(default)]
    task_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathParams {
    path: String,
}

/// Minimum time between `workspace/progress` notifications while indexing.
const PROGRESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(150);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NameParams {
    name: String,
}

#[derive(Deserialize)]
struct UndoParams {
    operation: usize,
}

const APPROVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderParams {
    provider: ProviderConfig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatParams {
    provider: ProviderConfig,
    request: ChatRequest,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenParams {
    root: PathBuf,
    #[serde(default)]
    exclude: Vec<String>,
    /// Look for file changes every `WATCH_INTERVAL` and index them (for clients without a file watcher).
    #[serde(default)]
    watch: bool,
    /// Accepted from older clients and ignored: only the workspace instruction file is read.
    #[serde(default, rename = "userInstructions")]
    _user_instructions: Option<serde::de::IgnoredAny>,
    #[serde(default, rename = "userPromptsDir")]
    _user_prompts_dir: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetrieveParams {
    query: String,
    #[serde(default)]
    budget_tokens: Option<usize>,
    #[serde(default)]
    focus_paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolCallParams {
    name: String,
    #[serde(default)]
    input: Value,
}

#[derive(Deserialize)]
struct FilesChangedParams {
    paths: Vec<PathBuf>,
}

const MAX_RETRIEVE_BUDGET: usize = 200_000;

#[derive(Deserialize)]
struct CancelParams {
    id: Value,
}

/// Waiting side of a runtime → client request.
type Pending = oneshot::Sender<Result<Value, Value>>;

#[derive(Clone)]
pub struct Server {
    out: UnboundedSender<String>,
    providers: Providers,
    inflight: Arc<Mutex<HashMap<String, CancellationToken>>>,
    tasks: TaskTracker,
    initialized: Arc<AtomicBool>,
    shutting_down: Arc<AtomicBool>,
    workspace: Arc<RwLock<Option<Workspace>>>,
    seen: Arc<Mutex<HashMap<String, u64>>>,
    edits: Arc<Mutex<EditLog>>,
    grants: Arc<Mutex<HashSet<String>>>,
    store: Arc<RwLock<Store>>,
    outbound: Arc<Mutex<HashMap<String, Pending>>>,
    mcp: Arc<tokio::sync::RwLock<mcp::Manager>>,
    hooks: Arc<RwLock<Vec<hooks::Hook>>>,
    next_out: Arc<AtomicU64>,
    subagents: Arc<Mutex<HashMap<String, CancellationToken>>>,
    steers: agent::Steers,
    tool_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// One slot per task id, so two runs never load, change, and save the same record at once.
    task_slots: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Where task files and checkpoints are saved (`initialize.dataDir`).
    data_dir: Arc<RwLock<Option<PathBuf>>>,
    /// Extra plugin folders and disabled plugins (`plugins/configure`).
    plugins: Arc<RwLock<plugins::Settings>>,
    /// Bumped by every `workspace/open`, so the watcher of an earlier workspace stops.
    watch_gen: Arc<AtomicU64>,
    /// Tasks that were running when the runtime began to shut down.
    interrupted: Arc<Mutex<Vec<String>>>,
    /// Last policy from `agent/run`, `tools/approvals`, or `tools/setApproval`. `tools/call` uses it.
    policy: Arc<RwLock<agent::policy::PolicyConfig>>,
}

/// How often the watcher looks for changed files, and how long it waits for a burst of writes to settle.
const WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const WATCH_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

fn params<T: DeserializeOwned>(v: Value) -> Result<T, RpcError> {
    serde_json::from_value(v).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, format!("invalid params: {e}")))
}

fn provider_error(e: ProviderError) -> RpcError {
    let code = if e.kind == ErrorKind::Cancelled { rpc::REQUEST_CANCELLED } else { rpc::PROVIDER_ERROR };
    RpcError::new(code, e.message.clone()).with_data(json!(e))
}

fn log(msg: std::fmt::Arguments<'_>) {
    // CORTEX_LOG turns on diagnostics (legacy TASKX_LOG and ANVIL_LOG still work).
    if std::env::var_os("CORTEX_LOG")
        .or_else(|| std::env::var_os("TASKX_LOG"))
        .or_else(|| std::env::var_os("ANVIL_LOG"))
        .is_some()
    {
        eprintln!("[cortex-runtime] {msg}");
    }
}

impl Server {
    pub fn new(out: UnboundedSender<String>) -> Result<Self, ProviderError> {
        Ok(Self {
            out,
            providers: Providers::new()?,
            inflight: Arc::default(),
            tasks: TaskTracker::new(),
            initialized: Arc::default(),
            shutting_down: Arc::default(),
            workspace: Arc::default(),
            seen: Arc::default(),
            edits: Arc::default(),
            grants: Arc::default(),
            store: Arc::new(RwLock::new(Store::new(None))),
            outbound: Arc::default(),
            mcp: Arc::default(),
            hooks: Arc::default(),
            next_out: Arc::default(),
            subagents: Arc::default(),
            steers: Arc::default(),
            tool_cancels: Arc::default(),
            task_slots: Arc::default(),
            data_dir: Arc::default(),
            plugins: Arc::default(),
            watch_gen: Arc::default(),
            interrupted: Arc::default(),
            policy: Arc::default(),
        })
    }

    fn remember_policy(&self, policy: agent::policy::PolicyConfig) {
        *self.policy.write().unwrap_or_else(std::sync::PoisonError::into_inner) = policy;
    }

    /// Indexes file changes made outside the client (another editor, git, a build) until the next
    /// `workspace/open` or shutdown. A burst of writes is indexed once it settles.
    fn watch(&self) {
        let generation = self.watch_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH_INTERVAL).await;
                if this.watch_gen.load(Ordering::SeqCst) != generation || this.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                let mut changed: Vec<String> = Vec::new();
                // Rescan until a scan finds nothing new, so one save of many files is one update.
                for _ in 0..5 {
                    let ws = this.workspace.clone();
                    let found = tokio::task::spawn_blocking(move || {
                        // Tools keep reading during the scan; only the update needs the write lock.
                        let found = ws.read().expect("workspace lock").as_ref().map(|w| w.index.changes()).filter(|c| !c.is_empty());
                        found.and_then(|c| ws.write().expect("workspace lock").as_mut().map(|w| w.apply(&c))).unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    if found.is_empty() {
                        break;
                    }
                    changed.extend(found);
                    tokio::time::sleep(WATCH_SETTLE).await;
                }
                if changed.is_empty() {
                    continue;
                }
                changed.sort();
                changed.dedup();
                let stats = this.workspace.read().expect("workspace lock").as_ref().map(|w| json!(w.index.stats()));
                let shown: Vec<&String> = changed.iter().take(50).collect();
                this.progress(
                    json!({ "phase": "updated", "stats": stats, "changed": shown, "changedCount": changed.len(), "by": "watcher" }),
                );
            }
        });
    }

    fn send(&self, msg: String) {
        // A closed channel means stdout is gone; there is no one left to report to.
        let _ = self.out.send(msg);
    }

    fn reply(&self, id: &Value, r: Result<Value, RpcError>) {
        self.send(match r {
            Ok(v) => rpc::response(id, v),
            Err(e) => rpc::error(id, &e),
        });
    }

    pub fn handle_line(&self, line: &str) -> Flow {
        if line.trim().is_empty() {
            return Flow::Continue;
        }
        let msg: Incoming = match serde_json::from_str(line) {
            Ok(m) => m,
            Err(e) => {
                self.reply(&Value::Null, Err(RpcError::new(rpc::PARSE_ERROR, format!("parse error: {e}"))));
                return Flow::Continue;
            }
        };
        let invalid = |m: &str| RpcError::new(rpc::INVALID_REQUEST, m);
        let id = msg.id.clone().unwrap_or(Value::Null);
        if msg.jsonrpc != "2.0" {
            self.reply(&id, Err(invalid("jsonrpc must be \"2.0\"")));
            return Flow::Continue;
        }
        let Some(method) = msg.method else {
            // A response to a request the runtime sent to the client (e.g. an approval).
            if let Some(tx) = msg.id.as_ref().and_then(Value::as_str).and_then(|k| self.outbound.lock().expect("outbound lock").remove(k)) {
                let _ = tx.send(match (msg.result, msg.error) {
                    (_, Some(e)) => Err(e),
                    (r, None) => Ok(r.unwrap_or(Value::Null)),
                });
                return Flow::Continue;
            }
            self.reply(&id, Err(invalid("missing method")));
            return Flow::Continue;
        };
        let Some(id) = msg.id else {
            return self.notification(&method, msg.params);
        };
        let Some(key) = rpc::id_key(&id) else {
            self.reply(&Value::Null, Err(invalid("id must be a string or integer")));
            return Flow::Continue;
        };
        log(format_args!("<- {method} {key}"));
        if self.shutting_down.load(Ordering::SeqCst) {
            self.reply(&id, Err(invalid("server is shutting down")));
            return Flow::Continue;
        }
        if method != "initialize" && !self.initialized.load(Ordering::SeqCst) {
            self.reply(&id, Err(RpcError::new(rpc::NOT_INITIALIZED, "call initialize first")));
            return Flow::Continue;
        }
        match method.as_str() {
            "initialize" => self.reply(&id, self.initialize(msg.params)),
            "shutdown" => {
                self.shutting_down.store(true, Ordering::SeqCst);
                self.stop_for_exit();
                self.reply(&id, Ok(Value::Null));
            }
            "provider/capabilities" => self.reply(&id, Ok(provider::capability_table())),
            "tools/list" => self.reply(&id, Ok(json!(tools::infos()))),
            "mcp/discover" => self.reply(&id, self.discover_mcp(msg.params)),
            "agent/active" => self.reply(&id, Ok(agent::activity::json())),
            "tools/setApproval" => self.reply(
                &id,
                params::<ApprovalParams>(msg.params).and_then(|p| {
                    let (tool, choice) = p.tool.zip(p.choice).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "give tool and choice (allow, ask, or deny)"))?;
                    self.remember_policy(p.policy.clone());
                    let res = agent::approvals::set(&p.policy, &tool, choice).map(|e| json!(e)).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
                    if !matches!(choice, agent::approvals::Choice::Allow) {
                        let mut grants = self.grants.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        grants.retain(|g| !agent::policy::tool_matches(&tool, g));
                    }
                    Ok(res)
                }),
            ),
            "agent/tasks" => self.reply(&id, Ok(json!(self.store.read().expect("store lock").list(100)))),
            "agent/task" => self.reply(&id, self.get_task(msg.params)),
            "agent/checkpoints" => self.reply(&id, self.with_record(msg.params, |r| Ok(agent::session::checkpoints(&r)))),
            "agent/cost" => self.reply(&id, self.with_record(msg.params, |r| Ok(agent::session::cost(&r)))),
            "agent/fork" => self.reply(
                &id,
                params::<CheckpointParams>(msg.params).and_then(|p| {
                    let r = agent::session::fork(&self.store.read().expect("store lock"), &p.task_id, p.checkpoint)
                        .map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
                    Ok(json!({ "taskId": r.id, "title": r.title, "messages": r.messages.len(), "forkedFrom": r.forked_from }))
                }),
            ),
            "agent/deleteTask" => self
                .reply(&id, params::<TaskIdParams>(msg.params).map(|p| json!(self.store.read().expect("store lock").delete(&p.task_id)))),
            "edits/list" => self.reply(&id, Ok(self.list_edits())),
            "config/hooks" => self.reply(&id, self.configure_hooks(msg.params)),
            "skills/list" => self.reply(&id, Ok(self.list_skills())),
            "skills/resolve" => self.reply(
                &id,
                params::<SkillsResolveParams>(msg.params).map(|p| {
                    json!({ "active": skills::resolve(&skills::load(self.content_root().as_deref(), &skills::user_dirs(), &self.plugin_dirs()), &p.prompt, &p.paths) })
                }),
            ),
            "memory/search" | "memory/forget" => self.reply(&id, self.memory(&method, msg.params)),
            "agents/list" => self.reply(&id, Ok(json!(agents::load(self.content_root().as_deref(), &agents::user_dirs(), &self.plugin_dirs())))),
            "plugins/list" => self.reply(&id, Ok(json!(self.list_plugins()))),
            "plugins/configure" => self.reply(&id, self.configure_plugins(msg.params)),
            "worktrees/list" => self.reply(
                &id,
                self.root().ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open")).and_then(|r| {
                    agent::team::list(&r, &CancellationToken::new()).map(|w| json!(w)).map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))
                }),
            ),
            "edits/pending" => self.reply(
                &id,
                // Params are optional: `{ taskId? }` limits the list to one task's changes.
                (if msg.params.is_null() { Ok(PathsParams { paths: None, task_id: None }) } else { params::<PathsParams>(msg.params) })
                    .map(|p| json!(tools::pending_for(&self.edits.lock().expect("edit log lock"), p.task_id.as_deref()))),
            ),
            "agent/steer" => self.reply(
                &id,
                params::<SteerParams>(msg.params).and_then(|p| {
                    agent::steer(&self.steers, &p.task_id, &p.text).map(|ok| json!(ok)).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
                }),
            ),
            "config/sandbox" => self.reply(
                &id,
                params::<SandboxParams>(msg.params).map(|p| {
                    tools::exec::SANDBOX.store(p.enabled, Ordering::Relaxed);
                    json!({ "enabled": p.enabled, "available": tools::exec::sandbox_available() })
                }),
            ),
            "agent/editSteer" => self.reply(
                &id,
                params::<EditSteerParams>(msg.params).and_then(|p| {
                    agent::edit_steer(&self.steers, &p.task_id, &p.old, &p.text).map(|ok| json!(ok)).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
                }),
            ),
            "procs/list" => self.reply(&id, Ok(crate::procs::list())),
            "procs/output" => self.reply(
                &id,
                params::<ProcIdParams>(msg.params).and_then(|p| crate::procs::output(&p.id).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))),
            ),
            "procs/stop" => self.reply(
                &id,
                params::<ProcIdParams>(msg.params)
                    .and_then(|p| crate::procs::stop(&p.id).map(|stopped| json!({ "stopped": stopped })).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))),
            ),
            "procs/clear" => self.reply(&id, Ok(json!({ "cleared": crate::procs::clear() }))),
            "agent/cancelTool" => self.reply(
                &id,
                params::<CancelToolParams>(msg.params).map(|p| agent::cancel_tool(&self.tool_cancels, &p.task_id, &p.call_id).into()),
            ),
            "agent/cancelSubagent" => self.reply(
                &id,
                params::<TaskIdParams>(msg.params).map(|p| {
                    let t = self.subagents.lock().expect("subagents lock").get(&p.task_id).cloned();
                    t.inspect(CancellationToken::cancel).is_some().into()
                }),
            ),
            "provider/test"
            | "provider/listModels"
            | "provider/models"
            | "provider/contextWindow"
            | "chat/send"
            | "workspace/open"
            | "workspace/refresh"
            | "context/retrieve"
            | "prompt/refine"
            | "provider/complete"
            | "context/inspect"
            | "tools/call"
            | "agent/run"
            | "edits/undo"
            | "edits/keep"
            | "edits/revert"
            | "chrome/status"
            | "claude/run"
            | "agy/run"
            | "codex/run"
            | "grok/run"
            | "agy/usage"
            | "agy/models"
            | "mcp/configure"
            | "mcp/start"
            | "worktrees/apply"
            | "worktrees/discard"
            | "agent/bestOf"
            | "graph/project"
            | "graph/file"
            | "mcp/catalog"
            | "docs/add"
            | "docs/list"
            | "docs/remove"
            | "mcp/getPrompt"
            | "mcp/readResource"
            | "agent/rewind"
            | "agent/compact"
            | "plugins/install"
            | "plugins/uninstall"
            | "plugins/update"
            | "plugins/marketplaces"
            | "plugins/marketplaceAdd"
            | "plugins/marketplaceUpdate"
            | "plugins/marketplaceRemove"
            | "mcp/authorize"
            | "timeline/tasks"
            | "timeline/list"
            | "timeline/diff"
            | "timeline/restore"
            | "agent/export"
            | "agent/turns"
            | "tools/approvals"
            | "ports/list"
            | "ports/stop"
            | "mcp/status" => self.spawn(id, key, method, msg.params),
            _ => self.reply(&id, Err(RpcError::new(rpc::METHOD_NOT_FOUND, format!("unknown method: {method}")))),
        }
        Flow::Continue
    }

    fn notification(&self, method: &str, p: Value) -> Flow {
        match method {
            "$/cancelRequest" => {
                if let Some(k) = params::<CancelParams>(p).ok().and_then(|c| rpc::id_key(&c.id)) {
                    if let Some(t) = self.inflight.lock().expect("inflight lock").get(&k) {
                        log(format_args!("cancel {k}"));
                        t.cancel();
                    }
                }
                Flow::Continue
            }
            "workspace/filesChanged" => {
                if let Ok(p) = params::<FilesChangedParams>(p) {
                    let ws = self.workspace.clone();
                    let this = self.clone();
                    self.tasks.spawn_blocking(move || {
                        if let Some(w) = ws.write().expect("workspace lock").as_mut() {
                            let n = w.files_changed(&p.paths);
                            log(format_args!("reindexed {n} paths"));
                            if n > 0 {
                                this.progress(json!({ "phase": "updated", "stats": w.index.stats() }));
                            }
                        }
                    });
                }
                Flow::Continue
            }
            "exit" => {
                self.shutting_down.store(true, Ordering::SeqCst);
                Flow::Exit
            }
            _ => Flow::Continue,
        }
    }

    fn initialize(&self, p: Value) -> Result<Value, RpcError> {
        let p: InitializeParams = params(p)?;
        if p.protocol_version != rpc::PROTOCOL_VERSION {
            return Err(RpcError::new(rpc::PROTOCOL_MISMATCH, format!("unsupported protocol version {}", p.protocol_version))
                .with_data(json!({ "serverProtocolVersion": rpc::PROTOCOL_VERSION })));
        }
        let client = p.client_info.as_ref().and_then(|c| c["name"].as_str()).unwrap_or("unknown");
        log(format_args!("initialized by {client}"));
        if let Some(on) = p.sandbox {
            tools::exec::SANDBOX.store(on, Ordering::Relaxed);
        }
        // OAuth tokens of MCP servers go to the client to keep (SecretStorage); the runtime never stores them.
        let sink = self.clone();
        mcp::set_token_sink(Arc::new(move |server, tokens| {
            sink.send(rpc::notification("mcp/tokens", json!({ "server": server, "tokens": tokens })))
        }));
        // The agent's commands and their live output, for the client's terminal list.
        let sink = self.clone();
        crate::procs::set_sink(Arc::new(move |method, params| sink.send(rpc::notification(method, params))));
        // MCP elicitation: a server's question goes to the client (`mcp/elicit`); no answer cancels it.
        let me = self.clone();
        mcp::set_elicit(Arc::new(move |server, params| {
            let me = me.clone();
            Box::pin(async move {
                let r = me.request_client("mcp/elicit", json!({ "server": server, "params": params }), &CancellationToken::new()).await;
                match r {
                    Ok(v) if v["action"] == "accept" && v["content"].is_object() => json!({ "action": "accept", "content": v["content"] }),
                    Ok(v) if v["action"] == "decline" => json!({ "action": "decline" }),
                    _ => json!({ "action": "cancel" }),
                }
            })
        }));
        if let Some(d) = p.data_dir.filter(|d| d.is_absolute()) {
            let store = match p.task_scope {
                Some(scope) => Store::scoped(&d, &scope).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "invalid task scope"))?,
                None => Store::new(Some(&d)),
            };
            *self.store.write().expect("store lock") = store;
            *self.data_dir.write().expect("data dir lock") = Some(d);
        }
        // Nothing runs yet, so a record left as `running` belongs to a runtime that died mid-task.
        let stale = self.store.read().expect("store lock").interrupt_stale();
        if stale > 0 {
            log(format_args!("marked {stale} stale tasks as interrupted"));
        }
        self.initialized.store(true, Ordering::SeqCst);
        Ok(json!({
            "protocolVersion": rpc::PROTOCOL_VERSION,
            "serverInfo": { "name": "cortex-runtime", "version": env!("CARGO_PKG_VERSION") },
            "providers": provider::capability_table(),
        }))
    }

    fn spawn(&self, id: Value, key: String, method: String, p: Value) {
        let token = CancellationToken::new();
        {
            let mut inflight = self.inflight.lock().expect("inflight lock");
            if inflight.contains_key(&key) {
                drop(inflight);
                self.reply(&id, Err(RpcError::new(rpc::INVALID_REQUEST, "duplicate request id in flight")));
                return;
            }
            inflight.insert(key.clone(), token.clone());
        }
        let this = self.clone();
        self.tasks.spawn(async move {
            let started = Instant::now();
            // A handler that panics answers with an internal error, so the client never waits on a
            // request that will not end, and the request id is freed.
            let handler = {
                let (this, id, token, method) = (this.clone(), id.clone(), token.clone(), method.clone());
                async move {
                    match method.as_str() {
                        "provider/test" => this.provider_test(p, &token).await,
                        "provider/listModels" => this.list_models(p, &token).await,
                        "provider/models" => this.model_infos(p, &token).await,
                        "provider/contextWindow" => this.context_window(p, &token).await,
                        "workspace/open" => this.open_workspace(p).await,
                        "workspace/refresh" => this.refresh_workspace().await,
                        "tools/call" => this.call_tool(p, &token).await,
                        "agent/run" => this.run_agent(p, &token).await,
                        "agent/bestOf" => this.best_of(p, &token).await,
                        "agent/rewind" => this.rewind(p, &token).await,
                        "agent/compact" => this.compact_task(p, &token).await,
                        m if m.starts_with("timeline/") => this.timeline(m, p).await,
                        "agent/export" => this.export(p).await,
                        "agent/turns" => this.turns(p),
                        m if m.starts_with("plugins/") => this.plugin_op(m, p, &token).await,
                        "worktrees/apply" | "worktrees/discard" => this.worktree(method == "worktrees/apply", p).await,
                        "edits/undo" => this.undo(p).await,
                        "edits/keep" | "edits/revert" => this.settle(method == "edits/keep", p).await,
                        "mcp/configure" => this.configure_mcp(p).await,
                        "mcp/start" => this.start_mcp(p).await,
                        "chrome/status" => Ok(crate::chrome::status().await),
                        "ports/list" | "ports/stop" => this.ports(&method, p).await,
                        "claude/run" => this.run_claude(p, &token).await,
                        "agy/run" => this.run_agy(p, &token).await,
                        "codex/run" => this.run_codex(p, &token).await,
                        "grok/run" => this.run_grok(p, &token).await,
                        "agy/usage" => {
                            let root = this.root();
                            match params::<crate::agy_cli::QueryParams>(p) {
                                Ok(q) => crate::agy_cli::usage(q, root).await.map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e)),
                                Err(e) => Err(e),
                            }
                        }
                        "agy/models" => match params::<crate::agy_cli::QueryParams>(p) {
                            Ok(q) => crate::agy_cli::models(q).await.map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e)),
                            Err(e) => Err(e),
                        },
                        "mcp/status" => Ok(this.mcp.read().await.status()),
                        "tools/approvals" => this.approvals(p).await,
                        "mcp/authorize" => this.mcp_authorize(p, &token).await,
                        "mcp/catalog" => Ok(this.mcp.read().await.catalog()),
                        "docs/add" => this.docs_add(p, &token).await,
                        "docs/list" => {
                            Ok(this.data_dir.read().expect("data dir lock").as_deref().map_or_else(|| json!([]), crate::docs::list))
                        }
                        "docs/remove" => params::<DocsNameParams>(p).and_then(|p| {
                            let d = this
                                .data_dir
                                .read()
                                .expect("data dir lock")
                                .clone()
                                .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "no data folder"))?;
                            Ok(json!({ "removed": crate::docs::remove(&d, &p.name) }))
                        }),
                        "mcp/getPrompt" => this.mcp_prompt(p, &token).await,
                        "mcp/readResource" => this.mcp_resource(p, &token).await,
                        "context/retrieve" => this.retrieve(p).await,
                        "prompt/refine" => this.refine(p, &token).await,
                        "provider/complete" => this.complete(p, &token).await,
                        "context/inspect" => this.with_workspace(|w| Ok(json!(w.summary()))).await,
                        "graph/project" => match params::<crate::context::graph::ViewOptions>(p) {
                            Ok(o) => {
                                this.with_workspace(move |w| {
                                    let mut v = w.graph().view(&o);
                                    let st = w.index.stats();
                                    v["skippedDirs"] = json!(st.skipped_dirs);
                                    v["skippedDirCount"] = json!(st.skipped_dir_count);
                                    Ok(v)
                                })
                                .await
                            }
                            Err(e) => Err(e),
                        },
                        "graph/file" => match params::<PathParams>(p) {
                            Ok(p) => {
                                this.with_workspace(move |w| {
                                    w.graph()
                                        .neighbors(&p.path)
                                        .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, format!("{} is not in the index", p.path)))
                                })
                                .await
                            }
                            Err(e) => Err(e),
                        },
                        _ => this.chat(&id, p, &token).await,
                    }
                }
            };
            let res = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(handler))
                .await
                .unwrap_or_else(|_| Err(RpcError::new(rpc::INTERNAL_ERROR, format!("internal error: the {method} handler crashed"))));
            this.inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);
            log(format_args!("-> {method} {key} {}ms ok={}", started.elapsed().as_millis(), res.is_ok()));
            this.reply(&id, res);
        });
    }

    async fn provider_test(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ProviderParams = params(p)?;
        let r = self.providers.test(&p.provider, cancel).await.map_err(provider_error)?;
        Ok(json!(r))
    }

    async fn list_models(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ProviderParams = params(p)?;
        Ok(json!({ "models": self.providers.list_models(&p.provider, cancel).await.map_err(provider_error)? }))
    }

    async fn model_infos(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ProviderParams = params(p)?;
        Ok(json!({ "models": self.providers.model_infos(&p.provider, cancel).await.map_err(provider_error)? }))
    }

    async fn context_window(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ProviderParams = params(p)?;
        Ok(json!({ "tokens": provider::context_window_dynamic(&self.providers, &p.provider, cancel).await.map_err(provider_error)? }))
    }

    async fn chat(&self, id: &Value, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ChatParams = params(p)?;
        let out = self
            .providers
            .stream_chat(&p.provider, &p.request, cancel, |ev| {
                self.send(rpc::notification("chat/event", json!({ "requestId": id, "event": ev })))
            })
            .await
            .map_err(provider_error)?;
        Ok(json!(out))
    }

    /// Sends a `workspace/progress` notification (indexing status for the client).
    fn progress(&self, v: Value) {
        self.send(rpc::notification("workspace/progress", v));
    }

    async fn open_workspace(&self, p: Value) -> Result<Value, RpcError> {
        let p: OpenParams = params(p)?;
        let watch = p.watch;
        let ws = self.workspace.clone();
        let (edits, data_dir) = (self.edits.clone(), self.data_dir.read().expect("data dir lock").clone());
        let this = self.clone();
        let summary = tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            this.progress(json!({ "phase": "indexing", "files": 0, "parsed": 0, "elapsedMs": 0 }));
            let last = Mutex::new(Instant::now());
            let report = |files: usize, parsed: usize| {
                let mut l = last.lock().expect("progress lock");
                if l.elapsed() >= PROGRESS_INTERVAL {
                    *l = Instant::now();
                    this.progress(
                        json!({ "phase": "indexing", "files": files, "parsed": parsed, "elapsedMs": started.elapsed().as_millis() as u64 }),
                    );
                }
            };
            let mut w = Workspace::open_cached(&p.root, &p.exclude, &report, data_dir.as_deref()).map_err(|e| {
                this.progress(json!({ "phase": "failed", "error": e }));
                RpcError::new(rpc::INVALID_PARAMS, e)
            })?;
            // The project graph is saved per workspace and read back while the files are unchanged.
            if let Some(d) = &data_dir {
                w.graph_file = Some(d.join("graphs").join(format!("{:016x}.json", tools::fingerprint(&w.index.root().to_string_lossy()))));
            }
            log(format_args!("indexed {} files in {}ms", w.index.stats().files, started.elapsed().as_millis()));
            this.progress(json!({ "phase": "graph", "files": w.index.stats().files, "elapsedMs": started.elapsed().as_millis() as u64 }));
            let graph = w.graph().stats();
            this.progress(
                json!({ "phase": "ready", "stats": w.index.stats(), "graph": graph, "elapsedMs": started.elapsed().as_millis() as u64 }),
            );
            let summary = json!(w.summary());
            // Checkpoints (the edit log) are saved per workspace, so undo works after a restart.
            if let Some(d) = data_dir {
                let file = d.join("checkpoints").join(format!("{:016x}.json", tools::fingerprint(&w.index.root().to_string_lossy())));
                let mut log = edits.lock().expect("edit log lock");
                if log.file.as_ref() != Some(&file) {
                    *log = EditLog::open(file);
                }
            }
            *ws.write().expect("workspace lock") = Some(w);
            Ok(summary)
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, format!("indexing failed: {e}")))??;
        if watch {
            self.watch();
        } else {
            // A new workspace without a watcher stops the one of the previous workspace.
            self.watch_gen.fetch_add(1, Ordering::SeqCst);
        }
        Ok(summary)
    }

    pub fn tool_ctx(&self, cancel: CancellationToken) -> Result<Arc<ToolCtx>, RpcError> {
        let root = self
            .workspace
            .read()
            .expect("workspace lock")
            .as_ref()
            .map(|w| w.index.root().to_path_buf())
            .ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open; call workspace/open first"))?;
        Ok(Arc::new(ToolCtx {
            root,
            workspace: self.workspace.clone(),
            cancel,
            seen: self.seen.clone(),
            edits: self.edits.clone(),
            task_id: None,
            allow_outside_edit: self.policy.read().unwrap_or_else(std::sync::PoisonError::into_inner).outside_edits(),
        }))
    }

    /// Direct tool invocation by the client (the user's editor), e.g. for UI actions and tests.
    async fn call_tool(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ToolCallParams = params(p)?;
        let def = tools::find(&p.name).ok_or_else(|| RpcError::new(rpc::METHOD_NOT_FOUND, format!("unknown tool: {}", p.name)))?;
        let cfg = self.policy.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if agent::policy::Policy::new(cfg).decide(def.name, def.permission) == agent::policy::Decision::Deny {
            return Err(RpcError::new(rpc::TOOL_ERROR, format!("{} is refused by the current policy", def.name)));
        }
        let ctx = self.tool_ctx(cancel.child_token())?;
        let input = if p.input.is_null() { json!({}) } else { p.input };
        tools::call(def, ctx, input).await.map_err(|e| {
            let code = if e.kind == tools::ToolErrorKind::Cancelled { rpc::REQUEST_CANCELLED } else { rpc::TOOL_ERROR };
            RpcError::new(code, e.message.clone()).with_data(json!(e))
        })
    }

    /// Sends a request to the client and waits for its response.
    async fn request_client(&self, method: &str, params: Value, cancel: &CancellationToken) -> Result<Value, Value> {
        type OutboundMap = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, Value>>>>>;
        struct OutboundGuard {
            map: OutboundMap,
            key: String,
        }
        impl Drop for OutboundGuard {
            fn drop(&mut self) {
                self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.key);
            }
        }
        let key = format!("srv-{}", self.next_out.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = oneshot::channel();
        self.outbound.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.clone(), tx);
        let _guard = OutboundGuard { map: self.outbound.clone(), key: key.clone() };
        self.send(rpc::request(&key, method, params));
        tokio::select! {
            _ = cancel.cancelled() => Err(json!("cancelled")),
            r = tokio::time::timeout(APPROVAL_TIMEOUT, rx) => match r {
                Ok(Ok(v)) => v,
                _ => Err(json!("no response")),
            },
        }
    }

    fn host(&self) -> Host {
        let out = self.clone();
        let ask = self.clone();
        let asker = self.clone();
        let rpc_srv = self.clone();
        Host {
            providers: self.providers.clone(),
            workspace: self.workspace.clone(),
            seen: self.seen.clone(),
            edits: self.edits.clone(),
            grants: self.grants.clone(),
            store: self.store.read().expect("store lock").clone(),
            emit: Arc::new(move |task, event| out.send(rpc::notification("agent/event", json!({ "taskId": task, "event": event })))),
            mcp: self.mcp.clone(),
            hooks: self.hooks.clone(),
            subagents: self.subagents.clone(),
            steers: self.steers.clone(),
            tool_cancels: self.tool_cancels.clone(),
            plugins: self.plugins.clone(),
            approve: Arc::new(move |req: ApprovalRequest, cancel| {
                let ask = ask.clone();
                Box::pin(async move {
                    // Anything other than an explicit approval counts as a denial.
                    match ask.request_client("agent/requestApproval", json!(req), &cancel).await {
                        Ok(v) => serde_json::from_value::<ApprovalDecision>(v["decision"].clone()).unwrap_or(ApprovalDecision::Deny),
                        Err(_) => ApprovalDecision::Deny,
                    }
                })
            }),
            ask: Arc::new(move |req: AskRequest, cancel| {
                let asker = asker.clone();
                Box::pin(async move {
                    // No answer, or an error, counts as dismissed.
                    let v = asker.request_client("agent/askUser", json!(req), &cancel).await.ok()?;
                    v["answers"].as_object()?;
                    serde_json::from_value(v).ok()
                })
            }),
            client_rpc: Some(Arc::new(move |method: &'static str, params: Value, cancel| {
                let rpc_srv = rpc_srv.clone();
                Box::pin(async move { rpc_srv.request_client(method, params, &cancel).await.ok() })
            })),
        }
    }

    async fn run_agent(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let mut p: RunParams = params(p)?;
        self.remember_policy(p.policy.clone());
        // Assign a task id up front if omitted so follow-ups arriving after `started` serialize
        // behind this run rather than racing on the same record.
        let id = p.task_id.as_deref().filter(|i| agent::store::valid_id(i)).map(str::to_owned).unwrap_or_else(agent::store::new_id);
        p.task_id = Some(id.clone());
        let _slot = self.task_slot(Some(&id), cancel).await?;
        let rec = agent::run(self.host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
        Ok(agent::summary(&rec))
    }

    /// Waits for this task's turn: two runs on one id would lose each other's history and changes.
    /// The entry is dropped as soon as nobody holds or waits for it.
    async fn task_slot(
        &self,
        task_id: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, RpcError> {
        let Some(key) = task_id else { return Ok(None) };
        let lock = {
            let mut slots = self.task_slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.retain(|_, l| Arc::strong_count(l) > 1);
            slots.entry(key.to_owned()).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone()
        };
        tokio::select! {
            _ = cancel.cancelled() => Err(RpcError::new(rpc::REQUEST_CANCELLED, "cancelled")),
            guard = lock.lock_owned() => Ok(Some(guard)),
        }
    }

    async fn best_of(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: agent::BestOfParams = params(p)?;
        agent::best_of(self.host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
    }

    /// Applies (through the edit log, so it can be undone) or discards a kept subagent worktree.
    async fn worktree(&self, apply: bool, p: Value) -> Result<Value, RpcError> {
        let p: NameParams = params(p)?;
        if !agent::team::valid_name(&p.name) {
            return Err(RpcError::new(rpc::INVALID_PARAMS, "invalid worktree name"));
        }
        let ctx = self.tool_ctx(CancellationToken::new())?;
        tokio::task::spawn_blocking(move || {
            let (repo, c) = (ctx.root.clone(), CancellationToken::new());
            if apply {
                let v = agent::team::merge(&ctx, &repo, &p.name, &c)?;
                agent::team::remove(&repo, &p.name, true, true, &c)?;
                Ok(v)
            } else {
                agent::team::remove(&repo, &p.name, true, false, &c).map(|_| json!({ "discarded": p.name }))
            }
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
        .map_err(|e: String| RpcError::new(rpc::TOOL_ERROR, e))
    }

    fn get_task(&self, p: Value) -> Result<Value, RpcError> {
        self.with_record(p, |r| {
            Ok(json!({ "summary": agent::summary(&r), "messages": r.messages, "title": r.title, "checkpoints": agent::session::checkpoints(&r), "forkedFrom": r.forked_from }))
        })
    }

    /// Loads the task named by `{ taskId }` and hands it to `f`.
    fn with_record(&self, p: Value, f: impl FnOnce(agent::store::TaskRecord) -> Result<Value, RpcError>) -> Result<Value, RpcError> {
        let p: TaskIdParams = params(p)?;
        let r =
            self.store.read().expect("store lock").load(&p.task_id).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "unknown task"))?;
        f(r)
    }

    /// `agent/rewind`: cuts the conversation back to before a prompt and, by default, undoes the
    /// edits made since. A file the user changed after the agent's edit is left as is (a conflict).
    async fn rewind(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: CheckpointParams = params(p)?;
        let at = p.checkpoint.ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "checkpoint is required"))?;
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        let store = self.store.read().expect("store lock").clone();
        let mut r = store.load(&p.task_id).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "unknown task"))?;
        let ops = agent::session::cut(&mut r, at).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
        let (mut undone, mut conflicts) = (Vec::new(), Vec::new());
        if p.restore_code.unwrap_or(true) && !ops.is_empty() {
            let ctx = self.tool_ctx(CancellationToken::new())?;
            let list = ops.clone();
            let results = tokio::task::spawn_blocking(move || list.iter().map(|op| (*op, tools::undo(&ctx, *op))).collect::<Vec<_>>())
                .await
                .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?;
            for (op, res) in results {
                match res {
                    Ok(v) => {
                        undone.push(op);
                        conflicts.extend(v["conflicts"].as_array().cloned().unwrap_or_default());
                    }
                    // Already undone by hand, or too old: nothing more to do for it.
                    Err(e) => conflicts.push(json!({ "operation": op, "reason": e.message })),
                }
            }
        }
        store.save(&r).map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?;
        Ok(
            json!({ "taskId": r.id, "checkpoint": at, "messages": r.messages.len(), "undone": undone, "conflicts": conflicts, "text": r.final_text }),
        )
    }

    /// `timeline/tasks`, `timeline/list`, `timeline/diff`, and `timeline/restore` on the workspace's
    /// timeline (`agent::timeline`). A restore waits until no task runs, then reindexes.
    async fn timeline(&self, method: &str, p: Value) -> Result<Value, RpcError> {
        use agent::timeline::{KEEP_TASKS, Timeline};
        let root = self.root().ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open"))?;
        let bad = |e: String| RpcError::new(rpc::INVALID_PARAMS, e);
        let run = |f: Box<dyn FnOnce(Timeline) -> Result<Value, String> + Send>| async move {
            tokio::task::spawn_blocking(move || f(Timeline::open(&root)?))
                .await
                .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
                .map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
        };
        if method == "timeline/tasks" {
            return run(Box::new(|t| t.tasks().map(|l| json!({ "tasks": l, "keep": KEEP_TASKS })))).await;
        }
        let p: TimelineParams = params(p)?;
        let snapshot = || p.snapshot.clone().ok_or_else(|| bad("snapshot is required".into()));
        match method {
            "timeline/list" => {
                let id = p.task_id.clone();
                run(Box::new(move |t| t.list(&id).map(|s| json!({ "taskId": id, "snapshots": s, "keep": KEEP_TASKS })))).await
            }
            "timeline/diff" => {
                let (id, snap, against) = (p.task_id.clone(), snapshot()?, p.against.clone());
                run(Box::new(move |t| t.diff(&id, &snap, against.as_deref()))).await
            }
            "timeline/restore" => {
                let (id, snap) = (p.task_id.clone(), snapshot()?);
                if !self.steers.lock().expect("steers lock").is_empty() {
                    return Err(RpcError::new(rpc::INVALID_REQUEST, "a task is running; stop it before restoring a snapshot"));
                }
                let out = run(Box::new(move |t| t.restore(&id, &snap))).await?;
                // Files changed under the tools: re-read them before any edit, and reindex.
                self.seen.lock().expect("seen lock").clear();
                self.refresh_workspace().await?;
                Ok(out)
            }
            m => Err(RpcError::new(rpc::METHOD_NOT_FOUND, format!("unknown method: {m}"))),
        }
    }

    /// `agent/export { taskId, path?, from?, to? }`: those turns of the task as one HTML file →
    /// `{ taskId, path, bytes, from, to, turns }`.
    async fn export(&self, p: Value) -> Result<Value, RpcError> {
        let p: ExportParams = params(p)?;
        let rec = self.store.read().expect("store lock").load(&p.task_id).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, NOT_SAVED))?;
        let (root, edits) = (self.root(), self.edits.clone());
        let range = agent::export::Range { from: p.from, to: p.to };
        let (path, bytes, span) = tokio::task::spawn_blocking(move || {
            let log = edits.lock().expect("edit log lock");
            agent::export::export_task(&rec, &log, root.as_deref(), p.path.as_deref(), range)
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
        .map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
        Ok(json!({ "taskId": p.task_id, "path": path, "bytes": bytes, "from": span.from, "to": span.to, "turns": span.total }))
    }

    /// `tools/approvals { policy }`: every tool (cortex's own and each running MCP server's) with
    /// what that policy and this session's approvals decide → `{ tools, servers }`.
    async fn approvals(&self, p: Value) -> Result<Value, RpcError> {
        let p: ApprovalParams = params(p)?;
        self.remember_policy(p.policy.clone());
        if self.mcp.read().await.needs_start() {
            self.mcp.write().await.ensure_started().await;
        }
        let mcp = self.mcp.read().await.tools();
        let grants = self.grants.lock().expect("grants lock").clone();
        Ok(json!(agent::approvals::list(&p.policy, &grants, &mcp)))
    }

    /// `agent/turns { taskId }`: the turns an export can start and end at → `{ taskId, turns: Turn[] }`.
    fn turns(&self, p: Value) -> Result<Value, RpcError> {
        let p: ExportParams = params(p)?;
        let rec = self.store.read().expect("store lock").load(&p.task_id).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, NOT_SAVED))?;
        Ok(json!({ "taskId": p.task_id, "turns": agent::export::turns(&rec) }))
    }

    /// `memory/search { query, limit? }` and `memory/forget { id }` on the workspace memory.
    fn memory(&self, method: &str, p: Value) -> Result<Value, RpcError> {
        let p: MemoryParams = params(p)?;
        let root = self.root().ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open"))?;
        let data = self.data_dir.read().expect("data dir lock").clone();
        let bad = |m: &str| RpcError::new(rpc::INVALID_PARAMS, m);
        if method == "memory/search" {
            let q = p.query.filter(|q| !q.trim().is_empty()).ok_or_else(|| bad("query is required"))?;
            return Ok(agent::recall::recall(data.as_deref(), &root, &q, p.limit.unwrap_or(10).clamp(1, 50)));
        }
        let id = p.id.ok_or_else(|| bad("id is required"))?;
        let d = data.ok_or_else(|| bad("no data folder"))?;
        let removed =
            agent::recall::forget(&agent::recall::file(&d, &root), &id).map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?;
        Ok(json!({ "removed": removed }))
    }

    /// `mcp/authorize`: the OAuth sign-in for a remote server. The client opens the sign-in page
    /// (`mcp/openUrl`), keeps the tokens it gets in `mcp/tokens`, and sends them back with
    /// `mcp/configure` from then on. Returns the server status.
    async fn mcp_authorize(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: ServerNameParams = params(p)?;
        let (url, hint) = self.mcp.read().await.auth_target(&p.server).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
        let (me, server) = (self.clone(), p.server.clone());
        let open: crate::oauth::Opener = Arc::new(move |u: String| {
            let (me, server) = (me.clone(), server.clone());
            Box::pin(async move {
                // The link also goes out as a notification, for a client that shows it rather than opening it.
                me.send(rpc::notification("mcp/authorizeUrl", json!({ "server": server, "url": u })));
                let never = CancellationToken::new();
                let ask = me.request_client("mcp/openUrl", json!({ "server": server, "url": u }), &never);
                let _ = tokio::time::timeout(std::time::Duration::from_secs(15), ask).await;
            })
        });
        let tokens = crate::oauth::sign_in(&url, hint.as_deref(), open, cancel).await.map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))?;
        self.mcp.write().await.install_tokens(&p.server, tokens).await.map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))?;
        Ok(self.mcp.read().await.status())
    }

    /// The plugin and marketplace methods: git clones and copies, on a blocking thread.
    async fn plugin_op(&self, method: &str, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: PluginOpParams = if p.is_null() { PluginOpParams::default() } else { params(p)? };
        let home = agent::plugins::home().ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "no home folder"))?;
        let (root, method, cancel) = (self.root(), method.to_owned(), cancel.clone());
        let need = |v: Option<String>, what: &str| v.filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("{what} is required"));
        tokio::task::spawn_blocking(move || -> Result<Value, String> {
            use agent::marketplace as m;
            let scope = p.scope.clone().unwrap_or_default();
            match method.as_str() {
                "plugins/marketplaces" => Ok(json!(m::list(&home))),
                "plugins/marketplaceAdd" => m::add(&home, &need(p.source, "source")?, &cancel).map(|v| json!(v)),
                "plugins/marketplaceUpdate" => m::update(&home, &need(p.name, "name")?, &cancel).map(|v| json!(v)),
                "plugins/marketplaceRemove" => m::remove(&home, &need(p.name, "name")?).map(|_| json!({ "removed": true })),
                "plugins/install" => m::install(&home, root.as_deref(), &need(p.spec, "spec")?, &scope, p.force, &cancel),
                "plugins/uninstall" => {
                    m::uninstall(&home, root.as_deref(), &need(p.name, "name")?, &scope).map(|_| json!({ "removed": true }))
                }
                "plugins/update" => m::update_plugin(&home, root.as_deref(), &need(p.name, "name")?, &scope, &cancel),
                other => Err(format!("unknown method: {other}")),
            }
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
        .map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))
    }

    /// `agent/compact`: compresses a saved conversation now, between runs.
    async fn compact_task(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: TaskIdParams = params(p)?;
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        let store = self.store.read().expect("store lock").clone();
        let mut r = store.load(&p.task_id).ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "unknown task"))?;
        let out = agent::session::compact_record(&mut r);
        store.save(&r).map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?;
        Ok(out)
    }

    fn list_edits(&self) -> Value {
        let log = self.edits.lock().expect("edit log lock");
        json!(
            log.operations
                .iter()
                .rev()
                .take(200)
                .map(|o| json!({
                    "id": o.id, "tool": o.tool, "taskId": o.task_id, "undone": o.undone,
                    "files": o.changes.iter().map(|c| json!({ "path": c.path, "diff": c.diff })).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        )
    }

    fn root(&self) -> Option<PathBuf> {
        self.workspace.read().expect("workspace lock").as_ref().map(|w| w.index.root().to_path_buf())
    }

    /// `ports/list` and `ports/stop` (`{ pid }`): they run `lsof`/`ps`, and a stop waits for the process.
    async fn ports(&self, method: &str, p: Value) -> Result<Value, RpcError> {
        let root = self.root();
        let pid = if method == "ports/stop" { Some(params::<PortStopParams>(p)?.pid) } else { None };
        let job = tokio::task::spawn_blocking(move || match pid {
            Some(pid) => crate::ports::stop(pid, root.as_deref()).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e)),
            None => Ok(crate::ports::list(root.as_deref())),
        });
        job.await.map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
    }

    /// User hooks always apply; workspace hooks (`.anvil/hooks.json`) only in a trusted workspace.
    fn configure_hooks(&self, p: Value) -> Result<Value, RpcError> {
        let p: HooksParams = params(p)?;
        // Hooks from the user's own settings are trusted: they may approve a call.
        let mut all: Vec<hooks::Hook> = p.hooks.into_iter().map(|h| hooks::Hook { trusted: true, ..h }).collect();
        let mut workspace = 0;
        if p.workspace_trusted {
            workspace += p.workspace_setting_hooks.len();
            all.extend(p.workspace_setting_hooks);
        }
        if p.workspace_trusted {
            if let Some(root) = self.root() {
                let ws = hooks::load_workspace(&root).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
                workspace += ws.len();
                all.extend(ws);
            }
        }
        hooks::validate(&all).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?;
        let total = all.len();
        *self.hooks.write().expect("hooks lock") = all;
        Ok(json!({ "hooks": total, "workspaceHooks": workspace }))
    }

    async fn run_claude(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: crate::claude_cli::Params = params(p)?;
        // Claude Code edits the same workspace and records changes under the same task id.
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        crate::claude_cli::run(self.cli_host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
    }

    async fn run_agy(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: crate::agy_cli::Params = params(p)?;
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        crate::agy_cli::run(self.cli_host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
    }

    async fn run_codex(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: crate::codex_cli::Params = params(p)?;
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        crate::codex_cli::run(self.cli_host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
    }

    async fn run_grok(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: crate::grok_cli::Params = params(p)?;
        let _slot = self.task_slot(Some(&p.task_id), cancel).await?;
        crate::grok_cli::run(self.cli_host(), p, cancel.clone()).await.map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))
    }

    /// What a CLI engine (Claude Code, Antigravity) needs from the server.
    fn cli_host(&self) -> crate::cli_common::Host {
        let out = self.clone();
        let agent_host = self.host();
        crate::cli_common::Host {
            workspace: self.workspace.clone(),
            store: self.store.read().expect("store lock").clone(),
            edits: self.edits.clone(),
            seen: self.seen.clone(),
            emit: Arc::new(move |task, event| out.send(rpc::notification("agent/event", json!({ "taskId": task, "event": event })))),
            steers: self.steers.clone(),
            approve: agent_host.approve,
            ask: agent_host.ask,
            tool_cancels: self.tool_cancels.clone(),
        }
    }

    /// The servers other tools set up (`import`), then the workspace's `.cortex/mcp.json`, then the
    /// client's own `servers`: a later one wins for a name. `disabled` names are not started.
    fn mcp_servers(
        &self,
        p: &McpParams,
    ) -> Result<(std::collections::BTreeMap<String, mcp::ServerConfig>, Option<crate::mcp_import::Imported>), RpcError> {
        if let Some(bad) = p.import.iter().flatten().find(|s| !crate::mcp_import::SOURCES.contains(&s.as_str())) {
            return Err(RpcError::new(
                rpc::INVALID_PARAMS,
                format!("unknown import source '{bad}' (use {})", crate::mcp_import::SOURCES.join(", ")),
            ));
        }
        let root = self.root();
        let fill = p.import.is_none();
        let sources: Vec<String> = p.import.clone().unwrap_or_else(|| crate::mcp_import::SOURCES.iter().map(|s| s.to_string()).collect());
        let mut imported = (!sources.is_empty()).then(|| {
            let env = crate::mcp_import::Env::current(home_dir().unwrap_or_default(), root.clone(), p.workspace_trusted);
            crate::mcp_import::import(&sources, &env, &crate::mcp_import::read_file)
        });
        let mut servers = if fill { Default::default() } else { imported.as_ref().map(|i| i.servers.clone()).unwrap_or_default() };
        if p.workspace_trusted {
            if let Some(r) = &root {
                servers.extend(mcp::load_workspace(r).map_err(|e| RpcError::new(rpc::INVALID_PARAMS, e))?);
            }
        }
        servers.extend(p.servers.clone());
        if let (true, Some(i)) = (fill, imported.as_mut()) {
            // Only what the client lacks: a name it does not have, and not the same command or URL
            // under another name.
            let same = |a: &mcp::ServerConfig, b: &mcp::ServerConfig| match (
                crate::mcp_import::server_fingerprint(a),
                crate::mcp_import::server_fingerprint(b),
            ) {
                (Some(fa), Some(fb)) => fa == fb,
                _ => (a.command.trim(), &a.args, &a.url) == (b.command.trim(), &b.args, &b.url),
            };
            let added: Vec<String> = i
                .servers
                .keys()
                .filter(|n| !servers.contains_key(*n) && !servers.values().any(|s| same(s, &i.servers[*n])))
                .cloned()
                .collect();
            for n in &added {
                servers.insert(n.clone(), i.servers[n].clone());
            }
            i.origins.retain(|n, _| added.contains(n));
            i.servers.retain(|n, _| added.contains(n));
        }
        for name in &p.disabled {
            if let Some(s) = servers.get_mut(name) {
                s.disabled = true;
            }
        }
        Ok((servers, imported))
    }

    async fn configure_mcp(&self, p: Value) -> Result<Value, RpcError> {
        let p: McpParams = params(p)?;
        let (servers, imported) = self.mcp_servers(&p)?;
        // Keep Antigravity's mcp_config.json disabled flags in sync when an existing config is present.
        if home_dir().is_some_and(|h| h.join(".gemini").join("config").join("mcp_config.json").is_file()) {
            let mut off: Vec<String> = p.disabled.clone();
            for (name, cfg) in &servers {
                if cfg.disabled && !off.contains(name) {
                    off.push(name.clone());
                }
            }
            crate::cli_common::sync_agy_mcp(true, &off, false);
        }
        let mut m = self.mcp.write().await;
        m.configure_with(servers, self.root(), p.lazy).await;
        let mut status = m.status();
        if let Some(i) = imported {
            status["imported"] = json!({ "origins": i.origins, "notes": i.notes });
        }
        drop(m);
        self.ensure_mcp_reaper();
        Ok(status)
    }

    async fn start_mcp(&self, p: Value) -> Result<Value, RpcError> {
        let p: ServerNameParams = params(p)?;
        let mut m = self.mcp.write().await;
        m.start_server(&p.server).await.map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))?;
        let status = m.status();
        drop(m);
        self.ensure_mcp_reaper();
        Ok(status)
    }

    fn ensure_mcp_reaper(&self) {
        // One idle reaper task per Server instance; weak refs let test servers drop cleanly.
        if Arc::weak_count(&self.mcp) > 0 {
            return;
        }
        let mcp = Arc::downgrade(&self.mcp);
        let inflight = Arc::downgrade(&self.inflight);
        let shutting_down = Arc::downgrade(&self.shutting_down);
        tokio::spawn(async move {
            const IDLE_CHECK: std::time::Duration = std::time::Duration::from_secs(60);
            const MAX_MCP_IDLE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
            loop {
                tokio::time::sleep(IDLE_CHECK).await;
                let (Some(mcp), Some(inflight), Some(shutting_down)) = (mcp.upgrade(), inflight.upgrade(), shutting_down.upgrade()) else {
                    return;
                };
                if shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                let busy = !inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty();
                if busy {
                    mcp.read().await.touch();
                    continue;
                }
                let n = mcp.write().await.reap_idle(MAX_MCP_IDLE);
                if n > 0 {
                    log(format_args!("reaped {n} idle stdio MCP server(s) back to standby"));
                }
            }
        });
    }

    /// `mcp/discover`: what `mcp/configure` with the same params would start, without starting it.
    /// Commands and URLs only: env values and headers (tokens) stay out.
    fn discover_mcp(&self, p: Value) -> Result<Value, RpcError> {
        let p: McpParams = params(p)?;
        let (servers, imported) = self.mcp_servers(&p)?;
        let origins = imported.as_ref().map(|i| i.origins.clone()).unwrap_or_default();
        let list: Vec<Value> = servers
            .iter()
            .map(|(name, s)| {
                let origin = if p.servers.contains_key(name) {
                    "cortex settings".to_owned()
                } else {
                    origins.get(name).cloned().unwrap_or_else(|| "cortex (.cortex/mcp.json)".into())
                };
                json!({
                    "name": name,
                    "origin": origin,
                    "type": s.transport.clone().unwrap_or_else(|| if s.command.trim().is_empty() { "http".into() } else { "stdio".into() }),
                    "command": s.command,
                    "args": s.args,
                    "url": s.url,
                    "disabled": s.disabled,
                })
            })
            .collect();
        Ok(json!({ "servers": list, "notes": imported.map(|i| i.notes).unwrap_or_default() }))
    }

    /// `docs/add`: crawls and indexes a docs site, with `docs/progress` notifications as pages come in.
    async fn docs_add(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: DocsAddParams = params(p)?;
        let data = self
            .data_dir
            .read()
            .expect("data dir lock")
            .clone()
            .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, "no data folder: the client sends dataDir in initialize"))?;
        let out = self.out.clone();
        let name = p.name.clone();
        let embed = p.embeddings.filter(|e| e.resolve().is_ok());
        crate::docs::add(
            &self.providers,
            embed.as_ref(),
            &data,
            &p.name,
            &p.url,
            p.max_pages.unwrap_or(crate::docs::DEFAULT_PAGES),
            cancel,
            |done, total| {
                let _ = out.send(rpc::notification("docs/progress", json!({ "name": name, "pages": done, "total": total })));
            },
        )
        .await
        .map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))
    }

    /// `mcp/getPrompt`: a server's prompt template, filled in, as text for the chat input.
    async fn mcp_prompt(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: McpPromptParams = params(p)?;
        if self.mcp.read().await.client(&p.server).is_none() {
            let _ = self.mcp.write().await.start_server(&p.server).await;
        } else {
            self.mcp.read().await.touch();
        }
        let c = self
            .mcp
            .read()
            .await
            .client(&p.server)
            .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, format!("MCP server '{}' is not running", p.server)))?;
        let text = c.get_prompt(&p.name, &p.arguments, cancel).await.map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))?;
        Ok(json!({ "text": text }))
    }

    /// `mcp/readResource`: the text of a server's resource, for a message's context.
    async fn mcp_resource(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: McpResourceParams = params(p)?;
        if self.mcp.read().await.client(&p.server).is_none() {
            let _ = self.mcp.write().await.start_server(&p.server).await;
        } else {
            self.mcp.read().await.touch();
        }
        let c = self
            .mcp
            .read()
            .await
            .client(&p.server)
            .ok_or_else(|| RpcError::new(rpc::INVALID_PARAMS, format!("MCP server '{}' is not running", p.server)))?;
        let text = c.read_resource(&p.uri, cancel).await.map_err(|e| RpcError::new(rpc::TOOL_ERROR, e))?;
        Ok(json!({ "text": text }))
    }

    fn list_skills(&self) -> Value {
        json!(skills::load(self.content_root().as_deref(), &skills::user_dirs(), &self.plugin_dirs()))
    }

    /// Every plugin found on this machine and in the workspace, with the client's settings applied.
    fn list_plugins(&self) -> Vec<plugins::Plugin> {
        let s = self.plugins.read().expect("plugins lock").clone();
        plugins::load(self.root().as_deref(), plugins::home().as_deref(), &s.dirs, &s.disabled)
    }

    /// `(name, path)` of the enabled plugins, for the skill, command, and agent loaders.
    fn plugin_dirs(&self) -> Vec<(String, PathBuf)> {
        plugins::enabled_dirs(&self.list_plugins(), self.plugins.read().expect("plugins lock").workspace_trusted)
    }

    /// The workspace, for loading its own skills, commands, and agents: only when it is trusted
    /// (`plugins/configure { workspaceTrusted }`), since a cloned repository can ship them.
    fn content_root(&self) -> Option<PathBuf> {
        self.root().filter(|_| self.plugins.read().expect("plugins lock").workspace_trusted)
    }

    /// `plugins/configure`: extra plugin folders and names to turn off. Returns the resulting list.
    fn configure_plugins(&self, p: Value) -> Result<Value, RpcError> {
        let s: plugins::Settings = params(p)?;
        if s.dirs.iter().any(|d| !d.is_absolute()) {
            return Err(RpcError::new(rpc::INVALID_PARAMS, "plugin folders must be absolute paths"));
        }
        *self.plugins.write().expect("plugins lock") = s;
        let list = self.list_plugins();
        Ok(json!({ "plugins": list.len(), "enabled": list.iter().filter(|p| p.enabled).count() }))
    }

    async fn settle(&self, keep: bool, p: Value) -> Result<Value, RpcError> {
        let p: PathsParams = params(p)?;
        let ctx = self.tool_ctx(CancellationToken::new())?;
        tokio::task::spawn_blocking(move || {
            let task = p.task_id.as_deref();
            if keep {
                Ok(json!({ "kept": tools::keep(&ctx, p.paths.as_deref(), task) }))
            } else {
                tools::revert(&ctx, p.paths.as_deref(), task)
            }
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
        .map_err(|e| RpcError::new(rpc::TOOL_ERROR, e.message.clone()).with_data(json!(e)))
    }

    async fn undo(&self, p: Value) -> Result<Value, RpcError> {
        let p: UndoParams = params(p)?;
        let ctx = self.tool_ctx(CancellationToken::new())?;
        tokio::task::spawn_blocking(move || tools::undo(&ctx, p.operation))
            .await
            .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, e.to_string()))?
            .map_err(|e| RpcError::new(rpc::TOOL_ERROR, e.message.clone()).with_data(json!(e)))
    }

    async fn refresh_workspace(&self) -> Result<Value, RpcError> {
        let ws = self.workspace.clone();
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = ws.write().expect("workspace lock");
            let w = guard.as_mut().ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open; call workspace/open first"))?;
            this.progress(json!({ "phase": "indexing", "files": 0, "parsed": 0, "elapsedMs": 0 }));
            let started = Instant::now();
            w.refresh();
            let graph = w.graph().stats();
            this.progress(
                json!({ "phase": "ready", "stats": w.index.stats(), "graph": graph, "elapsedMs": started.elapsed().as_millis() as u64 }),
            );
            Ok(json!(w.summary()))
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, format!("workspace task failed: {e}")))?
    }

    async fn with_workspace(&self, f: impl FnOnce(&Workspace) -> Result<Value, RpcError> + Send + 'static) -> Result<Value, RpcError> {
        let ws = self.workspace.clone();
        tokio::task::spawn_blocking(move || {
            let guard = ws.read().expect("workspace lock");
            let w = guard.as_ref().ok_or_else(|| RpcError::new(rpc::NO_WORKSPACE, "no workspace is open; call workspace/open first"))?;
            f(w)
        })
        .await
        .map_err(|e| RpcError::new(rpc::INTERNAL_ERROR, format!("workspace task failed: {e}")))?
    }

    async fn retrieve(&self, p: Value) -> Result<Value, RpcError> {
        let p: RetrieveParams = params(p)?;
        self.with_workspace(move |w| {
            let budget = p.budget_tokens.unwrap_or(retrieve::DEFAULT_BUDGET_TOKENS).clamp(1, MAX_RETRIEVE_BUDGET);
            let r = retrieve::retrieve(&w.index, &p.query, &retrieve::Options { budget_tokens: budget, focus_paths: &p.focus_paths });
            Ok(json!({ "retrieval": r, "instructions": w.instructions }))
        })
        .await
    }

    /// `provider/complete`: one model call with no tools (commit messages and other short texts).
    async fn complete(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: CompleteParams = params(p)?;
        let prompt = p.prompt.trim();
        if prompt.is_empty() || prompt.chars().count() > MAX_REFINE_CHARS {
            return Err(RpcError::new(rpc::INVALID_PARAMS, format!("prompt must be 1..={MAX_REFINE_CHARS} characters")));
        }
        if let Some(provider) = p.provider {
            let req = ChatRequest {
                system: p.system.filter(|s| !s.trim().is_empty()),
                messages: vec![Message { role: Role::User, content: vec![ContentPart::Text { text: prompt.to_owned() }] }],
                tools: Vec::new(),
                max_tokens: Some(p.max_tokens.unwrap_or(1024).clamp(16, 8192)),
                temperature: None,
                context_window: None,
                effort: None,
                session_id: None,
            };
            let out = self.providers.stream_chat(&provider, &req, cancel, |_| {}).await.map_err(provider_error)?;
            if out.text.trim().is_empty() {
                return Err(RpcError::new(rpc::INTERNAL_ERROR, "the model returned no text"));
            }
            return Ok(json!({ "text": out.text.trim(), "usage": out.usage }));
        }
        if let Some(fb) = p.cli_fallback {
            let (text, _model) = crate::cli_common::complete_cli(&fb, p.system.as_deref(), prompt, cancel)
                .await
                .map_err(|e| RpcError::new(rpc::PROVIDER_ERROR, e))?;
            if text.trim().is_empty() {
                return Err(RpcError::new(rpc::INTERNAL_ERROR, "the model returned no text"));
            }
            return Ok(json!({ "text": text.trim(), "usage": { "inputTokens": null, "outputTokens": null } }));
        }
        Err(RpcError::new(rpc::INVALID_PARAMS, "no model configured: provide provider or cliFallback"))
    }

    /// `prompt/refine`: one model call that rewrites the user's prompt as a senior developer, using only the project's technology stack.
    async fn refine(&self, p: Value, cancel: &CancellationToken) -> Result<Value, RpcError> {
        let p: RefineParams = params(p)?;
        let text = p.prompt.trim().to_owned();
        if text.is_empty() || text.chars().count() > MAX_REFINE_CHARS {
            return Err(RpcError::new(rpc::INVALID_PARAMS, format!("prompt must be 1..={MAX_REFINE_CHARS} characters")));
        }
        let kind = agent::prompt::classify(&text);
        let chosen = refine_provider(&p.routes, p.provider.as_ref(), kind);
        if chosen.is_none() && p.cli_fallback.is_none() {
            return Err(RpcError::new(rpc::INVALID_PARAMS, "no model to refine with: pick a provider model or add a cortex.routing entry"));
        }
        let tech = {
            let guard = self.workspace.read().expect("workspace lock");
            guard.as_ref().map(|w| tech_stack_context(&w.project)).unwrap_or_default()
        };
        let user = if tech.is_empty() {
            format!("<request>\n{text}\n</request>")
        } else {
            format!("Project technology stack:\n<tech_stack>\n{tech}\n</tech_stack>\n\n<request>\n{text}\n</request>")
        };
        if let Some((provider, routed)) = chosen {
            let req = ChatRequest {
                system: Some(REFINE_SYSTEM.into()),
                messages: vec![Message { role: Role::User, content: vec![ContentPart::Text { text: user }] }],
                tools: Vec::new(),
                max_tokens: Some(4096),
                temperature: Some(0.2),
                context_window: None,
                effort: None,
                session_id: None,
            };
            let out = self.providers.stream_chat(&provider, &req, cancel, |_| {}).await.map_err(provider_error)?;
            let refined = clean_refined(&out.text);
            if refined.is_empty() {
                return Err(RpcError::new(rpc::INTERNAL_ERROR, "the model returned no text"));
            }
            return Ok(json!({ "text": refined, "kind": kind, "model": provider.model, "routed": routed, "usage": out.usage }));
        }
        let fb = p.cli_fallback.expect("checked above");
        let (raw_out, model) = crate::cli_common::complete_cli(&fb, Some(REFINE_SYSTEM), &user, cancel)
            .await
            .map_err(|e| RpcError::new(rpc::PROVIDER_ERROR, e))?;
        let refined = clean_refined(&raw_out);
        if refined.is_empty() {
            return Err(RpcError::new(rpc::INTERNAL_ERROR, "the model returned no text"));
        }
        Ok(
            json!({ "text": refined, "kind": kind, "model": model, "routed": false, "usage": { "inputTokens": null, "outputTokens": null } }),
        )
    }

    pub fn cancel_all(&self) {
        self.inflight.lock().expect("inflight lock").values().for_each(CancellationToken::cancel);
    }

    /// Notes the tasks running now (they are interrupted, not cancelled by the user), then cancels
    /// all work. VS Code sends `shutdown` or closes stdin when it reloads or quits.
    fn stop_for_exit(&self) {
        let ids = self.store.read().expect("store lock").active_ids();
        let mut stopped = self.interrupted.lock().expect("interrupted lock");
        for id in ids {
            if !stopped.contains(&id) {
                stopped.push(id);
            }
        }
        drop(stopped);
        self.cancel_all();
    }

    /// Cancels outstanding work and waits for every task to send its final reply. The tasks that
    /// were running are saved as `interrupted`, so the client can continue them after a restart.
    pub async fn drain(&self) {
        self.stop_for_exit();
        self.tasks.close();
        self.tasks.wait().await;
        self.mcp.write().await.shutdown();
        let ids = std::mem::take(&mut *self.interrupted.lock().expect("interrupted lock"));
        let n = self.store.read().expect("store lock").interrupt(&ids);
        if n > 0 {
            log(format_args!("saved {n} running tasks as interrupted"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        Server::new(tx).unwrap()
    }

    #[tokio::test]
    async fn runs_that_share_a_task_id_wait_for_each_other() {
        let s = server();
        let c = CancellationToken::new();
        let first = s.task_slot(Some("t1"), &c).await.unwrap().unwrap();
        let waiter = {
            let s = s.clone();
            let c = c.clone();
            tokio::spawn(async move {
                let _slot = s.task_slot(Some("t1"), &c).await.unwrap();
                true
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!waiter.is_finished(), "a second run on the same task must wait, not rewrite the record");
        drop(first);
        assert!(waiter.await.unwrap(), "it starts once the first run is done");
        // A different task never waits for this one.
        let a = s.task_slot(Some("t2"), &c).await.unwrap().unwrap();
        let other = tokio::time::timeout(std::time::Duration::from_secs(1), s.task_slot(Some("t3"), &c)).await;
        assert!(other.is_ok_and(|g| g.is_ok_and(|opt| opt.is_some())));
        drop(a);
        // Slots are dropped on the next acquisition, so the map never grows with old task ids.
        let _fresh = s.task_slot(Some("t4"), &c).await.unwrap().unwrap();
        let keys: Vec<String> = s.task_slots.lock().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["t4"], "stale slots are pruned");
    }

    #[tokio::test]
    async fn a_run_without_a_task_id_takes_no_slot() {
        let s = server();
        let c = CancellationToken::new();
        assert!(s.task_slot(None, &c).await.unwrap().is_none());
        assert!(s.task_slots.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cancelling_a_waiting_task_slot_returns_immediately() {
        let s = server();
        let c1 = CancellationToken::new();
        let c2 = CancellationToken::new();
        let _first = s.task_slot(Some("t1"), &c1).await.unwrap().unwrap();
        let c2_cancel = c2.clone();
        let waiter = {
            let s = s.clone();
            tokio::spawn(async move { s.task_slot(Some("t1"), &c2).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        c2_cancel.cancel();
        let res = tokio::time::timeout(std::time::Duration::from_secs(1), waiter).await.unwrap().unwrap();
        assert!(res.is_err(), "cancelled waiter should fail instead of hanging");
    }
}
