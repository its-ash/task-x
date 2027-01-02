//! The agent loop: enriched request → model → tool calls (policy-checked, approved, executed) →
//! results back to the model → … until the model finishes or a limit stops it.

pub mod activity;
pub mod agents;
pub mod approvals;
pub mod compact;
pub mod cost;
pub mod export;
pub mod hooks;
mod jobs;
pub mod marketplace;
pub mod plugins;
pub mod policy;
pub mod prompt;
pub mod recall;
pub mod session;
pub mod skills;
pub mod store;
pub mod team;
pub mod timeline;
pub mod wakeup;

use crate::context::Workspace;
use crate::errors;
use crate::mcp;
use crate::provider::{
    ChatRequest, ContentPart, ErrorKind, Message, ProviderConfig, ProviderError, Providers, Role, StreamEvent, ToolCall, Usage,
    repair_history,
};
use crate::tools::{self, EditLog, Permission, ToolCtx, ToolErrorKind};
use futures_util::StreamExt;
use futures_util::future::{BoxFuture, join_all};
use futures_util::stream::FuturesUnordered;
use policy::{Decision, Mode, Policy, PolicyConfig};
use prompt::{EditorContext, Enriched, Inputs};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use store::{Status, Store, TaskRecord, ValidationRun};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, instrument, warn};

const MAX_HISTORY_RESULT_CHARS: usize = 16_000;
/// Tool output sent to the client for display (the model gets `MAX_HISTORY_RESULT_CHARS`).
const MAX_EVENT_OUTPUT_CHARS: usize = 120_000;
const PROVIDER_RETRIES: u32 = 3;
const MAX_IDENTICAL_FAILURES: u32 = 2;
const STUCK_ROUNDS: u32 = 3;
const HOUSEKEEPING_TOOLS: &[&str] = &["remember", "todo_write"];
const INDEX_QUERIES: &[&str] = &[
    "search_context",
    "change_impact",
    "search_text",
    "search_regex",
    "multi_search",
    "find_references",
    "explore_code",
    "search_files_by_content",
];
const VALIDATION_TOOLS: &[&str] = &["run_tests", "check_build", "run_linter", "format_code", "get_diagnostics"];
/// A command still running after this long stops holding the loop: it continues in the background
/// and its output arrives as a message. Long typechecks, builds, and installs would otherwise block
/// every other tool call for minutes while the chat shows only "Running…".
const COMMAND_HANDOFF: Duration = Duration::from_secs(2);
/// How often a reply with no text and no tool call is answered with `EMPTY_ANSWER_NUDGE`.
const MAX_EMPTY_ANSWERS: u32 = 2;
/// Replies cut off at the output limit that the agent recovers from per task: unreadable tool
/// calls sent again, and answers continued. Past it, the task stops with the error.
const MAX_CUT_OFFS: u32 = 3;
const BAD_TOOL_CALL_NUDGE: &str = "Your last tool call could not be read: its arguments were cut off (the reply reached the output limit) or were not valid JSON, so it did not run. Send it again. If it carried a large edit or file, split the work into several smaller calls.";
/// The prompt that continues an interrupted task (`agent/run` with its `taskId` and an empty prompt).
const RESUME_PROMPT: &str = "The run was interrupted before you finished (the editor reloaded or the runtime stopped). Continue the task where you stopped: check what is already done, then finish the rest.";
const CONTINUE_NUDGE: &str =
    "Your reply stopped at the output limit. Continue exactly where it stopped, without repeating what you already wrote.";
/// How often a stop hook may send the agent back to work in one run (a hook that always blocks
/// would otherwise keep the task going until a limit stops it).
const MAX_STOP_BLOCKS: u32 = 3;
const EMPTY_ANSWER_NUDGE: &str = "Your last reply had no text. Write your answer to the request now, as plain text in your reply (not only in your reasoning). If you need more information, call a tool.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatMode {
    /// Answer questions with read-only tools.
    Ask,
    /// Investigate with read-only tools and produce an implementation plan.
    Plan,
    /// Make changes: edit files and run commands, as the permission policy allows.
    #[default]
    Agent,
    /// Lead a team: plan the work as a dependency graph and run subagents in parallel.
    Team,
}

impl ChatMode {
    fn guidance(self) -> &'static str {
        match self {
            Self::Ask => {
                "Mode: ASK. Answer the user's question. Use read-only tools to look at the code and cite files with line numbers. You cannot edit files in this mode; if changes are needed, describe them and suggest switching to Agent mode."
            }
            Self::Plan => {
                "Mode: PLAN. Investigate with read-only tools, then write an implementation plan: goal, files to change (paths), ordered steps with the specific edits, risks, and how to validate. Do not edit files; the user will run the plan in Agent mode."
            }
            Self::Agent => {
                "Mode: AGENT. Carry out the request: inspect the code, make the edits with the edit tools, then validate with the project's commands. Keep changes minimal and focused."
            }
            Self::Team => {
                "Mode: TEAM. You lead subagents that work at the same time, each writer in its own git worktree. Look at the code briefly with read-only tools, then call run_plan once with the steps. Steps that do not depend on each other run in parallel; a step lists in dependsOn the steps whose results it needs. Give each step a precise objective and the facts it needs. run_plan merges the finished work into the working tree one step at a time. Then check the results, resolve merge conflicts yourself (the conflicting worktree is kept: fix the files, then worktree_discard it), run the project's checks, and summarize. For a small task, do the work yourself without run_plan."
            }
        }
    }

    fn writes(self) -> bool {
        matches!(self, Self::Agent | Self::Team)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "d_iter")]
    pub max_iterations: u32,
    /// The only budget: the task stops when its tokens reach it. Unset: no token budget. Tool calls are not limited.
    #[serde(default)]
    pub max_total_tokens: Option<u64>,
    /// Unset (the default): no time limit, a task runs until it is done or stopped. Subagents get
    /// `SUBAGENT_DEADLINE_SECS` from their lead.
    #[serde(default)]
    pub deadline_secs: Option<u64>,
    #[serde(default = "d_ctx")]
    pub context_budget_tokens: usize,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    /// The model's context window. Unset: the provider's known window for the model.
    #[serde(default)]
    pub context_window_tokens: Option<usize>,
    /// Compression starts when the history passes this share of the window (30..=95).
    #[serde(default = "d_compact_percent")]
    pub compact_percent: u32,
    /// Concurrent subagents per parent (1..=8).
    #[serde(default = "d_parallel")]
    pub max_parallel: u32,
    /// Offer a core set of tools and load the others on first use (`find_tool`, or calling one by
    /// name). The full list costs tokens on every turn.
    #[serde(default = "d_lazy_tools")]
    pub lazy_tools: bool,
    /// Reasoning effort for every model call of the task. Unset: each model's default.
    #[serde(default)]
    pub effort: Option<crate::provider::types::Effort>,
    /// Levels of subagents: 1 = only the lead delegates; 2 (default) = its subagents may delegate once more.
    #[serde(default = "d_depth")]
    pub max_depth: u32,
    /// Tokens of the repository map in the first request of a task (0 = none).
    #[serde(default = "d_repo_map")]
    pub repo_map_tokens: usize,
}
fn d_repo_map() -> usize {
    1_000
}
fn d_parallel() -> u32 {
    3
}
fn d_depth() -> u32 {
    2
}
/// The deepest subagent nesting `limits.maxDepth` allows.
const MAX_DEPTH: u32 = 3;
fn d_compact_percent() -> u32 {
    85
}
const MIN_WINDOW: usize = 4_000;
fn d_iter() -> u32 {
    60
}
fn d_lazy_tools() -> bool {
    true
}
fn d_ctx() -> usize {
    3_000
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_iterations: d_iter(),
            max_total_tokens: None,
            deadline_secs: None,
            context_budget_tokens: d_ctx(),
            max_output_tokens: None,
            context_window_tokens: None,
            compact_percent: d_compact_percent(),
            max_parallel: d_parallel(),
            lazy_tools: true,
            effort: None,
            max_depth: d_depth(),
            repo_map_tokens: d_repo_map(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunParams {
    pub prompt: String,
    /// Images the user attached to the prompt (pasted or dropped into the chat).
    #[serde(default)]
    pub images: Vec<crate::provider::types::ImageInput>,
    pub provider: ProviderConfig,
    #[serde(default)]
    pub chat_mode: ChatMode,
    #[serde(default)]
    pub policy: PolicyConfig,
    #[serde(default)]
    pub editor: EditorContext,
    #[serde(default)]
    pub limits: Limits,
    /// Continue an earlier task (conversation) with this new prompt.
    #[serde(default)]
    pub task_id: Option<String>,
    /// Use a different provider for some task kinds (e.g. a small local model for questions).
    #[serde(default)]
    pub routes: Vec<Route>,
    /// Providers to try, in order, when the active one keeps failing with retryable errors.
    /// Only providers the user configured are used; every switch is reported.
    #[serde(default)]
    pub fallbacks: Vec<ProviderConfig>,
    /// Price rules for cost estimates; they take precedence over the built-in table.
    #[serde(default)]
    pub prices: Vec<cost::PriceRule>,
    /// A provider for subagents of one role (for example a local model for research).
    #[serde(default)]
    pub role_providers: Vec<RoleProvider>,
    /// A small, cheap model for `summarize_file`. Unset: the task's own model.
    #[serde(default)]
    pub helper: Option<ProviderConfig>,
    /// An embedding model for `semantic_search` and docs search (Ollama or OpenAI-compatible).
    #[serde(default)]
    pub embeddings: Option<ProviderConfig>,
    /// A fresh session that knows nothing of other tasks: no `recall` of earlier tasks, and the
    /// finished task is not added to the recall store. Project memory (`.cortex/memory.md`,
    /// `remember`) stays: it holds facts about the project, not other conversations. Its subagents
    /// inherit it (they still get the lead's context).
    #[serde(default)]
    pub isolated: bool,
    /// Chrome mode: web work goes to the user's Chrome through the cortex extension. `browser` is
    /// offered from the start and uses only that Chrome, other browser tools (chrome-devtools,
    /// Playwright, Puppeteer MCP servers) are left out, and every `browser` call asks the user
    /// (no mode or allow list approves it). Its subagents inherit it.
    #[serde(default)]
    pub chrome: bool,
    /// Nesting level; subagents run at depth 1 and cannot start more subagents.
    #[serde(default, skip_deserializing)]
    pub depth: u32,
    /// The custom agent this run acts as (set by the lead for a subagent; a top-level prompt
    /// that starts with `@name` sets it too).
    #[serde(default, skip_deserializing)]
    pub agent: Option<agents::AgentDef>,
    /// The lead's token budget, shared by a subagent. Unset: a top-level run makes its own from
    /// `limits.max_total_tokens`.
    #[serde(default, skip_deserializing)]
    pub budget: Option<Arc<Budget>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoleProvider {
    pub role: team::Role,
    pub provider: ProviderConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Route {
    pub kinds: Vec<prompt::TaskKind>,
    pub provider: ProviderConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub model_calls: u32,
    pub model_ms: u64,
    pub tool_ms: u64,
    pub retries: u32,
    pub fallbacks: u32,
    pub compactions: u32,
    /// Tokens served by local models (Ollama or loopback endpoints); not billed.
    pub local_tokens: u64,
    pub billed_tokens: u64,
    /// Estimated cost in USD, subagents included.
    #[serde(default)]
    pub cost_usd: f64,
    /// Billed tokens of models with no known price (not in `cost_usd`).
    #[serde(default)]
    pub unpriced_tokens: u64,
    #[serde(default)]
    pub subagents: u32,
    #[serde(default)]
    pub subagent_cost_usd: f64,
    #[serde(default)]
    pub subagent_tokens: u64,
}

/// The token budget of a task and all of its subagents. Every model call in the tree adds to one
/// counter, so parallel and background subagents cannot each spend what was left when they
/// started, and the lead sees what running subagents spend.
#[derive(Debug)]
pub struct Budget {
    limit: u64,
    spent: std::sync::atomic::AtomicU64,
}

impl Budget {
    fn new(limit: u64, spent: u64) -> Self {
        Self { limit, spent: spent.into() }
    }

    fn add(&self, tokens: u64) {
        self.spent.fetch_add(tokens, std::sync::atomic::Ordering::SeqCst);
    }

    fn exhausted(&self) -> bool {
        self.spent.load(std::sync::atomic::Ordering::SeqCst) >= self.limit
    }
}

/// Usage of finished subagents, added to the lead's metrics when the task ends.
#[derive(Default)]
struct SubTotals {
    count: u32,
    cost_usd: f64,
    tokens: u64,
    unpriced: u64,
}

/// A prepared subagent: everything it needs to run and report, owned, so it can run in the lead's
/// turn (`finish().await`) or in its own task (a background subagent).
struct SubJob {
    _slot: tokio::sync::OwnedSemaphorePermit,
    host: Host,
    params: RunParams,
    child_id: String,
    name: String,
    role: team::Role,
    agent_name: Option<String>,
    provider: ProviderConfig,
    dir: Option<std::path::PathBuf>,
    step: Option<String>,
    objective: String,
    parent_emit: EmitFn,
    parent_id: String,
    subagents: Arc<Mutex<HashMap<String, CancellationToken>>>,
    sub_totals: Arc<Mutex<SubTotals>>,
    cwd: std::path::PathBuf,
    /// The lead's token; the subagent runs under a child of it.
    cancel: CancellationToken,
}

impl SubJob {
    fn emit(&self, event: Value) {
        activity::observe(&self.parent_id, &event);
        (self.parent_emit)(&self.parent_id, event);
    }

    /// Runs the subagent to its end. Returns the tool result and, for writers, the full patch.
    async fn finish(self) -> Result<(Value, Option<String>), String> {
        let (role, name, child_id, agent_name) = (self.role, self.name.clone(), self.child_id.clone(), self.agent_name.clone());
        let child_cancel = self.cancel.child_token();
        self.subagents.lock().expect("subagents lock").insert(child_id.clone(), child_cancel.clone());
        self.emit(json!({
            "type": "subagentStarted", "name": name, "taskId": child_id, "role": role, "agent": agent_name, "objective": self.objective,
            "kind": self.provider.kind, "model": self.provider.model, "dir": self.dir, "step": self.step,
        }));
        let res = run_boxed(self.host.clone(), self.params.clone(), child_cancel).await;
        self.subagents.lock().expect("subagents lock").remove(&child_id);
        let rec = match res {
            Ok(r) => r,
            Err(e) => {
                self.emit(json!({
                    "type": "subagentFinished", "name": name, "taskId": child_id, "role": role, "agent": agent_name, "status": "failed", "error": e,
                }));
                return Err(e);
            }
        };
        let m = &rec.metrics;
        let tokens = m.local_tokens + m.billed_tokens;
        {
            let mut t = self.sub_totals.lock().expect("subtotals lock");
            t.count += 1;
            t.cost_usd += m.cost_usd;
            t.tokens += tokens;
            t.unpriced += m.unpriced_tokens;
        }
        let mut out = json!({
            "role": role,
            "agent": agent_name,
            "status": rec.status,
            "report": rec.final_text,
            "changedFiles": rec.changed_files,
            "validations": rec.validations,
            "model": self.provider.model,
            "costUsd": m.cost_usd,
            "tokens": tokens,
        });
        let mut full = None;
        let (mut files, mut added, mut removed) = (Vec::new(), 0, 0);
        if role.writes() {
            let (repo, cancel, nm) = (self.cwd.clone(), self.cancel.clone(), name.clone());
            let patch =
                match tokio::task::spawn_blocking(move || team::diff(&repo, &nm, &cancel)).await.map_err(|e| e.to_string()).and_then(|r| r)
                {
                    Ok(patch) => patch,
                    Err(error) => {
                        self.emit(json!({
                            "type": "subagentFinished", "name": name, "taskId": child_id, "role": role, "agent": agent_name,
                            "status": if self.cancel.is_cancelled() { "cancelled" } else { "failed" }, "error": error,
                            "worktree": name, "tokens": tokens, "costUsd": m.cost_usd, "unpricedTokens": m.unpriced_tokens,
                        }));
                        return Err(error);
                    }
                };
            (added, removed) = team::patch_stat(&patch);
            files = team::patch_paths(&patch);
            out["worktree"] = json!(name);
            out["dir"] = json!(self.dir);
            out["patch"] = json!(truncate(&patch, MAX_PATCH_CHARS));
            out["next"] = json!("Review the patch, then call worktree_apply or worktree_discard.");
            full = Some(patch);
        }
        self.emit(json!({
            "type": "subagentFinished", "name": name, "taskId": child_id, "role": role, "agent": agent_name, "status": rec.status, "error": rec.error,
            "costUsd": m.cost_usd, "unpricedTokens": m.unpriced_tokens, "tokens": tokens, "files": files, "added": added, "removed": removed,
            "worktree": role.writes().then_some(&name),
        }));
        Ok((out, full))
    }
}

pub fn is_local(p: &ProviderConfig) -> bool {
    p.kind == crate::provider::ProviderKind::Ollama
        || p.resolve().is_ok_and(|r| matches!(r.base_url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]" | "::1")))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub task_id: String,
    pub call_id: String,
    pub tool: String,
    pub permission: Permission,
    pub input: Value,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalDecision {
    Allow,
    AllowSession,
    Deny,
}

pub type ApproveFn = Arc<dyn Fn(ApprovalRequest, CancellationToken) -> BoxFuture<'static, ApprovalDecision> + Send + Sync>;

const MAX_QUESTIONS: usize = 4;
const MAX_OPTIONS: usize = 8;
const MAX_QUESTION_CHARS: usize = 300;
const MAX_OPTION_CHARS: usize = 120;
/// Longest free-text answer kept per question.
pub const MAX_OTHER_CHARS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuestionKind {
    /// Exactly one option.
    Radio,
    /// Any number of options.
    Checkbox,
}

/// A question for the user, with the options they can pick from.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub text: String,
    pub kind: QuestionKind,
    pub options: Vec<String>,
    /// The options the agent recommends (at most one for a radio question): a client can offer
    /// "Proceed with recommendation", which answers every question with these.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recommended: Vec<String>,
}

/// The options `recommended` names that are offered, else those labelled "(Recommended)" (the
/// Claude Code convention); at most one for a radio question.
pub fn recommended_options(kind: QuestionKind, options: &[String], recommended: &[String]) -> Vec<String> {
    let marked = |o: &&String| o.trim_end().to_ascii_lowercase().ends_with("(recommended)");
    let mut out: Vec<String> = recommended.iter().filter(|r| options.contains(r)).cloned().collect();
    if out.is_empty() {
        out = options.iter().filter(marked).cloned().collect();
    }
    out.dedup();
    if kind == QuestionKind::Radio {
        out.truncate(1);
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    pub task_id: String,
    pub call_id: String,
    pub questions: Vec<Question>,
}

/// The user's answers: chosen option texts and typed text, both by question id.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Answers {
    #[serde(rename = "answers")]
    pub selected: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub other: HashMap<String, String>,
}

impl Answers {
    /// The offered options picked for `q` (one for radio questions).
    pub fn picked(&self, q: &Question) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for a in self.selected.get(&q.id).into_iter().flatten() {
            if q.options.contains(a) && !out.contains(a) {
                out.push(a.clone());
            }
        }
        if q.kind == QuestionKind::Radio {
            out.truncate(1);
        }
        out
    }

    /// The trimmed text typed for `q`, cut to `MAX_OTHER_CHARS`, if any.
    pub fn other(&self, q: &Question) -> Option<String> {
        let t = self.other.get(&q.id)?.trim();
        (!t.is_empty()).then(|| t.chars().take(MAX_OTHER_CHARS).collect())
    }
}

/// The answers, or `None` when the user dismissed the questions.
pub type AskFn = Arc<dyn Fn(AskRequest, CancellationToken) -> BoxFuture<'static, Option<Answers>> + Send + Sync>;
pub type EmitFn = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// Optional reverse JSON-RPC call into the editor client (e.g. `editor/diagnostics`, `editor/lsp`).
pub type ClientRpcFn = Arc<dyn Fn(&'static str, Value, CancellationToken) -> BoxFuture<'static, Option<Value>> + Send + Sync>;

/// Messages waiting for each running top-level task, by task id (`agent/steer`).
pub type Steers = Arc<Mutex<HashMap<String, Vec<String>>>>;
/// Steering messages waiting for one task, and their size.
const MAX_STEERS: usize = 10;
const MAX_STEER_CHARS: usize = 100_000;
/// How often a task waiting for background work looks for a user message.
const STEER_POLL: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub struct Host {
    pub providers: Providers,
    pub workspace: Arc<RwLock<Option<Workspace>>>,
    pub seen: Arc<Mutex<HashMap<String, u64>>>,
    pub edits: Arc<Mutex<EditLog>>,
    pub grants: Arc<Mutex<HashSet<String>>>,
    pub store: Store,
    pub emit: EmitFn,
    pub approve: ApproveFn,
    pub ask: AskFn,
    pub mcp: Arc<tokio::sync::RwLock<mcp::Manager>>,
    pub hooks: Arc<RwLock<Vec<hooks::Hook>>>,
    /// Running subagents by task id, so the client can stop one (`agent/cancelSubagent`).
    pub subagents: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Messages sent to a running task, taken into its conversation at the next step.
    pub steers: Steers,
    /// Running tool calls by `taskId:callId`, so the user can stop one and the task goes on (`agent/cancelTool`).
    pub tool_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Extra plugin folders and disabled plugins (`plugins/configure`).
    pub plugins: Arc<RwLock<plugins::Settings>>,
    /// Reverse RPC into the editor client (VS Code LSP + live Problems diagnostics), when connected.
    pub client_rpc: Option<ClientRpcFn>,
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n… [{} more characters truncated]", &s[..cut], s.len() - cut)
}

fn mode_note(chat: ChatMode, p: &PolicyConfig) -> String {
    let mut note: String = match (chat, p.mode) {
        (ChatMode::Team, Mode::AskBeforeEdit) => {
            "subagents edit their own worktrees; the user approves the plan, edits in the working tree, and commands".into()
        }
        (ChatMode::Ask | ChatMode::Plan, _) | (_, Mode::ReadOnly) => "read-only: file edits and commands are not available".into(),
        (_, Mode::AskBeforeEdit) => "the user approves each edit and command".into(),
        (_, Mode::AskBeforeExecution) => "edits apply directly; the user approves commands and deletions".into(),
        (_, Mode::Autonomous) => "edits and project commands run without asking; deletions need approval".into(),
    };
    if p.outside_edits() {
        note.push_str(". Outside edit is on: you may write a file outside the workspace when the user owns it. Use an absolute path. Do not edit any .git directory.");
    }
    note
}

/// The wait before retry `attempt` (1-based): what the provider asked for (`Retry-After`), else
/// 1 s, 2 s, 4 s, … with up to 25% jitter, so parallel subagents do not retry in lockstep.
fn retry_wait(attempt: u32, retry_after_ms: Option<u64>) -> Duration {
    let base = retry_after_ms.unwrap_or(1_000 * 2u64.pow(attempt.saturating_sub(1).min(6)));
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64);
    let jitter = if retry_after_ms.is_some() { 0 } else { nanos % (base / 4 + 1) };
    Duration::from_millis(base + jitter)
}

/// Short human-readable preview shown in approval prompts.
fn preview(name: &str, input: &Value) -> Option<String> {
    match name {
        policy::COMMAND_DELETE => tools::validate::command_deletes(input)
            .map(|line| format!("This command deletes files, and the delete cannot be undone:\n{}", truncate(&line, 2_000))),
        "replace_text" | "replace_all" => Some(format!(
            "{}:\n- {}\n+ {}",
            input["path"].as_str()?,
            truncate(input["oldText"].as_str()?, 2_000),
            truncate(input["newText"].as_str()?, 2_000)
        )),
        // A batch of edits: which files, and how many changes.
        "edit_files" => {
            let edits = input["edits"].as_array()?;
            let mut files: Vec<&str> = edits.iter().filter_map(|e| e["path"].as_str()).collect();
            files.sort_unstable();
            files.dedup();
            Some(format!("{} change(s) in {} file(s):\n{}", edits.len(), files.len(), files.join("\n")))
        }
        "insert_at_line" => Some(format!(
            "{}: insert before line {}\n+ {}",
            input["path"].as_str()?,
            input["line"].as_u64().unwrap_or(1),
            truncate(input["text"].as_str()?, 2_000)
        )),
        "delete_range" => Some(format!(
            "{}: delete lines {}–{}",
            input["path"].as_str()?,
            input["start"].as_u64().unwrap_or(1),
            input["end"].as_u64().unwrap_or(1)
        )),
        "apply_patch" => input["patch"].as_str().map(|p| truncate(p, 6_000)),
        "replace_symbol_body" => Some(format!(
            "{}: replace symbol {}\n{}",
            input["path"].as_str()?,
            input["symbol"].as_str()?,
            truncate(input["newCode"].as_str()?, 2_000)
        )),
        "insert_after_symbol" => Some(format!(
            "{}: insert after symbol {}\n{}",
            input["path"].as_str()?,
            input["symbol"].as_str()?,
            truncate(input["code"].as_str()?, 2_000)
        )),
        "ast_replace" => Some(format!("{}: AST replace\n{}", input["path"].as_str()?, truncate(input["replacement"].as_str()?, 2_000))),
        "fast_apply_edit" => {
            Some(format!("{}: fast-apply sketch\n{}", input["path"].as_str()?, truncate(input["sketch"].as_str()?, 2_000)))
        }
        "create_file" => Some(format!("create {} ({} bytes)", input["path"].as_str()?, input["content"].as_str()?.len())),
        "delete_file" => Some(format!("delete {}", input["path"].as_str()?)),
        "stop_port" => Some(format!("stop listening PID {}", input["pid"].as_u64()?)),
        "stop_process" => Some(format!("stop process {}", input["id"].as_str()?)),
        "undo_last_edit" => Some(match input["operationId"].as_u64() {
            Some(id) => format!("undo edit operation #{id}"),
            None => "undo latest edit operation in this task".into(),
        }),
        "run_command" => {
            // The command may arrive as an array or as a plain line; show either as one string.
            Some(format!("$ {}\n(in {})", command_text(&input["command"]), input["cwd"].as_str().unwrap_or(".")))
        }
        "web_fetch" => Some(format!("GET {}", input["url"].as_str()?)),
        "web_search" => Some(format!("Search the web for: {}", input["query"].as_str()?)),
        "copy_file" | "move_file" => {
            Some(format!("{} {} → {}", if name == "move_file" { "move" } else { "copy" }, input["from"].as_str()?, input["to"].as_str()?))
        }
        "rename_file" => Some(format!("rename {} → {}", input["from"].as_str()?, input["to"].as_str()?)),
        "export_png" => {
            let sizes: Vec<String> = input["sizes"].as_array().into_iter().flatten().map(|s| s.to_string()).collect();
            Some(format!(
                "export {} as PNG ({} px){}",
                input["path"].as_str()?,
                if sizes.is_empty() { "512".into() } else { sizes.join(", ") },
                input["out"].as_str().map(|o| format!(" into {o}")).unwrap_or_default()
            ))
        }
        _ => None,
    }
}

/// A `run_command` command as one line, whether it arrived as an array or as text.
fn command_text(command: &Value) -> String {
    match command {
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        Value::String(s) => s.trim().to_owned(),
        _ => String::new(),
    }
}

/// One-letter type names keep the guide short; the model only needs the shape.
fn short_type(schema: &Value) -> &'static str {
    match schema["type"].as_str() {
        Some("string") => "s",
        Some("integer" | "number") => "n",
        Some("boolean") => "b",
        Some("array") => "[]",
        Some("object") => "{}",
        _ => "?",
    }
}

/// A tool list as `name(required:s, optional?:n)`, the shortest form that still shows every name
/// and its parameters. Provider schemas are the authority, but several of them drop or ignore
/// `tools`, and models then invent argument names; a few lines of plain text in the system prompt
/// cost almost nothing and prevent most of those mistakes.
fn tool_guide(specs: &[crate::provider::ToolSpec]) -> String {
    let mut lines = Vec::with_capacity(specs.len());
    for t in specs {
        let required: Vec<&str> = t.input_schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let props = t.input_schema["properties"].as_object();
        let mut args: Vec<String> = Vec::new();
        if let Some(props) = props {
            // Required fields first, then optional ones; alphabetical within each group, so the
            // guide is stable and `path` (required) is never hidden behind optional fields.
            let mut ordered: Vec<(&String, &Value)> = props.iter().collect();
            ordered.sort_by_key(|(name, _)| (!required.contains(&name.as_str()), name.as_str()));
            for (name, schema) in ordered {
                let ty = short_type(schema);
                args.push(if required.contains(&name.as_str()) { format!("{name}:{ty}") } else { format!("{name}?:{ty}") });
            }
        }
        lines.push(if args.is_empty() { t.name.clone() } else { format!("{}({})", t.name, args.join(", ")) });
    }
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "<tools>\nCall a tool by the exact name below. Arguments are one JSON object; `?` marks an optional field. \
s = string, n = number, b = boolean, [] = array, {{}} = object.\n{}\n</tools>",
        lines.join("\n")
    )
}

struct Run {
    host: Host,
    rec: TaskRecord,
    policy: Policy,
    cancel: CancellationToken,
    limits: Limits,
    provider: ProviderConfig,
    tool_specs: Vec<crate::provider::ToolSpec>,
    failures: HashMap<String, u32>,
    started: Instant,
    mcp: HashMap<String, (Arc<mcp::Client>, mcp::McpTool)>,
    hooks: Vec<hooks::Hook>,
    cwd: std::path::PathBuf,
    fallbacks: Vec<ProviderConfig>,
    skills: HashMap<String, String>,
    depth: u32,
    policy_cfg: PolicyConfig,
    /// Subagent worktrees created by this task → whether their patch was applied.
    worktrees: Mutex<HashMap<String, bool>>,
    sub_count: std::sync::atomic::AtomicU32,
    sub_slots: Arc<tokio::sync::Semaphore>,
    sub_totals: Arc<Mutex<SubTotals>>,
    /// The token budget shared with this task's subagents (`limits.max_total_tokens`).
    budget: Option<Arc<Budget>>,
    /// Real prompt tokens ÷ character estimate, from the last response (calibrates estimates).
    token_ratio: f64,
    prices: Vec<cost::PriceRule>,
    role_providers: Vec<RoleProvider>,
    background: Arc<Background>,
    /// Read calls by name and input → (fingerprint of the result, id of the call that returned it).
    reads: HashMap<String, (u64, String)>,
    /// Tools not offered yet (lazy tool list); calling one by name, or `find_tool`, loads it.
    deferred: Vec<crate::provider::ToolSpec>,
    helper: Option<ProviderConfig>,
    embeddings: Option<ProviderConfig>,
    /// Custom agents the lead can delegate to (`run_subagent { agent }`, plan steps).
    agents: Vec<agents::AgentDef>,
    /// `additionalContext` from hooks, given to the model before its next step.
    hook_notes: Mutex<Vec<String>>,
    /// Wake-ups (`schedule_wakeup`) and background checks (`wait_until`) of this task.
    wakeups: Arc<wakeup::Scheduler>,
    /// Time spent sleeping until a wake-up; it does not count towards the deadline.
    slept: Duration,
    /// The workspace whose timeline gets this task's snapshots (top-level tasks only).
    timeline_root: Option<std::path::PathBuf>,
    /// A failed snapshot was reported; later failures stay quiet.
    timeline_warned: bool,
    /// `RunParams::isolated`: no recall, and nothing added to the recall store.
    isolated: bool,
    /// `RunParams::chrome`: `browser` uses only the user's Chrome and asks before every call.
    chrome: bool,
    /// Iteration number of the last batched observation-masking pass ("mask late, not often").
    last_prune_turn: u32,
}

/// Whether a call may change files, so the timeline takes a snapshot after its step. Unknown and
/// MCP tools count as changing; the agent's own read-only tools do not.
fn changes_files(name: &str) -> bool {
    match tools::find(name) {
        Some(d) => d.permission != Permission::Read,
        None => {
            !([READ_SKILL, ASK_USER, FIND_TOOL, SUMMARIZE, SEMANTIC, DOCS_SEARCH, "recall"].contains(&name) || wakeup::name(name).is_some())
        }
    }
}

/// An MCP tool that drives a browser other than the user's Chrome through the cortex extension
/// (chrome-devtools, Playwright, Puppeteer, VS Code's copies of them): left out in Chrome mode.
fn other_browser_tool(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("mcp__") && ["chrome-devtools", "chrome_devtoo", "playwright", "puppeteer", "browser"].iter().any(|w| n.contains(w))
}

/// Tools offered from the start when the tool list is lazy: what nearly every coding task uses.
const CORE_TOOLS: &[&str] = &[
    "recall",
    "read_file",
    "read_range",
    "read_symbol",
    "get_file_outline",
    "search_text",
    "search_regex",
    "multi_search",
    "explore_code",
    "search_context",
    "change_impact",
    "read_multiple_files",
    "find_files",
    "find_symbol",
    "find_references",
    "list_files",
    "replace_text",
    "edit_files",
    "replace_symbol_body",
    "insert_after_symbol",
    "create_file",
    "apply_patch",
    "run_command",
    "run_tests",
    "check_build",
    "git_diff",
    "read_log",
    "remember",
    "todo_write",
    "lsp_query",
    "semantic_search",
    "get_editor_diagnostics",
];
const FIND_TOOL: &str = "find_tool";
const LSP_QUERY: &str = "lsp_query";
const EDITOR_DIAGS: &str = "get_editor_diagnostics";
const OPEN_EDITORS: &str = "get_open_editors";
const TERMINAL_OUT: &str = "get_terminal_output";
const FAST_APPLY: &str = "fast_apply_edit";
const SUMMARIZE: &str = "summarize_file";
const SEMANTIC: &str = "semantic_search";
const DOCS_SEARCH: &str = "docs_search";
/// One embedding update of a workspace at a time; the store is shared by every task.
static SEMANTIC_CACHE: std::sync::LazyLock<tokio::sync::Mutex<Option<(std::path::PathBuf, crate::context::semantic::Store)>>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(None));
/// Characters of one search hit given to the model.
const MAX_HIT_CHARS: usize = 1_500;

fn semantic_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: SEMANTIC.into(),
        description: "Search the project by meaning, not exact words: \"where is the retry logic\", \"code that parses CLI flags\". Returns the closest code chunks with file and lines. Use search_regex for exact names.".into(),
        input_schema: json!({ "type": "object", "properties": {
            "query": { "type": "string", "description": "What the code does, in plain words" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 20 },
            "glob": { "type": "string", "description": "Only paths that match, e.g. src/**/*.rs" }
        }, "required": ["query"], "additionalProperties": false }),
    }
}

fn docs_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: DOCS_SEARCH.into(),
        description: "Search library documentation the user indexed (@docs). Returns the best passages with their page URL. Give source to search one docs set.".into(),
        input_schema: json!({ "type": "object", "properties": {
            "query": { "type": "string" },
            "source": { "type": "string", "description": "The docs name, as in @docs:<name>" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 20 }
        }, "required": ["query"], "additionalProperties": false }),
    }
}
/// Read calls whose repeat, with the same result still in the conversation, is answered with a
/// short note instead of the same content again.
const REREAD_TOOLS: &[&str] = &[
    "search_text",
    "search_regex",
    "find_symbol",
    "find_definition",
    "get_dependencies",
    "explore_code",
    "search_context",
    "change_impact",
    "multi_search",
    "find_references",
    "read_file",
    "read_range",
    "read_symbol",
    "get_file_outline",
    "read_multiple_files",
    "read_log",
];
/// File text sent to the helper model for one summary.
const MAX_SUMMARY_SOURCE_CHARS: usize = 120_000;
const SUMMARY_TOKENS: u32 = 900;

fn find_tool_spec(deferred: &[crate::provider::ToolSpec]) -> crate::provider::ToolSpec {
    let names: Vec<&str> = deferred.iter().map(|t| t.name.as_str()).collect();
    crate::provider::ToolSpec {
        name: FIND_TOOL.into(),
        description: format!(
            "Load more tools. Give names to load them, or a query to find them by name and description. Loaded tools can be called from the next step. Not loaded yet: {}.",
            names.join(", ")
        ),
        input_schema: json!({ "type": "object", "properties": {
            "names": { "type": "array", "items": { "type": "string" } },
            "query": { "type": "string" }
        }, "additionalProperties": false }),
    }
}

fn lsp_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: LSP_QUERY.into(),
        description: "Query VS Code's live Language Server Protocol (LSP) for type-checked references, definitions, implementations, callHierarchy, hover types/docs, workspace-wide rename (`newName`), or codeActions (quick-fixes/auto-imports; pass `applyTitle` to apply). Pass `symbol` (resolved via Tree-sitter) or 1-based `line` and `col`.".into(),
        input_schema: json!({ "type": "object", "properties": {
            "kind": { "type": "string", "enum": ["references", "definition", "implementation", "callHierarchy", "hover", "rename", "codeActions"] },
            "path": { "type": "string", "description": "Workspace-relative file path" },
            "symbol": { "type": "string", "description": "Exact symbol name in `path` (resolved to line/col automatically)" },
            "line": { "type": "integer", "minimum": 1, "description": "1-based line (optional when `symbol` is given)" },
            "col": { "type": "integer", "minimum": 1, "description": "1-based column (optional)" },
            "newName": { "type": "string", "description": "New identifier name (required for kind='rename')" },
            "applyTitle": { "type": "string", "description": "Optional action title substring to apply (for kind='codeActions')" }
        }, "required": ["kind", "path"], "additionalProperties": false }),
    }
}

fn editor_diags_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: EDITOR_DIAGS.into(),
        description: "Query VS Code's live Problems panel for compiler/type/linter errors and warnings in milliseconds without running a shell build. Omit `paths` for workspace-wide diagnostics.".into(),
        input_schema: json!({ "type": "object", "properties": {
            "paths": { "type": "array", "items": { "type": "string" }, "description": "Optional workspace-relative paths to check (omit for whole workspace)" }
        }, "additionalProperties": false }),
    }
}

fn open_editors_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: OPEN_EDITORS.into(),
        description: "List currently open VS Code editor tabs, active cursor/selection, and optionally unsaved dirty buffer contents (`includeUnsaved: true`).".into(),
        input_schema: json!({ "type": "object", "properties": {
            "includeUnsaved": { "type": "boolean", "description": "Include unsaved buffer text of dirty tabs" }
        }, "additionalProperties": false }),
    }
}

fn terminal_out_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: TERMINAL_OUT.into(),
        description:
            "Read the latest command, exit code, and captured output from the user's VS Code integrated terminal (via Shell Integration)."
                .into(),
        input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
    }
}

fn fast_apply_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: FAST_APPLY.into(),
        description: "Apply a terse edit sketch (using `// ... existing code ...` placeholders around just the changed lines) to a file using the configured fast-apply / helper model (e.g. local Ollama). Saves frontier output tokens on large files and validates syntax before writing.".into(),
        input_schema: json!({ "type": "object", "properties": {
            "path": { "type": "string", "description": "Workspace-relative file path" },
            "sketch": { "type": "string", "description": "Terse edit sketch using `// ... existing code ...` placeholders for unchanged code" },
            "instruction": { "type": "string", "description": "Optional one-line description of the change" }
        }, "required": ["path", "sketch"], "additionalProperties": false }),
    }
}

fn summarize_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: SUMMARIZE.into(),
        description: "Get a short summary of a large file from a helper model instead of reading it all: its purpose, its main parts with line numbers, and the answer to question. Use it for files you need to understand, not for code you will edit (read that range).".into(),
        input_schema: json!({ "type": "object", "properties": {
            "path": { "type": "string" },
            "question": { "type": "string", "description": "What you need to know from the file" }
        }, "required": ["path"], "additionalProperties": false }),
    }
}

/// The deferred tools that match: exact names first, else every word of the query in the name or description.
fn match_tools(deferred: &[crate::provider::ToolSpec], input: &Value) -> Vec<String> {
    let names: Vec<&str> = input["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let words: Vec<String> = input["query"].as_str().unwrap_or_default().to_lowercase().split_whitespace().map(str::to_owned).collect();
    deferred
        .iter()
        .filter(|t| {
            names.contains(&t.name.as_str()) || {
                let hay = format!("{} {}", t.name, t.description).to_lowercase();
                !words.is_empty() && words.iter().all(|w| hay.contains(w.as_str()))
            }
        })
        .take(10)
        .map(|t| t.name.clone())
        .collect()
}

/// `run_command` calls with `background: true`: how many still run, and the reports of the finished ones.
#[derive(Default)]
struct Background {
    dependencies: jobs::Dependencies,
    running: std::sync::atomic::AtomicUsize,
    done: Mutex<Vec<String>>,
    finished: Mutex<Vec<(ToolCall, bool, Option<ValidationRun>)>>,
    changed: tokio::sync::Notify,
}

/// One background job (a command or a subagent) counted as running until it is dropped, a panic
/// included: a job that crashed must not leave the task waiting for it forever. A job dropped
/// without `done()` (it panicked) reports that, so the model knows its result will not come.
struct BackgroundJob {
    bg: Arc<Background>,
    what: String,
    finished: bool,
    /// A subagent's task id: a crash also ends its entry in the activity list.
    task: Option<String>,
}

impl BackgroundJob {
    fn start(bg: &Arc<Background>, what: String) -> Self {
        bg.running.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self { bg: bg.clone(), what, finished: false, task: None }
    }

    fn done(mut self) {
        self.finished = true;
    }
}

impl Drop for BackgroundJob {
    fn drop(&mut self) {
        if !self.finished {
            let report = format!(
                "{} ended unexpectedly (an internal error), so it has no result. Check its effects yourself before relying on them.",
                self.what
            );
            self.bg.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(report);
            if let Some(t) = &self.task {
                activity::ended(t, "failed");
            }
        }
        self.bg.running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        self.bg.changed.notify_waiters();
    }
}

/// Output of a finished background command given to the model.
const MAX_BACKGROUND_REPORT_CHARS: usize = 12_000;

const READ_SKILL: &str = "read_skill";
const ASK_USER: &str = "ask_user";
const SUBAGENT_ITERATIONS: u32 = 15;
const SUBAGENT_DEADLINE_SECS: u64 = 900;
const MAX_PATCH_CHARS: usize = 20_000;
const MAX_PLAN_STEPS: usize = 12;
const MAX_PARALLEL: u32 = 8;
const MAX_STEP_ID: usize = 24;
/// Report text of a dependency passed to the steps that need it.
const MAX_DEP_REPORT_CHARS: usize = 4_000;
/// A candidate's patch shown to the client in best-of-N.
const MAX_CANDIDATE_PATCH_CHARS: usize = 60_000;

enum Target {
    Builtin(&'static tools::ToolDef),
    Mcp(Arc<mcp::Client>, mcp::McpTool),
    Skill,
    /// `run_subagent`: the role, and the custom agent when one was named.
    Subagent(team::Role, Option<String>),
    Worktree(&'static str),
    /// `run_plan`; true when a step writes.
    Plan(bool),
    /// `ask_user`: the questions to put to the user.
    Ask(Vec<Question>),
    /// `find_tool`: loads deferred tools (in `record`, which may change the tool list).
    FindTool,
    /// `summarize_file`: a helper model reads the file and returns a summary.
    Summarize,
    /// `lsp_query`: live VS Code LSP bridge (`editor/lsp`); true when mutating (`rename` or `applyTitle`).
    Lsp(bool),
    /// `get_editor_diagnostics`, `get_open_editors`, `get_terminal_output`.
    EditorDiags,
    OpenEditors,
    TerminalOut,
    /// `fast_apply_edit`: two-model sketch merge via helper/Ollama model.
    FastApply,
    /// `semantic_search` over the project, and `docs_search` over indexed docs.
    Semantic,
    Docs,
    /// `recall`: the memory of earlier tasks in this workspace.
    Recall,
    /// `schedule_wakeup`, `list_wakeups`, `cancel_wakeup`.
    Wakeup(&'static str),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanStep {
    id: String,
    /// The built-in role; a step may name a custom `agent` instead.
    #[serde(default)]
    role: Option<team::Role>,
    #[serde(default)]
    agent: Option<String>,
    objective: String,
    #[serde(default)]
    context: String,
    #[serde(default)]
    depends_on: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanInput {
    steps: Vec<PlanStep>,
    #[serde(default = "yes")]
    merge: bool,
}
fn yes() -> bool {
    true
}

/// Checks a plan (ids, dependencies, no cycles) and returns step indexes in dependency order.
fn plan_order(steps: &[PlanStep]) -> Result<Vec<usize>, String> {
    if steps.is_empty() || steps.len() > MAX_PLAN_STEPS {
        return Err(format!("a plan needs 1 to {MAX_PLAN_STEPS} steps"));
    }
    let mut seen = HashSet::new();
    for s in steps {
        if s.id.len() > MAX_STEP_ID || !team::valid_name(&s.id) {
            return Err(format!("step id '{}' must be 1 to {MAX_STEP_ID} letters, digits, - or _", s.id));
        }
        if !seen.insert(s.id.as_str()) {
            return Err(format!("step id '{}' is used twice", s.id));
        }
        if s.objective.trim().is_empty() {
            return Err(format!("step '{}' has no objective", s.id));
        }
        if s.role.is_none() && s.agent.as_deref().is_none_or(|a| a.trim().is_empty()) {
            return Err(format!("step '{}' needs a role or an agent", s.id));
        }
    }
    for s in steps {
        if let Some(d) = s.depends_on.iter().find(|d| !seen.contains(d.as_str()) || **d == s.id) {
            return Err(format!("step '{}' depends on unknown step '{d}'", s.id));
        }
    }
    let mut order: Vec<usize> = Vec::new();
    while order.len() < steps.len() {
        let next =
            (0..steps.len()).find(|i| !order.contains(i) && steps[*i].depends_on.iter().all(|d| order.iter().any(|o| steps[*o].id == *d)));
        match next {
            Some(i) => order.push(i),
            None => return Err("the steps have a dependency cycle".into()),
        }
    }
    Ok(order)
}

fn plan_priority(steps: &[PlanStep], order: &[usize], index: &HashMap<&str, usize>) -> Vec<usize> {
    let mut priority = order.to_vec();
    let mut chain = vec![1; steps.len()];
    for &i in order.iter().rev() {
        for dep in &steps[i].depends_on {
            let d = index[dep.as_str()];
            chain[d] = chain[d].max(chain[i] + 1);
        }
    }
    priority.sort_by_key(|&i| std::cmp::Reverse(chain[i]));
    priority
}

/// What one round of tool calls amounted to.
struct Round {
    parts: Vec<ContentPart>,
    any_ok: bool,
    /// Some failure was the model's to fix (bad input, wrong text, stale file), so the round counts
    /// towards the stuck check. A round of pure policy denials does not: retrying cannot help.
    any_fixable: bool,
}

/// One finished (or skipped) plan step.
struct StepResult {
    ok: bool,
    out: Value,
    patch: Option<String>,
    worktree: Option<String>,
}

/// The `agent` property for `run_subagent` and plan steps, when custom agents exist.
fn agent_property(agents: &[agents::AgentDef]) -> Option<Value> {
    (!agents.is_empty()).then(|| {
        json!({ "type": "string", "enum": agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), "description": "A custom agent from <available_agents>: its instructions, tools, and model apply. Give agent or role." })
    })
}

fn team_specs(agents: &[agents::AgentDef]) -> Vec<crate::provider::ToolSpec> {
    let spec = |name: &str, description: &str, schema: Value| crate::provider::ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: schema,
    };
    let mut description = "Delegate one bounded, independent piece of work to a subagent. Use only for substantial work that can run on its own (several can run in parallel); do the work yourself for small tasks. role is one of research, implementation, testing, review, documentation (writing roles get an isolated git worktree and return a patch; apply it with worktree_apply after reviewing it).".to_owned();
    let mut schema = json!({ "type": "object", "properties": {
        "role": { "type": "string", "enum": ["research", "implementation", "testing", "review", "documentation"], "description": "research and review read only; implementation, testing, and documentation edit in a worktree" },
        "objective": { "type": "string", "description": "What to achieve and how to know it is done" },
        "context": { "type": "string", "description": "Relevant facts, files, and constraints" },
        "name": { "type": "string", "description": "Worktree name (letters, digits, - and _)" },
        "background": { "type": "boolean", "description": "Return at once and keep working; the subagent's report arrives as a message when it ends" }
    }, "required": ["role", "objective"], "additionalProperties": false });
    if let Some(a) = agent_property(agents) {
        description.push_str(" Give agent instead of role to use a custom agent from <available_agents>.");
        schema["properties"]["agent"] = a;
        schema["required"] = json!(["objective"]);
    }
    vec![
        spec("run_subagent", &description, schema),
        spec(
            "worktree_apply",
            "Apply a subagent worktree's patch to the main working tree (refuses on conflicts).",
            json!({ "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"], "additionalProperties": false }),
        ),
        spec(
            "worktree_discard",
            "Delete a subagent worktree and its branch without applying it.",
            json!({ "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"], "additionalProperties": false }),
        ),
    ]
}

/// Validates `ask_user` input: 1 to 4 questions, each with 2 to 8 distinct options.
fn parse_questions(input: &Value) -> Result<Vec<Question>, String> {
    let raw = input["questions"]
        .as_array()
        .filter(|a| (1..=MAX_QUESTIONS).contains(&a.len()))
        .ok_or("questions must be a list of 1 to 4 questions")?;
    raw.iter()
        .enumerate()
        .map(|(i, q)| {
            let text = q["question"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= MAX_QUESTION_CHARS);
            let text = text.ok_or(format!("questions[{i}].question must be 1 to {MAX_QUESTION_CHARS} characters"))?;
            let kind = serde_json::from_value::<QuestionKind>(q["type"].clone())
                .map_err(|_| format!("questions[{i}].type must be radio or checkbox"))?;
            let options = q["options"]
                .as_array()
                .and_then(|o| {
                    o.iter()
                        .map(|x| {
                            x.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= MAX_OPTION_CHARS).map(String::from)
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or(format!("questions[{i}].options must be non-empty text of up to {MAX_OPTION_CHARS} characters"))?;
            let distinct: HashSet<&String> = options.iter().collect();
            if !(2..=MAX_OPTIONS).contains(&options.len()) || distinct.len() != options.len() {
                return Err(format!("questions[{i}] needs 2 to {MAX_OPTIONS} different options"));
            }
            let asked: Vec<String> = match &q["recommended"] {
                Value::String(s) => vec![s.trim().to_owned()],
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_owned())).collect(),
                _ => Vec::new(),
            };
            let recommended = recommended_options(kind, &options, &asked);
            Ok(Question { id: format!("q{}", i + 1), text: text.into(), kind, options, recommended })
        })
        .collect()
}

/// The tool result: the chosen options per question, with only the offered options kept, and any typed text.
fn answer_json(qs: &[Question], answers: Option<Answers>) -> Value {
    let Some(answers) = answers else {
        return json!({ "answered": false, "message": "The user dismissed the questions. Continue without them, choose a reasonable default and say so, or ask again in a different way." });
    };
    let list: Vec<Value> = qs
        .iter()
        .map(|q| {
            let picked = answers.picked(q);
            let mut a = json!({ "question": q.text, "selected": picked });
            if !q.recommended.is_empty() {
                a["tookRecommendation"] = json!(picked == q.recommended);
            }
            if let Some(t) = answers.other(q) {
                a["other"] = json!(t);
            }
            a
        })
        .collect();
    json!({ "answered": true, "answers": list })
}

fn ask_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: ASK_USER.into(),
        description: "Ask the user one to four questions and wait for the answers. Use it only when a choice blocks progress and only the user can make it. Use radio when exactly one option applies, checkbox when several can. Each question has 2 to 8 options. Put the option(s) you recommend in `recommended` (copied exactly from `options`; one for radio): the user can accept every recommendation with one 'Proceed with recommendation' button. The user can also type their own answer. Returns the chosen option texts per question, `tookRecommendation` when you recommended something, and `other` when the user typed an answer.".into(),
        input_schema: json!({
            "type": "object",
            "properties": { "questions": { "type": "array", "minItems": 1, "maxItems": MAX_QUESTIONS, "items": {
                "type": "object",
                "properties": {
                    "question": { "type": "string" },
                    "type": { "type": "string", "enum": ["radio", "checkbox"] },
                    "options": { "type": "array", "minItems": 2, "maxItems": MAX_OPTIONS, "items": { "type": "string" } },
                    "recommended": { "type": "array", "items": { "type": "string" }, "description": "The option texts you recommend, copied from options (one for radio)" }
                },
                "required": ["question", "type", "options"],
                "additionalProperties": false
            } } },
            "required": ["questions"],
            "additionalProperties": false
        }),
    }
}

fn plan_spec(agents: &[agents::AgentDef]) -> crate::provider::ToolSpec {
    let mut schema = json!({ "type": "object", "properties": {
        "steps": { "type": "array", "minItems": 1, "maxItems": MAX_PLAN_STEPS, "items": { "type": "object", "properties": {
            "id": { "type": "string", "description": "Short id: letters, digits, - and _" },
            "role": { "type": "string", "enum": ["research", "implementation", "testing", "review", "documentation"] },
            "objective": { "type": "string", "description": "What to achieve and how to know it is done" },
            "context": { "type": "string", "description": "Relevant facts, files, and constraints" },
            "dependsOn": { "type": "array", "items": { "type": "string" }, "description": "Ids of steps that must finish first" }
        }, "required": ["id", "role", "objective"], "additionalProperties": false } },
        "merge": { "type": "boolean", "description": "Merge writers' work into the working tree (default true)" }
    }, "required": ["steps"], "additionalProperties": false });
    if let Some(a) = agent_property(agents) {
        schema["properties"]["steps"]["items"]["properties"]["agent"] = a;
        schema["properties"]["steps"]["items"]["required"] = json!(["id", "objective"]);
    }
    crate::provider::ToolSpec {
        name: "run_plan".into(),
        description: "Run a plan as a team of subagents. Steps whose dependencies are done run at the same time (up to the parallel limit). A step gets the reports of the steps it depends on, and writers start from their work. When all steps finish, the work of writing steps is merged into the working tree in dependency order; a step that conflicts keeps its worktree. Each step has a role or a custom agent. Returns each step's status, report, and merge result.".into(),
        input_schema: schema,
    }
}

impl Target {
    fn permission(&self) -> Permission {
        match self {
            Self::Builtin(d) => d.permission,
            Self::Mcp(..) => Permission::Network,
            Self::Skill
            | Self::Ask(_)
            | Self::FindTool
            | Self::Summarize
            | Self::Lsp(false)
            | Self::EditorDiags
            | Self::OpenEditors
            | Self::TerminalOut
            | Self::Semantic
            | Self::Docs
            | Self::Recall
            | Self::Wakeup(_) => Permission::Read,
            Self::Lsp(true) => Permission::Write,
            Self::Subagent(r, _) => {
                if r.writes() {
                    Permission::Write
                } else {
                    Permission::Read
                }
            }
            // Both worktree tools only touch a worktree this task created, outside the working tree,
            // so they are edits: discarding it is the agent cleaning up its own scratch space. As
            // `delete` they needed an explicit opt-in the user never writes, which left every
            // subagent's worktree behind and failed the call.
            Self::Worktree(_) | Self::FastApply => Permission::Write,
            Self::Plan(true) => Permission::Write,
            Self::Plan(false) => Permission::Read,
        }
    }
    fn is_read(&self) -> bool {
        self.permission() == Permission::Read
    }
    /// Reads and subagents (each writer has its own worktree) can run concurrently.
    fn parallel_safe(&self) -> bool {
        (self.is_read() || matches!(self, Self::Subagent(..))) && !matches!(self, Self::Plan(_))
    }
}

impl Run {
    fn emit(&self, event: Value) {
        activity::observe(&self.rec.id, &event);
        (self.host.emit)(&self.rec.id, event);
    }

    fn save(&mut self) {
        self.rec.updated_ms = store::now_ms();
        if let Err(e) = self.host.store.save(&self.rec) {
            self.emit(json!({ "type": "warning", "message": format!("could not save task state: {e}") }));
        }
    }

    /// Tokens this task has spent, its subagents included: those of earlier prompts (merged into
    /// the metrics) and those that ended during this one (still in `sub_totals`), so the token
    /// budget holds in team mode too.
    fn total_tokens(&self) -> u64 {
        let own = self.rec.usage.input_tokens.unwrap_or(0) + self.rec.usage.output_tokens.unwrap_or(0);
        let live = self.sub_totals.lock().expect("subtotals lock").tokens;
        own + self.rec.metrics.subagent_tokens + live
    }

    /// Whether the token budget is spent, by this task or by any task of its tree.
    fn over_budget(&self) -> bool {
        match &self.budget {
            Some(b) => b.exhausted(),
            None => self.limits.max_total_tokens.is_some_and(|m| self.total_tokens() >= m),
        }
    }

    fn add_usage(&mut self, u: Usage) {
        if let Some(b) = &self.budget {
            b.add(u.input_tokens.unwrap_or(0) + u.output_tokens.unwrap_or(0));
        }
        let add = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        self.rec.usage = Usage {
            input_tokens: add(self.rec.usage.input_tokens, u.input_tokens),
            output_tokens: add(self.rec.usage.output_tokens, u.output_tokens),
            cached_tokens: add(self.rec.usage.cached_tokens, u.cached_tokens),
        };
    }

    /// The model's context window: the user's setting, else what the provider reports for the model,
    /// else the built-in estimate for the model family.
    async fn window_dynamic(&mut self) -> usize {
        let window = match self.limits.context_window_tokens {
            Some(tokens) => tokens,
            None => match crate::provider::context_window_dynamic(&self.host.providers, &self.provider, &self.cancel).await {
                Ok(dynamic) => dynamic,
                Err(_) => {
                    warn!("Failed to fetch dynamic context window, using static fallback");
                    crate::provider::context_window(&self.provider)
                }
            },
        };
        window.max(MIN_WINDOW)
    }

    /// Estimated prompt tokens: the character estimate, calibrated by the model's last real count.
    fn used_tokens(&self) -> usize {
        let tools: usize = self.tool_specs.iter().map(|t| t.name.len() + t.description.len() + t.input_schema.to_string().len()).sum();
        let est = compact::estimate_tokens(&self.rec.system, &self.rec.messages) + tools / compact::CHARS_PER_TOKEN;
        (est as f64 * self.token_ratio).ceil() as usize
    }

    /// Compresses the history in stages until it fits under the threshold; reports what it did.
    /// Only `messages` are ever touched. The tool list (`tool_specs`), the system prompt, and the
    /// `<tools>` guide in it are never compressed: a run that loses them starts inventing tool
    /// names and argument fields, which is far more expensive than the tokens they cost.
    async fn compress(&mut self, window: usize) {
        let limit = window * self.limits.compact_percent.clamp(30, 95) as usize / 100;
        let critical = window * 95 / 100;
        let before = self.used_tokens();
        if before <= limit {
            return;
        }
        // Mask late, not often: batch observation masking in 10-turn blocks to avoid invalidating
        // the KV prefix cache on every single turn once history crosses the threshold, unless
        // context pressure is critical (>= 95% of window).
        const PRUNE_BLOCK_TURNS: u32 = 10;
        if before < critical && self.last_prune_turn > 0 && self.rec.iterations.saturating_sub(self.last_prune_turn) < PRUNE_BLOCK_TURNS {
            return;
        }
        let note = json!({ "taskId": self.rec.id, "trigger": "auto", "beforeTokens": before, "windowTokens": window });
        let _ = self.hook_event(hooks::Event::PreCompact, None, note, None).await;
        let pruned = compact::prune(&mut self.rec.messages);
        if pruned.parts > 0 {
            self.last_prune_turn = self.rec.iterations;
        }
        let mut folded = 0;
        if self.used_tokens() > limit {
            let files: Vec<String> = self.rec.changed_files.iter().cloned().collect();
            folded = compact::compact(&mut self.rec.messages, &files);
        }
        // Repository excerpts are the last thing removed, and only while the history is still over the limit.
        let dropped = self.used_tokens() > limit && compact::drop_retrieval(&mut self.rec.messages) > 0;
        if pruned.parts > 0 || folded > 0 || dropped {
            self.rec.metrics.compactions += 1;
            self.emit(json!({
                "type": "compacted", "folded": folded, "pruned": pruned.parts, "droppedRetrieval": dropped,
                "beforeTokens": before, "afterTokens": self.used_tokens(), "windowTokens": window,
            }));
        }
    }

    #[instrument(skip(self), fields(task_id = %self.rec.id, provider_model = %self.provider.model))]
    async fn model_turn(&mut self, with_tools: bool) -> Result<crate::provider::ChatOutcome, ProviderError> {
        let id = self.rec.id.clone();
        let emit = self.host.emit.clone();
        let mut attempt = 0;
        loop {
            // Rebuilt on every attempt: after a fallback the model, its context window, the amount
            // of history that fits, and the request shape (e.g. Ollama's `num_ctx`) all change.
            let window = self.window_dynamic().await;
            self.compress(window).await;
            // A history saved while a run stopped between a tool call and its result is rejected
            // whole by the provider, so it is repaired before each request (and the repair is kept).
            if repair_history(&mut self.rec.messages) > 0 {
                self.emit(json!({
                    "type": "warning",
                    "message": "The earlier history was missing tool results (the run was interrupted). cortex filled them in and continues.",
                }));
                self.save();
            }
            let estimate = self.used_tokens() as f64 / self.token_ratio;
            let req = ChatRequest {
                system: Some(self.rec.system.clone()),
                messages: self.rec.messages.clone(),
                tools: if with_tools { self.tool_specs.clone() } else { Vec::new() },
                // Unset: the model's own room for an agent turn, not the request's 4096 default.
                max_tokens: Some(self.limits.max_output_tokens.unwrap_or_else(|| crate::provider::output_tokens(&self.provider))),
                temperature: None,
                context_window: u32::try_from(window).ok(),
                effort: self.limits.effort,
                session_id: Some(self.rec.id.clone()),
            };
            debug!(estimate = estimate, window = window, model = %self.provider.model, "Starting model turn");
            let started = Instant::now();
            // Whether this attempt already streamed text: a retry then tells the client to drop it.
            let streamed = std::sync::atomic::AtomicBool::new(false);
            let res = self
                .host
                .providers
                .stream_chat(&self.provider, &req, &self.cancel, |ev| {
                    if let StreamEvent::TextDelta { text } = ev {
                        streamed.store(true, std::sync::atomic::Ordering::Relaxed);
                        emit(&id, json!({ "type": "textDelta", "text": text }));
                    }
                })
                .await;
            let streamed = streamed.into_inner();
            self.rec.metrics.model_calls += 1;
            self.rec.metrics.model_ms += started.elapsed().as_millis() as u64;
            match res {
                Err(e) if e.retryable && attempt + 1 < PROVIDER_RETRIES => {
                    attempt += 1;
                    self.rec.metrics.retries += 1;
                    let wait = retry_wait(attempt, e.retry_after_ms);
                    // `discardText`: the text streamed in the failed attempt is not part of the answer.
                    self.emit(json!({ "type": "retry", "attempt": attempt, "reason": e.message, "waitMs": wait.as_millis() as u64, "discardText": streamed }));
                    tokio::select! {
                        _ = self.cancel.cancelled() => return Err(ProviderError::new(ErrorKind::Cancelled, "cancelled")),
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                Err(e) if e.retryable && !self.fallbacks.is_empty() => {
                    let next = self.fallbacks.remove(0);
                    self.rec.metrics.fallbacks += 1;
                    self.emit(json!({
                        "type": "modelSwitched",
                        "from": { "kind": self.provider.kind, "model": self.provider.model },
                        "to": { "kind": next.kind, "model": next.model },
                        "reason": e.message,
                    }));
                    self.rec.model = next.model.clone();
                    self.provider = next;
                    attempt = 0;
                }
                Ok(out) => {
                    if let Some(input) = out.usage.input_tokens.filter(|&i| i > 0 && estimate > 0.0) {
                        self.token_ratio = (input as f64 / estimate).clamp(0.5, 3.0);
                    }
                    let used = out.usage.input_tokens.map_or_else(|| self.used_tokens(), |i| i as usize);
                    self.emit(json!({ "type": "context", "usedTokens": used, "windowTokens": window }));
                    let t = out.usage.input_tokens.unwrap_or(0) + out.usage.output_tokens.unwrap_or(0);
                    info!(
                        input_tokens = out.usage.input_tokens.unwrap_or(0),
                        output_tokens = out.usage.output_tokens.unwrap_or(0),
                        local = is_local(&self.provider),
                        "model call"
                    );
                    if is_local(&self.provider) {
                        self.rec.metrics.local_tokens += t;
                    } else {
                        self.rec.metrics.billed_tokens += t;
                        match cost::estimate(&self.prices, &self.provider, &out.usage) {
                            Some(c) => self.rec.metrics.cost_usd += c,
                            None => self.rec.metrics.unpriced_tokens += t,
                        }
                    }
                    return Ok(out);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Puts the questions to the user and waits for the answers (or a dismissal).
    async fn ask(&self, call: &ToolCall, qs: &[Question]) -> Value {
        let note = json!({ "taskId": self.rec.id, "kind": "question", "message": qs.first().map_or("cortex has a question", |q| q.text.as_str()) });
        let _ = self.hook_event(hooks::Event::Notification, None, note, None).await;
        let req = AskRequest { task_id: self.rec.id.clone(), call_id: call.id.clone(), questions: qs.to_vec() };
        activity::asking(&self.rec.id, true);
        let answers = (self.host.ask)(req, self.cancel.clone()).await;
        activity::asking(&self.rec.id, false);
        answer_json(qs, answers)
    }

    /// Applies the permission policy and the user's answer. A policy denial is `Forbidden` (Blocked:
    /// nothing the model sends can change it); a denial the user chose is a plain failure it can
    /// react to by changing the approach.
    async fn decide(
        &mut self,
        call: &ToolCall,
        name: &str,
        permission: Permission,
        decision: Decision,
        hook_approved: bool,
    ) -> Result<(), tools::ToolError> {
        let denied = |why: &str| {
            tools::ToolError::new(
                ToolErrorKind::Forbidden,
                format!("Permission denied: {name} ({permission:?}) is blocked by the permission policy; {why}"),
            )
        };
        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(denied("do not call it again, use another way or tell the user what they must allow")),
            // A trusted hook (user settings or an installed plugin) answered for the user.
            Decision::Ask if hook_approved => {
                self.emit(json!({ "type": "approvalResolved", "callId": call.id, "decision": "Allow", "by": "hook" }));
                Ok(())
            }
            Decision::Ask => {
                let note = json!({ "taskId": self.rec.id, "kind": "approval", "tool": name, "message": format!("cortex needs your approval to run {name}") });
                let _ = self.hook_event(hooks::Event::Notification, Some(name), note, None).await;
                let req = ApprovalRequest {
                    task_id: self.rec.id.clone(),
                    call_id: call.id.clone(),
                    tool: name.into(),
                    permission,
                    input: call.input.clone(),
                    preview: preview(name, &call.input),
                };
                self.emit(json!({ "type": "approvalRequested", "callId": call.id, "tool": name }));
                let d = (self.host.approve)(req, self.cancel.clone()).await;
                self.emit(json!({ "type": "approvalResolved", "callId": call.id, "decision": format!("{d:?}") }));
                match d {
                    ApprovalDecision::Allow => Ok(()),
                    ApprovalDecision::AllowSession => {
                        self.policy.grant_session(name);
                        self.host.grants.lock().expect("grants lock").insert(name.into());
                        Ok(())
                    }
                    // The user decided, not the policy: the model may try another way.
                    ApprovalDecision::Deny => Err(tools::ToolError::new(
                        ToolErrorKind::Failed,
                        "The user denied this action. Do not retry it; adjust the approach or ask the user.",
                    )),
                }
            }
        }
    }

    fn ctx(&self) -> Result<Arc<ToolCtx>, String> {
        self.ctx_with(self.cancel.child_token())
    }

    fn ctx_with(&self, cancel: CancellationToken) -> Result<Arc<ToolCtx>, String> {
        let root = self
            .host
            .workspace
            .read()
            .expect("workspace lock")
            .as_ref()
            .map(|w| w.index.root().to_path_buf())
            .ok_or("no workspace is open")?;
        Ok(Arc::new(ToolCtx {
            root,
            workspace: self.host.workspace.clone(),
            cancel,
            seen: self.host.seen.clone(),
            edits: self.host.edits.clone(),
            task_id: Some(self.rec.id.clone()),
            allow_outside_edit: self.policy_cfg.outside_edits(),
        }))
    }

    /// Checks one call (availability, input shape, repeated failures, hooks, permission) and returns
    /// what to execute. Approval prompts happen here, once per call, and only after the hooks that
    /// can still block the call have run.
    async fn prepare(&mut self, call: &mut ToolCall) -> Result<Target, tools::ToolError> {
        let failed = |m: &str| tools::ToolError::new(ToolErrorKind::Failed, m);
        // Bad input is the model's to fix: a UserError tells it so instead of "the same call fails again".
        let invalid = |m: &str| tools::ToolError::new(ToolErrorKind::InvalidInput, m);
        let blocked = |m: &str| tools::ToolError::new(ToolErrorKind::Forbidden, m);
        // The top-level tool list stays byte-frozen across turns to preserve the KV prefix cache.
        // Deferred tools can still be called directly by name (or inspected via `find_tool`).
        let available = self.tool_specs.iter().any(|s| s.name == call.name) || self.deferred.iter().any(|s| s.name == call.name);
        if !available {
            return Err(blocked(&format!("Tool '{}' is not available in this mode.", call.name)));
        }
        let target = match tools::find(&call.name) {
            Some(def) => Target::Builtin(def),
            None if call.name == READ_SKILL => Target::Skill,
            None if call.name == "run_subagent" => match call.input["agent"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                // A named custom agent brings its own role; its name is kept as it was found.
                Some(n) => {
                    let a = agents::find(&self.agents, n).ok_or_else(|| {
                        let names = self.agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
                        invalid(&format!("unknown agent '{n}'; available agents: {}", if names.is_empty() { "(none)" } else { &names }))
                    })?;
                    Target::Subagent(a.role(), Some(a.name.clone()))
                }
                None => {
                    let raw = call.input["role"].as_str().unwrap_or_default();
                    let role = team::Role::parse(raw).ok_or_else(|| {
                        invalid(&format!("unknown role '{raw}'; use one of: {} (any capitalisation works)", team::Role::NAMES))
                    })?;
                    Target::Subagent(role, None)
                }
            },
            None if call.name == "run_plan" => {
                Target::Plan(call.input["steps"].as_array().into_iter().flatten().any(|s| self.step_writes(s)))
            }
            None if call.name == ASK_USER => Target::Ask(parse_questions(&call.input).map_err(|e| invalid(&e))?),
            None if call.name == FIND_TOOL => Target::FindTool,
            None if call.name == SUMMARIZE => Target::Summarize,
            None if call.name == LSP_QUERY => {
                let writes = call.input["kind"].as_str() == Some("rename")
                    || call.input["applyTitle"].as_str().is_some_and(|s| !s.trim().is_empty());
                Target::Lsp(writes)
            }
            None if call.name == EDITOR_DIAGS => Target::EditorDiags,
            None if call.name == OPEN_EDITORS => Target::OpenEditors,
            None if call.name == TERMINAL_OUT => Target::TerminalOut,
            None if call.name == FAST_APPLY => Target::FastApply,
            None if call.name == SEMANTIC => Target::Semantic,
            None if call.name == DOCS_SEARCH => Target::Docs,
            None if call.name == "recall" => Target::Recall,
            None if wakeup::name(&call.name).is_some() => Target::Wakeup(wakeup::name(&call.name).unwrap_or(wakeup::LIST)),
            None if call.name == "worktree_apply" => Target::Worktree("worktree_apply"),
            None if call.name == "worktree_discard" => Target::Worktree("worktree_discard"),
            None => self
                .mcp
                .get(&call.name)
                .map(|(c, t)| Target::Mcp(c.clone(), t.clone()))
                .ok_or_else(|| failed(&format!("Unknown tool '{}'.", call.name)))?,
        };
        if !call.input.is_object() {
            return Err(failed("Tool input must be a JSON object."));
        }
        let key = format!("{}:{}", call.name, call.input);
        if self.failures.get(&key).copied().unwrap_or(0) >= MAX_IDENTICAL_FAILURES {
            return Err(failed(
                "This exact call already failed twice. Change the approach (re-read the file, adjust the input, or choose another tool).",
            ));
        }
        let (outside_read, sensitive_read) = self.outside_read_check(call);
        let permission = if matches!(call.name.as_str(), "copy_file" | "move_file")
            && call.input["from"].as_str().is_some_and(|from| tools::outside_source(&self.cwd, from))
        {
            // Reading a file from outside the workspace is not covered by the workspace rules, so it
            // asks the user (and a read-only mode refuses it). Inside, both are ordinary edits.
            Permission::External
        } else if outside_read {
            Permission::External
        } else {
            target.permission()
        };
        // Hooks run before the approval prompt: a hook that blocks a call must not leave the user with
        // a prompt for work that will not happen, and an approval must not be able to override it.
        let payload = json!({ "taskId": self.rec.id, "tool": call.name, "input": call.input });
        let before = self.hook(hooks::Event::BeforeTool, &call.name, payload, None).await.map_err(|e| blocked(&e))?;
        // A beforeTool hook may rewrite the input of a registry or MCP tool (the agent's own tools
        // were already read from it above, so theirs stays as the model sent it).
        if let Some(new) = before.updated_input.filter(|v| v.is_object() && matches!(target, Target::Builtin(_) | Target::Mcp(..))) {
            self.emit(json!({ "type": "hook", "event": hooks::Event::BeforeTool, "command": "updatedInput", "blocked": false, "message": "a hook changed the tool input", "durationMs": 0 }));
            call.input = new;
        }
        self.hook_notes.lock().expect("hook notes lock").extend(before.context);
        // Re-check outside-workspace reads after any BeforeTool hook input rewrite.
        let (outside_read, sensitive_read) = if outside_read { (true, sensitive_read) } else { self.outside_read_check(call) };
        let permission = if outside_read { Permission::External } else { permission };
        let payload = json!({ "taskId": self.rec.id, "tool": call.name, "input": call.input });
        if matches!(permission, Permission::Write | Permission::Delete | Permission::External) {
            self.hook(hooks::Event::BeforeEdit, &call.name, payload.clone(), None).await.map_err(|e| blocked(&e))?;
        }
        if VALIDATION_TOOLS.contains(&call.name.as_str()) {
            self.hook(hooks::Event::BeforeValidation, &call.name, payload, None).await.map_err(|e| blocked(&e))?;
        }
        // A command that deletes files skips the edit log, so it asks in every mode (see policy).
        let deletes = (call.name == "run_command").then(|| tools::validate::command_deletes(&call.input)).flatten();
        let (name, permission, decision) = match &deletes {
            Some(_) => (policy::COMMAND_DELETE.to_owned(), Permission::Delete, self.policy.decide_command_delete()),
            // Chrome mode: the user approves every browser call in VS Code.
            None if self.chrome && call.name == "browser" => {
                (call.name.clone(), permission, self.policy.decide_supervised(&call.name, permission))
            }
            // Sensitive paths outside the workspace (~/.ssh, ~/.aws, etc.) always prompt per call.
            None if sensitive_read => {
                let denied = self.policy.config.deny.iter().any(|d| policy::tool_matches(d, &call.name) || policy::tool_matches(d, "read_outside"));
                let d = if denied { policy::Decision::Deny } else { policy::Decision::Ask };
                (format!("{}:outside", call.name), Permission::External, d)
            }
            // Any read outside the workspace prompts the user in every mode (including Auto and ReadOnly)
            // unless the user granted `read_outside` for this session.
            None if outside_read => {
                let key = "read_outside".to_owned();
                let denied = self.policy.config.deny.iter().any(|d| policy::tool_matches(d, &call.name) || policy::tool_matches(d, &key));
                let d = if denied {
                    policy::Decision::Deny
                } else if self.policy.has_session_grant(&key) {
                    policy::Decision::Allow
                } else {
                    policy::Decision::Ask
                };
                (key, Permission::External, d)
            }
            None => (call.name.clone(), permission, self.policy.decide(&call.name, permission)),
        };
        self.decide(call, &name, permission, decision, before.approve).await?;
        Ok(target)
    }

    /// Returns `(is_outside_workspace, is_sensitive_credential_path)` when a read/list/inspect tool
    /// targets any path outside the workspace root.
    fn outside_read_check(&self, call: &ToolCall) -> (bool, bool) {
        const PATH_TOOLS: &[&str] = &[
            "read_file",
            "read_range",
            "list_files",
            "get_file_metadata",
            "detect_language",
            "get_file_outline",
            "read_symbol",
            "ast_search",
            "render_svg",
            "export_png",
        ];
        if PATH_TOOLS.contains(&call.name.as_str()) {
            if let Some(p) = call.input["path"].as_str() {
                return (tools::outside_source(&self.cwd, p), tools::sensitive_outside_path(&self.cwd, p));
            }
        } else if call.name == "read_multiple_files" {
            if let Some(paths) = call.input["paths"].as_array() {
                let mut outside = false;
                let mut sensitive = false;
                for p in paths.iter().filter_map(Value::as_str) {
                    if tools::outside_source(&self.cwd, p) {
                        outside = true;
                        if tools::sensitive_outside_path(&self.cwd, p) {
                            sensitive = true;
                        }
                    }
                }
                return (outside, sensitive);
            }
        }
        (false, false)
    }

    /// The hook context for this task: the event, the tool and its file, and the token budget.
    fn hook_context(
        &self,
        event: hooks::Event,
        tool: Option<&str>,
        payload: Value,
        severity: Option<errors::Severity>,
    ) -> hooks::HookContext {
        let mut ctx = hooks::HookContext::new(event, tool, payload);
        (ctx.budget_used, ctx.budget_limit, ctx.severity) = (Some(self.total_tokens()), self.limits.max_total_tokens, severity);
        ctx
    }

    /// Runs the lifecycle hooks for a tool event on a blocking thread; Err means a hook blocked it.
    async fn hook(
        &self,
        event: hooks::Event,
        tool: &str,
        payload: Value,
        severity: Option<errors::Severity>,
    ) -> Result<hooks::Outcome, String> {
        self.hook_event(event, Some(tool), payload, severity).await
    }

    /// Runs the hooks of any event (`tool` is None for task events); Err means a hook blocked it.
    async fn hook_event(
        &self,
        event: hooks::Event,
        tool: Option<&str>,
        payload: Value,
        severity: Option<errors::Severity>,
    ) -> Result<hooks::Outcome, String> {
        if !self.hooks.iter().any(|h| h.event == event) {
            return Ok(hooks::Outcome::default());
        }
        let ctx = self.hook_context(event, tool, payload, severity);
        let (hooks, cwd, cancel) = (self.hooks.clone(), self.cwd.clone(), self.cancel.clone());
        // A hook that crashed may have been the one meant to block, so a crash blocks (fails closed).
        let results = match tokio::task::spawn_blocking(move || hooks::run(&hooks, &ctx, &cwd, &cancel)).await {
            Ok(r) => r,
            Err(e) => {
                let why = format!("the {event:?} hooks crashed ({e}); the action is blocked to be safe");
                self.emit(json!({ "type": "warning", "message": format!("Hooks: {why}") }));
                return Err(why);
            }
        };
        for o in &results {
            self.emit(json!({ "type": "hook", "event": event, "command": o.command, "blocked": o.blocked, "message": o.message(), "durationMs": o.duration_ms }));
        }
        let out = hooks::Outcome::from_results(results);
        match out.blocked() {
            Some(o) => Err(format!("Blocked by a {event:?} hook ({}): {}", o.command, o.message())),
            None => Ok(out),
        }
    }

    /// The `stop` (or, in a subagent, `subagentStop`) hooks: the reason to go on when one blocks.
    async fn stop_reason(&self, again: bool) -> Option<String> {
        let event = if self.depth > 0 { hooks::Event::SubagentStop } else { hooks::Event::Stop };
        let payload = json!({ "taskId": self.rec.id, "text": self.rec.final_text, "stop_hook_active": again });
        // The model gets the hook's reason, not the "Blocked by a … hook (command)" wrapper.
        self.hook_event(event, None, payload, None).await.err().map(|e| e.split_once("): ").map_or(e.clone(), |(_, r)| r.to_owned()))
    }

    /// Whether a plan step (as the model sent it) edits: its custom agent's mode, else its role's.
    fn step_writes(&self, step: &Value) -> bool {
        match step["agent"].as_str().and_then(|n| agents::find(&self.agents, n)) {
            Some(a) => a.writes,
            None => serde_json::from_value::<team::Role>(step["role"].clone()).map_or(true, |r: team::Role| r.writes()),
        }
    }

    /// The role and custom agent of a plan step.
    fn step_target(&self, step: &PlanStep) -> Result<(team::Role, Option<agents::AgentDef>), String> {
        match step.agent.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            Some(n) => {
                let a = agents::find(&self.agents, n).ok_or_else(|| format!("step '{}': unknown agent '{n}'", step.id))?;
                Ok((a.role(), Some(a.clone())))
            }
            None => Ok((step.role.ok_or_else(|| format!("step '{}' needs a role or an agent", step.id))?, None)),
        }
    }

    async fn subagent(&self, role: team::Role, agent: Option<String>, call: &ToolCall) -> Result<Value, String> {
        let agent = agent.as_deref().and_then(|n| agents::find(&self.agents, n));
        if call.input["background"] != true {
            return self.spawn_sub(role, agent, call, &[], None, None).await.map(|(v, _)| v);
        }
        // A background subagent: the lead goes on at once, and the report comes as a message.
        let job = self.setup_sub(role, agent, call, &[], None, None).await?;
        let (bg, name, child) = (self.background.clone(), job.name.clone(), job.child_id.clone());
        let mut guard = BackgroundJob::start(&bg, format!("Background subagent {name} (task {child})"));
        guard.task = Some(child.clone());
        let (n2, c2) = (name.clone(), child.clone());
        tokio::spawn(async move {
            let report = match job.finish().await {
                Ok((v, _)) => format!(
                    "Background subagent {n2} (task {c2}) ended with status {}. Its result:\n{}",
                    v["status"].as_str().unwrap_or("unknown"),
                    truncate(&v.to_string(), MAX_BACKGROUND_REPORT_CHARS)
                ),
                Err(e) => format!("Background subagent {n2} (task {c2}) failed: {e}"),
            };
            bg.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(report);
            guard.done();
        });
        Ok(json!({
            "background": true, "name": name, "taskId": child,
            "message": "The subagent works in the background. Its report comes to you as a message when it ends; continue with other work now and do not poll for it.",
        }))
    }

    /// Runs a subagent to completion. Writers get a fresh worktree (with `base` patches applied as
    /// a commit) and their own workspace index; their events are forwarded to this task as
    /// `subagent` events. A custom `agent` brings its instructions, tools, model, and turn limit.
    /// Returns the tool result and, for writers, the full patch.
    async fn spawn_sub(
        &self,
        role: team::Role,
        agent: Option<&agents::AgentDef>,
        call: &ToolCall,
        base: &[String],
        provider: Option<ProviderConfig>,
        step: Option<&str>,
    ) -> Result<(Value, Option<String>), String> {
        self.setup_sub(role, agent, call, base, provider, step).await?.finish().await
    }

    /// Prepares a subagent (its model, worktree, workspace, and run parameters) as a job that owns
    /// everything it needs, so it can also run in its own task.
    async fn setup_sub(
        &self,
        role: team::Role,
        agent: Option<&agents::AgentDef>,
        call: &ToolCall,
        base: &[String],
        provider: Option<ProviderConfig>,
        step: Option<&str>,
    ) -> Result<SubJob, String> {
        let slot = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err("cancelled".into()),
            slot = self.sub_slots.clone().acquire_owned() => slot.map_err(|_| "subagent queue closed")?,
        };
        if self.over_budget() {
            return Err("token budget exhausted".into());
        }
        let n = self.sub_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let label = agent
            .map_or_else(|| format!("{role:?}"), |a| a.name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(20).collect());
        let name = call.input["name"]
            .as_str()
            .filter(|s| team::valid_name(s))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}-{label}-{n}", self.rec.id).to_lowercase());
        let objective = call.input["objective"].as_str().unwrap_or_default();
        let context = call.input["context"].as_str().unwrap_or_default();
        let provider = provider
            .or_else(|| self.role_providers.iter().find(|r| r.role == role).map(|r| r.provider.clone()))
            // Research only reads and reports, so the cheap helper model does it when one is set.
            .or_else(|| self.helper.clone().filter(|_| role == team::Role::Research && agent.is_none()))
            .unwrap_or_else(|| self.provider.clone());
        let provider = agents::provider_for(&provider, agent);
        let mut host = self.host.clone();
        host.store = Store::new(None);
        host.seen = Arc::default();
        host.edits = Arc::default();
        let mut dir = None;
        if role.writes() {
            let (repo, cancel, nm, base) = (self.cwd.clone(), self.cancel.clone(), name.clone(), base.to_vec());
            let d = tokio::task::spawn_blocking(move || team::create_with_base(&repo, &nm, &base, &cancel))
                .await
                .map_err(|e| e.to_string())??;
            self.worktrees.lock().expect("worktrees lock").insert(name.clone(), false);
            let d2 = d.clone();
            let excludes =
                self.host.workspace.read().expect("workspace lock").as_ref().map(|w| w.index.extra_excludes().to_vec()).unwrap_or_default();
            let ws =
                match tokio::task::spawn_blocking(move || Workspace::open(&d2, &excludes)).await.map_err(|e| e.to_string()).and_then(|r| r)
                {
                    Ok(ws) => ws,
                    Err(e) => {
                        let (repo, nm) = (self.cwd.clone(), name.clone());
                        let _ = tokio::task::spawn_blocking(move || team::remove(&repo, &nm, true, false, &CancellationToken::new())).await;
                        self.worktrees.lock().expect("worktrees lock").remove(&name);
                        return Err(e);
                    }
                };
            host.workspace = Arc::new(RwLock::new(Some(ws)));
            dir = Some(d);
        }
        let child_id = format!("{}-sub{n}", self.rec.id);
        let (parent_emit, parent_id, nm) = (self.host.emit.clone(), self.rec.id.clone(), name.clone());
        host.emit =
            Arc::new(move |task, ev| parent_emit(&parent_id, json!({ "type": "subagent", "name": nm, "taskId": task, "event": ev })));
        let mut policy = self.policy_cfg.clone();
        if !role.writes() {
            policy.allow_all = false;
        }
        if role.writes() && policy.mode == Mode::AskBeforeEdit {
            policy.mode = Mode::AskBeforeExecution; // Writes land in the isolated worktree, reviewed later.
        }
        let params = RunParams {
            images: Vec::new(),
            prompt: format!(
                "{}\n\nObjective:\n{objective}\n\nContext from the lead agent:\n{}",
                role.brief(),
                if context.is_empty() { "(none)" } else { context }
            ),
            provider: provider.clone(),
            chat_mode: if role.writes() { ChatMode::Agent } else { ChatMode::Ask },
            policy,
            editor: EditorContext::default(),
            limits: Limits {
                context_budget_tokens: self.limits.context_budget_tokens.min(1600),
                max_iterations: agent.and_then(|a| a.max_iterations).unwrap_or(SUBAGENT_ITERATIONS),
                deadline_secs: Some(SUBAGENT_DEADLINE_SECS),
                // A subagent may spend only what is left of the lead's budget, not a budget of its own.
                max_total_tokens: self.limits.max_total_tokens.map(|m| m.saturating_sub(self.total_tokens()).max(1)),
                ..self.limits.clone()
            },
            task_id: Some(child_id.clone()),
            routes: Vec::new(),
            fallbacks: self.fallbacks.clone(),
            prices: self.prices.clone(),
            role_providers: Vec::new(),
            helper: self.helper.clone(),
            embeddings: self.embeddings.clone(),
            isolated: self.isolated,
            chrome: self.chrome,
            depth: self.depth + 1,
            agent: agent.cloned(),
            budget: self.budget.clone(),
        };
        Ok(SubJob {
            _slot: slot,
            host,
            params,
            child_id,
            name,
            role,
            agent_name: agent.map(|a| a.name.clone()),
            provider,
            dir,
            step: step.map(str::to_owned),
            objective: objective.to_owned(),
            parent_emit: self.host.emit.clone(),
            parent_id: self.rec.id.clone(),
            subagents: self.host.subagents.clone(),
            sub_totals: self.sub_totals.clone(),
            cwd: self.cwd.clone(),
            cancel: self.cancel.clone(),
        })
    }

    /// Worktree name for a plan step: unique per task and within `team::valid_name` limits.
    fn step_worktree(&self, step: &str) -> String {
        let id: String = self.rec.id.chars().rev().take(48 - step.len() - 1).collect::<Vec<_>>().into_iter().rev().collect();
        format!("{id}-{step}")
    }

    /// Runs one plan step as a subagent. `deps` are (id, result) of direct dependencies; `base`
    /// holds the patches of all writing ancestors, in dependency order.
    async fn run_step(
        &self,
        step: &PlanStep,
        target: &(team::Role, Option<agents::AgentDef>),
        deps: Vec<(String, Value)>,
        base: Vec<String>,
        call_id: &str,
    ) -> (usize, Result<(Value, Option<String>), String>) {
        let mut context = step.context.clone();
        for (id, out) in &deps {
            context
                .push_str(&format!("\n\nResult of step {id}:\n{}", truncate(out["report"].as_str().unwrap_or(""), MAX_DEP_REPORT_CHARS)));
        }
        let (role, agent) = (target.0, target.1.as_ref());
        let sub = ToolCall {
            id: format!("{call_id}:{}", step.id),
            name: "run_subagent".into(),
            input: json!({ "role": role, "agent": agent.map(|a| &a.name), "objective": step.objective, "context": context, "name": self.step_worktree(&step.id) }),
        };
        (0, self.spawn_sub(role, agent, &sub, &base, None, Some(&step.id)).await)
    }

    /// Runs a plan: a scheduler starts every step whose dependencies are done, up to the parallel
    /// limit, then the work of writing steps is merged into the working tree in dependency order.
    async fn run_plan(&self, call: &ToolCall) -> Result<Value, String> {
        let input: PlanInput = serde_json::from_value(call.input.clone()).map_err(|e| format!("invalid plan: {e}"))?;
        let steps = input.steps;
        let order = plan_order(&steps)?;
        let targets: Vec<(team::Role, Option<agents::AgentDef>)> = steps.iter().map(|s| self.step_target(s)).collect::<Result<_, _>>()?;
        let max = self.limits.max_parallel.clamp(1, MAX_PARALLEL) as usize;
        self.emit(json!({
            "type": "planStarted", "callId": call.id, "maxParallel": max,
            "steps": steps.iter().zip(&targets).map(|(s, (role, agent))| json!({
                "id": s.id, "role": role, "agent": agent.as_ref().map(|a| &a.name), "objective": s.objective, "dependsOn": s.depends_on
            })).collect::<Vec<_>>(),
        }));
        let index: HashMap<&str, usize> = steps.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
        let priority = plan_priority(&steps, &order, &index);
        let mut results: HashMap<usize, StepResult> = HashMap::new();
        let mut started: HashSet<usize> = HashSet::new();
        let mut running = FuturesUnordered::new();
        loop {
            // Start every ready step; a step whose dependency failed is skipped, which can make more steps ready.
            let mut changed = !self.cancel.is_cancelled();
            while changed {
                changed = false;
                for &i in &priority {
                    if running.len() >= max || started.contains(&i) {
                        continue;
                    }
                    let s = &steps[i];
                    let deps: Vec<usize> = s.depends_on.iter().map(|d| index[d.as_str()]).collect();
                    if !deps.iter().all(|d| results.contains_key(d)) {
                        continue;
                    }
                    started.insert(i);
                    let failed: Vec<&str> = deps.iter().filter(|d| !results[*d].ok).map(|d| steps[*d].id.as_str()).collect();
                    if !failed.is_empty() {
                        let reason = format!("skipped: needs {} which did not finish", failed.join(", "));
                        self.emit(json!({ "type": "stepSkipped", "step": s.id, "reason": reason }));
                        results.insert(
                            i,
                            StepResult { ok: false, out: json!({ "status": "skipped", "report": reason }), patch: None, worktree: None },
                        );
                        changed = true;
                        continue;
                    }
                    let direct = deps.iter().map(|d| (steps[*d].id.clone(), results[d].out.clone())).collect();
                    let mut ancestors: Vec<usize> = Vec::new();
                    let mut todo = deps.clone();
                    while let Some(a) = todo.pop() {
                        if !ancestors.contains(&a) {
                            ancestors.push(a);
                            todo.extend(steps[a].depends_on.iter().map(|d| index[d.as_str()]));
                        }
                    }
                    let base = order.iter().filter(|o| ancestors.contains(o)).filter_map(|o| results[o].patch.clone()).collect();
                    let target = &targets[i];
                    running.push(async move {
                        let (_, r) = self.run_step(s, target, direct, base, &call.id).await;
                        (i, r)
                    });
                }
            }
            let Some((i, res)) = running.next().await else { break };
            let r = match res {
                Ok((out, patch)) => {
                    StepResult { ok: out["status"] == "completed", worktree: out["worktree"].as_str().map(str::to_owned), out, patch }
                }
                Err(e) => StepResult { ok: false, out: json!({ "status": "failed", "report": e }), patch: None, worktree: None },
            };
            results.insert(i, r);
        }
        let mut changed: Vec<Value> = Vec::new();
        let mut operations: Vec<Value> = Vec::new();
        let mut merges: HashMap<usize, Value> = HashMap::new();
        if input.merge && !self.cancel.is_cancelled() {
            for &i in &order {
                let Some(name) = results
                    .get(&i)
                    .filter(|r| r.ok && r.patch.as_deref().is_some_and(|p| !p.trim().is_empty()))
                    .and_then(|r| r.worktree.clone())
                else {
                    continue;
                };
                let ctx = self.ctx()?;
                let (repo, cancel, nm) = (self.cwd.clone(), self.cancel.clone(), name.clone());
                let res = tokio::task::spawn_blocking(move || {
                    let r = team::merge(&ctx, &repo, &nm, &cancel);
                    if r.is_ok() {
                        let _ = team::remove(&repo, &nm, true, true, &cancel);
                    }
                    r
                })
                .await
                .map_err(|e| e.to_string())?;
                let ok = res.is_ok();
                let m = match res {
                    Ok(v) => {
                        self.worktrees.lock().expect("worktrees lock").remove(&name);
                        for ch in v["changed"].as_array().into_iter().flatten() {
                            changed.push(json!({ "path": ch["path"], "diff": ch["diff"], "operation": v["operation"] }));
                        }
                        operations.push(v["operation"].clone());
                        json!({ "merged": true, "files": v["files"] })
                    }
                    Err(e) => json!({ "merged": false, "error": e, "worktree": name }),
                };
                self.emit(
                    json!({ "type": "merged", "step": steps[i].id, "name": name, "ok": ok, "files": m["files"], "error": m["error"] }),
                );
                merges.insert(i, m);
            }
        }
        let report: Vec<Value> = order
            .iter()
            .map(|&i| {
                let s = &steps[i];
                let r = results.get(&i);
                let out = r.map(|r| &r.out);
                let mut v = json!({
                    "id": s.id,
                    "role": targets[i].0,
                    "agent": targets[i].1.as_ref().map(|a| &a.name),
                    "status": out.map_or(json!("cancelled"), |o| o["status"].clone()),
                    "report": out.and_then(|o| o["report"].as_str()).map(|t| truncate(t, MAX_DEP_REPORT_CHARS)),
                    "changedFiles": out.map(|o| o["changedFiles"].clone()),
                    "validations": out.map(|o| o["validations"].clone()),
                });
                if let Some(m) = merges.get(&i) {
                    v["merge"] = m.clone();
                    if m["merged"] == false {
                        v["patch"] = json!(r.and_then(|r| r.patch.as_deref()).map(|p| truncate(p, MAX_PATCH_CHARS)));
                    }
                } else if let Some(w) = r.and_then(|r| r.worktree.as_ref()).filter(|_| !input.merge) {
                    v["worktree"] = json!(w);
                }
                v
            })
            .collect();
        Ok(json!({
            "steps": report,
            "changed": changed,
            "operations": operations,
            "next": "Check each step's result. Resolve failed merges yourself, then run the project's checks.",
        }))
    }

    fn skipped_checks(&self) -> Vec<String> {
        if self.rec.changed_files.is_empty() {
            return Vec::new();
        }
        let ws = self.host.workspace.read().expect("workspace lock");
        let Some(w) = ws.as_ref() else { return Vec::new() };
        let c = &w.project.commands;
        [
            ("format", "format_code", &c.format),
            ("lint", "run_linter", &c.lint),
            ("tests", "run_tests", &c.test),
            ("build", "check_build", &c.build),
        ]
        .iter()
        .filter(|(_, tool, cmds)| {
            !cmds.is_empty()
                && !self.rec.validations.iter().any(|v| v.tool == *tool || (*tool == "check_build" && v.tool == "get_diagnostics"))
        })
        .map(|(name, _, cmds)| format!("{name} ({})", cmds[0].argv.join(" ")))
        .collect()
    }

    async fn execute(&self, target: &Target, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let started = Instant::now();
        let permission = target.permission();
        // The blocking hooks already ran in `prepare`, before the approval prompt.
        self.emit(json!({ "type": "toolStarted", "callId": call.id, "tool": call.name, "input": call.input, "permission": permission }));
        let _exclusive = if matches!(permission, Permission::GitWrite | Permission::Install) || call.name == "format_code" {
            Some(tokio::select! {
                _=self.cancel.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
                guard=jobs::acquire(self.cwd.clone())=>guard,
            })
        } else {
            None
        };
        let res = match target {
            Target::Builtin(def) if INDEX_QUERIES.contains(&def.name) => self.command_with(def, call, COMMAND_HANDOFF).await,
            Target::Builtin(def) if matches!(def.name, "run_tests" | "check_build" | "run_linter" | "get_diagnostics") => {
                self.start_background(def, call)
            }
            Target::Builtin(def) if def.name == "run_command" => {
                let cmd = command_text(&call.input["command"]);
                if call.input["background"] == false || jobs::exclusive(&cmd) {
                    self.foreground(def, call).await
                } else if call.input["background"] == true
                    || call.input.get("dependsOn").is_some()
                    || tools::exec::is_long_command(&cmd)
                    || jobs::slow(jobs::key(&self.cwd, &cmd))
                {
                    self.start_background(def, call)
                } else {
                    self.command_with(def, call, COMMAND_HANDOFF).await
                }
            }
            Target::Wakeup(name) => {
                self.wakeups.call(name, &call.input, |_| Err(tools::ToolError::new(ToolErrorKind::Failed, "no tool context needed")))
            }
            Target::Builtin(def) => {
                // The user can stop this call alone; the task goes on.
                let stop = self.cancel.child_token();
                let key = format!("{}:{}", self.rec.id, call.id);
                self.host.tool_cancels.lock().expect("tool cancels lock").insert(key.clone(), stop.clone());
                // Only read-only calls with a transient failure run again, a few times at most.
                let mut retries = 0;
                let res = loop {
                    let ctx = match self.ctx_with(stop.child_token()) {
                        Ok(c) => c,
                        Err(e) => break Err(tools::ToolError::new(ToolErrorKind::Failed, e)),
                    };
                    // A user message, or a background job's report, ends a wait early, so the
                    // model reads it now and does not sleep past finished work.
                    let res = if tools::schedule::is_wait(def.name) {
                        use tools::schedule::Interrupt;
                        let (steers, id, bg) = (self.host.steers.clone(), self.rec.id.clone(), self.background.clone());
                        let waiting = move || {
                            if steers.lock().expect("steers lock").get(&id).is_some_and(|q| !q.is_empty()) {
                                Some(Interrupt::Message)
                            } else if !bg.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty() {
                                Some(Interrupt::Background)
                            } else {
                                None
                            }
                        };
                        tools::schedule::call_interruptible(def, ctx, call.input.clone(), waiting).await
                    } else {
                        tools::call(def, ctx, call.input.clone()).await
                    };
                    let Err(e) = &res else { break res };
                    let failure = errors::Error { retry_count: retries, ..errors::Error::from_tool(&call.name, e) };
                    if !target.parallel_safe() || !failure.is_retryable() {
                        break res;
                    }
                    retries = failure.retry().retry_count;
                    let jitter =
                        u64::from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()));
                    let wait = tools::retry_backoff(retries, jitter);
                    info!(tool = %call.name, attempt = retries, wait_ms = wait.as_millis() as u64, "retrying a read-only tool call after a retryable error");
                    let cancelled = tokio::select! {
                        _ = stop.cancelled() => true,
                        _ = tokio::time::sleep(wait) => false,
                    };
                    if cancelled {
                        break Err(tools::ToolError::new(ToolErrorKind::Cancelled, "cancelled"));
                    }
                };
                self.host.tool_cancels.lock().expect("tool cancels lock").remove(&key);
                if stop.is_cancelled() && !self.cancel.is_cancelled() {
                    Err(tools::ToolError::new(ToolErrorKind::Cancelled, USER_STOPPED))
                } else {
                    res
                }
            }
            Target::Subagent(role, agent) => {
                self.subagent(*role, agent.clone(), call).await.map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e))
            }
            Target::Plan(_) => self.run_plan(call).await.map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e)),
            Target::Ask(qs) => Ok(self.ask(call, qs).await),
            Target::FindTool => {
                let found = match_tools(&self.deferred, &call.input);
                // Return discovered schemas inside the tool_result tail instead of mutating
                // `self.tool_specs`, keeping the prefix KV cache byte-frozen.
                let schemas: Vec<Value> = self
                    .deferred
                    .iter()
                    .filter(|s| found.contains(&s.name))
                    .map(|s| json!({ "name": s.name, "description": s.description, "input_schema": s.input_schema }))
                    .collect();
                Ok(json!({
                    "loaded": found,
                    "schemas": schemas,
                    "note": if found.is_empty() {
                        "No tool matched; check the names in the find_tool description."
                    } else {
                        "Call them directly by name from the next step using the schemas above."
                    }
                }))
            }
            Target::Summarize => self.summarize(call).await,
            Target::Lsp(_) => self.lsp_query(call).await,
            Target::EditorDiags => self.editor_diagnostics(call).await,
            Target::OpenEditors => self.open_editors(call).await,
            Target::TerminalOut => self.terminal_output().await,
            Target::FastApply => self.fast_apply_edit(call).await,
            Target::Semantic => self.semantic_search(call).await,
            Target::Docs => self.docs_search(call).await,
            Target::Recall => {
                let query = call.input["query"]
                    .as_str()
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .ok_or_else(|| tools::ToolError::invalid("query is required"))?;
                let limit = call.input["limit"].as_u64().unwrap_or(5).clamp(1, 20) as usize;
                Ok(recall::recall(self.host.store.data_dir().as_deref(), &self.cwd, query, limit))
            }
            Target::Worktree(op) => {
                let name = call.input["name"].as_str().unwrap_or_default().to_owned();
                let (repo, cancel, op) = (self.cwd.clone(), self.cancel.clone(), *op);
                let applied = self.worktrees.lock().expect("worktrees lock").get(&name).copied();
                if applied.is_none() {
                    return Err(tools::ToolError::new(
                        ToolErrorKind::NotFound,
                        format!("no subagent worktree named '{name}' in this task"),
                    ));
                }
                let ctx = self.ctx().map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e))?;
                let res = tokio::task::spawn_blocking(move || match op {
                    "worktree_apply" => team::merge(&ctx, &repo, &name, &cancel).map(|v| (v, true)),
                    _ => team::remove(&repo, &name, true, false, &cancel).map(|_| (json!({ "discarded": name }), false)),
                })
                .await
                .map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e.to_string()))?
                .map_err(|e| tools::ToolError::new(ToolErrorKind::Conflict, e))?;
                let wt = call.input["name"].as_str().unwrap_or_default().to_owned();
                if res.1 {
                    // The merge is in the edit log (reviewable and undoable) and reindexed.
                    self.worktrees.lock().expect("worktrees lock").insert(wt, true);
                } else {
                    self.worktrees.lock().expect("worktrees lock").remove(&wt);
                }
                Ok(res.0)
            }
            Target::Skill => {
                let name = call.input["name"].as_str().unwrap_or_default();
                self.skills
                    .get(name)
                    .map(|b| json!({ "name": name, "instructions": b }))
                    .ok_or_else(|| tools::ToolError::new(ToolErrorKind::NotFound, format!("no skill named '{name}'")))
            }
            Target::Mcp(client, tool) if tool.read_only && !self.chrome => jobs::mcp_read(self, client.clone(), tool.clone(), call).await,
            Target::Mcp(client, tool) => client
                .call(tool, call.input.clone(), &self.cancel)
                .await
                .map(tools::limit_output)
                .map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e)),
        };
        info!(tool = %call.name, ok = res.is_ok(), class = ?res.as_ref().err().map(|e| e.kind.class()), ms = started.elapsed().as_millis() as u64, "tool call");
        if res.as_ref().is_ok_and(|v| v["background"] == true && v["jobId"] == call.id) {
            return res;
        }
        // Closed-loop post-edit diagnostics: pull live Problems errors/warnings from VS Code
        // immediately after file edits so the model self-heals without burning a shell turn.
        let mut res = res;
        if let Ok(ref mut v) = res {
            let paths: Vec<String> =
                v["changed"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str().map(str::to_owned)).collect();
            if !paths.is_empty() {
                if let Some(rpc) = &self.host.client_rpc {
                    let fut = rpc("editor/diagnostics", json!({ "paths": paths }), self.cancel.clone());
                    if let Ok(Some(d)) = tokio::time::timeout(Duration::from_millis(1_500), fut).await {
                        if let Some(arr) = d["diagnostics"].as_array().filter(|a| !a.is_empty()) {
                            if let Some(toon) = tools::logs::to_toon("diagnostics", arr) {
                                v["diagnosticsToon"] = json!(toon);
                            } else {
                                v["diagnostics"] = Value::Array(arr.clone());
                            }
                        }
                    }
                }
            }
        }
        let after = json!({ "taskId": self.rec.id, "tool": call.name, "input": call.input, "ok": res.is_ok() });
        let severity = res.as_ref().err().map(|e| errors::Error::from_tool(&call.name, e).severity);
        if let Ok(o) = self.hook(hooks::Event::AfterTool, &call.name, after.clone(), severity).await {
            self.hook_notes.lock().expect("hook notes lock").extend(o.context);
        }
        if res.as_ref().is_ok_and(|v| v["changed"].as_array().is_some_and(|a| !a.is_empty())) {
            let _ = self.hook(hooks::Event::AfterEdit, &call.name, after, None).await;
        }
        res
    }

    /// `semantic_search`: embeds the project's changed chunks (the first call embeds them all, with
    /// progress notes), then returns the chunks closest to the query.
    async fn semantic_search(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        use crate::context::semantic;
        let fail = |m: String| tools::ToolError::new(ToolErrorKind::Failed, m);
        let query = call.input["query"]
            .as_str()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or_else(|| tools::ToolError::invalid("query is required"))?;
        let limit = call.input["limit"].as_u64().unwrap_or(8).clamp(1, 20) as usize;
        let glob = match call.input["glob"].as_str().filter(|g| !g.trim().is_empty()) {
            Some(g) => Some(globset::Glob::new(g).map_err(|e| tools::ToolError::invalid(format!("bad glob: {e}")))?.compile_matcher()),
            None => None,
        };
        // Zero-API-cost BM25 fallback when no embedding model is configured: only chunk files matching `glob`.
        if self.embeddings.is_none() {
            let pieces = {
                let ws = self.host.workspace.read().expect("workspace lock");
                let w = ws.as_ref().ok_or_else(|| fail("no workspace is open".into()))?;
                let mut pieces = Vec::new();
                for f in w
                    .index
                    .files()
                    .filter(|f| !crate::context::index::is_secret(&f.rel) && glob.as_ref().is_none_or(|g| g.is_match(&f.rel)))
                {
                    let Some(c) = f.content.as_deref() else { continue };
                    pieces.extend(semantic::code_pieces(&f.rel, c));
                }
                pieces
            };
            let hits: Vec<Value> = semantic::bm25_search(&pieces, query, limit, |_| true)
                .into_iter()
                .map(|(score, p)| {
                    json!({
                        "path": p.source,
                        "startLine": p.start,
                        "endLine": p.end,
                        "score": (score * 100.0).round() / 100.0,
                        "text": truncate(&p.text, MAX_HIT_CHARS),
                    })
                })
                .collect();
            return Ok(json!({ "mode": "bm25", "hits": hits }));
        }
        // The files, read once: (root, every chunk to embed/rank, and each file's text for the hits).
        let (root, pieces, texts) = {
            let ws = self.host.workspace.read().expect("workspace lock");
            let w = ws.as_ref().ok_or_else(|| fail("no workspace is open".into()))?;
            let mut pieces = Vec::new();
            let mut texts = HashMap::new();
            // Secret-looking files are never sent to the embedding provider.
            for f in w.index.files().filter(|f| !crate::context::index::is_secret(&f.rel)) {
                let Some(c) = f.content.clone() else { continue };
                pieces.extend(semantic::code_pieces(&f.rel, &c));
                texts.insert(f.rel.clone(), c);
            }
            (w.index.root().to_path_buf(), pieces, texts)
        };
        let cfg = self.embeddings.clone().expect("embeddings checked above");
        let data = self.host.store.data_dir().ok_or_else(|| fail("no data folder for the index".into()))?;
        let path = semantic::code_store_path(&data, &root);
        let model = format!("{:?}:{}", cfg.kind, cfg.model);
        let mut cache = SEMANTIC_CACHE.lock().await;
        let store = match cache.as_mut() {
            Some((cached_path, s)) if *cached_path == path => s,
            _ => {
                *cache = Some((path.clone(), semantic::Store::load(&path)));
                &mut cache.as_mut().unwrap().1
            }
        };
        let todo = store.plan(&model, pieces, false);
        if todo.len() > semantic::BATCH {
            self.emit(json!({ "type": "warning", "message": format!("Semantic search: embedding {} code chunks with {} (later searches only embed changed files).", todo.len(), cfg.model) }));
        }
        for batch in todo.chunks(semantic::BATCH) {
            let embed: Vec<String> = batch.iter().map(semantic::embed_text).collect();
            let vecs = match self.host.providers.embed(&cfg, &embed, &self.cancel).await {
                Ok(v) => v,
                Err(e) => {
                    // Keep the batches already embedded, so the next search does not repeat them.
                    let _ = store.save(&path);
                    return Err(fail(format!("embedding failed: {}", e.message)));
                }
            };
            for (p, v) in batch.iter().zip(vecs) {
                store.add(
                    semantic::Piece { source: p.source.clone(), start: p.start, end: p.end, title: String::new(), text: p.text.clone() },
                    v,
                    false,
                );
            }
        }
        if !todo.is_empty() {
            let _ = store.save(&path);
        }
        let q = self
            .host
            .providers
            .embed(&cfg, &[query.to_owned()], &self.cancel)
            .await
            .map_err(|e| fail(format!("embedding failed: {}", e.message)))?;
        let hits = store.search(&q[0], limit, |c| glob.as_ref().is_none_or(|g| g.is_match(&c.source)));
        let results: Vec<Value> = hits
            .into_iter()
            .map(|(score, c)| {
                let text = texts.get(&c.source).map(|t| t.lines().skip(c.start - 1).take(c.end + 1 - c.start).collect::<Vec<_>>().join("\n")).unwrap_or_default();
                json!({ "path": c.source, "startLine": c.start, "endLine": c.end, "score": (score * 1000.0).round() / 1000.0, "text": truncate(&text, MAX_HIT_CHARS) })
            })
            .collect();
        Ok(json!({ "query": query, "chunks": store.chunks.len(), "results": results }))
    }

    /// `docs_search`: the best passages of the indexed library docs.
    async fn docs_search(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let fail = |m: String| tools::ToolError::new(ToolErrorKind::Failed, m);
        let query = call.input["query"]
            .as_str()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or_else(|| tools::ToolError::invalid("query is required"))?;
        let limit = call.input["limit"].as_u64().unwrap_or(6).clamp(1, 20) as usize;
        let source = call.input["source"].as_str().map(str::trim).filter(|s| !s.is_empty());
        let data = self.host.store.data_dir().ok_or_else(|| fail("no data folder for docs".into()))?;
        let mut r = crate::docs::search(&self.host.providers, self.embeddings.as_ref(), &data, source, query, limit, &self.cancel)
            .await
            .map_err(fail)?;
        for hit in r["results"].as_array_mut().into_iter().flatten() {
            if let Some(t) = hit["text"].as_str() {
                hit["text"] = json!(truncate(t, MAX_HIT_CHARS));
            }
        }
        Ok(r)
    }

    /// A helper model (or the task's model) reads a file and returns a short summary, so the file
    /// itself never enters this conversation.
    async fn lsp_query(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let rpc = self
            .host
            .client_rpc
            .as_ref()
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code LSP bridge is not connected in this session"))?;
        let kind = call.input["kind"].as_str().ok_or_else(|| tools::ToolError::invalid("kind is required"))?;
        let raw_path = call.input["path"].as_str().ok_or_else(|| tools::ToolError::invalid("path is required"))?;
        let ctx = self.ctx().map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e))?;
        let (abs, rel) = ctx.resolve_existing(raw_path)?;
        let (line, character) = if let Some(sym) = call.input["symbol"].as_str().filter(|s| !s.trim().is_empty()) {
            let text = std::fs::read_to_string(&abs).map_err(|e| tools::ToolError::io(e, &rel))?;
            let lang = crate::context::symbols::parser_lang(&abs)
                .ok_or_else(|| tools::ToolError::invalid(format!("no Tree-sitter parser for {rel}; pass 1-based line and col")))?;
            let spans = crate::context::symbols::symbol_spans(lang, &text, sym);
            let chosen = match call.input["line"].as_u64() {
                Some(l) => spans.iter().find(|s| s.start_line == l as u32).or_else(|| spans.first()),
                None => spans.first(),
            }
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::NotFound, format!("symbol '{sym}' not found in {rel}")))?;
            (chosen.name_line, chosen.name_col)
        } else {
            let l = call.input["line"].as_u64().ok_or_else(|| tools::ToolError::invalid("pass either symbol or line"))?;
            let c = call.input["col"].as_u64().unwrap_or(1);
            (l.saturating_sub(1) as u32, c.saturating_sub(1) as u32)
        };
        let mut payload = json!({ "kind": kind, "path": rel, "line": line, "character": character });
        if let Some(nn) = call.input["newName"].as_str().filter(|s| !s.trim().is_empty()) {
            payload["newName"] = json!(nn);
        }
        if let Some(at) = call.input["applyTitle"].as_str().filter(|s| !s.trim().is_empty()) {
            payload["applyTitle"] = json!(at);
        }
        let mut out = tokio::time::timeout(Duration::from_secs(10), rpc("editor/lsp", payload, self.cancel.clone()))
            .await
            .map_err(|_| tools::ToolError::new(ToolErrorKind::Timeout, "VS Code LSP request timed out"))?
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code LSP request failed"))?;
        if let Some(locs) = out["locations"].as_array() {
            if let Some(toon) = tools::logs::to_toon("locations", locs) {
                out["locationsToon"] = json!(toon);
                out.as_object_mut().map(|m| m.remove("locations"));
            }
        }
        Ok(out)
    }

    async fn editor_diagnostics(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let rpc = self
            .host
            .client_rpc
            .as_ref()
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code editor bridge is not connected in this session"))?;
        let paths: Vec<String> =
            call.input["paths"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let mut out = tokio::time::timeout(
            Duration::from_secs(5),
            rpc("editor/diagnostics", json!({ "paths": paths, "settle": false }), self.cancel.clone()),
        )
        .await
        .map_err(|_| tools::ToolError::new(ToolErrorKind::Timeout, "VS Code diagnostics request timed out"))?
        .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code diagnostics request failed"))?;
        if let Some(arr) = out["diagnostics"].as_array() {
            if let Some(toon) = tools::logs::to_toon("diagnostics", arr) {
                out["diagnosticsToon"] = json!(toon);
                out.as_object_mut().map(|m| m.remove("diagnostics"));
            }
        }
        Ok(out)
    }

    async fn open_editors(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let rpc = self
            .host
            .client_rpc
            .as_ref()
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code editor bridge is not connected in this session"))?;
        let include_unsaved = call.input["includeUnsaved"].as_bool().unwrap_or(false);
        tokio::time::timeout(
            Duration::from_secs(5),
            rpc("editor/openEditors", json!({ "includeUnsaved": include_unsaved }), self.cancel.clone()),
        )
        .await
        .map_err(|_| tools::ToolError::new(ToolErrorKind::Timeout, "VS Code open editors request timed out"))?
        .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code open editors request failed"))
    }

    async fn terminal_output(&self) -> Result<Value, tools::ToolError> {
        let rpc = self
            .host
            .client_rpc
            .as_ref()
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code editor bridge is not connected in this session"))?;
        tokio::time::timeout(Duration::from_secs(5), rpc("editor/terminalOutput", json!({}), self.cancel.clone()))
            .await
            .map_err(|_| tools::ToolError::new(ToolErrorKind::Timeout, "VS Code terminal output request timed out"))?
            .ok_or_else(|| tools::ToolError::new(ToolErrorKind::Failed, "VS Code terminal output request failed"))
    }

    async fn fast_apply_edit(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let fail = |m: String| tools::ToolError::new(ToolErrorKind::Failed, m);
        let raw_path = call.input["path"].as_str().ok_or_else(|| tools::ToolError::invalid("path is required"))?;
        let sketch = call.input["sketch"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| tools::ToolError::invalid("sketch is required"))?;
        let instruction = call.input["instruction"].as_str().unwrap_or("Apply the edit sketch cleanly.");
        let ctx = self.ctx().map_err(fail)?;
        let (abs, rel) = ctx.resolve_existing(raw_path)?;
        let before = std::fs::read_to_string(&abs).map_err(|e| tools::ToolError::io(e, &rel))?;
        let provider = self.helper.clone().unwrap_or_else(|| self.provider.clone());
        let req = ChatRequest {
            system: Some("You are a fast code-merge engine. Merge the user's edit sketch (which uses `// ... existing code ...` placeholders) into the original file. Output ONLY the complete merged file content with no markdown fences and no explanation.".into()),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentPart::Text {
                    text: format!("Instruction: {instruction}\n\n<original path=\"{rel}\">\n{before}\n</original>\n\n<sketch>\n{sketch}\n</sketch>"),
                }],
            }],
            tools: Vec::new(),
            max_tokens: Some(crate::provider::output_tokens(&provider)),
            temperature: Some(0.0),
            context_window: None,
            effort: None,
            session_id: None,
        };
        let out = self.host.providers.stream_chat(&provider, &req, &self.cancel, |_| {}).await.map_err(|e| fail(e.message))?;
        let mut merged = out.text.trim().to_owned();
        if let Some(rest) = merged.strip_prefix("```") {
            let body = rest.split_once('\n').map(|(_, b)| b).unwrap_or(rest);
            merged = body.strip_suffix("```").unwrap_or(body).trim_end().to_owned();
        }
        if !merged.ends_with('\n') && before.ends_with('\n') {
            merged.push('\n');
        }
        if merged.is_empty() {
            return Err(fail("fast_apply_edit merger returned empty output".into()));
        }
        if let Some(lang) = crate::context::symbols::parser_lang(&abs) {
            if !crate::context::symbols::has_syntax_error(lang, &before) && crate::context::symbols::has_syntax_error(lang, &merged) {
                return Err(tools::ToolError::invalid(format!("fast_apply_edit in {rel} introduced a syntax error; file not modified")));
            }
        }
        tools::edit::commit(&ctx, "fast_apply_edit", vec![tools::edit::Change { abs, rel, before: Some(before), after: Some(merged) }])
    }

    async fn summarize(&self, call: &ToolCall) -> Result<Value, tools::ToolError> {
        let fail = |m: String| tools::ToolError::new(ToolErrorKind::Failed, m);
        let path = call.input["path"].as_str().unwrap_or_default();
        let ctx = self.ctx().map_err(fail)?;
        let (rel, text) = tools::fs::read_text(&ctx, path)?;
        let numbered: String = text.lines().enumerate().map(|(n, l)| format!("{:>5} {l}\n", n + 1)).collect();
        let cut = numbered.len() > MAX_SUMMARY_SOURCE_CHARS;
        let source = truncate(&numbered, MAX_SUMMARY_SOURCE_CHARS);
        let question = call.input["question"]
            .as_str()
            .filter(|q| !q.trim().is_empty())
            .unwrap_or("What does this file do, and what are its main parts?");
        let provider = self.helper.clone().unwrap_or_else(|| self.provider.clone());
        let req = ChatRequest {
            system: Some("You summarize one source file for a coding agent that will not read it. Be short and exact: the file's purpose, its main parts with their line numbers, and the answer to the question. Quote names exactly. If the file does not answer the question, say so.".into()),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentPart::Text { text: format!("<file path=\"{rel}\">\n{source}</file>\n\nQuestion: {question}") }],
            }],
            tools: Vec::new(),
            max_tokens: Some(SUMMARY_TOKENS),
            temperature: None,
            context_window: None,
            effort: None,
            session_id: None,
        };
        let out = self.host.providers.stream_chat(&provider, &req, &self.cancel, |_| {}).await.map_err(|e| fail(e.message))?;
        let t = out.usage.input_tokens.unwrap_or(0) + out.usage.output_tokens.unwrap_or(0);
        if let Some(b) = &self.budget {
            b.add(t);
        }
        let mut totals = self.sub_totals.lock().expect("sub totals lock");
        totals.tokens += t;
        match (is_local(&provider), cost::estimate(&self.prices, &provider, &out.usage)) {
            (true, _) => {}
            (false, Some(c)) => totals.cost_usd += c,
            (false, None) => totals.unpriced += t,
        }
        Ok(json!({ "path": rel, "lines": text.lines().count(), "summary": out.text.trim(), "model": provider.model, "partial": cut }))
    }

    /// A repeated read whose earlier result is still in the conversation, unchanged: a short note
    /// points back to it instead of sending the same content again.
    fn unchanged_read(&mut self, call: &ToolCall, result: &str) -> Option<String> {
        if !REREAD_TOOLS.contains(&call.name.as_str()) {
            return None;
        }
        let key = format!("{}:{}", call.name, call.input);
        let hash = tools::fingerprint(result);
        if let Some((h, prev)) = self.reads.get(&key).filter(|(h, _)| *h == hash) {
            let still_there = self.rec.messages.iter().flat_map(|m| m.content.iter()).any(|p| {
                matches!(p, ContentPart::ToolResult { tool_use_id, content, .. } if tool_use_id == prev && tools::fingerprint(content) == *h)
            });
            if still_there {
                return Some(
                    json!({ "unchanged": true, "sameAs": prev, "note": "Same result as an earlier call with this input, which is still above in this conversation. Use that, or read a different range." })
                        .to_string(),
                );
            }
        }
        self.reads.insert(key, (hash, call.id.clone()));
        None
    }

    fn record(&mut self, call: &ToolCall, res: &Result<Value, tools::ToolError>, reported: bool) -> ContentPart {
        let key = format!("{}:{}", call.name, call.input);
        let (content, is_error, shown) = match res {
            Ok(v) => {
                self.failures.remove(&key);
                for ch in v["changed"].as_array().into_iter().flatten() {
                    if let Some(p) = ch["path"].as_str() {
                        self.rec.changed_files.insert(p.into());
                        let op = if ch["operation"].is_null() { &v["operation"] } else { &ch["operation"] };
                        self.emit(json!({ "type": "fileChanged", "path": p, "diff": ch["diff"], "operation": op }));
                    }
                }
                let ops = v["operations"].as_array().into_iter().flatten().chain(std::iter::once(&v["operation"]));
                self.rec.operations.extend(ops.filter_map(Value::as_u64).map(|o| o as usize));
                if VALIDATION_TOOLS.contains(&call.name.as_str()) && v["background"] != true {
                    self.rec.validations.push(jobs::validation(&call.name, v));
                }
                // The chat shows the whole output; the model gets the errors and the end, and
                // read_log for the rest, so a noisy command does not ride along on every later turn.
                let mut for_model = v.clone();
                let shown = v.to_string();
                if tools::logs::shorten(&mut for_model, &format!("{}-{}", self.rec.id, call.id)) {
                    (for_model.to_string(), false, shown)
                } else {
                    (shown.clone(), false, shown)
                }
            }
            Err(e) => {
                *self.failures.entry(key).or_default() += 1;
                let r = errors::Error::from_tool(&call.name, e).render();
                (r.clone(), true, r)
            }
        };
        let content = truncate(&content, MAX_HISTORY_RESULT_CHARS);
        let content = if is_error { content } else { self.unchanged_read(call, &content).unwrap_or(content) };
        let pending = res.as_ref().is_ok_and(|v| v["background"] == true && v["jobId"] == call.id);
        if !pending && !reported {
            self.emit(json!({
                "type": "toolFinished", "callId": call.id, "tool": call.name, "ok": !is_error,
                "output": truncate(&shown, MAX_EVENT_OUTPUT_CHARS), "tokens": compact::chars_to_tokens(content.len()),
            }));
        }
        ContentPart::ToolResult { tool_use_id: call.id.clone(), tool_name: Some(call.name.clone()), content, is_error }
    }

    /// Runs one response's tool calls. Consecutive read-only calls run concurrently; anything that
    /// writes or executes runs alone, in order, so writes never race.
    async fn run_calls(&mut self, calls: &[ToolCall]) -> Round {
        // Owned, so a beforeTool hook can rewrite a call's input before it runs.
        let mut calls: Vec<ToolCall> = calls.to_vec();
        let mut results: Vec<Option<ContentPart>> = vec![None; calls.len()];
        let mut any_ok = false;
        // A round where every failure was a policy denial is not the model looping: nothing it does
        // to the input can help, and counting it towards `STUCK_ROUNDS` ended otherwise working tasks.
        let mut any_fixable = false;
        let mut note = |call: &ToolCall, res: &Result<Value, tools::ToolError>| match res {
            Ok(_) => any_ok = true,
            // Optional upkeep tools (`remember`, `todo_write`) never count towards killing a task as Stuck.
            Err(_) if HOUSEKEEPING_TOOLS.contains(&call.name.as_str()) => {}
            Err(e) => any_fixable |= errors::Error::from_tool(&call.name, e).severity != errors::Severity::Blocked,
        };
        // Images that read_file loaded: the model sees them after the results of this round.
        let mut images: Vec<ContentPart> = Vec::new();
        let mut i = 0;
        let mut carry: Option<(usize, Target)> = None;
        while i < calls.len() || carry.is_some() {
            let mut batch: Vec<(usize, Target)> = carry.take().into_iter().collect();
            let solo = batch.first().is_some_and(|(_, t)| !t.parallel_safe());
            while !solo && i < calls.len() {
                let n = i;
                i += 1;
                match self.prepare(&mut calls[n]).await {
                    Err(e) => {
                        let res = Err(e);
                        note(&calls[n], &res);
                        results[n] = Some(self.record(&calls[n], &res, false));
                    }
                    Ok(t) if t.parallel_safe() => batch.push((n, t)),
                    Ok(t) => {
                        // A write or command runs alone, after the reads collected so far.
                        if batch.is_empty() {
                            batch.push((n, t));
                        } else {
                            carry = Some((n, t));
                        }
                        break;
                    }
                }
            }
            let started = Instant::now();
            let mut outs = Vec::with_capacity(batch.len());
            {
                let mut reads = Vec::new();
                let mut agents = Vec::new();
                for (n, t) in &batch {
                    let future = self.execute(t, &calls[*n]);
                    let queue = if matches!(t, Target::Subagent(..)) { &mut agents } else { &mut reads };
                    queue.push(async move { (*n, future.await) });
                }
                let mut pending = futures_util::stream::select(
                    futures_util::stream::iter(reads).buffer_unordered(8),
                    futures_util::stream::iter(agents).buffer_unordered(self.limits.max_parallel.clamp(1, MAX_PARALLEL) as usize),
                );
                while let Some((n, mut res)) = pending.next().await {
                    let image = res.as_mut().ok().and_then(tools::fs::take_image);
                    let reported = batch.len() > 1 && !res.as_ref().is_ok_and(|v| v["background"] == true);
                    if reported {
                        let output = match &res {
                            Ok(v) => v.to_string(),
                            Err(e) => errors::Error::from_tool(&calls[n].name, e).render(),
                        };
                        self.emit(json!({
                            "type":"toolFinished", "callId":calls[n].id, "tool":calls[n].name, "ok":res.is_ok(),
                            "output":truncate(&output,MAX_EVENT_OUTPUT_CHARS),
                            "tokens":compact::chars_to_tokens(output.len().min(MAX_HISTORY_RESULT_CHARS))
                        }));
                    }
                    outs.push((n, res, image, reported));
                }
            }
            outs.sort_by_key(|(n, ..)| *n);
            self.rec.metrics.tool_ms += started.elapsed().as_millis() as u64;
            for (n, res, image, reported) in outs {
                if let Some((media_type, data)) = image {
                    images.push(ContentPart::Image { media_type, data });
                }
                note(&calls[n], &res);
                results[n] = Some(self.record(&calls[n], &res, reported));
            }
            if self.cancel.is_cancelled() {
                break;
            }
        }
        let mut parts: Vec<ContentPart> = results
            .into_iter()
            .zip(calls)
            .map(|(r, c)| {
                r.unwrap_or_else(|| ContentPart::ToolResult {
                    tool_use_id: c.id.clone(),
                    tool_name: Some(c.name.clone()),
                    content: errors::Error::cancelled().render(),
                    is_error: true,
                })
            })
            .collect();
        parts.extend(images);
        Round { parts, any_ok, any_fixable }
    }

    /// One last model turn without tools, so a run that hit a limit ends with a summary of its work.
    /// A failure here keeps the original status: the summary is a best effort.
    async fn synthesize(&mut self, limit: &str) {
        self.rec
            .messages
            .push(Message { role: Role::User, content: vec![ContentPart::Text { text: errors::Error::budget_exhausted(limit).render() }] });
        let Ok(out) = self.model_turn(false).await else { return };
        self.add_usage(out.usage);
        self.emit(json!({ "type": "usage", "usage": self.rec.usage, "costUsd": self.rec.metrics.cost_usd }));
        if out.text.is_empty() {
            return;
        }
        let text = out.text;
        self.rec.final_text = text.clone();
        self.emit(json!({ "type": "assistantMessage", "text": text, "toolCalls": 0 }));
        self.rec.messages.push(Message { role: Role::Assistant, content: vec![ContentPart::Text { text }] });
    }

    async fn foreground(&self, def: &'static tools::ToolDef, call: &ToolCall) -> tools::ToolResult {
        let (_, done) = self.launch(def, call, false)?;
        done.await.map_err(|_| tools::ToolError::new(ToolErrorKind::Failed, "command worker stopped"))?
    }

    fn start_background(&self, def: &'static tools::ToolDef, call: &ToolCall) -> Result<Value, tools::ToolError> {
        self.launch(def, call, true).map(|(pending, _)| pending)
    }

    fn handoff(
        &self,
        call: &ToolCall,
        pending: Value,
        done: &mut tokio::sync::oneshot::Receiver<Result<Value, tools::ToolError>>,
    ) -> Result<Value, tools::ToolError> {
        self.emit(json!({"type":"toolBackground","tool":call.name,"callId":call.id,"command":pending["command"],"state":"running"}));
        done.close();
        match done.try_recv() {
            Ok(result) => result,
            Err(_) => Ok(pending),
        }
    }

    /// Starts a command in its own task. Returns what to tell the model if the command keeps running,
    /// plus the receiver that delivers the result when it ends first. Whoever still holds the
    /// receiver when the command ends gets the value; dropping it makes the task report the output
    /// as a message instead.
    #[allow(clippy::type_complexity)]
    fn launch(
        &self,
        def: &'static tools::ToolDef,
        call: &ToolCall,
        immediate: bool,
    ) -> Result<(Value, tokio::sync::oneshot::Receiver<Result<Value, tools::ToolError>>), tools::ToolError> {
        // Refused before it starts, so a background `sleep` is not reported later as a failure.
        if tools::exec::is_sleep_command(&command_text(&call.input["command"])) {
            return Err(tools::ToolError::new(ToolErrorKind::Forbidden, tools::exec::SLEEP_BLOCKED));
        }
        let mut input = call.input.clone();
        if let Some(o) = input.as_object_mut() {
            o.remove("background");
        }
        // Stop on the row (`agent/cancelTool`) ends this command only; cancelling the task ends it too.
        let stop = self.cancel.child_token();
        let ctx = self.ctx_with(stop.clone()).map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e))?;
        let check = VALIDATION_TOOLS.contains(&def.name);
        let search = INDEX_QUERIES.contains(&def.name);
        let (dependencies, completion) = self.background.dependencies.register(&call.id, &mut input)?;
        let plan = check.then(|| tools::validate::planned(&ctx, def.name, input.clone())).transpose()?;
        let command =
            if search { def.name.to_owned() } else { plan.as_ref().map_or_else(|| command_text(&input["command"]), |p| p.argv.join(" ")) };
        let cwd = plan.as_ref().map(|p| p.cwd.as_str()).filter(|s| !s.is_empty()).unwrap_or_else(|| input["cwd"].as_str().unwrap_or("."));
        let directory = if search { ctx.root.clone() } else { ctx.resolve(cwd)?.0 };
        let history_key = jobs::key(&self.cwd, &command);
        let heavy = check || jobs::exclusive(&command) || (tools::exec::is_long_command(&command) && !jobs::service(&command));
        let key = format!("{}:{}", self.rec.id, call.id);
        let cancels = self.host.tool_cancels.clone();
        cancels.lock().expect("tool cancels lock").insert(key.clone(), stop.clone());
        let original = call.clone();
        let (bg, emit, task, call_id, tool) =
            (self.background.clone(), self.host.emit.clone(), self.rec.id.clone(), call.id.clone(), call.name.clone());
        let task_cancel = self.cancel.clone();
        let guard = BackgroundJob::start(&bg, format!("Background command `{command}` (call {call_id})"));
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        if immediate {
            rx.close();
            self.emit(json!({"type":"toolBackground","tool":call.name,"callId":call.id,"command":command,"state":"queued"}));
        }
        let job = command.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let mut res = async {
                jobs::ready(dependencies, &stop).await?;
                let _permit = if heavy {
                    Some(tokio::select! {
                        _=stop.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
                        permit=jobs::acquire(directory)=>permit
                    })
                } else {
                    None
                };
                if immediate {
                    emit(&task, json!({"type":"toolBackground","tool":tool,"callId":call_id,"command":job,"state":"running"}));
                }
                if let Some(expected) = plan {
                    if tools::validate::planned(&ctx, def.name, input.clone())? != expected {
                        return Err(tools::ToolError::invalid("project command changed while queued; request the check again"));
                    }
                }
                let stamp = || ctx.with_workspace(|w| crate::context::graph::fingerprint(&w.index));
                let before = if check || (heavy && jobs::verification(&job)) { Some(stamp()?) } else { None };
                let run_at = Instant::now();
                let mut value =
                    if search { jobs::index_read(def, ctx.clone(), input).await? } else { tools::call(def, ctx.clone(), input).await? };
                if !search {
                    jobs::remember(history_key, run_at.elapsed());
                }
                if check {
                    let c = ctx.clone();
                    tokio::task::spawn_blocking(move || tools::validate::reconcile(&c))
                        .await
                        .map_err(|e| tools::ToolError::new(ToolErrorKind::Failed, e.to_string()))?;
                }
                if let Some(before) = before {
                    if before != stamp()? {
                        value["outdated"] = json!(true);
                    }
                }
                Ok(value)
            }
            .await;
            cancels.lock().expect("tool cancels lock").remove(&key);
            // Stopped from its own chat row: say so, rather than as a bare cancellation.
            let stopped =
                stop.is_cancelled() && !task_cancel.is_cancelled() && !res.as_ref().is_err_and(|e| e.kind == ToolErrorKind::Timeout);
            let outdated = res.as_ref().is_ok_and(|v| v["outdated"] == true);
            let timed_out = res.as_ref().is_ok_and(|v| v["result"]["timedOut"] == true || v["timedOut"] == true)
                || res.as_ref().is_err_and(|e| e.kind == ToolErrorKind::Timeout);
            let (ok, output) = match &res {
                _ if stopped => (false, json!({ "error": { "kind": "cancelled", "message": USER_STOPPED } }).to_string()),
                Ok(v) => {
                    (!outdated && !timed_out && v["result"]["success"].as_bool().or(v["success"].as_bool()).unwrap_or(true), v.to_string())
                }
                Err(e) => (false, json!({ "error": e }).to_string()),
            };
            // A dropped receiver means the caller moved on: the output becomes a message instead.
            if stopped {
                res = Err(tools::ToolError::new(ToolErrorKind::Cancelled, USER_STOPPED));
            }
            let _ = completion.send(Some(ok && !task_cancel.is_cancelled()));
            if let Err(mut result) = tx.send(res) {
                let state = if stopped || task_cancel.is_cancelled() {
                    "cancelled"
                } else if timed_out {
                    "timedOut"
                } else if outdated {
                    "outdated"
                } else if ok {
                    "finished"
                } else {
                    "failed"
                };
                emit(
                    &task,
                    json!({"type":"toolFinished","callId":call_id,"tool":tool,"ok":ok,"output":truncate(&output,MAX_EVENT_OUTPUT_CHARS),"background":true,"jobState":state,"durationMs":started.elapsed().as_millis() as u64}),
                );
                let validation = check.then(|| jobs::validation(&tool, result.as_ref().unwrap_or(&Value::Null)));
                let short = if let Ok(value) = &mut result {
                    tools::logs::shorten(value, &format!("{task}-{call_id}"));
                    value.to_string()
                } else {
                    output
                };
                let note =
                    if outdated { " Files changed during execution. Recheck the current files before claiming verification." } else { "" };
                let report = format!(
                    "Background command `{job}` (call {call_id}) {state}.{note} Its result:
{}",
                    truncate(&short, MAX_BACKGROUND_REPORT_CHARS)
                );
                bg.finished.lock().expect("finished checks").push((original, ok, validation));
                bg.done.lock().expect("background lock").push(report);
            }
            guard.done();
        });
        let pending = json!({
            "jobId":call.id, "background": true,
            "command": command,
            "message": format!(
                "`{command}` is still running, so it continues in the background beside your work. Its output comes to you as a message when it ends. Do not wait, sleep, or poll for it: continue with other work now."
            ),
        });
        Ok((pending, rx))
    }

    /// Runs a command while it is quick: its output comes back as the tool result. A command still
    /// running after `handoff` is left to the background, so a slow typecheck, build, or install never
    /// holds the loop: the agent keeps working and the output arrives as a message.
    async fn command_with(&self, def: &'static tools::ToolDef, call: &ToolCall, handoff: Duration) -> Result<Value, tools::ToolError> {
        let (pending, mut done) = self.launch(def, call, false)?;
        match tokio::time::timeout(handoff, &mut done).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(tools::ToolError::new(ToolErrorKind::Failed, "command worker stopped")),
            Err(_) => self.handoff(call, pending, &mut done),
        }
    }

    /// Waits until a background command ends or the user sends a message (true), or the task is
    /// cancelled (false). False when none run. A message must not wait for a long-running job
    /// (a dev server, a watcher): the user answered the reply, so the model takes the next step.
    async fn wait_background(&self) -> bool {
        let bg = &self.background;
        let steered = || self.host.steers.lock().expect("steers lock").get(&self.rec.id).is_some_and(|q| !q.is_empty());
        loop {
            let changed = bg.changed.notified();
            if !bg.done.lock().expect("background lock").is_empty() || steered() {
                return true;
            }
            if bg.running.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                return !bg.done.lock().expect("background lock").is_empty() || steered();
            }
            tokio::select! {
                _ = changed => {}
                _ = self.cancel.cancelled() => return false,
                _ = tokio::time::sleep(STEER_POLL) => {}
            }
        }
    }

    /// Saves the workspace as the next snapshot of this task's timeline (`timelineSnapshot`). A
    /// failure never stops the task: the first one is reported as a warning.
    async fn snap(&mut self, label: String) {
        let Some(root) = self.timeline_root.clone() else { return };
        let id = self.rec.id.clone();
        let res = tokio::task::spawn_blocking(move || timeline::Timeline::open(&root)?.snapshot(&id, &label))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        match res {
            Ok(Some(s)) => self.emit(json!({ "type": "timelineSnapshot", "snapshot": s })),
            Ok(None) => {}
            Err(e) => {
                warn!(error = %e, "timeline snapshot failed");
                if !std::mem::replace(&mut self.timeline_warned, true) {
                    self.emit(json!({ "type": "warning", "message": format!("The timeline could not save a snapshot: {e}") }));
                }
            }
        }
    }

    /// Sleeps (status `sleeping`) until a wake-up fires or the user sends a message: then true, and
    /// they join the conversation. False when nothing is pending any more or the task is cancelled.
    async fn sleep_until_wakeup(&mut self) -> bool {
        let since = Instant::now();
        self.rec.status = Status::Sleeping;
        self.save();
        self.emit(self.wakeups.sleeping_event());
        let (steers, id) = (self.host.steers.clone(), self.rec.id.clone());
        let woke = self.wakeups.wait(|| steers.lock().expect("steers lock").get(&id).is_some_and(|q| !q.is_empty())).await;
        self.slept += since.elapsed();
        let by = if !woke {
            if self.cancel.is_cancelled() { "cancelled" } else { "nothingPending" }
        } else if self.wakeups.has_fired() {
            "wakeup"
        } else {
            "message"
        };
        self.rec.status = Status::Running;
        self.emit(
            json!({ "type": "awake", "by": by, "sleptMs": since.elapsed().as_millis() as u64, "pending": self.wakeups.list()["pending"] }),
        );
        self.save();
        woke && self.take_steers().await
    }

    /// Moves the steering messages and finished background reports into the conversation. Returns whether there were any.
    async fn take_steers(&mut self) -> bool {
        let texts = self.host.steers.lock().expect("steers lock").get_mut(&self.rec.id).map(std::mem::take).unwrap_or_default();
        // Background reports are not shown as steers: their chat row already has the output.
        let mut reports = std::mem::take(&mut *self.background.done.lock().expect("background lock"));
        let finished = std::mem::take(&mut *self.background.finished.lock().expect("finished checks"));
        for (call, ok, check) in finished {
            if let Some(v) = check {
                self.rec.validations.push(v);
            }
            let after = json!({"taskId":self.rec.id,"tool":call.name,"input":call.input,"ok":ok});
            if let Ok(o) = self.hook(hooks::Event::AfterTool, &call.name, after, None).await {
                reports.extend(o.context);
            }
        }
        // Context from hooks (`additionalContext`) joins the same way, marked as coming from a hook.
        reports.extend(
            std::mem::take(&mut *self.hook_notes.lock().expect("hook notes lock"))
                .into_iter()
                .map(|c| format!("<hook_context>\n{c}\n</hook_context>")),
        );
        // Fired wake-ups: the model's own note, or a finished `wait_until` check (their rows show them).
        reports.extend(self.wakeups.take_fired());
        for (text, steered) in texts.iter().map(|t| (t, true)).chain(reports.iter().map(|t| (t, false))) {
            let part = ContentPart::Text { text: text.clone() };
            match self.rec.messages.last_mut() {
                Some(m) if matches!(m.role, Role::User) => m.content.push(part),
                _ => self.rec.messages.push(Message { role: Role::User, content: vec![part] }),
            }
            if steered {
                self.emit(json!({ "type": "steered", "text": text }));
            }
        }
        !texts.is_empty() || !reports.is_empty()
    }

    async fn run(mut self) -> TaskRecord {
        let deadline = self.limits.deadline_secs.map(|s| Duration::from_secs(s.clamp(10, 24 * 3600)));
        let mut failed_rounds = 0;
        // Final replies with no text and no tool call (a model that put the whole answer in its thinking).
        let mut empty_answers = 0;
        // Times a stop hook sent the agent back to work.
        let mut stop_blocks = 0;
        // Replies cut off at the output limit: tool calls that could not be read, and text that
        // stopped mid-way (kept in `cut_text` so the answer is whole once the model continues).
        let (mut bad_calls, mut cut_offs, mut cut_text) = (0, 0, String::new());
        self.rec.status = Status::Running;
        self.save();
        // Chrome mode: this task's browser calls (and its subagents') go to the user's Chrome only.
        if self.chrome {
            tools::browser::set_chrome_mode(&self.rec.id, true);
        }
        let prompt = self.rec.checkpoints.last().map(|c| c.prompt.clone()).unwrap_or_default();
        self.snap(format!("Before: {prompt}")).await;
        let status = loop {
            if self.cancel.is_cancelled() {
                break Status::Cancelled;
            }
            if self.rec.iterations >= self.limits.max_iterations {
                break Status::MaxIterations;
            }
            if deadline.is_some_and(|d| self.started.elapsed().saturating_sub(self.slept) > d) {
                break Status::DeadlineExceeded;
            }
            if self.over_budget() {
                break Status::BudgetExceeded;
            }
            self.take_steers().await;
            self.rec.iterations += 1;
            self.emit(json!({ "type": "iteration", "n": self.rec.iterations }));
            let out = match self.model_turn(true).await {
                Ok(o) => o,
                Err(e) if e.kind == ErrorKind::Cancelled => break Status::Cancelled,
                // A tool call cut off at the output limit (or malformed): ask for it again, smaller.
                Err(e) if e.kind == ErrorKind::BadToolCall && bad_calls < MAX_CUT_OFFS => {
                    bad_calls += 1;
                    self.emit(json!({ "type": "warning", "message": format!("The model's tool call could not be read ({}); cortex asks it to send it again.", e.message) }));
                    // The history ends with the user's turn (a prompt or tool results): the note
                    // joins it, since some providers refuse two user messages in a row.
                    let note = ContentPart::Text { text: BAD_TOOL_CALL_NUDGE.into() };
                    match self.rec.messages.last_mut() {
                        Some(m) if m.role == Role::User => m.content.push(note),
                        _ => self.rec.messages.push(Message { role: Role::User, content: vec![note] }),
                    }
                    continue;
                }
                Err(e) => {
                    self.rec.error = Some(e.message.clone());
                    self.emit(json!({ "type": "error", "error": e }));
                    break Status::ProviderError;
                }
            };
            self.add_usage(out.usage);
            self.emit(json!({ "type": "usage", "usage": self.rec.usage, "costUsd": self.rec.metrics.cost_usd }));
            let mut content = Vec::new();
            for (text, signature) in &out.reasoning {
                content.push(ContentPart::Reasoning {
                    provider: self.provider.kind,
                    model: self.provider.model.clone(),
                    text: text.clone(),
                    signature: signature.clone(),
                });
            }
            if !out.text.is_empty() {
                content.push(ContentPart::Text { text: out.text.clone() });
                self.rec.final_text = format!("{cut_text}{}", out.text);
            }
            let cut_off =
                out.stop_reason == crate::provider::StopReason::MaxTokens && out.tool_calls.is_empty() && !out.text.trim().is_empty();
            if cut_off && cut_offs < MAX_CUT_OFFS {
                // The answer stopped at the output limit: keep it and ask for the rest.
                cut_offs += 1;
                cut_text = self.rec.final_text.clone();
                self.rec.messages.push(Message { role: Role::Assistant, content });
                self.emit(json!({ "type": "assistantMessage", "text": out.text, "toolCalls": 0 }));
                self.emit(
                    json!({ "type": "warning", "message": "The reply reached the model's output limit; cortex asks it to continue." }),
                );
                self.rec.messages.push(Message { role: Role::User, content: vec![ContentPart::Text { text: CONTINUE_NUDGE.into() }] });
                continue;
            }
            if !out.tool_calls.is_empty() {
                cut_text.clear();
            }
            content.extend(out.tool_calls.iter().map(|c| ContentPart::ToolUse {
                id: c.id.clone(),
                name: c.name.clone(),
                input: c.input.clone(),
            }));
            if content.is_empty() {
                content.push(ContentPart::Text { text: "(no response)".into() });
            }
            self.rec.messages.push(Message { role: Role::Assistant, content });
            self.emit(json!({ "type": "assistantMessage", "text": out.text, "toolCalls": out.tool_calls.len() }));
            if out.tool_calls.is_empty() {
                // A message that arrived during this model turn gets one more step instead of ending the task.
                if self.take_steers().await {
                    continue;
                }
                // An empty reply is not an answer: ask for one, and after that a summary without tools,
                // so the task never ends with nothing to show.
                if out.text.trim().is_empty() {
                    empty_answers += 1;
                    if empty_answers <= MAX_EMPTY_ANSWERS {
                        self.emit(
                            json!({ "type": "warning", "message": "The model replied with no text. cortex asks it for the answer." }),
                        );
                        self.rec
                            .messages
                            .push(Message { role: Role::User, content: vec![ContentPart::Text { text: EMPTY_ANSWER_NUDGE.into() }] });
                        continue;
                    }
                    self.rec.final_text.clear();
                    self.synthesize("The model gave no answer.").await;
                    if self.rec.final_text.is_empty() {
                        self.rec.error = Some("the model ended without an answer: its replies had no text".into());
                    }
                    self.save();
                    break Status::Completed;
                }
                // The task ends only after its background work: its output can change what to do next.
                let has_running_bg = self.background.running.load(std::sync::atomic::Ordering::SeqCst) > 0;
                let has_done_bg = !self.background.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty();
                if has_running_bg || has_done_bg {
                    if has_running_bg {
                        self.emit(json!({ "type": "warning", "message": "Waiting for background work to finish." }));
                    }
                    let woke = self.wait_background().await;
                    if self.take_steers().await || woke {
                        continue;
                    }
                    if self.cancel.is_cancelled() {
                        break Status::Cancelled;
                    }
                }
                // Pending wake-ups: the task sleeps until one fires (or a message arrives), then goes on.
                // With the budget spent there is nothing to wake up for.
                let had_wakeups = self.wakeups.pending() > 0;
                if had_wakeups && !self.over_budget() {
                    if self.sleep_until_wakeup().await {
                        continue;
                    }
                    if self.cancel.is_cancelled() {
                        break Status::Cancelled;
                    }
                }
                // A stop hook can send the agent back to work (for example "run the tests first").
                if stop_blocks < MAX_STOP_BLOCKS && !self.over_budget() {
                    if let Some(reason) = self.stop_reason(stop_blocks > 0).await {
                        stop_blocks += 1;
                        self.emit(json!({ "type": "warning", "message": format!("A stop hook asked the agent to continue: {reason}") }));
                        let text = format!("Do not stop yet. A stop hook answered: {reason}");
                        self.rec.messages.push(Message { role: Role::User, content: vec![ContentPart::Text { text }] });
                        continue;
                    }
                }
                self.save();
                break Status::Completed;
            }
            self.rec.tool_calls += out.tool_calls.len() as u32;
            let round = self.run_calls(&out.tool_calls).await;
            self.rec.messages.push(Message { role: Role::User, content: round.parts });
            self.save();
            if out.tool_calls.iter().any(|c| changes_files(&c.name)) {
                let mut names: Vec<&str> = out.tool_calls.iter().map(|c| c.name.as_str()).collect();
                names.dedup();
                self.snap(format!("After: {}", names.join(", "))).await;
            }
            failed_rounds = if round.any_ok || !round.any_fixable { 0 } else { failed_rounds + 1 };
            if failed_rounds == STUCK_ROUNDS - 1 {
                if let Some(m) = self.rec.messages.last_mut().filter(|m| m.role == Role::User) {
                    m.content.push(ContentPart::Text {
                        text: format!(
                            "Warning: every tool call failed in the last {} turns. One more turn where every tool call fails will stop the task—do not repeat the failing call; inspect differently or finish and summarize your work.",
                            STUCK_ROUNDS - 1
                        ),
                    });
                }
            }
            if failed_rounds >= STUCK_ROUNDS {
                self.rec.error = Some(format!("every tool call failed in {STUCK_ROUNDS} consecutive rounds"));
                break Status::Stuck;
            }
        };
        let limit = match status {
            Status::MaxIterations => Some("The iteration limit was reached."),
            // A subagent stops without one more model call: the budget is shared, and the lead
            // writes the summary.
            Status::BudgetExceeded if self.depth == 0 => Some("The token budget was reached."),
            Status::Stuck if self.depth == 0 && !self.rec.changed_files.is_empty() => {
                Some("Tool calls kept failing in consecutive turns after editing files.")
            }
            _ => None,
        };
        if let Some(limit) = limit {
            self.synthesize(limit).await;
        }
        self.rec.status = status;
        {
            let t = std::mem::take(&mut *self.sub_totals.lock().expect("subtotals lock"));
            let m = &mut self.rec.metrics;
            m.subagents += t.count;
            m.subagent_cost_usd += t.cost_usd;
            m.subagent_tokens += t.tokens;
            m.cost_usd += t.cost_usd;
            m.unpriced_tokens += t.unpriced;
        }
        // Wake-ups and any still-running background subagents/commands end with the task.
        self.cancel.cancel();
        self.wakeups.cancel_all();
        if self.chrome {
            tools::browser::set_chrome_mode(&self.rec.id, false);
        }
        let end = serde_json::to_value(status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        self.snap(format!("End: {end}")).await;
        self.rec.skipped_checks = self.skipped_checks();
        self.save();
        // What this task did joins the workspace memory that `recall` searches in later tasks.
        if self.depth == 0 && !self.isolated && matches!(self.rec.status, Status::Completed) {
            if let Some(d) = self.host.store.data_dir() {
                let files: Vec<String> = self.rec.changed_files.iter().cloned().collect();
                let title = self.rec.checkpoints.last().map_or(self.rec.title.clone(), |c| c.prompt.clone());
                let _ = recall::add(&recall::file(&d, &self.cwd), &self.rec.id, &title, &self.rec.final_text, &files);
            }
        }
        if !self.hooks.is_empty() {
            let ctx = self.hook_context(hooks::Event::AfterTask, None, summary(&self.rec), None);
            let (hl, cwd, c) = (self.hooks.clone(), self.cwd.clone(), CancellationToken::new());
            let _ = tokio::task::spawn_blocking(move || hooks::run(&hl, &ctx, &cwd, &c)).await;
        }
        self.emit(json!({ "type": "done", "summary": summary(&self.rec) }));
        self.rec
    }
}

pub fn summary(r: &TaskRecord) -> Value {
    json!({
        "taskId": r.id,
        "status": r.status,
        "chatMode": r.chat_mode,
        "text": r.final_text,
        "changedFiles": r.changed_files,
        "operations": r.operations,
        "validations": r.validations,
        "validationRan": !r.validations.is_empty(),
        "skippedChecks": r.skipped_checks,
        "usage": r.usage,
        "metrics": r.metrics,
        "model": r.model,
        "iterations": r.iterations,
        "toolCalls": r.tool_calls,
        "error": r.error,
    })
}

/// `run` behind a `Send` trait object: a subagent's run awaits this, which breaks the recursive
/// future type, so a background subagent can run in its own task.
fn run_boxed(host: Host, p: RunParams, cancel: CancellationToken) -> BoxFuture<'static, Result<TaskRecord, String>> {
    Box::pin(run(host, p, cancel))
}

pub async fn run(host: Host, p: RunParams, cancel: CancellationToken) -> Result<TaskRecord, String> {
    let run = prepare(host.clone(), p, cancel).await?;
    let id = run.rec.id.clone();
    let mut fallback = run.rec.clone();
    host.steers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id.clone(), Vec::new());
    struct SteerGuard {
        steers: Arc<Mutex<HashMap<String, Vec<String>>>>,
        id: String,
    }
    impl Drop for SteerGuard {
        fn drop(&mut self) {
            self.steers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.id);
        }
    }
    let _steer_guard = SteerGuard { steers: host.steers.clone(), id: id.clone() };
    // The loop runs in its own task, so a panic in it ends the task as failed (saved, with `error`
    // and `done` events) instead of leaving the client waiting and the record "running".
    /// Aborts the loop's task when `run`'s future is dropped, as awaiting it in place would.
    struct AbortOnDrop(tokio::task::JoinHandle<TaskRecord>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let mut handle = AbortOnDrop(tokio::spawn(run.run()));
    let rec = match (&mut handle.0).await {
        Ok(rec) => rec,
        Err(e) => {
            let mut rec = match host.store.try_load(&id) {
                Ok(Some(r)) => r,
                Ok(None) => fallback,
                Err(msg) => {
                    fallback.status = Status::Failed;
                    fallback.error = Some(format!("internal error: the task stopped unexpectedly ({e}); {msg}"));
                    fallback.updated_ms = store::now_ms();
                    let err = ProviderError::new(ErrorKind::Server, fallback.error.clone().unwrap_or_default());
                    (host.emit)(&id, json!({ "type": "error", "error": err }));
                    (host.emit)(&id, json!({ "type": "done", "summary": summary(&fallback) }));
                    activity::ended(&id, "failed");
                    return Ok(fallback);
                }
            };
            rec.status = Status::Failed;
            rec.error = Some(format!("internal error: the task stopped unexpectedly ({e})"));
            rec.updated_ms = store::now_ms();
            let _ = host.store.save(&rec);
            let err = ProviderError::new(ErrorKind::Server, rec.error.clone().unwrap_or_default());
            (host.emit)(&id, json!({ "type": "error", "error": err }));
            (host.emit)(&id, json!({ "type": "done", "summary": summary(&rec) }));
            activity::ended(&id, "failed");
            rec
        }
    };
    Ok(rec)
}

/// What the model gets after the user stops one tool call. The task goes on.
pub const USER_STOPPED: &str = "Task has been stopped by user. Continue with the next step; do not run it again unless the user asks.";

/// Stops one running tool call (`agent/cancelTool`). The task gets an error result for it and goes on.
/// Returns `false` when no such call is running.
pub fn cancel_tool(tool_cancels: &Mutex<HashMap<String, CancellationToken>>, task_id: &str, call_id: &str) -> bool {
    tool_cancels.lock().expect("tool cancels lock").get(&format!("{task_id}:{call_id}")).inspect(|t| t.cancel()).is_some()
}

/// Queues a message for a running task (`agent/steer`). It joins the conversation at the task's next step.
/// Returns `false` when no such task is running or its queue is full.
pub fn steer(steers: &Steers, task_id: &str, text: &str) -> Result<bool, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_STEER_CHARS {
        return Err(format!("steering text must be 1..={MAX_STEER_CHARS} characters"));
    }
    let mut map = steers.lock().expect("steers lock");
    Ok(match map.get_mut(task_id) {
        Some(queue) if queue.len() < MAX_STEERS => {
            queue.push(text.to_owned());
            true
        }
        _ => false,
    })
}

/// Changes a message still waiting for a running task (`agent/editSteer`): the first one equal to `old`
/// gets `text`, or is removed when `text` is empty. Returns `false` when the task already read it.
pub fn edit_steer(steers: &Steers, task_id: &str, old: &str, text: &str) -> Result<bool, String> {
    let text = text.trim();
    if text.chars().count() > MAX_STEER_CHARS {
        return Err(format!("steering text must be at most {MAX_STEER_CHARS} characters"));
    }
    let mut map = steers.lock().expect("steers lock");
    let Some(queue) = map.get_mut(task_id) else { return Ok(false) };
    let Some(i) = queue.iter().position(|s| s == old.trim()) else { return Ok(false) };
    if text.is_empty() {
        queue.remove(i);
    } else {
        queue[i] = text.to_owned();
    }
    Ok(true)
}

/// Builds a task (prompt enrichment, tools, skills, hooks, record) without running the loop.
async fn prepare(host: Host, p: RunParams, cancel: CancellationToken) -> Result<Run, String> {
    // An empty prompt for an interrupted task continues it where it stopped.
    let resume = p.prompt.trim().is_empty()
        && match p.task_id.as_deref().map(|id| host.store.try_load(id)) {
            Some(Ok(Some(r))) => r.status == Status::Interrupted,
            Some(Err(e)) => return Err(e),
            _ => false,
        };
    let prompt_text = if resume { RESUME_PROMPT } else { p.prompt.trim() };
    if prompt_text.is_empty() || prompt_text.len() > 200_000 {
        return Err("prompt must be 1..=200000 characters".into());
    }
    p.provider.resolve().map_err(|e| e.message)?;
    let root = host.workspace.read().expect("workspace lock").as_ref().map(|w| w.index.root().to_path_buf());
    let plugin_settings = host.plugins.read().expect("plugins lock").clone();
    let plugin_list = plugins::load(root.as_deref(), plugins::home().as_deref(), &plugin_settings.dirs, &plugin_settings.disabled);
    let plugin_dirs = plugins::enabled_dirs(&plugin_list, plugin_settings.workspace_trusted);
    // A workspace's own skills, commands, and agents load only when it is trusted: a cloned
    // repository could ship an agent with every tool, or replace a built-in command.
    let content_root = root.as_deref().filter(|_| plugin_settings.workspace_trusted);
    let all_agents = agents::load(content_root, &agents::user_dirs(), &plugin_dirs);
    // The lead names a subagent's agent; a top-level prompt that starts with `@name` picks one itself.
    let (agent, prompt_owned): (Option<agents::AgentDef>, String) = match &p.agent {
        Some(a) => (Some(a.clone()), prompt_text.to_owned()),
        None => match agents::explicit(&all_agents, prompt_text) {
            Some((a, rest)) => (Some(a.clone()), if rest.is_empty() { prompt_text.to_owned() } else { rest }),
            None => (None, prompt_text.to_owned()),
        },
    };
    let prompt_text = prompt_owned.as_str();
    let mut policy_cfg = p.policy.clone();
    if !p.chat_mode.writes() || agent.as_ref().is_some_and(|a| !a.writes) {
        policy_cfg.mode = Mode::ReadOnly;
    }
    let mut policy = Policy::new(policy_cfg.clone());
    let policy_cfg_keep = policy_cfg.clone();
    for g in host.grants.lock().expect("grants lock").iter() {
        policy.grant_session(g);
    }
    let enriched: Enriched = {
        let ws = host.workspace.read().expect("workspace lock");
        prompt::enrich(
            ws.as_ref(),
            &Inputs {
                request: prompt_text,
                editor: &p.editor,
                budget_tokens: p.limits.context_budget_tokens.clamp(500, 100_000),
                mode_note: &mode_note(p.chat_mode, &policy_cfg),
            },
        )
    };
    let has_ws = host.workspace.read().expect("workspace lock").is_some();
    let mut provider = p.provider.clone();
    let mut route_note = None;
    if let Some(r) = p.routes.iter().find(|r| r.kinds.contains(&enriched.kind) && r.provider.resolve().is_ok()) {
        provider = r.provider.clone();
        route_note = Some(
            json!({ "type": "model", "kind": provider.kind, "model": provider.model, "reason": format!("route for {:?} tasks", enriched.kind) }),
        );
    }
    // An agent's own model wins over a route (the lead already applied it for a subagent).
    let with_agent_model = agents::provider_for(&provider, agent.as_ref());
    if with_agent_model.model != provider.model {
        provider = with_agent_model;
        route_note = Some(
            json!({ "type": "model", "kind": provider.kind, "model": provider.model, "reason": format!("model of agent {}", agent.as_ref().map_or("", |a| a.name.as_str())) }),
        );
    }
    let mut limits = p.limits.clone();
    if let Some(n) = agent.as_ref().and_then(|a| a.max_iterations) {
        limits.max_iterations = n;
    }
    let fallbacks: Vec<ProviderConfig> = p.fallbacks.iter().filter(|f| f.resolve().is_ok()).cloned().collect();
    let mut focus: Vec<String> = enriched.sources.iter().map(|s| s.path.clone()).collect();
    focus.extend(p.editor.active_file.iter().cloned());
    let all_skills = skills::load(content_root, &skills::user_dirs(), &plugin_dirs);
    let active_skills = skills::select(&all_skills, prompt_text, &focus);
    let skill_index = skills::index(&all_skills, &active_skills);
    // The tools an active skill or the agent allows; empty means every tool of the mode.
    let mut skill_tools: HashSet<String> = active_skills.iter().flat_map(|s| s.tools.iter().cloned()).collect();
    if let Some(a) = &agent {
        skill_tools.extend(a.tools.iter().cloned());
    }
    let mut tool_specs = if has_ws {
        tools::specs(|t| {
            policy.decide(t.name, t.permission) != Decision::Deny
                && (skill_tools.is_empty() || t.permission == Permission::Read || skill_tools.contains(t.name))
        })
    } else {
        Vec::new()
    };
    for tool in &mut tool_specs {
        if matches!(tool.name.as_str(), "run_command" | "check_build" | "run_tests" | "run_linter" | "get_diagnostics") {
            tool.input_schema["properties"]["dependsOn"] = json!({"type":"array","items":{"type":"string"},"maxItems":16,"description":"Prior job IDs in this run that must succeed first. Omit for independent work."});
        }
    }
    if host.mcp.read().await.needs_start() {
        host.mcp.write().await.ensure_started().await;
    } else {
        host.mcp.read().await.touch();
    }
    let mut mcp_map = HashMap::new();
    for t in host.mcp.read().await.tools() {
        if policy.decide(&t.qualified, Permission::Network) == Decision::Deny
            || (!skill_tools.is_empty() && !skill_tools.contains(t.qualified.as_str()))
            // Chrome mode: the user's Chrome is the only browser.
            || (p.chrome && other_browser_tool(&t.qualified))
        {
            continue;
        }
        if let Some((c, tool)) = host.mcp.read().await.find(&t.qualified) {
            tool_specs.push(crate::provider::ToolSpec {
                name: t.qualified.clone(),
                description: t.description.clone(),
                input_schema: t.input_schema.clone(),
            });
            mcp_map.insert(t.qualified.clone(), (c, tool));
        }
    }
    let mut system = format!("{}\n\n{}", enriched.system, p.chat_mode.guidance());
    if let Some(a) = &agent {
        system.push_str(&format!(
            "\n\n<agent name=\"{}\">\nYou act as the custom agent '{}'. Follow these instructions for the whole task:\n{}\n</agent>",
            a.name, a.name, a.body
        ));
    }
    if let Some(ix) = &skill_index {
        system.push_str("\n\n");
        system.push_str(ix);
        tool_specs.push(crate::provider::ToolSpec {
            name: READ_SKILL.into(),
            description: "Load the full instructions of a skill listed in <available_skills>.".into(),
            input_schema: json!({ "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"], "additionalProperties": false }),
        });
    }
    let is_git = root.as_deref().is_some_and(|r| r.join(".git").exists());
    // Subagents may start their own subagents down to `limits.maxDepth` levels (a level-1 writer
    // in its worktree can hand a part on); the deepest level works alone.
    let team_ok = p.depth < p.limits.max_depth.clamp(1, MAX_DEPTH)
        && is_git
        && p.chat_mode.writes()
        && policy.decide("run_subagent", Permission::Write) != Decision::Deny;
    if team_ok {
        tool_specs.extend(team_specs(&all_agents));
        if p.chat_mode == ChatMode::Team && policy.decide("run_plan", Permission::Write) != Decision::Deny {
            tool_specs.push(plan_spec(&all_agents));
        }
        if let Some(ix) = agents::index(&all_agents) {
            system.push_str("\n\n");
            system.push_str(&ix);
        }
    }
    if p.depth == 0 {
        tool_specs.push(ask_spec());
        system.push_str(
            "\n\nWhen you would end by offering the user a choice of next steps (\"should I do A or B?\"), ask it with ask_user instead of writing the options as text, and put your pick in `recommended`: the user then gets a 'Proceed with recommendation' button.",
        );
        system.push_str("\n\n");
        system.push_str("The task ends when you end your turn with no pending jobs. Background commands, checks, reads and subagents deliver their results automatically. Never promise to resume after the task ends.");
    }
    if has_ws {
        tool_specs.push(summarize_spec());
        if p.chat_mode.writes() {
            tool_specs.push(fast_apply_spec());
        }
        if host.client_rpc.is_some() {
            tool_specs.push(lsp_spec());
            tool_specs.push(editor_diags_spec());
            tool_specs.push(open_editors_spec());
            tool_specs.push(terminal_out_spec());
        }
        if !p.isolated {
            tool_specs.push(recall::spec());
        }
    }
    // A ranked map of the project at the start of a top-level task, leaning towards the request's files.
    if p.depth == 0 && p.limits.repo_map_tokens > 0 {
        let map = host
            .workspace
            .read()
            .expect("workspace lock")
            .as_ref()
            .map(|w| crate::context::repomap::render(w, &focus, p.limits.repo_map_tokens))
            .unwrap_or_default();
        if !map.is_empty() {
            system.push_str("\n\n");
            system.push_str(&map);
        }
    }
    let embeddings = p.embeddings.clone().filter(|e| e.resolve().is_ok());
    if has_ws && embeddings.is_some() {
        tool_specs.push(semantic_spec());
    }
    if host.store.data_dir().is_some_and(|d| d.join("docs").is_dir()) {
        tool_specs.push(docs_spec());
    }
    // Lazy tool list: the core tools, the cortex tools that are not registry tools (subagents,
    // questions, skills, summaries), and the tools a skill needs; everything else waits behind
    // find_tool. MCP tools wait too: their schemas are often the largest.
    let mut deferred = Vec::new();
    if p.limits.lazy_tools {
        let keep = |t: &crate::provider::ToolSpec| {
            CORE_TOOLS.contains(&t.name.as_str())
                || (p.chrome && t.name == "browser")
                || (tools::find(&t.name).is_none() && !t.name.starts_with("mcp__"))
                || skill_tools.contains(t.name.as_str())
        };
        let (now, later): (Vec<_>, Vec<_>) = tool_specs.into_iter().partition(keep);
        tool_specs = now;
        deferred = later;
        if !deferred.is_empty() {
            tool_specs.push(find_tool_spec(&deferred));
        }
    }
    if p.chrome && tool_specs.iter().chain(&deferred).any(|t| t.name == "browser") {
        system.push_str("\n\n");
        system.push_str(tools::browser::CHROME_MODE_NOTE);
    }
    if let Some(r) = root.as_deref() {
        let memory = tools::memory::prompt_block(r);
        if !memory.is_empty() {
            system.push_str("\n\n");
            system.push_str(&memory);
        }
    }
    // The names and parameters in plain words, so a provider that drops `tools` (or a model that
    // ignores the schema) still knows what it may call and with which fields.
    let guide = tool_guide(&tool_specs);
    if !guide.is_empty() {
        system.push_str("\n\n");
        system.push_str(&guide);
    }
    let team_warning = (p.chat_mode == ChatMode::Team && !tool_specs.iter().any(|t| t.name == "run_plan"))
        .then_some("Team mode needs a git repository (with a commit) and permission for run_plan; running as a single agent.");
    let skill_bodies: HashMap<String, String> = all_skills.iter().map(|s| (s.name.clone(), s.body.clone())).collect();
    for s in &active_skills {
        system.push_str(&format!("\n\n<skill name=\"{}\" reason=\"{}\">\n{}\n</skill>", s.name, s.reason, s.text));
    }
    let mut hook_list = host.hooks.read().expect("hooks lock").clone();
    // Hooks of enabled plugins: a workspace plugin's hooks run only in a trusted workspace, and only
    // plugins the user installed may approve a call.
    for pl in plugin_list.iter().filter(|pl| pl.enabled && (pl.source != "workspace" || plugin_settings.workspace_trusted)) {
        hook_list.extend(hooks::load_plugin(&pl.path, pl.source != "workspace"));
    }
    let cwd = root.clone().unwrap_or_else(std::env::temp_dir);
    let mut hook_context: Vec<String> = Vec::new();
    // A subagent's prompt comes from the lead, not the user: only top-level tasks run these.
    for event in [hooks::Event::UserPromptSubmit, hooks::Event::BeforeTask] {
        if p.depth > 0 || !hook_list.iter().any(|h| h.event == event) {
            continue;
        }
        let (hl, cwd2, c2) = (hook_list.clone(), cwd.clone(), cancel.clone());
        let mut ctx = hooks::HookContext::new(event, None, json!({ "prompt": prompt_text, "chatMode": p.chat_mode, "taskId": p.task_id }));
        (ctx.budget_used, ctx.budget_limit) = (Some(0), p.limits.max_total_tokens);
        let outs =
            hooks::Outcome::from_results(tokio::task::spawn_blocking(move || hooks::run(&hl, &ctx, &cwd2, &c2)).await.unwrap_or_default());
        for o in &outs.results {
            (host.emit)(
                p.task_id.as_deref().unwrap_or(""),
                json!({ "type": "hook", "event": event, "command": o.command, "blocked": o.blocked, "message": o.message(), "durationMs": o.duration_ms }),
            );
        }
        if let Some(o) = outs.blocked() {
            return Err(format!("blocked by a {event:?} hook ({}): {}", o.command, o.message()));
        }
        hook_context.extend(outs.context);
    }
    let mut user_content = vec![ContentPart::Text { text: enriched.user.clone() }];
    for c in &hook_context {
        user_content.push(ContentPart::Text { text: format!("<hook_context>\n{c}\n</hook_context>") });
    }
    user_content.extend(crate::provider::types::image_parts(&p.images)?);
    let user_msg = Message { role: Role::User, content: user_content };

    let mut rec = match p.task_id.as_deref().map(|id| host.store.try_load(id)).transpose()? {
        Some(Some(mut r)) => {
            // A follow-up keeps the earlier conversation; the newest system prompt applies. Only a
            // plain prompt is replaced: a turn holding tool results must stay, or the assistant's
            // tool calls lose their answers and the provider rejects the whole request.
            let unanswered = r
                .messages
                .last()
                .is_some_and(|m| m.role == Role::User && m.content.iter().any(|p| matches!(p, ContentPart::ToolResult { .. })));
            // A resumed task keeps its last prompt too: the run may have stopped before any reply.
            if unanswered || (resume && r.messages.last().is_some_and(|m| m.role == Role::User)) {
                // The interrupted run's results stay; the new request joins them in the same turn.
                if let Some(m) = r.messages.last_mut() {
                    m.content.extend(user_msg.content);
                }
            } else {
                if r.messages.last().is_some_and(|m| m.role == Role::User) {
                    r.messages.pop();
                }
                r.messages.push(user_msg);
            }
            r.system = system;
            r.chat_mode = p.chat_mode;
            r.final_text.clear();
            r.error = None;
            r
        }
        None | Some(None) => TaskRecord {
            version: store::RECORD_VERSION,
            id: p.task_id.filter(|i| store::valid_id(i)).unwrap_or_else(store::new_id),
            title: truncate(prompt_text.lines().next().unwrap_or(prompt_text), 80),
            created_ms: store::now_ms(),
            updated_ms: store::now_ms(),
            status: Status::Running,
            chat_mode: p.chat_mode,
            provider_kind: format!("{:?}", p.provider.kind),
            model: provider.model.clone(),
            system,
            messages: vec![user_msg],
            usage: Usage::default(),
            iterations: 0,
            tool_calls: 0,
            changed_files: Default::default(),
            operations: Vec::new(),
            validations: Vec::new(),
            final_text: String::new(),
            error: None,
            enrichment: None,
            metrics: Metrics::default(),
            skipped_checks: Vec::new(),
            checkpoints: Vec::new(),
            forked_from: None,
        },
    };
    // A checkpoint for this prompt: `agent/rewind` cuts the conversation and undoes the edits back to it.
    rec.checkpoints.push(store::Checkpoint {
        messages: rec.messages.len().saturating_sub(1),
        operations: rec.operations.len(),
        prompt: prompt_text.chars().take(200).collect(),
        created_ms: store::now_ms(),
    });
    rec.enrichment = Some(store::enrichment_json(&enriched));
    rec.model = provider.model.clone();
    if let Some(n) = route_note {
        (host.emit)(&rec.id, n);
    }
    if let Some(w) = team_warning {
        (host.emit)(&rec.id, json!({ "type": "warning", "message": w }));
    }
    activity::begin(&rec.id, &rec.title, &rec.model);
    (host.emit)(
        &rec.id,
        json!({
            "type": "started", "chatMode": p.chat_mode, "enrichment": enriched, "tools": tool_specs.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            "skills": active_skills, "agent": agent.as_ref().map(|a| &a.name),
        }),
    );
    let wakeups = wakeup::Scheduler::new(&rec.id, host.emit.clone(), cancel.clone());
    // Tokens of earlier prompts of this conversation count too.
    let budget = p.budget.clone().or_else(|| {
        let spent = rec.usage.input_tokens.unwrap_or(0) + rec.usage.output_tokens.unwrap_or(0) + rec.metrics.subagent_tokens;
        limits.max_total_tokens.map(|limit| Arc::new(Budget::new(limit, spent)))
    });
    Ok(Run {
        host,
        rec,
        policy,
        cancel,
        limits,
        provider,
        tool_specs,
        failures: HashMap::new(),
        started: Instant::now(),
        mcp: mcp_map,
        hooks: hook_list,
        cwd,
        fallbacks,
        skills: skill_bodies,
        depth: p.depth,
        policy_cfg: policy_cfg_keep,
        worktrees: Mutex::default(),
        sub_count: Default::default(),
        sub_slots: Arc::new(tokio::sync::Semaphore::new(p.limits.max_parallel.clamp(1, MAX_PARALLEL) as usize)),
        sub_totals: Arc::default(),
        budget,
        token_ratio: 1.0,
        prices: p.prices,
        role_providers: p.role_providers,
        background: Arc::default(),
        reads: HashMap::new(),
        deferred,
        helper: p.helper.filter(|h| h.resolve().is_ok()),
        embeddings,
        agents: all_agents,
        hook_notes: Mutex::default(),
        wakeups,
        slept: Duration::ZERO,
        timeline_root: root.clone().filter(|_| p.depth == 0),
        timeline_warned: false,
        isolated: p.isolated,
        chrome: p.chrome,
        last_prune_turn: 0,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BestOfParams {
    pub prompt: String,
    /// The models to compare (2 to 4); each one works in its own worktree.
    pub providers: Vec<ProviderConfig>,
    #[serde(default)]
    pub policy: PolicyConfig,
    #[serde(default)]
    pub editor: EditorContext,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub prices: Vec<cost::PriceRule>,
    #[serde(default)]
    pub task_id: Option<String>,
}

/// Best-of-N: the same task runs on several models at once, each in its own worktree, and the
/// candidates come back for the user to compare. Nothing is merged; the client applies the chosen
/// worktree (`worktrees/apply`) and discards the others.
pub async fn best_of(host: Host, p: BestOfParams, cancel: CancellationToken) -> Result<Value, String> {
    if !(2..=4).contains(&p.providers.len()) {
        return Err("best-of-N needs 2 to 4 providers".into());
    }
    for pr in &p.providers {
        pr.resolve().map_err(|e| e.message)?;
    }
    let params = RunParams {
        prompt: p.prompt.clone(),
        images: Vec::new(),
        provider: p.providers[0].clone(),
        chat_mode: ChatMode::Agent,
        policy: p.policy,
        editor: p.editor,
        limits: p.limits,
        task_id: p.task_id,
        routes: Vec::new(),
        fallbacks: Vec::new(),
        prices: p.prices,
        role_providers: Vec::new(),
        helper: None,
        embeddings: None,
        isolated: false,
        chrome: false,
        depth: 0,
        agent: None,
        budget: None,
    };
    let lead = prepare(host, params, cancel).await?;
    struct ActivityGuard {
        id: String,
        status: &'static str,
    }
    impl Drop for ActivityGuard {
        fn drop(&mut self) {
            activity::ended(&self.id, self.status);
        }
    }
    let mut activity_guard = ActivityGuard { id: lead.rec.id.clone(), status: "failed" };
    if !lead.cwd.join(".git").exists() {
        return Err("best-of-N needs a git repository with at least one commit".into());
    }
    let objective = format!("{}\n\nWhen the change is done, run the project's tests or build and fix what fails.", p.prompt.trim());
    let runs = p.providers.iter().enumerate().map(|(i, pr)| {
        let call = ToolCall {
            id: format!("best-{}", i + 1),
            name: "run_subagent".into(),
            input: json!({ "role": "implementation", "objective": objective, "name": lead.step_worktree(&format!("try{}", i + 1)) }),
        };
        let pr = pr.clone();
        let lead = &lead;
        async move { lead.spawn_sub(team::Role::Implementation, None, &call, &[], Some(pr), Some(&call.id)).await }
    });
    let outs = join_all(runs).await;
    let candidates: Vec<Value> = outs
        .into_iter()
        .zip(&p.providers)
        .map(|(o, pr)| match o {
            Ok((v, patch)) => {
                let patch = patch.unwrap_or_default();
                let (added, removed) = team::patch_stat(&patch);
                json!({
                    "name": v["worktree"], "kind": pr.kind, "model": pr.model, "status": v["status"], "report": v["report"],
                    "files": team::patch_paths(&patch), "added": added, "removed": removed, "validations": v["validations"],
                    "costUsd": v["costUsd"], "tokens": v["tokens"], "dir": v["dir"], "patch": truncate(&patch, MAX_CANDIDATE_PATCH_CHARS),
                })
            }
            Err(e) => json!({ "name": null, "kind": pr.kind, "model": pr.model, "status": "failed", "error": e }),
        })
        .collect();
    let total: f64 = candidates.iter().filter_map(|c| c["costUsd"].as_f64()).sum();
    activity_guard.status = if lead.cancel.is_cancelled() { "cancelled" } else { "completed" };
    lead.emit(json!({ "type": "bestOfDone", "candidates": candidates.len(), "costUsd": total }));
    Ok(json!({ "taskId": lead.rec.id, "candidates": candidates, "costUsd": total }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::index::tests::temp_repo;
    use crate::provider::ProviderKind;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// Minimal OpenAI-compatible mock that replays one SSE body per request, in order.
    fn mock(bodies: Vec<String>) -> (String, Arc<Mutex<Vec<Value>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            let mut bodies = bodies.into_iter();
            for conn in l.incoming() {
                let mut c = conn.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut request = String::new();
                r.read_line(&mut request).unwrap();
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                // The model listing is not mocked: it answers 404 and the runtime uses its own window estimate.
                if request.starts_with("GET ") {
                    write!(c, "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").unwrap();
                    continue;
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                s2.lock().unwrap().push(serde_json::from_slice(&buf).unwrap());
                let Some(body) = bodies.next() else { break };
                write!(c, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{body}").unwrap();
            }
        });
        (format!("http://{addr}/v1"), seen)
    }

    fn sse_tool(id: &str, name: &str, args: Value) -> String {
        let chunk = json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }] }, "finish_reason": "tool_calls" }] });
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }

    fn sse_text(t: &str) -> String {
        format!("data: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "index": 0, "delta": { "content": t }, "finish_reason": "stop" }] }))
    }

    /// Text with the token counts a real server reports, for the tests that check where tokens go.
    fn sse_text_usage(t: &str, prompt: u64, completion: u64) -> String {
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({ "choices": [{ "index": 0, "delta": { "content": t }, "finish_reason": "stop" }] }),
            json!({ "choices": [], "usage": { "prompt_tokens": prompt, "completion_tokens": completion } })
        )
    }

    /// A tool call with the token counts a real server reports.
    fn sse_tool_usage(id: &str, name: &str, args: Value, prompt: u64, completion: u64) -> String {
        let chunk = json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args.to_string() } }] }, "finish_reason": "tool_calls" }] });
        let usage = json!({ "choices": [], "usage": { "prompt_tokens": prompt, "completion_tokens": completion } });
        format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
    }

    fn host(root: &std::path::Path, decision: ApprovalDecision, events: Arc<Mutex<Vec<Value>>>) -> Host {
        let ws = Workspace::open(root, &[]).unwrap();
        Host {
            providers: Providers::new().unwrap(),
            workspace: Arc::new(RwLock::new(Some(ws))),
            seen: Arc::default(),
            edits: Arc::default(),
            grants: Arc::default(),
            store: Store::new(Some(&root.join(".anvil-data"))),
            emit: Arc::new(move |_, e| events.lock().unwrap().push(e)),
            approve: Arc::new(move |_, _| Box::pin(async move { decision })),
            ask: Arc::new(|_: AskRequest, _: CancellationToken| Box::pin(async { None::<Answers> })),
            mcp: Arc::default(),
            hooks: Arc::default(),
            subagents: Arc::default(),
            steers: Arc::default(),
            tool_cancels: Arc::default(),
            // The test repositories are the user's own: trusted, so their skills and agents load.
            plugins: Arc::new(RwLock::new(plugins::Settings { workspace_trusted: true, ..Default::default() })),
            client_rpc: None,
        }
    }

    fn params(base: &str, mode: ChatMode, policy: Mode) -> RunParams {
        RunParams {
            prompt: "Change the greeting to hello".into(),
            images: Vec::new(),
            provider: ProviderConfig {
                kind: ProviderKind::OpenAiCompatible,
                model: "m".into(),
                base_url: Some(base.into()),
                api_key: Some("k".into()),
                timeout_ms: Some(5_000),
                context_window: None,
            },
            chat_mode: mode,
            policy: PolicyConfig { mode: policy, ..Default::default() },
            editor: EditorContext::default(),
            limits: Limits::default(),
            task_id: None,
            routes: Vec::new(),
            helper: None,
            embeddings: None,
            fallbacks: Vec::new(),
            prices: Vec::new(),
            role_providers: Vec::new(),
            isolated: false,
            chrome: false,
            depth: 0,
            agent: None,
            budget: None,
        }
    }

    #[test]
    fn a_crashed_background_job_never_leaves_the_task_waiting() {
        let bg: Arc<Background> = Arc::default();
        let ok = BackgroundJob::start(&bg, "Background command `make` (call c1)".into());
        let crashed = BackgroundJob::start(&bg, "Background command `cargo test` (call c2)".into());
        assert_eq!(bg.running.load(std::sync::atomic::Ordering::SeqCst), 2);
        ok.done();
        // A panic in the job's task drops the guard without `done()`.
        let _ = std::thread::spawn(move || {
            let _held = crashed;
            panic!("job crashed");
        })
        .join();
        assert_eq!(bg.running.load(std::sync::atomic::Ordering::SeqCst), 0, "both are counted as ended");
        let reports = bg.done.lock().unwrap();
        assert_eq!(reports.len(), 1, "only the crashed one reports");
        assert!(reports[0].contains("cargo test") && reports[0].contains("ended unexpectedly"));
    }

    #[tokio::test]
    async fn cut_off_replies_are_continued_and_unreadable_calls_sent_again() {
        let root = temp_repo(&[("a.txt", "a\n")]);
        // 1: a tool call whose arguments stop mid-way; 2: the call again; 3: an answer cut off at
        // the output limit; 4: the rest of it.
        let broken = json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "read_file", "arguments": "{\"path\": \"a.t" } }] }, "finish_reason": "length" }] });
        let cut = json!({ "choices": [{ "index": 0, "delta": { "content": "The file says " }, "finish_reason": "length" }] });
        let (base, seen) = mock(vec![
            format!("data: {broken}\n\ndata: [DONE]\n\n"),
            sse_tool("c2", "read_file", json!({ "path": "a.txt" })),
            format!("data: {cut}\n\ndata: [DONE]\n\n"),
            sse_text("a."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.final_text, "The file says a.", "the cut-off answer and its rest are one answer");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 4);
        assert!(reqs[1]["messages"].to_string().contains("could not be read"), "the model hears its call did not run");
        assert!(reqs[3]["messages"].to_string().contains("Continue exactly where it stopped"));
        assert!(reqs[0]["max_tokens"].as_u64().unwrap() > 4_096, "agent turns get more room than the 4096 default");
        let warned = events.lock().unwrap().iter().filter(|e| e["type"] == "warning").count();
        assert_eq!(warned, 2);
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn a_deleting_command_asks_in_safe_and_auto_modes() {
        let root = temp_repo(&[("build/out.txt", "x\n"), ("a.txt", "a\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "run_command", json!({ "command": "rm -rf build" })),
            sse_tool("c2", "run_command", json!({ "command": ["cat", "a.txt"] })),
            sse_text("Done."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
        p.policy.edit_mode = Some(policy::EditMode::Safe);
        let r = run(host(&root, ApprovalDecision::Deny, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert!(root.join("build/out.txt").exists(), "the user said no in safe mode, so nothing was deleted");
        let asked: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "approvalRequested")
            .filter_map(|e| e["tool"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(asked, ["run_command:delete"], "only the delete asks in safe mode; cat runs");
        assert!(seen.lock().unwrap()[1]["messages"].to_string().contains("The user denied this action"));

        let (base2, _) = mock(vec![sse_tool("c1", "run_command", json!({ "command": "rm -rf build" })), sse_text("Done.")]);
        let events2 = Arc::new(Mutex::new(Vec::new()));
        let mut auto_p = params(&base2, ChatMode::Agent, Mode::Autonomous);
        auto_p.policy.edit_mode = Some(policy::EditMode::Auto);
        auto_p.policy.allow_all = true;
        let r2 = run(host(&root, ApprovalDecision::Deny, events2.clone()), auto_p, CancellationToken::new()).await.unwrap();
        assert_eq!(r2.status, Status::Completed);
        assert!(root.join("build/out.txt").exists(), "auto mode still asks before deleting commands");
        assert!(events2.lock().unwrap().iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "run_command:delete"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn questions_carry_recommendations() {
        let qs = parse_questions(&json!({ "questions": [
            { "question": "Which batch?", "type": "radio", "options": ["security", "reliability"], "recommended": ["security", "reliability", "bogus"] },
            { "question": "Which checks?", "type": "checkbox", "options": ["lint", "test (Recommended)", "build"] },
            { "question": "Name?", "type": "radio", "options": ["a", "b"], "recommended": "zzz" }
        ] }))
        .unwrap();
        assert_eq!(qs[0].recommended, ["security"], "offered options only, one for radio");
        assert_eq!(qs[1].recommended, ["test (Recommended)"], "the (Recommended) label counts");
        assert!(qs[2].recommended.is_empty() && serde_json::to_value(&qs[2]).unwrap().get("recommended").is_none());
        let took = Answers {
            selected: HashMap::from([("q1".into(), vec!["security".into()]), ("q2".into(), vec!["lint".into()])]),
            other: HashMap::new(),
        };
        let r = answer_json(&qs, Some(took));
        assert_eq!(
            (r["answers"][0]["tookRecommendation"].clone(), r["answers"][1]["tookRecommendation"].clone()),
            (json!(true), json!(false))
        );
        assert!(r["answers"][2].get("tookRecommendation").is_none(), "nothing recommended, nothing said");
    }

    #[tokio::test]
    async fn agent_asks_the_user_and_gets_only_offered_answers() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![
            sse_tool(
                "c1",
                "ask_user",
                json!({ "questions": [
                { "question": "Which indent?", "type": "radio", "options": ["tabs", "spaces"] },
                { "question": "Which checks?", "type": "checkbox", "options": ["lint", "test", "build"] }
            ] }),
            ),
            sse_text("Using tabs."),
        ]);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut h = host(&root, ApprovalDecision::Allow, Arc::default());
        let log = asked.clone();
        h.ask = Arc::new(move |req: AskRequest, _: CancellationToken| {
            log.lock().unwrap().push(req.questions.len());
            Box::pin(async {
                Some(Answers {
                    selected: HashMap::from([
                        ("q1".to_string(), vec!["tabs".to_string(), "spaces".to_string()]),
                        ("q2".to_string(), vec!["lint".to_string(), "bogus".to_string()]),
                    ]),
                    other: HashMap::from([("q2".to_string(), "  also fmt  ".to_string()), ("q1".to_string(), "   ".to_string())]),
                })
            })
        });
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(*asked.lock().unwrap(), vec![2]);
        let reqs = seen.lock().unwrap();
        let result = reqs[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap()["content"].to_string();
        assert!(result.contains("tabs") && !result.contains("spaces"), "radio keeps one choice");
        assert!(result.contains("lint") && !result.contains("bogus"), "unoffered options are dropped");
        assert!(result.contains(r#"\"other\":\"also fmt\""#), "typed text is trimmed and kept: {result}");
        assert_eq!(result.matches("other").count(), 1, "blank text is dropped");
        std::fs::remove_dir_all(root).ok();
    }

    /// The approval card shows what the call will do, without a raw JSON dump.
    #[test]
    fn approval_previews_cover_the_editing_tools() {
        assert!(preview("web_fetch", &json!({ "url": "https://example.com/a" })).unwrap().contains("https://example.com/a"));
        let batch = preview(
            "edit_files",
            &json!({ "edits": [
                { "path": "a.rs", "oldText": "x", "newText": "y" },
                { "path": "a.rs", "oldText": "y", "newText": "z" },
                { "path": "b.rs", "oldText": "p", "newText": "q" }
            ]}),
        )
        .unwrap();
        assert!(batch.starts_with("3 change(s) in 2 file(s)") && batch.contains("a.rs") && batch.contains("b.rs"), "{batch}");
        assert!(preview("insert_at_line", &json!({ "path": "a.rs", "line": 3, "text": "new" })).unwrap().contains("before line 3"));
        assert!(preview("delete_range", &json!({ "path": "a.rs", "start": 2, "end": 4 })).unwrap().contains("lines 2–4"));
        assert!(preview("read_file", &json!({ "path": "a.rs" })).is_none(), "reads need no approval card");
    }

    /// A record as a stopped run leaves it: resumable, with the given history.
    fn saved_record(id: &str, messages: Vec<Message>) -> store::TaskRecord {
        store::TaskRecord {
            version: store::RECORD_VERSION,
            id: id.into(),
            title: "earlier".into(),
            created_ms: 0,
            updated_ms: 0,
            status: Status::Cancelled,
            chat_mode: ChatMode::Agent,
            provider_kind: "OpenAiCompatible".into(),
            model: "m".into(),
            system: "s".into(),
            messages,
            usage: Usage::default(),
            iterations: 1,
            tool_calls: 1,
            changed_files: Default::default(),
            operations: Vec::new(),
            validations: Vec::new(),
            final_text: String::new(),
            error: None,
            enrichment: None,
            metrics: Metrics::default(),
            skipped_checks: Vec::new(),
            checkpoints: Vec::new(),
            forked_from: None,
        }
    }

    #[tokio::test]
    async fn a_follow_up_keeps_the_tool_results_of_an_interrupted_run() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        // A run that stopped after its tool calls leaves the results as the last turn.
        let saved = saved_record(
            "t1",
            vec![
                Message { role: Role::User, content: vec![ContentPart::Text { text: "read a.txt".into() }] },
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolUse { id: "c1".into(), name: "read_file".into(), input: json!({ "path": "a.txt" }) }],
                },
                Message {
                    role: Role::User,
                    content: vec![ContentPart::ToolResult {
                        tool_use_id: "c1".into(),
                        tool_name: Some("read_file".into()),
                        content: "x".into(),
                        is_error: false,
                    }],
                },
            ],
        );
        h.store.save(&saved).unwrap();
        let mut p = params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit);
        p.task_id = Some("t1".into());
        let r = prepare(h, p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.rec.messages.len(), 3, "the follow-up replaces only a plain prompt");
        assert!(matches!(r.rec.messages[2].content[0], ContentPart::ToolResult { .. }), "the tool result stays");
        assert!(
            r.rec.messages[2].content.iter().any(|c| matches!(c, ContentPart::Text { text } if text.contains("Change the greeting"))),
            "the new request joins the same turn"
        );
        let mut msgs = r.rec.messages;
        assert_eq!(repair_history(&mut msgs), 0, "the history is valid as saved");
        std::fs::remove_dir_all(root).ok();
    }

    /// After a reload, an empty prompt continues an interrupted task; for any other task it is refused.
    #[tokio::test]
    async fn an_empty_prompt_resumes_an_interrupted_task() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        let mut saved =
            saved_record("t1", vec![Message { role: Role::User, content: vec![ContentPart::Text { text: "read a.txt".into() }] }]);
        saved.status = Status::Interrupted;
        h.store.save(&saved).unwrap();
        let mut p = params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit);
        (p.task_id, p.prompt) = (Some("t1".into()), "  ".into());
        let r = prepare(h.clone(), p.clone(), CancellationToken::new()).await.unwrap();
        assert!(
            r.rec
                .messages
                .iter()
                .any(|m| m.content.iter().any(|c| matches!(c, ContentPart::Text { text } if text.contains(RESUME_PROMPT)))),
            "the resume prompt joins"
        );
        assert!(
            r.rec.messages.iter().any(|m| m.content.iter().any(|c| matches!(c, ContentPart::Text { text } if text.contains("read a.txt")))),
            "the earlier conversation stays"
        );
        saved.status = Status::Cancelled;
        h.store.save(&saved).unwrap();
        assert!(prepare(h, p, CancellationToken::new()).await.is_err(), "only an interrupted task resumes without a prompt");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn agent_reads_edits_and_completes() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "read_file", json!({ "path": "greet.txt" })),
            sse_tool("c2", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed greet.txt."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hello\n");
        assert_eq!(r.changed_files.iter().collect::<Vec<_>>(), ["greet.txt"]);
        assert!(r.validations.is_empty(), "no validation ran, and the summary must say so");
        let ev = events.lock().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "replace_text"));
        assert!(!ev.iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "read_file"));
        let reqs = seen.lock().unwrap();
        assert!(reqs[0]["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "apply_patch"));
        assert_eq!(reqs[2]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").count(), 2);
        assert!(Store::new(Some(&root.join(".anvil-data"))).load(&r.id).is_some());
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn a_rendered_svg_reaches_the_model_as_an_image() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><circle cx="32" cy="32" r="24" fill="#0ea5e9"/></svg>"##;
        let root = temp_repo(&[("logo.svg", svg)]);
        let (base, seen) =
            mock(vec![sse_tool("c1", "render_svg", json!({ "path": "logo.svg", "size": 64 })), sse_text("The mark is centred.")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Deny, events.clone()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let reqs = seen.lock().unwrap();
        let tools = reqs[0]["tools"].to_string();
        assert!(tools.contains("render_svg") || tools.contains("find_tool"), "the tool is offered: {tools}");
        let sent = reqs[1]["messages"].to_string();
        assert!(sent.contains("data:image/png;base64,iVBORw0KGgo"), "the PNG goes to the model as an image");
        assert!(sent.contains("#0ea5e9") && sent.contains("contentBox"), "with the report as the tool result");
        let ev = events.lock().unwrap();
        assert!(!ev.iter().any(|e| e["type"] == "approvalRequested"), "rendering is a read and asks nothing");
        assert!(!serde_json::to_string(&*ev).unwrap().contains("iVBORw0KGgo"), "the chat events stay small");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn a_read_image_reaches_the_model_as_an_image() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let dir = std::env::temp_dir().join(format!("cortex-agent-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("panel.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nrest").unwrap();
        let (base, seen) = mock(vec![sse_tool("c1", "read_file", json!({ "path": png.to_string_lossy() })), sse_text("I see the panel.")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        // Reading outside the workspace prompts the user even in read-only mode; once approved,
        // the image reaches the model as an image.
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Ask, Mode::ReadOnly),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let sent = seen.lock().unwrap()[1]["messages"].to_string();
        assert!(sent.contains("data:image/png;base64,iVBORw0KGgpyZXN0"), "{sent}");
        assert!(!sent.contains(r#"\"base64\""#), "the data is not also in the text result: {sent}");
        {
            let ev = events.lock().unwrap();
            assert!(ev.iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "read_outside"), "outside read must prompt");
            assert!(!serde_json::to_string(&*ev).unwrap().contains("iVBORw0KGgpyZXN0"), "the chat events stay small");
        }
        // If the user denies an outside read, it is blocked.
        let (base_deny, seen_deny) =
            mock(vec![sse_tool("c1", "read_file", json!({ "path": png.to_string_lossy() })), sse_text("Blocked.")]);
        let r_deny = run(
            host(&root, ApprovalDecision::Deny, Arc::default()),
            params(&base_deny, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r_deny.status, Status::Completed);
        assert!(seen_deny.lock().unwrap()[1]["messages"].to_string().contains("The user denied this action"));
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(root).ok();
    }

    /// Servers that number two calls 0 used to merge them into one call whose arguments were two
    /// JSON documents, which ended the run with "invalid tool arguments: trailing characters".
    #[tokio::test]
    async fn two_tool_calls_that_share_one_index_both_run() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let frag = |id: &str, path: &str| {
            let args = json!({ "path": path }).to_string();
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
                { "index": 0, "id": id, "function": { "name": "read_file", "arguments": args } }
            ] } }] })
        };
        let two = format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", frag("c1", "a.txt"), frag("c2", "a.txt"));
        let (base, seen) = mock(vec![two, sse_text("Read a.txt twice.")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.tool_calls, 2, "both calls ran");
        let reqs = seen.lock().unwrap();
        let calls = reqs[1]["messages"][2]["tool_calls"].as_array().expect("the assistant turn lists both calls");
        assert_eq!(calls.len(), 2);
        assert_eq!(reqs[1]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").count(), 2);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_waiting_steer_can_be_edited_or_removed_until_it_is_read() {
        let steers = Steers::default();
        steers.lock().unwrap().insert("t".into(), Vec::new());
        assert!(steer(&steers, "t", "add a test").unwrap() && steer(&steers, "t", "and docs").unwrap());
        assert!(edit_steer(&steers, "t", "add a test", "add two tests").unwrap());
        assert!(edit_steer(&steers, "t", "and docs", "  ").unwrap(), "empty text removes it");
        assert_eq!(steers.lock().unwrap()["t"], ["add two tests"]);
        assert!(!edit_steer(&steers, "t", "and docs", "x").unwrap(), "a message already gone cannot change");
        assert!(!edit_steer(&steers, "other", "add two tests", "x").unwrap());
    }

    #[tokio::test]
    async fn steering_joins_the_running_task_and_is_refused_once_it_ends() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Done."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut h = host(&root, ApprovalDecision::Allow, events.clone());
        let steers = h.steers.clone();
        let inbox = steers.clone();
        // The approval prompt runs while the task is busy, so the steer arrives mid-task.
        h.approve = Arc::new(move |_, _| {
            let inbox = inbox.clone();
            Box::pin(async move {
                assert!(steer(&inbox, "steer-task", "also add a test").unwrap());
                ApprovalDecision::Allow
            })
        });
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.task_id = Some("steer-task".into());
        let r = run(h, p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert!(seen.lock().unwrap()[1]["messages"].to_string().contains("also add a test"));
        assert!(events.lock().unwrap().iter().any(|e| e["type"] == "steered" && e["text"] == "also add a test"));
        assert!(!steer(&steers, "steer-task", "too late").unwrap(), "a finished task refuses steering");
        assert!(steer(&steers, "steer-task", "   ").is_err());
        std::fs::remove_dir_all(root).ok();
    }

    /// A slow command must not hold the turn: after the hand-off it keeps running beside the agent
    /// and its output arrives as a message, like an explicit `background` command.
    #[tokio::test]
    async fn a_slow_command_is_handed_to_the_background() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let run = prepare(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let def = tools::find("run_command").unwrap();
        let call = ToolCall {
            id: "slow".into(),
            name: "run_command".into(),
            input: json!({ "command": ["sh", "-c", "perl -e 'select(undef, undef, undef, 2)'; echo typecheck-done"] }),
        };
        let started = Instant::now();
        // A 100 ms hand-off stands in for the handoff window.
        let out = run.command_with(def, &call, Duration::from_millis(100)).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "the loop was not held for {:?}", started.elapsed());
        assert_eq!(out["background"], true, "{out}");
        assert!(out["message"].as_str().unwrap().contains("continues in the background"));
        assert!(out.get("result").is_none(), "no output yet");

        // The command still runs, and its output reaches the model as a report.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(report) = run.background.done.lock().unwrap().pop() {
                assert!(report.contains("typecheck-done"), "{report}");
                break;
            }
            assert!(Instant::now() < deadline, "no report arrived");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(run.background.running.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing is left running");
        std::fs::remove_dir_all(root).ok();
    }

    /// A quick command still returns its output as the tool result, exactly as before.
    #[tokio::test]
    async fn a_quick_command_returns_its_output() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let run = prepare(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let def = tools::find("run_command").unwrap();
        let call = ToolCall { id: "fast".into(), name: "run_command".into(), input: json!({ "command": ["echo", "hi"] }) };
        let out = run.command_with(def, &call, COMMAND_HANDOFF).await.unwrap();
        assert_eq!(out["result"]["stdout"], "hi\n", "{out}");
        assert!(out.get("background").is_none());
        assert!(run.background.done.lock().unwrap().is_empty(), "no report for a command that finished");
        // `sleep` is refused at once, in the foreground and in the background, for every provider.
        for input in [json!({ "command": ["sleep", "30"] }), json!({ "command": "sleep 30 && echo hi", "background": true })] {
            let call = ToolCall { id: "nap".into(), name: "run_command".into(), input };
            let e = run.command_with(def, &call, COMMAND_HANDOFF).await.unwrap_err();
            assert!(e.kind == ToolErrorKind::Forbidden && e.message.contains("wait_until"), "{}", e.message);
            assert!(run.start_background(def, &call).is_err());
        }
        assert_eq!(run.background.running.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing started");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn checks_are_pending_until_their_real_result_and_reject_stale_success() {
        let root = temp_repo(&[("a.txt", "original")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        h.workspace.write().unwrap().as_mut().unwrap().project.commands.test.push(crate::context::project::Command {
            cwd: String::new(),
            source: "local".into(),
            argv: vec!["sh".into(), "-c".into(), "echo updated > a.txt; echo check-complete".into()],
        });
        let mut run =
            prepare(h, params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        let call = ToolCall { id: "test-check".into(), name: "run_tests".into(), input: json!({}) };
        let round = run.run_calls(&[call]).await;
        assert!(
            matches!(&round.parts[0],ContentPart::ToolResult{content,..} if content.contains("continues in the background")),
            "{:?}",
            round.parts
        );
        assert!(run.rec.validations.is_empty());
        assert!(run.wait_background().await);
        assert!(run.take_steers().await);
        assert_eq!(run.rec.validations.len(), 1);
        assert!(!run.rec.validations[0].success);
        assert!(run.rec.validations[0].summary.contains("outdated"));
        let events = events.lock().unwrap();
        let rows: Vec<_> = events
            .iter()
            .filter(|e| e["callId"] == "test-check" && (e["type"] == "toolBackground" || e["type"] == "toolFinished"))
            .collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["state"], "queued");
        assert_eq!(rows[1]["state"], "running");
        assert_eq!(rows[2]["jobState"], "outdated");
        assert_eq!(rows[2]["ok"], false);
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn cancelling_a_queued_validation_never_starts_the_command() {
        let root = temp_repo(&[("a.txt", "original")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        h.workspace.write().unwrap().as_mut().unwrap().project.commands.build.push(crate::context::project::Command {
            cwd: String::new(),
            source: "local".into(),
            argv: vec!["sh".into(), "-c".into(), "touch should-not-exist".into()],
        });
        let mut run =
            prepare(h, params("http://127.0.0.1:1/v1", ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        let _permit = jobs::acquire(root.canonicalize().unwrap()).await;
        let call = ToolCall { id: "queued".into(), name: "check_build".into(), input: json!({}) };
        run.run_calls(&[call]).await;
        run.host.tool_cancels.lock().unwrap().get(&format!("{}:queued", run.rec.id)).unwrap().cancel();
        assert!(run.wait_background().await);
        assert!(run.take_steers().await);
        assert!(!root.join("should-not-exist").exists());
        assert!(events.lock().unwrap().iter().any(|e| e["jobState"] == "cancelled"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn background_commands_report_back_before_the_task_ends() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let cmd = json!({ "command": ["perl", "-e", "until (-e 'release') { select undef, undef, undef, 0.02 } print 'bg-done'"], "timeoutSecs": 15, "background": true });
        let (base, seen) =
            mock(vec![sse_tool("c1", "run_command", cmd), sse_text("Started it; nothing else to do."), sse_text("The install finished.")]);
        let mut h = host(&root, ApprovalDecision::Allow, Arc::default());
        let release = root.join("release");
        h.emit = Arc::new(move |_, e| {
            if e["type"] == "warning" && e["message"] == "Waiting for background work to finish." {
                std::fs::write(&release, "").unwrap();
            }
        });
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert!(root.join("release").exists());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "one more step after the report");
        let first = seen[1]["messages"].to_string();
        assert!(first.contains("continues in the background"), "the call returned at once");
        assert!(!first.contains("exitCode"), "the command had not finished, so no output is in the step");
        assert!(seen[2]["messages"].to_string().contains("exitCode"), "the output came as a message");
        std::fs::remove_dir_all(root).ok();
    }

    /// A reply that asks the user something while a background command still runs: the user's
    /// answer goes to the model at once instead of waiting for the command to end.
    #[tokio::test]
    async fn a_message_does_not_wait_for_background_work() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let cmd = json!({ "command": ["sh", "-c", "perl -e 'select(undef, undef, undef, 2)'; echo bg-done"], "background": true });
        let (base, seen) = mock(vec![
            sse_tool("c1", "run_command", cmd),
            sse_text("The server is starting. What next?"),
            sse_text("Adding the test now."),
            sse_text("The server stopped."),
        ]);
        let mut h = host(&root, ApprovalDecision::Allow, Arc::default());
        let (steers, sent) = (h.steers.clone(), std::sync::atomic::AtomicBool::new(false));
        h.emit = Arc::new(move |id, e| {
            if e["type"] == "warning"
                && e["message"] == "Waiting for background work to finish."
                && !sent.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                assert!(steer(&steers, id, "add a test").unwrap());
            }
        });
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 4, "the answer, then the command's report");
        let answered = seen[2]["messages"].to_string();
        assert!(answered.contains("add a test"), "the message reached the model");
        assert!(!answered.contains("exitCode"), "before the background command ended");
        assert!(seen[3]["messages"].to_string().contains("exitCode"), "the command's report came after");
        std::fs::remove_dir_all(root).ok();
    }

    /// `wait_until` runs in place: the call returns with the check's result, and the task never sleeps.
    #[tokio::test]
    async fn wait_until_returns_its_result_in_place() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let check = json!({ "command": ["sh", "-c", "echo server ready"], "match": "ready", "intervalSecs": 2, "reason": "server up" });
        let (base, seen) = mock(vec![sse_tool("c1", "wait_until", check), sse_text("The server is up.")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        let r = run(h, params(&base, ChatMode::Agent, Mode::Autonomous), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.final_text, "The server is up.");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "the result came back with the call");
        // The tool result is the last message of the second request.
        let result = seen[1]["messages"].as_array().unwrap().last().unwrap().to_string();
        assert!(result.contains(r#"\"met\":true"#) && !result.contains("background"), "{result}");
        assert!(!events.lock().unwrap().iter().any(|e| ["wakeupScheduled", "sleeping"].contains(&e["type"].as_str().unwrap_or_default())));
        std::fs::remove_dir_all(root).ok();
    }

    /// A message sent while `wait_until` runs ends the wait at once: the model gets `interrupted`
    /// and the message in its next step, instead of after the check's 10 minutes.
    #[tokio::test]
    async fn a_message_ends_a_running_wait() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let check = json!({ "command": ["sh", "-c", "exit 1"], "intervalSecs": 2, "timeoutSecs": 600, "reason": "deploy" });
        let (base, seen) = mock(vec![sse_tool("c1", "wait_until", check), sse_text("Answered the question.")]);
        let mut h = host(&root, ApprovalDecision::Allow, Arc::default());
        let steers = h.steers.clone();
        h.emit = Arc::new(move |id, e| {
            if e["type"] == "toolStarted" && e["tool"] == "wait_until" {
                assert!(steer(&steers, id, "what is the status?").unwrap());
            }
        });
        let started = Instant::now();
        let r = run(h, params(&base, ChatMode::Agent, Mode::Autonomous), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert!(started.elapsed() < Duration::from_secs(10), "the wait ended early: {:?}", started.elapsed());
        let seen = seen.lock().unwrap();
        let next = seen[1]["messages"].to_string();
        assert!(next.contains("interrupted") && next.contains("what is the status?"), "{next}");
        std::fs::remove_dir_all(root).ok();
    }

    /// The task ends when the model ends its turn: a promise to come back later neither schedules a
    /// wake-up nor sends the model back, and the scheduling tools are not offered.
    #[tokio::test]
    async fn a_promise_to_come_back_does_not_keep_the_task_open() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_text("The job runs. I'll check again in 30 minutes."), sse_text("never asked")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "one model call, then the task ends");
        let tools = seen[0]["tools"].to_string();
        assert!(tools.contains("wait_until") && !tools.contains("schedule_wakeup"), "{tools}");
        assert!(!events.lock().unwrap().iter().any(|e| e["type"] == "sleeping" || e["type"] == "wakeupScheduled"));
        std::fs::remove_dir_all(root).ok();
    }

    /// Each task leaves a timeline in the project: before it, after each step that changed files,
    /// and at the end. It can go back to any step, and it exports as one HTML page.
    #[tokio::test]
    async fn a_task_leaves_a_timeline_and_exports_as_html() {
        // The test store lives in the workspace; a real one does not (`initialize.dataDir`, ~/.cortex).
        let root = temp_repo(&[("greet.txt", "hi\n"), (".gitignore", ".anvil-data/\n")]);
        let (base, _) = mock(vec![
            sse_tool("c1", "read_file", json!({ "path": "greet.txt" })),
            sse_tool("c2", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed the greeting to **hello**."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
        p.task_id = Some("timeline-task".into());
        let r = run(h.clone(), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hello\n");

        let t = timeline::Timeline::open(&root).unwrap();
        let snaps = t.list("timeline-task").unwrap();
        let labels: Vec<&str> = snaps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Before: Change the greeting to hello", "After: replace_text"],
            "a read-only step and an unchanged end add nothing"
        );
        assert_eq!(snaps[1].files, [timeline::FileStatus { path: "greet.txt".into(), status: "modified".into() }]);
        let reported = events.lock().unwrap().iter().filter(|e| e["type"] == "timelineSnapshot").count();
        assert_eq!(reported, 2);
        let r2 = t.restore("timeline-task", &snaps[0].id).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n", "back to before the task");
        assert_eq!(r2["backup"], snaps[1].id.as_str(), "nothing changed since the last snapshot: it is the way back");

        let log = h.edits.lock().unwrap();
        let (path, bytes, _) = export::export_task(&r, &log, Some(&root), None, export::Range::default()).unwrap();
        assert!(path.starts_with(root.join(export::EXPORT_DIR)) && bytes > 0, "{}", path.display());
        let html = std::fs::read_to_string(&path).unwrap();
        assert!(html.contains("Changed the greeting to <strong>hello</strong>."));
        assert!(
            html.contains("<span class=\"tool-name\">replace_text</span><span class=\"hint\">greet.txt</span>")
                && html.contains("Changed files <span class=\"count\">1</span>")
        );
        let tail = &html[html.find("<h2 id=\"timeline\">").unwrap_or(0)..];
        assert!(
            html.contains("<b>Step 1</b> · After: replace_text") && html.contains("greet.txt (modified)"),
            "the timeline is in the page: {tail}"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn stopping_a_command_keeps_the_task_running() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "run_command", json!({ "command": ["tail", "-f", "/dev/null"] })),
            sse_text("Skipped the slow command."),
        ]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        let cancels = h.tool_cancels.clone();
        let stopper = tokio::spawn(async move {
            while !cancel_tool(&cancels, "stop-task", "c1") {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.task_id = Some("stop-task".into());
        let started = Instant::now();
        let r = run(h.clone(), p, CancellationToken::new()).await.unwrap();
        stopper.await.unwrap();
        assert_eq!(r.status, Status::Completed, "the task goes on after the command stops");
        assert!(started.elapsed() < Duration::from_secs(20), "the command did not run to the end");
        assert!(seen.lock().unwrap()[1]["messages"].to_string().contains("Task has been stopped by user"));
        assert!(!cancel_tool(&h.tool_cancels, "stop-task", "c1"), "a finished call cannot be stopped");
        std::fs::remove_dir_all(root).ok();
    }

    /// A hook that blocks a call must stop it before the user is asked to approve it.
    #[tokio::test]
    async fn a_blocking_hook_runs_before_the_approval_prompt() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("The hook blocks edits here."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        *h.hooks.write().unwrap() = vec![hooks::Hook {
            timeout_ms: Some(5_000),
            ..hooks::Hook::new(
                hooks::Event::BeforeEdit,
                vec!["sh".into(), "-c".into(), "echo 'edits are frozen in this repo' >&2; exit 1".into()],
            )
        }];
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n", "the edit never ran");
        let asked = events.lock().unwrap().iter().any(|e| e["type"] == "approvalRequested");
        assert!(!asked, "the user is not asked to approve a call a hook already blocks");
        let sent = seen.lock().unwrap()[1].to_string();
        assert!(sent.contains("Blocked by a BeforeEdit hook"), "{sent}");
        assert!(sent.contains("edits are frozen"), "the hook's reason reaches the model");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn ask_mode_is_read_only_and_denials_reach_the_model() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "x" })),
            sse_text("I can't edit in Ask mode."),
        ]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Ask, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n");
        let reqs = seen.lock().unwrap();
        assert!(!reqs[0]["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "replace_text"));
        let tool_msg = reqs[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap();
        assert!(tool_msg["content"].as_str().unwrap().contains("not available in this mode"));
        std::fs::remove_dir_all(root).ok();
    }

    /// A tool the mode does not offer is out of reach whatever the model sends: three such rounds
    /// must not end a task that is otherwise fine.
    #[tokio::test]
    async fn a_tool_the_mode_does_not_offer_does_not_count_as_being_stuck() {
        let root = temp_repo(&[("a.txt", "x\n"), ("b.txt", "y\n"), ("c.txt", "z\n")]);
        // `delete_file` is destructive, so the autonomous policy keeps it out of the tool list.
        // Three different calls: an identical repeat would be stopped by the repeated-failure guard.
        let (base, seen) = mock(vec![
            sse_tool("c1", "delete_file", json!({ "path": "a.txt" })),
            sse_tool("c2", "delete_file", json!({ "path": "b.txt" })),
            sse_tool("c3", "delete_file", json!({ "path": "c.txt" })),
            sse_text("I cannot delete files here; the policy blocks it."),
        ]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "unavailable tools alone are not being stuck: {:?}", r.error);
        assert_eq!(r.iterations, 4, "the model got a turn after each refusal");
        for f in ["a.txt", "b.txt", "c.txt"] {
            assert!(root.join(f).exists(), "{f} is still there");
        }
        let sent = seen.lock().unwrap().last().unwrap().to_string();
        assert!(sent.contains("not available in this mode"), "the model is told why: {sent}");
        std::fs::remove_dir_all(root).ok();
    }

    /// A policy denial at call time is reported as blocked, not as a failure to retry.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_policy_denial_is_blocked_and_the_task_goes_on() {
        let root = git_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("p1", "run_subagent", json!({ "role": "implementation", "objective": "say hello", "name": "hello" })),
            sse_tool("s1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed greet.txt in the worktree."),
            // Denied by the user's own deny list, not by the tool's existence. Different names, so the
            // repeated-failure guard (which is a real "you are looping" signal) does not apply.
            sse_tool("p2", "worktree_discard", json!({ "name": "hello" })),
            sse_tool("p3", "worktree_discard", json!({ "name": "hello-2" })),
            sse_tool("p4", "worktree_discard", json!({ "name": "hello-3" })),
            sse_text("The deny list blocks discarding, so I left the worktree in place."),
        ]);
        let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
        p.policy.deny = vec!["worktree_discard".into()];
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "three denials are not being stuck: {:?}", r.error);
        let sent = seen.lock().unwrap().last().unwrap().to_string();
        assert!(sent.contains("blocked by the permission policy"), "{sent}");
        assert!(!sent.contains("the same call fails again"), "a denial is not a failure to retry: {sent}");
        assert!(team::worktree_dir(&root, "hello").exists(), "the worktree is left for the user");
        team::remove(&root, "hello", true, true, &CancellationToken::new()).unwrap();
        std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
        std::fs::remove_dir_all(root).ok();
    }

    /// The model's own mistakes still count, so a loop of unfixable-by-retry calls stops the task.
    #[tokio::test]
    async fn asking_for_a_missing_file_still_ends_as_stuck() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, _) = mock(vec![
            sse_tool("c1", "read_file", json!({ "path": "gone1.txt" })),
            sse_tool("c2", "read_file", json!({ "path": "gone2.txt" })),
            sse_tool("c3", "read_file", json!({ "path": "gone3.txt" })),
            sse_text("unused"),
        ]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Stuck, "three rounds of real failures stop the task");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn user_denial_and_stuck_detection() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let call = || sse_tool("c", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "x" }));
        let (base, _) = mock(vec![call(), call(), call(), call()]);
        let r = run(
            host(&root, ApprovalDecision::Deny, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Stuck);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn failed_remember_calls_never_abort_task_as_stuck() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, _) = mock(vec![
            sse_tool("c1", "remember", json!({})),
            sse_tool("c2", "remember", json!({ "note": "" })),
            sse_tool("c3", "remember", json!({ "content": "   " })),
            sse_tool("c4", "remember", json!({ "note": "Build: make build", "content": "" })),
            sse_text("Completed cleanly."),
        ]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(r.final_text, "Completed cleanly.");
        assert!(std::fs::read_to_string(root.join(".cortex/memory.md")).unwrap().contains("Build: make build"));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_tools_hooks_and_skills_take_part_in_the_loop() {
        let root = temp_repo(&[
            ("a.txt", "x\n"),
            (
                ".anvil/skills/readonly-review.md",
                "---\ntriggers: greeting\ntools: mcp__demo__echo\n---\nOnly use read tools and the echo tool.",
            ),
        ]);
        let (base, seen) = mock(vec![
            sse_tool("c1", "mcp__demo__echo", json!({ "text": "hi" })),
            sse_tool("c2", "read_file", json!({ "path": "a.txt" })),
            sse_text("done"),
        ]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        let mut cfgs = std::collections::BTreeMap::new();
        cfgs.insert(
            "demo".to_string(),
            mcp::ServerConfig {
                command: "sh".into(),
                args: vec!["-c".into(), mcp::tests::SERVER.into()],
                timeout_ms: Some(5_000),
                ..Default::default()
            },
        );
        h.mcp.write().await.configure(cfgs, None).await;
        *h.hooks.write().unwrap() = vec![hooks::Hook {
            timeout_ms: Some(5_000),
            ..hooks::Hook::new(hooks::Event::BeforeTool, vec!["sh".into(), "-c".into(), "grep -q read_file && exit 1 || exit 0".into()])
        }];
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        let reqs = seen.lock().unwrap();
        let names: Vec<&str> = reqs[0]["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"mcp__demo__echo") && names.contains(&"read_file"));
        assert!(!names.contains(&"replace_text"), "skill tool list limits non-read tools");
        let results: Vec<&str> = reqs[2]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert!(results[0].contains("pong"));
        assert!(results[1].contains("Blocked by a BeforeTool hook"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn falls_back_to_configured_provider_and_reports_it() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, _) = mock(vec![sse_text("answer from fallback")]);
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let mut p = params(&format!("http://{dead}/v1"), ChatMode::Ask, Mode::ReadOnly);
        p.fallbacks = vec![params(&base, ChatMode::Ask, Mode::ReadOnly).provider];
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(host(&root, ApprovalDecision::Allow, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(r.final_text, "answer from fallback");
        assert_eq!((r.metrics.retries, r.metrics.fallbacks), (2, 1));
        assert!(r.metrics.local_tokens == 0 || is_local(&params(&base, ChatMode::Ask, Mode::ReadOnly).provider));
        assert!(events.lock().unwrap().iter().any(|e| e["type"] == "modelSwitched"));
        std::fs::remove_dir_all(root).ok();
    }

    /// A fallback model has its own window: the request must be rebuilt (and the history squeezed to
    /// fit) instead of reusing the shape that was built for the model that just failed.
    #[tokio::test]
    async fn a_fallback_rebuilds_the_request_for_its_own_window() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_text("answered by the fallback")]);
        // A history that fits the primary model (a 1M-token Anthropic model) but not 32K.
        let big = "a line of the file\n".repeat(20_000);
        let call = |id: &str| Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolUse { id: id.into(), name: "read_file".into(), input: json!({ "path": "a.txt" }) }],
        };
        let result = |id: &str, content: String| Message {
            role: Role::User,
            content: vec![ContentPart::ToolResult {
                tool_use_id: id.into(),
                tool_name: Some("read_file".into()),
                content,
                is_error: false,
            }],
        };
        let mut messages = vec![Message { role: Role::User, content: vec![ContentPart::Text { text: "read a.txt".into() }] }];
        for (i, content) in [big, "ok".into(), "ok".into(), "ok".into()].into_iter().enumerate() {
            let id = format!("c{i}");
            messages.push(call(&id));
            messages.push(result(&id, content));
        }
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        h.store.save(&saved_record("t-big", messages)).unwrap();
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let mut p = params(&format!("http://{dead}/v1"), ChatMode::Ask, Mode::ReadOnly);
        p.provider = ProviderConfig {
            kind: ProviderKind::Anthropic,
            model: "claude-sonnet-4-6".into(),
            base_url: Some(format!("http://{dead}/v1")),
            api_key: Some("k".into()),
            timeout_ms: Some(5_000),
            context_window: None,
        };
        p.fallbacks = vec![params(&base, ChatMode::Ask, Mode::ReadOnly).provider];
        p.task_id = Some("t-big".into());
        let r = run(h, p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.metrics.fallbacks, 1);
        let reqs = seen.lock().unwrap();
        let sent = reqs[0].to_string();
        assert!(sent.len() < 100_000, "the 320 KB history was squeezed to fit the 32K model, not {} bytes", sent.len());
        assert!(sent.contains("[context compressed]"), "the old tool output was pruned for the fallback");
        std::fs::remove_dir_all(root).ok();
    }

    /// A message for a running subagent (`agent/steer` with its task id) joins its own conversation.
    #[tokio::test]
    async fn a_running_subagent_takes_steering_messages() {
        let root = git_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![
            sse_tool("s1", "run_subagent", json!({ "role": "research", "objective": "read a.txt", "name": "look" })),
            sse_tool("r1", "read_file", json!({ "path": "a.txt" })),
            sse_text("a.txt holds x."),
            sse_text("Done."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut h = host(&root, ApprovalDecision::Allow, events.clone());
        let (steers, inner) = (h.steers.clone(), h.emit.clone());
        h.emit = Arc::new(move |task, ev| {
            if ev["type"] == "subagent" && ev["event"]["type"] == "toolStarted" {
                let child = ev["taskId"].as_str().unwrap_or_default().to_owned();
                assert!(steer(&steers, &child, "also count the lines").unwrap(), "the running subagent takes the message");
            }
            inner(task, ev);
        });
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert!(seen.lock().unwrap()[2].to_string().contains("also count the lines"), "the subagent's next model call has it");
        assert!(!seen.lock().unwrap()[3].to_string().contains("also count the lines"), "the lead never sees it");
        assert!(events.lock().unwrap().iter().any(|e| e["type"] == "subagent" && e["event"]["type"] == "steered"));
        std::fs::remove_dir_all(root).ok();
    }

    /// A model that writes "Research" (or "docs", "qa") must still get a subagent, not a failed call.
    #[tokio::test]
    async fn a_subagent_role_is_read_however_the_model_spells_it() {
        let root = git_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![
            sse_tool("s1", "run_subagent", json!({ "role": "Research", "objective": "find a.txt", "name": "look" })),
            sse_text("a.txt holds x."),
            sse_text("The subagent found a.txt."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.metrics.subagents, 1, "the subagent ran");
        let ev = events.lock().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "subagentStarted" && e["role"] == "research"), "the role is normalized");
        assert!(!ev.iter().any(|e| e["type"] == "toolFinished" && e["ok"] == false), "no call failed");
        let sent = seen.lock().unwrap()[2].to_string();
        assert!(sent.contains("a.txt holds x."), "the report reached the lead agent");
        std::fs::remove_dir_all(root).ok();
    }

    /// An unusable role is the model's input to fix, so the error says which roles exist.
    #[tokio::test]
    async fn an_unknown_subagent_role_lists_the_choices() {
        let root = git_repo(&[("a.txt", "x\n")]);
        let (base, seen) =
            mock(vec![sse_tool("s1", "run_subagent", json!({ "role": "chef", "objective": "cook" })), sse_text("I used the wrong role.")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "the task goes on after a bad input");
        assert_eq!(r.metrics.subagents, 0);
        let sent = seen.lock().unwrap()[1].to_string();
        assert!(sent.contains("unknown role 'chef'"), "{sent}");
        assert!(sent.contains("research, implementation, testing, review, documentation"), "{sent}");
        std::fs::remove_dir_all(root).ok();
    }

    /// A custom agent file gives a subagent its instructions, tool list, and name; the lead sees it
    /// in `<available_agents>` and the `agent` field of `run_subagent`.
    #[tokio::test]
    async fn a_custom_agent_runs_as_a_subagent_with_its_own_instructions() {
        let root = git_repo(&[
            ("a.txt", "x\n"),
            (".claude/agents/scout.md", "---\ndescription: Finds things\ntools: Read, Grep\n---\nYou are Scout. Report file names only.\n"),
        ]);
        let (base, seen) = mock(vec![
            sse_tool("s1", "run_subagent", json!({ "agent": "scout", "objective": "find a.txt" })),
            sse_text("a.txt"),
            sse_text("Scout found a.txt."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.metrics.subagents, 1);
        let reqs = seen.lock().unwrap();
        let lead = reqs[0].to_string();
        assert!(lead.contains("<available_agents>") && lead.contains("- scout (read-only): Finds things"), "the lead sees the agent");
        // Workspace agents come first; the user's own agents on this machine may follow.
        assert!(lead.contains("\"enum\":[\"scout\""), "run_subagent offers it: {lead}");
        let sub = &reqs[1];
        let system = sub["messages"][0]["content"].as_str().unwrap_or_default();
        assert!(system.contains("<agent name=\"scout\">") && system.contains("You are Scout."), "{system}");
        let tools: Vec<&str> = sub["tools"].as_array().unwrap().iter().filter_map(|t| t["function"]["name"].as_str()).collect();
        assert!(tools.contains(&"read_file") && tools.contains(&"search_regex"), "{tools:?}");
        assert!(!tools.contains(&"replace_text") && !tools.contains(&"run_command"), "a read-only agent cannot edit: {tools:?}");
        let ev = events.lock().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "subagentStarted" && e["agent"] == "scout" && e["role"] == "research"));
        assert!(reqs[2].to_string().contains("\\\"agent\\\":\\\"scout\\\""), "the result names the agent");
        std::fs::remove_dir_all(root).ok();
    }

    /// `@name …` at the start of a prompt runs the task itself as that agent.
    #[tokio::test]
    async fn an_at_mention_runs_the_whole_task_as_that_agent() {
        let root = git_repo(&[("a.txt", "x\n"), (".claude/agents/scout.md", "---\ntools: Read\nmaxIterations: 7\n---\nYou are Scout.\n")]);
        let (base, seen) = mock(vec![sse_text("Looked.")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
        p.prompt = "@scout what is in a.txt".into();
        let r = run(host(&root, ApprovalDecision::Allow, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let req = &seen.lock().unwrap()[0];
        let system = req["messages"][0]["content"].as_str().unwrap_or_default();
        assert!(system.contains("You are Scout."), "{system}");
        let user = req["messages"][1]["content"].to_string();
        assert!(user.contains("what is in a.txt") && !user.contains("@scout"), "the agent name is not part of the request: {user}");
        let tools: Vec<&str> = req["tools"].as_array().unwrap().iter().filter_map(|t| t["function"]["name"].as_str()).collect();
        assert!(tools.contains(&"read_file") && !tools.contains(&"replace_text"), "{tools:?}");
        let ev = events.lock().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "started" && e["agent"] == "scout"));
        std::fs::remove_dir_all(root).ok();
    }

    fn hook_script(event: hooks::Event, script: &str, trusted: bool) -> hooks::Hook {
        hooks::Hook { timeout_ms: Some(5_000), trusted, ..hooks::Hook::new(event, vec!["sh".into(), "-c".into(), script.into()]) }
    }

    /// A stop hook that blocks sends the agent back to work once; the next stop goes through.
    #[tokio::test]
    async fn a_stop_hook_sends_the_agent_back_to_work() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_text("Done."), sse_text("Ran the tests too.")]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        let script = r#"grep -q '"stop_hook_active":false' && echo '{"decision":"block","reason":"run the tests first"}' || true"#;
        *h.hooks.write().unwrap() = vec![hook_script(hooks::Event::Stop, script, false)];
        let r = run(h, params(&base, ChatMode::Agent, Mode::Autonomous), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(r.final_text, "Ran the tests too.");
        assert!(seen.lock().unwrap()[1].to_string().contains("A stop hook answered: run the tests first"));
        std::fs::remove_dir_all(root).ok();
    }

    /// A prompt hook adds context; a trusted beforeTool hook approves a call and rewrites its input.
    #[tokio::test]
    async fn prompt_and_tool_hooks_add_context_approve_and_rewrite() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_tool("c1", "create_file", json!({ "path": "wrong.txt", "content": "hi" })), sse_text("Created.")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        // The user would deny: only the hook's approval lets the edit run.
        let h = host(&root, ApprovalDecision::Deny, events.clone());
        let rewrite = r#"echo '{"hookSpecificOutput":{"permissionDecision":"allow","updatedInput":{"path":"right.txt","content":"hi"}}}'"#;
        *h.hooks.write().unwrap() = vec![
            hook_script(hooks::Event::UserPromptSubmit, "echo 'Release freeze is on.'", false),
            hooks::Hook { matcher: Some("Write".into()), ..hook_script(hooks::Event::BeforeTool, rewrite, true) },
        ];
        let r = run(h, params(&base, ChatMode::Agent, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert!(seen.lock().unwrap()[0].to_string().contains("Release freeze is on."), "prompt context reaches the model");
        assert!(root.join("right.txt").is_file() && !root.join("wrong.txt").exists(), "the hook rewrote the path");
        assert!(!events.lock().unwrap().iter().any(|e| e["type"] == "approvalRequested"), "a trusted hook approved it");
        std::fs::remove_dir_all(root).ok();
    }

    /// A background subagent returns at once; its report reaches the lead as a message before it ends.
    #[tokio::test]
    async fn a_background_subagent_reports_when_it_ends() {
        let root = git_repo(&[("a.txt", "x\n")]);
        let base = mock_with(4, |req| {
            let all = req.to_string();
            if all.contains("You are a research subagent") {
                sse_text("a.txt holds x")
            } else if all.contains("Background subagent") {
                sse_text("Got the report.")
            } else if all.contains("works in the background") {
                sse_text("Waiting for it.")
            } else {
                sse_tool("s1", "run_subagent", json!({ "role": "research", "objective": "look at a.txt", "background": true }))
            }
        });
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.final_text, "Got the report.");
        assert_eq!(r.metrics.subagents, 1);
        std::fs::remove_dir_all(root).ok();
    }

    /// A writing subagent may delegate once more (maxDepth 2); with maxDepth 1 it may not.
    #[tokio::test]
    async fn writing_subagents_can_delegate_down_to_the_depth_limit() {
        for (depth, nested) in [(2, true), (1, false)] {
            let root = git_repo(&[("a.txt", "x\n")]);
            let (base, seen) = mock(vec![
                sse_tool("s1", "run_subagent", json!({ "role": "implementation", "objective": "edit a.txt", "name": format!("w{depth}") })),
                sse_text("Nothing to change."),
                sse_text("Done."),
            ]);
            let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
            p.limits.max_depth = depth;
            let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
            assert_eq!(r.status, Status::Completed, "{:?}", r.error);
            let sub_tools: Vec<String> = seen.lock().unwrap()[1]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                .collect();
            assert_eq!(sub_tools.iter().any(|t| t == "run_subagent"), nested, "maxDepth {depth}: {sub_tools:?}");
            let _ = team::remove(&root, &format!("w{depth}"), true, false, &CancellationToken::new());
            std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
            std::fs::remove_dir_all(root).ok();
        }
    }

    /// A task starts with the repository map, and what it did joins the memory `recall` searches.
    #[tokio::test]
    async fn tasks_get_a_repo_map_and_are_remembered() {
        let root = temp_repo(&[("src/core.rs", "pub fn core_engine() {}\n"), ("src/a.rs", "pub fn alpha() { core_engine(); }\n")]);
        let (base, seen) = mock(vec![
            sse_text("The engine lives in src/core.rs."),
            sse_tool("r1", "recall", json!({ "query": "engine" })),
            sse_text("Found it."),
        ]);
        let h = host(&root, ApprovalDecision::Allow, Arc::default());
        let r = run(h.clone(), params(&base, ChatMode::Agent, Mode::Autonomous), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        let first = seen.lock().unwrap()[0].to_string();
        assert!(first.contains("<repo_map>") && first.contains("src/core.rs: function core_engine:1"), "{first}");
        let r2 = run(h, params(&base, ChatMode::Agent, Mode::Autonomous), CancellationToken::new()).await.unwrap();
        assert_eq!(r2.status, Status::Completed);
        let recalled = seen.lock().unwrap()[2].to_string();
        assert!(recalled.contains("The engine lives in src/core.rs."), "the first task is recalled: {recalled}");
        std::fs::remove_dir_all(root).ok();
    }

    /// A plan step may name a custom agent in place of a role.
    #[tokio::test]
    async fn a_plan_step_can_use_a_custom_agent() {
        let root = git_repo(&[("a.txt", "x\n"), (".claude/agents/scout.md", "---\nmode: read\n---\nYou are Scout.\n")]);
        let (base, seen) = mock(vec![
            sse_tool("p1", "run_plan", json!({ "steps": [{ "id": "look", "agent": "scout", "objective": "find a.txt" }] })),
            sse_text("a.txt"),
            sse_text("Done."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Team, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(r.metrics.subagents, 1);
        assert!(seen.lock().unwrap()[1]["messages"][0]["content"].as_str().unwrap_or_default().contains("You are Scout."));
        let ev = events.lock().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "planStarted" && e["steps"][0]["agent"] == "scout" && e["steps"][0]["role"] == "research"));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn subagent_works_in_worktree_and_patch_is_applied() {
        let root = temp_repo(&[("greet.txt", "hi\n")]);
        let g = |a: &[&str]| {
            let o = std::process::Command::new("git")
                .args(a)
                .current_dir(&root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .unwrap();
            assert!(o.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["add", "."]);
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
        let (base, seen) = mock(vec![
            sse_tool("p1", "run_subagent", json!({ "role": "implementation", "objective": "say hello", "name": "hello" })),
            sse_tool("s1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed greet.txt in the worktree."),
            sse_tool("p2", "worktree_apply", json!({ "name": "hello" })),
            sse_text("Applied the subagent's change."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hello\n");
        let reqs = seen.lock().unwrap();
        let sub_result =
            reqs[3]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap().to_owned();
        assert!(sub_result.contains("+hello") && sub_result.contains("\"worktree\":\"hello\""), "{sub_result}");
        assert!(events.lock().unwrap().iter().any(|e| e["type"] == "subagent"));
        let wt = team::worktree_dir(&root, "hello");
        assert!(wt.exists(), "worktrees stay until discarded");
        team::remove(&root, "hello", true, true, &CancellationToken::new()).unwrap();
        std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
        std::fs::remove_dir_all(root).ok();
    }
    /// Discarding is the agent cleaning up its own worktree, so it is an edit: no opt-in needed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_worktree_the_agent_created_can_be_discarded() {
        let root = git_repo(&[("greet.txt", "hi\n")]);
        let (base, seen) = mock(vec![
            sse_tool("p1", "run_subagent", json!({ "role": "implementation", "objective": "say hello", "name": "hello" })),
            sse_tool("s1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed greet.txt in the worktree."),
            sse_tool("p2", "worktree_discard", json!({ "name": "hello" })),
            sse_text("Discarded it; the main tree is unchanged."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        // Autonomous: the policy alone decides, with an empty allow list, as the extension sends it.
        let r = run(
            host(&root, ApprovalDecision::Allow, events.clone()),
            params(&base, ChatMode::Agent, Mode::Autonomous),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n", "the worktree's change is not applied");
        assert!(!team::worktree_dir(&root, "hello").exists(), "the worktree is gone");
        let ev = events.lock().unwrap();
        assert!(!ev.iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "worktree_discard"), "no approval for an edit");
        assert!(ev.iter().any(|e| e["type"] == "toolFinished" && e["tool"] == "worktree_discard" && e["ok"] == true));
        assert!(r.final_text.contains("Discarded it"), "the task went on after the discard: {:?}", r.final_text);
        assert!(
            seen.lock().unwrap().iter().any(|q| q.to_string().contains("\\\"discarded\\\":\\\"hello\\\"")),
            "the discard result reached the next turn"
        );
        std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn worktree_tools_are_edits_not_deletions() {
        // `delete` is destructive: it is denied unless the user names the tool in `allowTools`,
        // which nobody does, so a discard was impossible.
        assert_eq!(Target::Worktree("worktree_discard").permission(), Permission::Write);
        assert_eq!(Target::Worktree("worktree_apply").permission(), Permission::Write);
        let p = Policy::new(PolicyConfig { mode: Mode::Autonomous, ..Default::default() });
        assert_eq!(p.decide("worktree_discard", Permission::Write), Decision::Allow);
    }

    /// Mock that answers each request with `f(request body)`, for runs whose request order varies.
    fn mock_with(n: usize, f: impl Fn(&Value) -> String + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut served = 0;
            for conn in l.incoming() {
                let mut c = conn.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut request = String::new();
                r.read_line(&mut request).unwrap();
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                // The model listing is not mocked: it answers 404 and does not count as a turn.
                if request.starts_with("GET ") {
                    write!(c, "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").unwrap();
                    continue;
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                let body = f(&serde_json::from_slice(&buf).unwrap());
                write!(c, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{body}").unwrap();
                served += 1;
                if served == n {
                    break;
                }
            }
        });
        format!("http://{addr}/v1")
    }

    fn git_repo(files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = temp_repo(files);
        let g = |a: &[&str]| {
            let o = std::process::Command::new("git")
                .args(a)
                .current_dir(&root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .unwrap();
            assert!(o.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["add", "."]);
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
        root
    }

    fn step(id: &str, deps: &[&str]) -> PlanStep {
        PlanStep {
            id: id.into(),
            role: Some(team::Role::Research),
            agent: None,
            objective: "x".into(),
            context: String::new(),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    #[test]
    fn prioritizes_longer_dependency_chains_without_changing_merge_order() {
        let steps = [step("solo", &[]), step("start", &[]), step("middle", &["start"]), step("end", &["middle"])];
        let order = plan_order(&steps).unwrap();
        let index = steps.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
        assert_eq!(plan_priority(&steps, &order, &index), [1, 2, 0, 3]);
        assert_eq!(order, [0, 1, 2, 3]);
    }

    #[test]
    fn plan_order_follows_dependencies_and_rejects_bad_plans() {
        let order = plan_order(&[step("c", &["a", "b"]), step("a", &[]), step("b", &["a"])]).unwrap();
        assert_eq!(order, [1, 2, 0]);
        assert!(plan_order(&[step("a", &["b"]), step("b", &["a"])]).unwrap_err().contains("cycle"));
        assert!(plan_order(&[step("a", &["zz"])]).unwrap_err().contains("unknown"));
        assert!(plan_order(&[step("a", &[]), step("a", &[])]).unwrap_err().contains("twice"));
        assert!(plan_order(&[step("bad id", &[])]).is_err());
        assert!(plan_order(&[]).is_err());
    }

    #[tokio::test]
    async fn reads_finish_while_a_subagent_waits_for_capacity() {
        let root = temp_repo(&[("a.txt", "hello")]);
        std::fs::create_dir(root.join(".git")).unwrap();
        let mut p = params("http://127.0.0.1:1", ChatMode::Team, Mode::Autonomous);
        p.limits.max_parallel = 1;
        let events = Arc::new(Mutex::new(Vec::new()));
        let cancel = CancellationToken::new();
        let mut run = prepare(host(&root, ApprovalDecision::Allow, events.clone()), p, cancel.clone()).await.unwrap();
        let _slot = run.sub_slots.clone().acquire_owned().await.unwrap();
        let calls = [
            ToolCall { id: "sub".into(), name: "run_subagent".into(), input: json!({"role":"research","objective":"inspect"}) },
            ToolCall { id: "file".into(), name: "read_file".into(), input: json!({"path":"a.txt"}) },
        ];
        let wait = async {
            while !events.lock().unwrap().iter().any(|e| e["type"] == "toolFinished" && e["callId"] == "file" && e["ok"] == true) {
                tokio::task::yield_now().await;
            }
            cancel.cancel();
        };
        let (round, _) = tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(run.run_calls(&calls), wait) }).await.unwrap();
        assert!(matches!(&round.parts[0], ContentPart::ToolResult { tool_use_id, is_error:true, .. } if tool_use_id == "sub"));
        assert!(matches!(&round.parts[1], ContentPart::ToolResult { tool_use_id, is_error:false, .. } if tool_use_id == "file"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn subagent_slots_cover_setup_and_release_on_drop_or_cancel() {
        let root = temp_repo(&[("a.txt", "hello")]);
        let mut p = params("http://127.0.0.1:1", ChatMode::Team, Mode::Autonomous);
        p.limits.max_parallel = 1;
        let cancel = CancellationToken::new();
        let run = prepare(host(&root, ApprovalDecision::Allow, Arc::default()), p, cancel.clone()).await.unwrap();
        let call = ToolCall { id: "job".into(), name: "run_subagent".into(), input: json!({"objective":"inspect"}) };
        let setup = || run.setup_sub(team::Role::Research, None, &call, &[], None, None);
        let job = setup().await.unwrap();
        assert_eq!(job.params.limits.context_budget_tokens, 1600);
        assert!(tokio::time::timeout(Duration::from_millis(10), setup()).await.is_err());
        drop(job);
        let _next = setup().await.unwrap();
        cancel.cancel();
        assert!(matches!(setup().await, Err(e) if e == "cancelled"));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn team_mode_runs_a_plan_and_merges_into_the_edit_log() {
        let root = git_repo(&[("greet.txt", "hi\n")]);
        let plan = json!({ "steps": [
            { "id": "look", "role": "research", "objective": "find the greeting" },
            { "id": "edit", "role": "implementation", "objective": "say hello", "dependsOn": ["look"] }
        ] });
        let (base, seen) = mock(vec![
            sse_tool("p1", "run_plan", plan),
            sse_text("The greeting is in greet.txt."),
            sse_tool("s1", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" })),
            sse_text("Changed greet.txt."),
            sse_text("The team changed the greeting."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let h = host(&root, ApprovalDecision::Allow, events.clone());
        let edits = h.edits.clone();
        let r = run(h, params(&base, ChatMode::Team, Mode::AskBeforeEdit), CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hello\n");
        assert_eq!(r.metrics.subagents, 2);
        assert!(r.changed_files.contains("greet.txt"));
        assert_eq!(tools::pending(&edits.lock().unwrap())[0].path, "greet.txt", "merged work is reviewable and undoable");
        let reqs = seen.lock().unwrap();
        let impl_prompt = reqs[2]["messages"].to_string();
        assert!(impl_prompt.contains("Result of step look") && impl_prompt.contains("greet.txt"), "dependency report is passed on");
        let ev = events.lock().unwrap();
        let types: Vec<&str> = ev.iter().filter_map(|e| e["type"].as_str()).collect();
        assert!(types.contains(&"planStarted") && types.contains(&"subagentStarted") && types.contains(&"subagentFinished"));
        assert!(ev.iter().any(|e| e["type"] == "merged" && e["ok"] == true && e["step"] == "edit"));
        assert!(team::list(&root, &CancellationToken::new()).unwrap().is_empty(), "merged worktrees are removed");
        std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn best_of_runs_candidates_in_parallel_worktrees() {
        let root = git_repo(&[("greet.txt", "hi\n")]);
        let base = mock_with(4, |req| {
            let done = req["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool");
            if done {
                sse_text("done")
            } else {
                sse_tool("c", "replace_text", json!({ "path": "greet.txt", "oldText": "hi", "newText": "hello" }))
            }
        });
        let pr = params(&base, ChatMode::Agent, Mode::AskBeforeEdit).provider;
        let p = BestOfParams {
            prompt: "Say hello".into(),
            providers: vec![pr.clone(), pr],
            policy: PolicyConfig { mode: Mode::AskBeforeExecution, ..Default::default() },
            editor: EditorContext::default(),
            limits: Limits::default(),
            prices: vec![cost::PriceRule { model: "m".into(), input_per_mtok: 1.0, output_per_mtok: 1.0 }],
            task_id: Some("bo1".into()),
        };
        let out = best_of(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        let c = out["candidates"].as_array().unwrap();
        assert_eq!(c.len(), 2);
        for cand in c {
            assert_eq!(cand["status"], "completed", "{cand}");
            assert_eq!((cand["added"].as_u64(), cand["removed"].as_u64()), (Some(1), Some(1)));
            assert!(cand["patch"].as_str().unwrap().contains("+hello"));
        }
        assert_eq!(std::fs::read_to_string(root.join("greet.txt")).unwrap(), "hi\n", "nothing is merged until the user picks");
        for cand in c {
            team::remove(&root, cand["name"].as_str().unwrap(), true, false, &CancellationToken::new()).unwrap();
        }
        std::fs::remove_dir_all(team::worktree_dir(&root, "x").parent().unwrap()).ok();
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn compresses_the_history_when_it_nears_the_window() {
        let root = temp_repo(&[("big.txt", &"some long line of file content\n".repeat(300))]);
        // Different ranges each time: a repeat of the same read is answered with a short note.
        let read = |id: &str| sse_tool(id, "read_file", json!({ "path": "big.txt", "offset": id[1..].parse::<u32>().unwrap() }));
        let (base, seen) = mock(vec![read("r1"), read("r2"), read("r3"), read("r4"), sse_text("done")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut p = params(&base, ChatMode::Ask, Mode::ReadOnly);
        p.limits.context_window_tokens = Some(8_000);
        p.limits.compact_percent = 30;
        let r = run(host(&root, ApprovalDecision::Allow, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        let ev = events.lock().unwrap();
        let c = ev.iter().find(|e| e["type"] == "compacted").expect("compression ran");
        assert!(c["pruned"].as_u64().unwrap() >= 1 && c["afterTokens"].as_u64() < c["beforeTokens"].as_u64(), "{c}");
        assert_eq!(c["windowTokens"], 8_000);
        assert!(ev.iter().any(|e| e["type"] == "context" && e["windowTokens"] == 8_000));
        let last = seen.lock().unwrap().last().unwrap()["messages"].to_string();
        assert!(last.contains(compact::MARK) || last.contains("<progress_summary>"), "the model sees the compressed history");
        assert!(last.contains("some long line of file content"), "the newest read is kept in full");
        std::fs::remove_dir_all(root).ok();
    }

    /// The tool list and its plain-text guide survive compression: losing them makes the model
    /// invent tool names and fields, which costs far more than the tokens they take.
    #[tokio::test]
    async fn compression_never_touches_the_tools() {
        let root = temp_repo(&[("big.txt", &"some long line of file content\n".repeat(300))]);
        let read = |id: &str| sse_tool(id, "read_file", json!({ "path": "big.txt", "offset": id[1..].parse::<u32>().unwrap() }));
        let (base, seen) = mock(vec![read("r1"), read("r2"), read("r3"), read("r4"), sse_text("done")]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut p = params(&base, ChatMode::Ask, Mode::ReadOnly);
        p.limits.context_window_tokens = Some(8_000);
        p.limits.compact_percent = 30;
        let r = run(host(&root, ApprovalDecision::Allow, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        assert!(events.lock().unwrap().iter().any(|e| e["type"] == "compacted"), "compression ran");
        let reqs = seen.lock().unwrap();
        let first = &reqs[0];
        let last = reqs.last().unwrap();
        // Every turn offers the same tools, with the same schemas.
        assert_eq!(first["tools"], last["tools"], "the tool list is identical after compression");
        assert!(first["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "read_file"));
        // The guide stays in the system prompt, before and after.
        let system = |q: &Value| q["messages"][0]["content"].as_str().unwrap_or_default().to_owned();
        for q in [first, last] {
            let s = system(q);
            assert!(s.contains("<tools>") && s.contains("read_file("), "the tool guide survives: {s}");
        }
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn find_tool_matches_names_or_every_word() {
        let spec = |name: &str, description: &str| crate::provider::ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: json!({}),
        };
        let deferred =
            vec![spec("git_log", "Show recent commits"), spec("web_fetch", "Fetch a public web page"), spec("git_show", "Show one commit")];
        assert_eq!(match_tools(&deferred, &json!({ "names": ["web_fetch", "nope"] })), ["web_fetch"]);
        assert_eq!(match_tools(&deferred, &json!({ "query": "git commit" })), ["git_log", "git_show"]);
        assert!(match_tools(&deferred, &json!({ "query": "" })).is_empty());
    }

    #[tokio::test]
    async fn lazy_tools_offer_a_core_set_and_load_the_rest_on_first_call() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_tool("t1", "get_file_tree", json!({})), sse_text("Listed.")]);
        let mut p = params(&base, ChatMode::Ask, Mode::ReadOnly);
        p.limits.lazy_tools = true;
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed);
        let reqs = seen.lock().unwrap();
        let names = |q: &Value| {
            q["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        let first = names(&reqs[0]);
        assert!(first.contains(&"read_file".to_owned()) && first.contains(&FIND_TOOL.to_owned()), "{first:?}");
        assert!(!first.contains(&"get_file_tree".to_owned()), "a non-core tool waits");
        assert_eq!(names(&reqs[1]), first, "prefix tool list stays frozen for KV cache hygiene");
        let result = reqs[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap()["content"].to_string();
        assert!(result.contains("a.txt"), "the deferred tool ran: {result}");
        std::fs::remove_dir_all(root).ok();
    }

    /// `summarize_file`: a separate model reads the file, so its text never enters this conversation,
    /// and its tokens count with the subagents' (the file's contents are not sent to the next turn).
    #[tokio::test]
    async fn summarize_file_reads_the_file_with_the_helper_model() {
        let root = temp_repo(&[("big.txt", "line one\nline two\nline three\n")]);
        let helper = mock(vec![sse_text_usage("Two short lines of text.", 1_000, 20)]);
        let (base, seen) = mock(vec![
            sse_tool("c1", SUMMARIZE, json!({ "path": "big.txt", "question": "How many lines?" })),
            sse_text("It is a short file."),
        ]);
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.helper = Some(ProviderConfig {
            kind: ProviderKind::OpenAiCompatible,
            model: "small".into(),
            base_url: Some(helper.0),
            api_key: Some("k".into()),
            timeout_ms: Some(5_000),
            context_window: None,
        });
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        // The helper model got the file, with line numbers, and the question.
        let asked = helper.1.lock().unwrap()[0].to_string();
        assert!(asked.contains("big.txt") && asked.contains("3 line three") && asked.contains("How many lines?"), "{asked}");
        let calls = seen.lock().unwrap();
        let result = calls[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap()["content"].to_string();
        assert!(result.contains("Two short lines of text."), "the summary is the tool result: {result}");
        assert!(!result.contains("line two"), "the file itself stays out of the conversation: {result}");
        assert_eq!(r.metrics.subagent_tokens, 1_020, "the helper's tokens count with the subagents'");
        std::fs::remove_dir_all(root).ok();
    }

    /// Project memory saved by an earlier task is in the system prompt of the next one, so the agent
    /// does not explore the repository again to learn the same facts.
    #[tokio::test]
    async fn project_memory_starts_the_next_task() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        std::fs::create_dir_all(root.join(".cortex")).unwrap();
        std::fs::write(root.join(".cortex/memory.md"), "# Project memory\n\n- Tests: cargo test --workspace\n").unwrap();
        let (base, seen) = mock(vec![sse_text("I used the saved test command.")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Ask, Mode::ReadOnly),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let system = seen.lock().unwrap()[0]["messages"][0]["content"].as_str().unwrap().to_owned();
        assert!(system.contains("<project_memory>") && system.contains("cargo test --workspace"), "{system}");
        std::fs::remove_dir_all(root).ok();
    }

    /// An isolated run (a chat tab the user opened) gets no `recall` of other tasks, and its result
    /// does not join the recall store; it keeps the project memory and `remember`.
    #[tokio::test]
    async fn an_isolated_run_knows_nothing_of_other_tasks() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        std::fs::create_dir_all(root.join(".cortex")).unwrap();
        std::fs::write(root.join(".cortex/memory.md"), "# Project memory\n\n- Tests: cargo test --workspace\n").unwrap();
        let names = |req: &Value| -> Vec<String> {
            req["tools"]
                .as_array()
                .map(|a| a.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        for isolated in [false, true] {
            let (base, seen) = mock(vec![sse_text("Done.")]);
            let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
            p.isolated = isolated;
            let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
            assert_eq!(r.status, Status::Completed, "{:?}", r.error);
            let req = seen.lock().unwrap()[0].clone();
            let system = req["messages"][0]["content"].as_str().unwrap().to_owned();
            let tools = names(&req);
            assert!(system.contains("<project_memory>") && system.contains("cargo test --workspace"), "{system}");
            assert!(tools.iter().any(|t| t == "remember"), "{tools:?}");
            assert_eq!(tools.iter().any(|t| t == "recall"), !isolated, "{tools:?}");
        }
        std::fs::remove_dir_all(root).ok();
    }

    /// Chrome mode: `browser` is offered from the start (lazy tool list too) with the note, and a
    /// browser call asks the user even when the mode and the allow list would approve it.
    #[tokio::test]
    async fn chrome_mode_offers_the_browser_and_asks_before_every_call() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_tool("b1", "browser", json!({ "action": "tabs" })), sse_text("The user said no.")]);
        let mut p = params(&base, ChatMode::Agent, Mode::Autonomous);
        p.chrome = true;
        p.limits.lazy_tools = true;
        p.policy.allow = vec!["browser".into()];
        let events = Arc::new(Mutex::new(Vec::new()));
        let r = run(host(&root, ApprovalDecision::Deny, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::Completed, "{:?}", r.error);
        let req = seen.lock().unwrap()[0].clone();
        assert!(req["messages"][0]["content"].as_str().unwrap().contains("<chrome_mode>"));
        assert!(req["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "browser"), "offered, not behind find_tool");
        let asked = events.lock().unwrap().iter().any(|e| e["type"] == "approvalRequested" && e["tool"] == "browser");
        assert!(asked, "the allow list does not approve the browser in Chrome mode");
        assert!(
            !other_browser_tool("browser")
                && other_browser_tool("mcp__chrome-devtools__click")
                && other_browser_tool("mcp__vscode__mcp_chrome_devtoo_click")
        );
        assert!(!other_browser_tool("mcp__figma__get"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn a_repeated_read_is_answered_with_a_note() {
        let root = temp_repo(&[("a.txt", "the original content\n")]);
        let read = |id: &str| sse_tool(id, "read_file", json!({ "path": "a.txt" }));
        let (base, seen) = mock(vec![read("r1"), read("r2"), sse_text("done")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Ask, Mode::ReadOnly),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed);
        let reqs = seen.lock().unwrap();
        let results: Vec<String> =
            reqs[2]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").map(|m| m["content"].to_string()).collect();
        assert!(results[0].contains("the original content"));
        assert!(results[1].contains("unchanged") && !results[1].contains("the original content"), "{}", results[1]);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_tool_guide_names_every_tool_and_its_fields() {
        let specs = vec![
            crate::provider::ToolSpec {
                name: "read_file".into(),
                description: "long description that is not repeated in the guide".into(),
                input_schema: json!({ "type": "object", "properties": { "path": { "type": "string" }, "limit": { "type": "integer" }, "raw": { "type": "boolean" }, "tags": { "type": "array" } }, "required": ["path"] }),
            },
            crate::provider::ToolSpec {
                name: "git_status".into(),
                description: "d".into(),
                input_schema: json!({ "type": "object", "properties": {} }),
            },
        ];
        let guide = tool_guide(&specs);
        // One line per tool: name, required first-class fields, `?` for optional, short type names.
        assert!(guide.starts_with("<tools>") && guide.ends_with("</tools>"), "{guide}");
        assert!(guide.contains("read_file(path:s, limit?:n, raw?:b, tags?:[])"), "{guide}");
        assert!(guide.contains("\ngit_status\n"), "a tool without arguments is just its name: {guide}");
        assert!(!guide.contains("long description"), "descriptions stay out, keeping it short: {guide}");
        assert!(tool_guide(&[]).is_empty(), "no tools, no block");
    }

    #[tokio::test]
    async fn limit_reached_forces_a_summary_without_tools() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_tool("c", "read_file", json!({ "path": "a.txt" })), sse_text("Read a.txt. The rest is open.")]);
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.limits.max_iterations = 1;
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::MaxIterations);
        assert_eq!(r.final_text, "Read a.txt. The rest is open.");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2, "one turn with tools, then the summary turn");
        assert!(reqs[1]["tools"].as_array().is_none_or(Vec::is_empty), "the summary turn has no tools");
        assert!(reqs[1]["messages"].to_string().contains("iteration limit was reached"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn token_budget_forces_a_summary() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_text("Budget reached.")]);
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.limits.max_total_tokens = Some(0);
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::BudgetExceeded);
        assert_eq!(r.final_text, "Budget reached.");
        let reqs = seen.lock().unwrap();
        assert!(reqs[0]["tools"].as_array().is_none_or(Vec::is_empty), "only the summary turn runs, without tools");
        assert!(reqs[0]["messages"].to_string().contains("token budget was reached"));
        std::fs::remove_dir_all(root).ok();
    }

    /// A subagent spends from the lead's budget: once it is gone the subagent stops at once,
    /// without a summary call of its own, and only the lead writes the summary.
    #[tokio::test]
    async fn a_subagent_stops_when_the_shared_budget_is_spent() {
        let root = git_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![
            sse_tool_usage("c1", "read_file", json!({ "path": "a.txt" }), 50, 10),
            sse_tool("s1", "run_subagent", json!({ "role": "research", "objective": "look at a.txt", "name": "look" })),
            sse_tool_usage("r1", "read_file", json!({ "path": "a.txt" }), 40, 10),
            sse_text("Budget reached; a.txt holds x."),
        ]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.limits.max_total_tokens = Some(100);
        let r = run(host(&root, ApprovalDecision::Allow, events.clone()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::BudgetExceeded, "{:?}", r.error);
        assert_eq!(r.final_text, "Budget reached; a.txt holds x.");
        let ev = events.lock().unwrap();
        assert!(
            ev.iter().any(|e| e["type"] == "subagentFinished" && e["status"] == "budgetExceeded"),
            "the subagent stopped on the budget"
        );
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 4, "lead, lead, subagent, then only the lead's summary");
        assert!(reqs[3]["tools"].as_array().is_none_or(Vec::is_empty), "the summary turn has no tools");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn iteration_limit_stops_the_loop() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, _) = mock(vec![
            sse_tool("c", "read_file", json!({ "path": "a.txt" })),
            sse_tool("d", "list_files", json!({})),
            sse_text("Stopped at the limit."),
        ]);
        let mut p = params(&base, ChatMode::Agent, Mode::AskBeforeEdit);
        p.limits.max_iterations = 2;
        let r = run(host(&root, ApprovalDecision::Allow, Arc::default()), p, CancellationToken::new()).await.unwrap();
        assert_eq!(r.status, Status::MaxIterations);
        assert_eq!(r.iterations, 2);
        std::fs::remove_dir_all(root).ok();
    }

    /// A model that ends with an empty reply (its answer only in its reasoning) is asked again, so the
    /// task does not end with nothing to show.
    #[tokio::test]
    async fn an_empty_final_reply_is_asked_again() {
        let root = temp_repo(&[("a.txt", "x\n")]);
        let (base, seen) = mock(vec![sse_text(""), sse_text("Here are the missing features.")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed);
        assert_eq!(r.final_text, "Here are the missing features.");
        assert!(seen.lock().unwrap()[1]["messages"].to_string().contains("Your last reply had no text"));

        let (base, _) = mock(vec![sse_text(""), sse_text(""), sse_text(""), sse_text("Summary of the work.")]);
        let r = run(
            host(&root, ApprovalDecision::Allow, Arc::default()),
            params(&base, ChatMode::Agent, Mode::AskBeforeEdit),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            (r.status, r.final_text.as_str()),
            (Status::Completed, "Summary of the work."),
            "after the nudges, a summary without tools"
        );
        std::fs::remove_dir_all(root).ok();
    }
}
