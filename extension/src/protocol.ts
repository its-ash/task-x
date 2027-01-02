// Wire types mirroring runtime/src/provider/types.rs and docs/protocol.md.

export const PROTOCOL_VERSION = 2;

export const ErrorCode = {
  ParseError: -32700,
  InvalidRequest: -32600,
  MethodNotFound: -32601,
  InvalidParams: -32602,
  Internal: -32603,
  Provider: -32001,
  ProtocolMismatch: -32002,
  NotInitialized: -32003,
  RequestCancelled: -32800,
} as const;

export const PROVIDER_KINDS = ['anthropic', 'gemini', 'openai', 'openaiCompatible', 'ollama'] as const;
export type ProviderKind = (typeof PROVIDER_KINDS)[number];

export const PROVIDER_LABELS: Record<ProviderKind, string> = {
  anthropic: 'Anthropic Claude',
  gemini: 'Google Gemini',
  openai: 'OpenAI',
  openaiCompatible: 'OpenAI-compatible',
  ollama: 'Ollama (local)',
};

/** Mirrors `ProviderKind::requires_api_key` in the runtime. */
export const requiresApiKey = (kind: ProviderKind) => kind !== 'ollama';

export const DEFAULT_BASE_URLS: Record<ProviderKind, string> = {
  anthropic: 'https://api.anthropic.com',
  gemini: 'https://generativelanguage.googleapis.com/v1beta',
  openai: 'https://api.openai.com/v1',
  openaiCompatible: '',
  ollama: 'http://127.0.0.1:11434',
};

export interface EditorDiagnosticsParams {
  paths?: string[];
  settle?: boolean;
}

export interface EditorDiagnosticItem {
  path: string;
  line: number;
  col: number;
  severity: 'error' | 'warning';
  source: string;
  message: string;
}

export interface EditorDiagnosticsResult {
  diagnostics: EditorDiagnosticItem[];
}

export interface EditorLspParams {
  kind: 'references' | 'definition' | 'implementation' | 'callHierarchy' | 'hover' | 'rename' | 'codeActions';
  path: string;
  /** 0-based line and character. */
  line: number;
  character: number;
  newName?: string;
  applyTitle?: string;
}

export interface LspLocation {
  path: string;
  line: number;
  col: number;
}

export interface EditorLspResult {
  locations: LspLocation[];
  callers?: { name: string; path: string; line: number }[];
  callees?: { name: string; path: string; line: number }[];
  hover?: string;
  renamed?: { applied: boolean; files: { path: string; edits: number }[] };
  codeActions?: string[];
  appliedAction?: string;
  error?: string;
}

export interface EditorOpenEditorsParams {
  includeUnsaved?: boolean;
}

export interface EditorOpenEditorsResult {
  active?: { path: string; line: number; col: number; dirty: boolean; selection?: string };
  tabs: { path: string; dirty: boolean; active: boolean; unsavedText?: string }[];
}

export interface EditorTerminalOutputResult {
  available: boolean;
  command?: string;
  cwd?: string;
  exitCode?: number;
  output?: string;
}

export interface ProviderConfig {
  kind: ProviderKind;
  model: string;
  baseUrl?: string;
  apiKey?: string;
  timeoutMs?: number;
  contextWindow?: number;
}

export type ContentPart =
  | { type: 'text'; text: string }
  | { type: 'toolUse'; id: string; name: string; input: unknown }
  | { type: 'toolResult'; toolUseId: string; toolName?: string; content: string; isError?: boolean };

export interface Message {
  role: 'user' | 'assistant';
  content: ContentPart[];
}

export interface ToolSpec {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}

export interface ChatRequest {
  system?: string;
  messages: Message[];
  tools?: ToolSpec[];
  maxTokens?: number;
  temperature?: number;
}

export type StopReason = 'endTurn' | 'maxTokens' | 'toolUse' | 'stopSequence' | 'contentFilter' | 'unknown';

export interface Usage {
  /** All prompt tokens, cached ones included. */
  inputTokens: number | null;
  outputTokens: number | null;
  /** Prompt tokens read from the provider's prompt cache. */
  cachedTokens?: number;
}

export type StreamEvent =
  | { type: 'textDelta'; text: string }
  | { type: 'toolCall'; id: string; name: string; input: unknown }
  | { type: 'usage'; usage: Usage }
  | { type: 'done'; stopReason: StopReason };

export interface ChatEventParams {
  requestId: number | string;
  event: StreamEvent;
}

export interface ChatOutcome {
  text: string;
  toolCalls: { id: string; name: string; input: unknown }[];
  stopReason: StopReason;
  usage: Usage;
}

export interface Capabilities {
  streaming: boolean;
  toolCalling: boolean;
  parallelToolCalls: boolean;
  systemPrompt: boolean;
  messageFormat: 'anthropicMessages' | 'openAiChat' | 'ollamaChat';
}

export interface TestReport {
  latencyMs: number;
  models: string[];
  modelAvailable: boolean | null;
  capabilities: Capabilities;
}

/** Result of `provider/contextWindow`. */
export interface ContextWindowResult {
  tokens: number;
}

export interface InitializeParams {
  protocolVersion: number;
  clientInfo?: { name: string; version: string };
  dataDir?: string;
  taskScope?: string;
  sandbox?: boolean;
}

export interface InitializeResult {
  protocolVersion: number;
  serverInfo: { name: string; version: string };
  providers: { kind: ProviderKind; capabilities: Capabilities; requiresApiKey: boolean }[];
}

export interface ProviderErrorData {
  kind: string;
  message: string;
  status?: number;
  retryable: boolean;
}

export interface ProjectCommand {
  argv: string[];
  cwd: string;
  source: string;
}

export interface WorkspaceSummary {
  project: {
    root: string;
    gitRoot: string | null;
    languages: { language: string; files: number }[];
    manifests: string[];
    packageManagers: string[];
    frameworks: string[];
    buildSystems: string[];
    testFrameworks: string[];
    commands: Record<'build' | 'test' | 'lint' | 'format' | 'typecheck', ProjectCommand[]>;
  };
  stats: {
    files: number;
    textFiles: number;
    contentBytes: number;
    symbols: number;
    skippedBinary: number;
    skippedLarge: number;
    skippedExcluded: number;
    skippedGenerated: number;
    reparsed: number;
    truncated: boolean;
    skippedDirs?: SkippedDir[];
    skippedDirCount?: number;
  };
  instructions: { source: string; scope: 'user' | 'workspace' | 'directory'; dir: string; bytes: number; truncated: boolean }[];
  excludes: string[];
}

/** `graph/project` stats and the `graph` field of a ready `workspace/progress`. */
export interface GraphStats {
  files: number;
  edges: number;
  importEdges: number;
  referenceEdges: number;
  modules: number;
  cycles: number;
  orphans: number;
  hubs: { path: string; dependents: number }[];
  importCycles: string[][];
  buildMs: number;
}

/** `workspace/progress` notification: indexing status. */
export type WorkspaceProgress =
  | { phase: 'indexing'; files: number; parsed: number; elapsedMs: number }
  | { phase: 'graph'; files: number; elapsedMs: number }
  | { phase: 'ready'; stats: WorkspaceSummary['stats']; graph: GraphStats; elapsedMs: number }
  | { phase: 'updated'; stats: WorkspaceSummary['stats'] }
  | { phase: 'failed'; error: string };

/** A build, dependency, or cache folder the index does not walk into. */
export interface SkippedDir {
  path: string;
  reason: string;
}

export interface GraphView {
  nodes: { id: string; language: string | null; symbols: number; files: number; degree: number; inCycle: boolean }[];
  edges: { from: number; to: number; weight: number; kind: 'import' | 'reference' }[];
  total: number;
  stats: GraphStats;
  skippedDirs?: SkippedDir[];
  skippedDirCount?: number;
}

export interface FileDependencies {
  path: string;
  dependsOn: { path: string; kind: 'import' | 'reference'; symbols: number }[];
  usedBy: { path: string; kind: 'import' | 'reference'; symbols: number }[];
  importCycle: string[] | null;
}

export interface Snippet {
  path: string;
  startLine: number;
  endLine: number;
  text: string;
  score: number;
  reason: string;
}

export interface ContextResult {
  retrieval: { terms: string[]; snippets: Snippet[]; filesConsidered: number; budgetTokens: number; usedTokens: number };
  instructions: { source: string; scope: 'user' | 'workspace' | 'directory'; dir: string; content: string; truncated: boolean }[];
}

export const CHAT_MODES = ['ask', 'plan', 'agent', 'team'] as const;
export type ChatMode = (typeof CHAT_MODES)[number];
export const USER_MODES: readonly ChatMode[] = CHAT_MODES;
export type ContextSource = Pick<Snippet, 'path' | 'startLine' | 'endLine' | 'reason'>;
export type ApprovalMode = 'readOnly' | 'askBeforeEdit' | 'askBeforeExecution' | 'autonomous';
export type ApprovalDecision = 'allow' | 'allowSession' | 'deny';

/** One entry of `provider/models`. */
export interface ModelInfo {
  id: string;
  contextWindow?: number;
  /** Any of `tools`, `vision`, `thinking`, `embedding`; empty when the endpoint does not say. */
  capabilities: string[];
  /** Size and quantization of a local model, such as `8.2B · Q4_K_M`. */
  details?: string;
}

/** An image attached to a prompt: base64 `data` without a `data:` prefix. */
export interface ImageInput {
  mediaType: 'image/png' | 'image/jpeg' | 'image/gif' | 'image/webp';
  data: string;
}
export const IMAGE_TYPES: readonly ImageInput['mediaType'][] = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
/** At most this many images per prompt, each at most `MAX_IMAGE_B64` base64 characters (about 5 MB). */
export const MAX_IMAGES = 8;
export const MAX_IMAGE_B64 = 7_000_000;

/** The valid images of a webview message; anything else is dropped. */
export function imagesFrom(v: unknown): ImageInput[] {
  if (!Array.isArray(v)) return [];
  return v
    .filter((i): i is ImageInput => !!i && IMAGE_TYPES.includes(i.mediaType) && typeof i.data === 'string' && i.data.length > 0 && i.data.length <= MAX_IMAGE_B64 && /^[A-Za-z0-9+/=]+$/.test(i.data))
    .slice(0, MAX_IMAGES)
    .map((i) => ({ mediaType: i.mediaType, data: i.data }));
}

export interface EditorContext {
  activeFile?: string;
  selection?: { path: string; startLine: number; endLine: number; text: string };
  openFiles: string[];
  diagnostics: { path: string; line: number; severity: string; message: string; source?: string }[];
  /** Files and folders referenced with `@path` in the prompt. */
  mentions?: string[];
}

/** How much the agent may do without asking (`policy.editMode`). */
export type EditMode = 'auto' | 'safe' | 'ask';

/** Reasoning effort, lowest to highest (`limits.effort`, `claude/run` `effort`). */
export const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'] as const;
export type Effort = (typeof EFFORTS)[number];

/**
 * `agent/run` `isolated`: a fresh session that knows nothing of other tasks: no `recall`, and the
 * finished task stays out of the recall store. Project memory (`.cortex/memory.md`, `remember`) is
 * kept. Subagents inherit it. Chat tabs send it.
 */
export interface RunScope {
  isolated?: boolean;
}

/**
 * `edits/pending`, `edits/keep`, `edits/revert` params. `taskId` limits them to that task's changes and
 * its subagents' (`<taskId>-sub…`), so each chat tab reviews only its own; unset: every pending change.
 */
export interface EditsScope {
  paths?: string[];
  taskId?: string;
}

/**
 * `chrome/status` result: whether the cortex Chrome extension answers. `agent/run` and `claude/run`
 * take `chrome: true` (Chrome mode) to do the task's web work in that Chrome, asking before every
 * browser call.
 */
export interface SharedChromeTab {
  id: string;
  title: string;
  url: string;
}

export interface ChromeStatus {
  connected: boolean;
  paused: boolean;
  version?: string;
  error?: string;
  sharedTabs?: SharedChromeTab[];
}

/**
 * One port in use (`ports/list`): a process Cortex started (`origin: 'cortex'`: the agent's commands,
 * Claude Code's shells, MCP servers) or one running in the workspace folder (`'workspace'`).
 * `addresses` are the local addresses it listens on (`*`, `0.0.0.0`, and `::` mean every interface).
 */
export interface PortInfo {
  port: number;
  addresses: string[];
  pid: number;
  name: string;
  command: string;
  origin: 'cortex' | 'workspace';
  cwd?: string;
}

/**
 * `agy/run` params: one request through the Antigravity CLI (`agy`). Chat modes other than agent
 * run agy's plan mode. The result is an `AgentSummary` with `engine: 'antigravity'` and the
 * `conversationId` to resume with.
 */
export interface AgyRunParams {
  prompt: string;
  taskId: string;
  /** Absolute path of the `agy` executable. */
  cliPath: string;
  model?: string;
  conversationId?: string;
  chatMode?: ChatMode;
  /** agy cannot ask for permission headless: `default` denies edits, `accept-edits` allows them, `auto` decides itself. */
  permissionMode?: 'default' | 'accept-edits' | 'auto';
  /** `--dangerously-skip-permissions` (agent mode only). */
  skipPermissions?: boolean;
  effort?: Effort;
  /** `--sandbox`: agy's terminal restrictions. */
  sandbox?: boolean;
  /** Prefer cortex's Rust MCP tools (index, graph, memory, browser, safe edits). */
  useTaskTools?: boolean;
  /** Cortex tool names disabled in the Tools chip for this window. */
  disabledTools?: string[];
  /** MCP server names turned off in `cortex.mcp.disabled` (synced to Antigravity's `mcp_config.json`). */
  disabledMcp?: string[];
  /** Chrome mode: drive the user's Chrome through the cortex `browser` MCP tool. */
  chrome?: boolean;
  /** Images attached to the prompt; saved to a temp folder exposed via `--add-dir`. */
  images?: ImageInput[];
  /** `cortex.agent.denyTools`. A non-empty list turns off skip-permissions. */
  denyTools?: string[];
  /** `cortex.agent.allowTools`. Matching cortex tools never ask. */
  allowTools?: string[];
  /** Auto mode: cortex edit tools may write files outside the workspace that the user owns. */
  allowOutsideEdit?: boolean;
}

/**
 * `codex/run` params: one request through OpenAI's Codex CLI (`codex exec --json`).
 * Returns an `AgentSummary` with `engine: 'codex'` and `sessionId` (Codex `thread_id`) for follow-up turns.
 */
export interface CodexRunParams {
  prompt: string;
  taskId: string;
  /** Absolute path of the `codex` executable. */
  cliPath: string;
  model?: string;
  sessionId?: string;
  chatMode?: ChatMode;
  sandboxMode?: 'read-only' | 'workspace-write' | 'danger-full-access';
  skipPermissions?: boolean;
  autoApprove?: boolean;
  effort?: Effort;
  images?: ImageInput[];
  denyTools?: string[];
  /** Accepted from the client. Codex owns its approvals, so this list cannot skip a prompt. */
  allowTools?: string[];
}

/**
 * `grok/run` params: one request through the Grok CLI (`grok --output-format stream-json`).
 * Returns an `AgentSummary` with `engine: 'grok'` and `sessionId` (Grok session UUID) for follow-up turns.
 * The runtime waits up to 6 hours for Grok background work. A finished turn stays `completed` when Grok then exits 1 for leftover background work or a later turn; the chat gets a `warning`.
 */
export interface GrokRunParams {
  prompt: string;
  taskId: string;
  /** Absolute path of the `grok` executable. */
  cliPath: string;
  model?: string;
  sessionId?: string;
  chatMode?: ChatMode;
  permissionMode?: 'default' | 'acceptEdits' | 'auto' | 'dontAsk' | 'bypassPermissions' | 'plan';
  alwaysApprove?: boolean;
  sandbox?: boolean;
  effort?: Effort;
  images?: ImageInput[];
  denyTools?: string[];
  /** Accepted from the client. Grok owns its approvals, so this list cannot skip a prompt. */
  allowTools?: string[];
}

/** CLI fallback for single-turn auxiliary calls (`prompt/refine`, `provider/complete`) when no API-key provider is configured. */
export interface CliFallback {
  engine: 'claudeCode' | 'antigravity';
  cliPath: string;
  model?: string;
}

/** One limit of `agy/usage`: `remainingFraction` is 0-1, `resetTime` an RFC 3339 time. */
export interface AgyUsageBucket {
  id: string;
  name: string;
  /** `5h` or `weekly`. */
  window: string;
  remainingFraction: number;
  resetTime?: string;
  description?: string;
}

/** `agy/usage` result: model groups sharing a 5-hour and a weekly limit, and the AI credits left. */
export interface AgyUsage {
  description?: string;
  groups: { name: string; description?: string; buckets: AgyUsageBucket[] }[];
  credits: { remaining: number; upgradeUri?: string } | null;
}

/** `agy/models` result. */
export interface AgyModels {
  models: { id: string; label: string }[];
}

/** `ports/list` result. `supported: false` when the machine has neither `lsof` nor `ss`. */
export interface PortList {
  supported: boolean;
  ports: PortInfo[];
}

/** `ports/stop` (`{ pid }`) result: `forced` when SIGTERM was not enough and SIGKILL followed. */
export interface PortStopResult {
  stopped: boolean;
  forced: boolean;
  port: number;
  name: string;
}

/**
 * One command the agent ran (`procs/list`, `procs/started`, `procs/ended`): `run_command`,
 * `run_tests`, `check_build`, and the other project commands. `exited` is exit code 0, `failed` any
 * other end, `stopped` a `procs/stop` or a cancelled call.
 */
export interface ProcInfo {
  id: string;
  taskId?: string;
  command: string;
  cwd: string;
  pid: number;
  startedMs: number;
  endedMs?: number;
  status: 'running' | 'exited' | 'failed' | 'stopped' | 'timedOut';
  exitCode?: number;
}

/** `procs/list` result, oldest first. */
export interface ProcList {
  procs: ProcInfo[];
}

/**
 * `procs/output` (`{ id }`) result: the output up to byte `to`. The `procs/output` notifications
 * with `from >= to` continue it; those before it are already in `data`.
 */
export interface ProcOutput {
  proc: ProcInfo;
  data: string;
  truncated: boolean;
  to: number;
}

/** `procs/output` notification: new output of a running command, bytes `from` to `to` of its output. */
export interface ProcOutputParams {
  id: string;
  data: string;
  from: number;
  to: number;
}

/** `agent/run` `policy`. */
export interface PolicyConfig {
  mode: 'readOnly' | 'askBeforeEdit' | 'askBeforeExecution' | 'autonomous';
  allow: string[];
  deny: string[];
  allowAll?: boolean;
  editMode?: EditMode;
  /** Auto only. Edit tools may write a file outside the workspace when the user owns it. */
  allowOutsideEdit?: boolean;
}

export type QuestionKind = 'radio' | 'checkbox';

/** A question the agent asks, with the options to pick from. */
export interface Question {
  id: string;
  text: string;
  kind: QuestionKind;
  options: string[];
  /** The options the agent recommends (offered ones only; at most one for radio). */
  recommended?: string[];
}

export interface AskUserRequest {
  taskId: string;
  callId: string;
  questions: Question[];
}

/** Chosen option texts and typed text by question id; `answers` is null when the user dismissed the questions. */
export interface AskUserResult {
  answers: Record<string, string[]> | null;
  other?: Record<string, string>;
}

export interface ApprovalRequest {
  taskId: string;
  callId: string;
  tool: string;
  permission: string;
  input: Record<string, unknown>;
  preview: string | null;
}

export interface ValidationRun {
  tool: string;
  command: string | null;
  success: boolean;
  summary: string;
}

export const ROLES = ['research', 'implementation', 'testing', 'review', 'documentation'] as const;
export type Role = (typeof ROLES)[number];

/** A price rule for cost estimates (USD per million tokens, matched by model id prefix). */
export interface PriceRule {
  model: string;
  inputPerMtok: number;
  outputPerMtok: number;
}

export interface Metrics {
  modelCalls: number;
  costUsd?: number;
  unpricedTokens?: number;
  subagents?: number;
  subagentCostUsd?: number;
  subagentTokens?: number;
  localTokens: number;
  billedTokens: number;
  [key: string]: unknown;
}

/** One result of `agent/bestOf`. */
export interface Candidate {
  name: string | null;
  kind: ProviderKind;
  model: string;
  status: TaskStatus;
  report?: string;
  error?: string;
  files?: string[];
  added?: number;
  removed?: number;
  validations?: ValidationRun[];
  costUsd?: number;
  tokens?: number;
  dir?: string | null;
  patch?: string;
}

export type TaskStatus = 'running' | 'sleeping' | 'completed' | 'cancelled' | 'interrupted' | 'maxIterations' | 'budgetExceeded' | 'deadlineExceeded' | 'providerError' | 'stuck' | 'failed';

/** `prompt/refine` result: the rewritten prompt and the model that wrote it. */
export interface RefineResult {
  text: string;
  kind: string;
  model: string;
  routed: boolean;
  usage?: Usage;
}

export interface AgentSummary {
  taskId: string;
  status: TaskStatus;
  chatMode: ChatMode;
  text: string;
  changedFiles: string[];
  operations: number[];
  validations: ValidationRun[];
  validationRan: boolean;
  skippedChecks?: string[];
  usage: Usage;
  metrics?: Metrics;
  iterations: number;
  toolCalls: number;
  error: string | null;
}

export type AgentEvent =
  | { type: 'started'; chatMode: ChatMode; enrichment: { kind: string; plan: string[]; instructions: string[]; sources: ContextSource[]; excerptTokens?: number; ambiguity: string | null }; tools: string[]; skills?: { name: string; reason: string }[]; agent?: string | null }
  | { type: 'iteration'; n: number }
  | { type: 'textDelta'; text: string }
  | { type: 'assistantMessage'; text: string; toolCalls: number }
  | { type: 'retry'; attempt: number; reason: string; waitMs: number; discardText?: boolean }
  | { type: 'toolStarted'; callId: string; tool: string; input: Record<string, unknown>; permission: string }
  | { type: 'toolBackground'; callId: string; tool: string; command: string; state: 'queued' | 'running' }
  | { type: 'toolFinished'; callId: string; tool: string; ok: boolean; output: string; background?: boolean; tokens?: number; durationMs?: number; jobState?: 'finished' | 'failed' | 'timedOut' | 'cancelled' | 'outdated' }
  | { type: 'approvalRequested'; callId: string; tool: string }
  | { type: 'approvalResolved'; callId: string; decision: string }
  | { type: 'fileChanged'; path: string; diff: string; operation: number | null }
  | { type: 'steered'; text: string }
  | { type: 'usage'; usage: Usage; costUsd?: number }
  | { type: 'warning'; message: string }
  | { type: 'error'; error: ProviderErrorData }
  | { type: 'done'; summary: AgentSummary }
  | { type: 'subagent'; name: string; taskId: string; event: AgentEvent }
  | { type: 'modelSwitched'; from: { kind: string; model: string }; to: { kind: string; model: string }; reason: string }
  | { type: 'model'; kind: string; model: string; reason: string }
  | { type: 'compacted'; folded: number; pruned?: number; droppedRetrieval?: boolean; beforeTokens?: number; afterTokens?: number; windowTokens?: number }
  | { type: 'context'; usedTokens: number; windowTokens: number }
  | { type: 'hook'; event: string; command: string; blocked: boolean; message: string }
  | { type: 'subagentStarted'; name: string; taskId: string; role: Role; agent?: string | null; objective: string; kind: ProviderKind | 'claudeCode' | 'antigravity' | 'codex' | 'grok'; model: string; dir: string | null; step: string | null }
  | { type: 'subagentFinished'; name: string; taskId: string; role: Role; agent?: string | null; status: TaskStatus; error?: string | null; costUsd?: number; unpricedTokens?: number; tokens?: number; files?: string[]; added?: number; removed?: number; worktree?: string | null }
  | { type: 'planStarted'; callId: string; maxParallel: number; steps: { id: string; role: Role; agent?: string | null; objective: string; dependsOn: string[] }[] }
  | { type: 'stepSkipped'; step: string; reason: string }
  | { type: 'merged'; step: string; name: string; ok: boolean; files?: string[]; error?: string }
  | { type: 'bestOfDone'; candidates: number; costUsd: number }
  | { type: 'timelineSnapshot'; snapshot: Snapshot }
  | { type: 'wakeupScheduled'; wakeup: Wakeup }
  | { type: 'wakeupFired'; id: string; kind: Wakeup['kind']; reason: string; met?: boolean }
  | { type: 'wakeupCancelled'; id: string; by: 'model' | 'taskEnded' }
  | { type: 'sleeping'; untilMs: number; pending: PendingWakeup[] }
  | { type: 'awake'; by: 'wakeup' | 'message' | 'nothingPending' | 'cancelled'; sleptMs: number; pending: PendingWakeup[] }
  | { type: 'rateLimit'; info: ClaudeRateLimitInfo };

/** Claude Code CLI rate-limit window reported by `rate_limit_event`. */
export interface ClaudeRateLimitInfo {
  rateLimitType?: string;
  status?: string;
  utilization?: number;
  resetsAt?: number | string;
}

/** A wake-up (`schedule_wakeup`) or a check (`wait_until`) of a task. */
export interface Wakeup {
  id: string;
  kind: 'wakeup' | 'watch';
  reason: string;
  prompt: string;
  createdMs: number;
  dueMs: number;
}

/** One entry of `list_wakeups` and of the `sleeping` / `awake` events. */
export interface PendingWakeup extends Wakeup {
  dueInSecs: number;
}

/** A timeline snapshot of the workspace (`timeline/list`, the `timelineSnapshot` event). */
export interface Snapshot {
  id: string;
  taskId: string;
  step: number;
  label: string;
  timeMs: number;
  base: boolean;
  files: { path: string; status: 'added' | 'modified' | 'deleted' | 'typeChanged' }[];
}

/** One entry of `timeline/tasks`. */
export interface TimelineTask {
  taskId: string;
  snapshots: number;
  lastMs: number;
  lastLabel: string;
}

/** `timeline/restore` result. */
export interface RestoreResult {
  taskId: string;
  restored: string;
  step: number;
  backup: string;
  /** The paths the restore wrote or removed. */
  files: string[];
}

/** One entry of `agent/turns`: a turn an export can start or end at. */
export interface Turn {
  n: number;
  prompt: string;
  createdMs: number;
}

/** `agent/export` result. */
export interface ExportResult {
  taskId: string;
  path: string;
  bytes: number;
  from: number;
  to: number;
  turns: number;
}

export type ApprovalChoice = 'allow' | 'ask' | 'deny';

/** `tools/approvals` result: every tool with what it does now, and each running MCP server. */
export interface ApprovalsResult {
  tools: { name: string; server?: string; tool: string; permission: string; decision: ApprovalChoice; why: 'denied' | 'allowed' | 'session' | 'mode'; rule?: string }[];
  servers: { name: string; pattern: string; tools: number; allowed: number; asks: number; denied: number; allowListed: boolean; denyListed: boolean }[];
}

/** `tools/setApproval` result: the lists to save, and another entry that still decides, if any. */
export interface SetApprovalResult {
  allow: string[];
  deny: string[];
  coveredBy?: string;
}

/** One entry of `agent/active`. */
export interface AgentState {
  taskId: string;
  parentId?: string;
  depth: number;
  name: string;
  role?: string;
  agent?: string;
  title: string;
  model?: string;
  status: string;
  running: boolean;
  currentTool?: string;
  iteration: number;
  toolCalls: number;
  tokens: number;
  startedMs: number;
  updatedMs: number;
  endedMs?: number;
}

/** One entry of `skills/list`: a skill, a Claude Code command, or a Copilot prompt file. */
export interface SkillInfo {
  name: string;
  description: string;
  kind?: 'skill' | 'command' | 'prompt';
  source: string;
  triggers: string[];
  patterns: string[];
  tools?: string[];
  params: string[];
  /** What to type after `/name` (commands). */
  argumentHint?: string;
  onDemand: boolean;
}

/** One entry of `agents/list`: a custom agent the lead can delegate to, or `@name` runs as. */
export interface AgentInfo {
  name: string;
  description: string;
  tools: string[];
  writes: boolean;
  model: string | null;
  maxIterations: number | null;
  source: string;
}

/** One entry of `plugins/list`. */
export interface PluginInfo {
  name: string;
  id: string;
  version: string;
  description: string;
  path: string;
  enabled: boolean;
  source: 'claude' | 'user' | 'workspace' | 'client';
  skills: number;
  agents: number;
  commands: number;
  mcpServers?: unknown;
}

/** One entry of `agent/checkpoints`: a prompt of the conversation, for `agent/rewind` and `agent/fork`. */
export interface Checkpoint {
  index: number;
  prompt: string;
  messages: number;
  operations: number;
  createdMs: number;
}

/** `agent/rewind` result. */
export interface RewindResult {
  taskId: string;
  checkpoint: number;
  messages: number;
  undone: number[];
  conflicts: unknown[];
  text: string;
}

/** One entry of `plugins/marketplaces`. */
export interface MarketplaceInfo {
  name: string;
  path: string;
  owner: 'cortex' | 'claude';
  plugins: { name: string; description?: string | null; version?: string | null; source: unknown }[];
}

/** One entry of `memory/search` results. */
export interface MemoryEntry {
  id: string;
  kind: 'task' | 'note';
  title: string;
  text: string;
  files: string[];
  createdMs: number;
  score: number;
}

/** The hook events (`cortex.hooks`); Claude Code's names (`PreToolUse`, `Stop`, …) are accepted too. */
export const HOOK_EVENTS = ['beforeTask', 'afterTask', 'beforeTool', 'afterTool', 'beforeEdit', 'afterEdit', 'beforeValidation', 'afterValidation', 'userPromptSubmit', 'stop', 'subagentStop', 'preCompact', 'notification'] as const;

/** One entry of `skills/resolve`: a skill that applies to the prompt, with params filled in. */
export interface ResolvedSkill {
  name: string;
  reason: string;
  source: string;
  text: string;
}

export interface AgentEventParams {
  taskId: string;
  event: AgentEvent;
}

export interface RuntimeStatus {
  pid: number;
  windows: number;
  jobs: number;
  relays: number;
  workspaces: { name?: string; running?: number; waiting?: number; subagents?: number; queued?: number }[];
}

export interface CacheClaim<T> {
  lease?: number;
  value?: T;
  age?: number;
  wait?: boolean;
  stale?: boolean;
}

export interface CliLimitEntry {
  data?: unknown;
  error?: string;
  updatedMs: number;
}

export interface CliLimitsSnapshot {
  entries: Record<string, CliLimitEntry | undefined>;
}

export interface MarkdownRequest {
  requestId: string;
  path: string;
  tabId: string;
}

export interface MarkdownReply {
  type: 'document';
  mobileId: string;
  windowId: string;
  requestId: string;
  path?: string;
  text?: string;
  error?: string;
}

export interface ReviewResult {
  status: string;
  text?: string;
  usage?: Usage;
}

export interface UsageCounts {
  input: number;
  output: number;
  cached: number;
  subagents: number;
  unpriced: number;
  runs: number;
  cost: number;
}

export interface UsageTotals {
  total: UsageCounts;
  project: UsageCounts;
}

export interface WindowSummary extends Record<string, unknown> {
  workspaceName: string;
  workspacePath?: string;
  engine: string;
  model: string;
  busy: boolean;
  pendingApprovals: number;
  pendingQuestions: number;
  runningProcs: number;
  runningSubagents: number;
  tokens: number;
  lastPrompt?: string;
  lastResponse?: string;
  activeTool?: string;
  daily?: UsageCounts;
  usageLimits: { label: string; limit?: import('./agyUsageFormat.js').LimitSummary }[];
  tabs: { id: string; title: string; status: string; active: boolean }[];
}

export interface ServiceRequests {
  'client/attach': { protocolVersion: number; windowId: string };
  'runtime/status': Record<string, never>;
  'window/update': RuntimeStatus['workspaces'][number];
  'jobs/acquire': { kind: 'agent' | 'index'; key: string };
  'jobs/release': { key: string };
  'cache/acquire': { key: string; ttl: number; force: boolean };
  'cache/publish': { key: string; lease: number; value?: unknown };
  'usage/summary': { project: string };
  'usage/record': { project: string; run: string; task?: string; counts: Partial<UsageCounts> };
  'limits/configure': { engines: Record<string, string> };
  'limits/get': Record<string, never>;
  'limits/poll': { engine?: string; force?: boolean };
  'provider/models': { provider: ProviderConfig };
  'provider/contextWindow': { provider: ProviderConfig };
  'agy/models': { cliPath: string };
  'grok/models': { cliPath: string };
  'relay/attach': { url: string; token: string; summary: WindowSummary & { machineName: string; readOnly: boolean } };
  'relay/send': { type: string } & Record<string, unknown>;
  'relay/detach': undefined;
  'review/start': { key: string; name: string; machine: string; root: string; exclude: string[];
    params: { prompt: string; provider: ProviderConfig; limits: unknown; policy: { deny?: string[] } } };
  'review/status': { key: string };
  'review/cancel': { key: string };
  'review/forget': { key: string };
}
