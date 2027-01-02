# Runtime protocol (v1)

The VS Code extension and `cortex-runtime` talk JSON-RPC 2.0 over the runtime's stdio.

## Framing

- One JSON object per line, UTF-8, terminated by `\n`. No `Content-Length` headers.
- Maximum message size is 32 MiB. A larger line ends the session.
- stdout carries protocol messages only. stderr carries diagnostics (set `CORTEX_LOG` to `error`, `warn`, `info`, `debug`, or `trace`; the default is `warn`). At `info`, each model call logs its token counts, each tool call logs its outcome, class, and duration, and each retry logs its attempt. Prompt and output text are never logged.
- Request ids must be strings or integers. `1` and `"1"` are different ids.

## Lifecycle

1. The client sends `initialize`. Every other request before it fails with `-32003`.
2. The client sends requests and notifications.
3. The client sends `shutdown`. The runtime cancels in-flight work and rejects new requests.
4. The client sends the `exit` notification. The runtime waits up to 5 s for open replies, then exits with code 0.

When stdin closes, the runtime does the same as `exit`.

## Methods

### `initialize` (request)

```json
{ "protocolVersion": 2, "clientInfo": { "name": "cortex-vscode", "version": "1.0.0" } }
```

Result:

```json
{
  "protocolVersion": 2,
  "serverInfo": { "name": "cortex-runtime", "version": "0.1.0" },
  "providers": [{ "kind": "anthropic", "capabilities": { ... }, "requiresApiKey": true }]
}
```

A different `protocolVersion` fails with `-32002`. `error.data.serverProtocolVersion` gives the supported version.

`initialize` also marks any task file still saved as `running` as `failed` (with `error` set): nothing can be running before the first request, so such a record belongs to a runtime that was killed mid-task. Clients therefore never list phantom running work.

### `provider/capabilities` (request)

No params. The result is the `providers` array from `initialize`.

### `provider/listModels` (request)

Params: `{ "provider": ProviderConfig }`. Result: `{ "models": string[] }` (sorted, max 500).

### `provider/models` (request)

Params: `{ "provider": ProviderConfig }`. Result: `{ "models": ModelInfo[] }` (sorted by id, max 500), where `ModelInfo` is `{ id, contextWindow?, capabilities, details? }`:

- `contextWindow`: the input window the endpoint reports (Anthropic `max_input_tokens`; OpenAI-compatible `context_length`, `max_context_length`, `context_window`, `max_model_len` (vLLM), or `top_provider.context_length` (OpenRouter); Ollama `/api/show`), else the built-in estimate for Anthropic and OpenAI. Absent when unknown.
- `capabilities`: any of `tools`, `vision`, `thinking`, `embedding`, in that order. Ollama reports them in `/api/show`; OpenRouter in `supported_parameters` and `architecture.input_modalities`. For Anthropic and the official OpenAI API they come from the model family. Empty when unknown.
- `details`: size and quantization of an Ollama model, such as `8.2B · Q4_K_M`.

For Ollama, the runtime asks `/api/show` about each installed model, 8 at a time, for the first 100 models.

### `provider/contextWindow` (request)

Params: `{ "provider": ProviderConfig }`. Result: `{ "tokens": number }`, the context window of `provider.model`. The runtime asks the provider first (the same lookup and 5-minute cache as `limits.contextWindowTokens`). If the provider does not say, the result is the built-in estimate.

### `provider/test` (request)

Params: `{ "provider": ProviderConfig }`. The runtime lists models to check connection and credentials. For Ollama, it also reads `/api/show` to find tool support. For an OpenAI-compatible endpoint without `/models`, it sends a one-token chat.

```json
{ "latencyMs": 84, "models": ["qwen3:latest"], "modelAvailable": true, "capabilities": { ... } }
```

`modelAvailable` is `null` when the endpoint cannot list models.

### `chat/send` (request, streaming)

Params: `{ "provider": ProviderConfig, "request": ChatRequest }`.

While the request runs, the runtime sends `chat/event` notifications:

```json
{ "jsonrpc": "2.0", "method": "chat/event", "params": { "requestId": 7, "event": { "type": "textDelta", "text": "Hel" } } }
```

Event types:

| type        | fields                         | meaning                                     |
|-------------|--------------------------------|---------------------------------------------|
| `textDelta` | `text`                         | Next part of the assistant text             |
| `toolCall`  | `id`, `name`, `input` (object) | A complete tool call (arguments are parsed) |
| `usage`     | `usage.inputTokens`, `usage.outputTokens` | Token counts, when the provider reports them |
| `done`      | `stopReason`                   | The provider finished the response          |

The final result combines all events:

```json
{ "text": "Hello", "toolCalls": [], "stopReason": "endTurn", "usage": { "inputTokens": 12, "outputTokens": 3 } }
```

`stopReason` is one of `endTurn`, `maxTokens`, `toolUse`, `stopSequence`, `contentFilter`, `unknown`.

### `workspace/open` (request)

Params: `{ "root": "/abs/path", "exclude"?: string[] }`. `userInstructions` and `userPromptsDir` from older clients are accepted and ignored. The runtime scans the folder, builds the file and symbol index, detects the project, and loads instructions. It replaces any workspace that was open before. Result: a workspace summary (`project`, `stats`, `instructions`, `excludes`). See [context.md](context.md).

### `workspace/progress` (notification, runtime → client)

Sent while `workspace/open` and `workspace/refresh` run, and after `workspace/filesChanged` updates the index:

| phase | fields |
|---|---|
| `indexing` | `files` (seen so far), `parsed`, `elapsedMs`. At most every 150 ms. |
| `graph` | `files`, `elapsedMs`: the project graph is being built |
| `ready` | `stats` (as in the workspace summary), `graph` (see `graph/project` stats), `elapsedMs` |
| `updated` | `stats`: changed files were re-indexed; the graph is rebuilt on its next use |
| `failed` | `error` |

### `graph/project` (request)

Params: `{ level?: "file"|"module", focus?: string, depth?: number, maxNodes?: number, importsOnly?: boolean }`. Result: `{ nodes, edges, total, stats, skippedDirs, skippedDirCount }`.

- `skippedDirs` is `[{ path, reason }]` (at most 200, sorted by path): the folders the index does not walk into because they are build output, dependencies, or caches. A folder is skipped for its name (`node_modules`, `target`, `dist`, `build`, `out`, …), for a marker file that tools write into their output (`CACHEDIR.TAG`, `.rustc_info.json`, `CMakeCache.txt`, `pyvenv.cfg`, `.nojekyll`, a `_nuxt`/`_next`/`_astro` folder, …), or because a `tsconfig.json` next to it names it as `outDir`. A folder that a build makes after the scan is found on its first change notice. `skippedDirCount` is the full count. The workspace `stats` carry the same `skippedDirs` and `skippedDirCount`.

- The graph comes from the index. **Import** edges come from resolved import statements (Rust `mod`/`use crate|super|self`, TypeScript/JavaScript relative `import`/`require`, Python `import`/`from`, Go package imports). **Reference** edges link a file to the file that defines a symbol it uses (any tree-sitter language). A name defined in more than 3 files is not linked.
- `level: "module"` rolls files up into their directories. Without `focus`, the `maxNodes` (default 250, at most 600) most connected nodes are returned; with `focus` (a file or directory), the nodes within `depth` (default 1, at most 4) steps.
- A node is `{ id, language, symbols, files, degree, inCycle }`. An edge is `{ from, to, weight, kind }`, where `from` and `to` are indexes into `nodes` and `weight` counts linked symbols.
- `stats` is `{ files, edges, importEdges, referenceEdges, modules, cycles, orphans, hubs: [{ path, dependents }], importCycles: string[][], buildMs, version }`. `version` is the graph engine version. Import cycles are strongly connected components of the import edges.

### `graph/file` (request)

Params: `{ path }`. Result: `{ path, dependsOn, usedBy, importCycle }`; each list entry is `{ path, kind, symbols }`. Fails with `-32602` when the file is not indexed. The agent has the same data through the read-only tool `get_dependencies`.

### `workspace/refresh` (request)

No params. Scans again. Files with the same size and modification time are not parsed again. Result: a workspace summary.

### `workspace/filesChanged` (notification)

Params: `{ "paths": string[] }` (absolute, or relative to the root). The runtime updates only these paths. Deleted paths leave the index.

### `context/inspect` (request)

No params. Result: the current workspace summary. Fails with `-32004` when no workspace is open.

### `context/retrieve` (request)

Params: `{ "query": string, "budgetTokens"?: number, "focusPaths"?: string[] }`. Result:

```json
{
  "retrieval": { "terms": ["..."], "snippets": [{ "path": "src/a.rs", "startLine": 3, "endLine": 9, "text": "...", "score": 21.5, "reason": "defines function `parse`" }], "filesConsidered": 4, "budgetTokens": 8000, "usedTokens": 120 },
  "instructions": [{ "source": "CLAUDE.md", "scope": "workspace", "dir": "", "content": "...", "truncated": false }]
}
```

### `prompt/refine` (request)

Params: `{ "prompt": string, "provider"?: ProviderConfig, "cliFallback"?: { "engine": "claudeCode" | "antigravity", "cliPath": string, "model"?: string }, "routes"?: Route[], "focusPaths"?: string[] }`. `Route` is `{ kinds, provider }`, as in `agent/run`. The runtime classifies the prompt, picks the route for its task kind (else `provider`, else `cliFallback`), and asks that model once (with a senior-developer system prompt) to rewrite the prompt into a clear, professional engineering request. When a workspace is open, only the detected technology stack (languages, frameworks, build systems, package managers, test frameworks — no source code excerpts) is included as context. Result:

```json
{ "text": "Rewritten prompt", "kind": "codeModification", "model": "qwen3:latest", "routed": false, "usage": { "inputTokens": 900, "outputTokens": 120 } }
```

The prompt is 1..=100 000 characters. With no route, no `provider`, and no `cliFallback`, the request fails with `-32602`. Reasoning (`<think>`), code fences, and echoed `<request>` tags are removed from the text.

### Agent, tools, and extensions

| Method | Kind | Params → result |
|---|---|---|
| `agent/run` | request (streams `agent/event`) | `{ prompt (empty only to continue an `interrupted` task), images?, provider, chatMode: "ask"\|"plan"\|"agent"\|"team", taskId?, editor?, policy?, limits?, routes?, fallbacks?, roleProviders?, prices?, helper?, isolated?, chrome? }`. `chrome` (default false) is Chrome mode: `browser` is offered from the start and drives only the user's Chrome through the Cortex extension (see [Chrome bridge](chrome-bridge.md)), MCP tools of other browsers (chrome-devtools, Playwright, Puppeteer) are left out, the model is told to do web work there, and every `browser` call asks the user (`agent/requestApproval`) whatever the mode, `allow`, or `allowAll` say; only "allow for this session" on one of its prompts lifts that. Subagents inherit it. `isolated` (default false) makes a fresh session that knows nothing of other tasks: no `recall` tool, and the finished task does not join the recall store (the project memory and `remember` stay); its subagents inherit it. The VS Code extension sends it for every chat tab. `helper` is a `ProviderConfig` for a small, cheap model: `summarize_file` uses it, and so do research subagents when `roleProviders` has no research entry; unset, both use the task's model. `images` is `ImageInput[]` (see [Images](#images)) → summary `{ taskId, status, text, changedFiles, operations, validations, validationRan, skippedChecks, usage, metrics, model, iterations, toolCalls, error }` |
| `agent/event` | notification (runtime → client) | `{ taskId, event }`. Event types: `started`, `model`, `iteration`, `textDelta`, `assistantMessage`, `retry`, `modelSwitched`, `compacted`, `toolStarted`, `toolBackground`, `toolFinished`, `approvalRequested`, `approvalResolved`, `fileChanged`, `steered`, `hook`, `subagent`, `subagentStarted`, `subagentFinished`, `planStarted`, `stepSkipped`, `merged`, `bestOfDone`, `usage`, `warning`, `error`, `done`, `wakeupScheduled`, `wakeupFired`, `wakeupCancelled`, `sleeping`, `awake`, `timelineSnapshot`. See [Team mode](#team-mode), [Wake-ups and waiting](#wake-ups-and-waiting), and [Timeline and export](#timeline-and-export). A `run_command` call with `background: true` gets two `toolFinished` events: one at once, with the result `{ background: true, command, message }`, then one with `background: true` and the real output when the command ends. The model gets that output as a user message before its next step, and the task does not end while background commands run. `agent/cancelTool` stops a background command too. A `run_command` call that is such a code search (see the shell-search hook below) does not start a process: the runtime answers it from the index in the usual command result (`stdout` in grep form), and adds `answeredBy: { tool, input }` and a `note` that name the search tool call to use next time. |
| `agent/cancelTool` | request | `{ taskId, callId }` (from `toolStarted`; a subagent's own task id for its calls) → `true` when a running built-in tool call (or a Claude Code `Bash` call) was stopped. Only that call stops: its process is ended, the model gets "Task has been stopped by user. Continue with the next step…" (for Claude Code, as a user message after the failed result), and the task goes on. |
| `agent/cancelSubagent` | request | `{ taskId }` (a subagent's task id from `subagentStarted`) → `true` when a running subagent was stopped |
| `agent/steer` | request | `{ taskId, text }` → `true` when a running task accepts the message, `false` when no such task is running or its queue (10 messages) is full. The task is a top-level task (`agent/run` or `claude/run`) or a running Cortex subagent (its `taskId` from `subagentStarted`); Claude Code's own subagents do not take messages. The message joins that task's conversation only, before its next model turn, or before it would end. Each accepted message is reported by a `steered` event `{ text }` when it joins (for a subagent, inside its `subagent` event). Text is 1..=100 000 characters after trimming; longer or empty text is an invalid-params error. |
| `agent/bestOf` | request (streams `agent/event`) | `{ prompt, providers: ProviderConfig[2..4], taskId?, editor?, policy?, limits?, prices? }` → `{ taskId, candidates, costUsd }`. See [Best of N](#best-of-n). |
| `worktrees/apply` / `worktrees/discard` | request | `{ name }` → the merge result `{ applied, files, changed, operation }` / `{ discarded }`. Apply goes through the edit log, so the change is pending review and can be undone. |
| `agent/requestApproval` | **request runtime → client** | `{ taskId, callId, tool, permission, input, preview }` → `{ decision: "allow"\|"allowSession"\|"deny" }`. No answer, or an error, counts as deny. A `run_command` whose command deletes files asks as `tool: "run_command:delete"` with `permission: "delete"` in every edit mode, `auto` too; `allowSession` then covers such commands for the session (see docs/security.md). |
| `agent/active` | request | → `{ agents: AgentState[], running }`: every agent of this runtime, for tracking several at once. Running ones come first, each followed by its subagents. `AgentState` is `{ taskId, parentId?, depth, name ("lead" or the subagent's name), role?, agent?, title, model?, status: "running"\|"waitingApproval"\|"waitingAnswer"\|"sleeping"\|<end status>, running, currentTool? (the tool and what it works on, e.g. "read_file src/a.rs"), iteration, toolCalls, tokens, startedMs, updatedMs, endedMs? }`. It is kept from the task events, so a client can also follow the events and ask for the list when it opens. Finished agents stay listed for 10 minutes. |
| `docs/add` | request (sends `docs/progress`) | `{ name, url, maxPages?, embeddings? }` → `{ name, url, pages, chunks, semantic, skipped }`. Crawls the pages under `url` (same host, same folder; default 40 pages, at most 300; public addresses only, as for `web_fetch`), reduces them to text, and saves passages under `<dataDir>/docs/<name>.json`. With `embeddings` (a `ProviderConfig` for an Ollama or OpenAI-compatible embedding model) the passages get vectors; without it, search uses keywords. `docs/progress` is `{ name, pages, total }`. |
| `docs/list` / `docs/remove` | request | → `[{ name, url, pages, chunks, indexedMs, semantic }]` / `{ name }` → `{ removed }`. |
| `provider/complete` | request | `{ provider?, cliFallback?, system?, prompt, maxTokens? }` → `{ text, usage }`. One model call with no tools (the Source Control commit message), routed to `provider` or, when omitted, `cliFallback` (`{ engine: "claudeCode"\|"antigravity", cliPath, model? }`). `maxTokens` defaults to 1024 (16 to 8192). |
| `mcp/catalog` | request | → `{ prompts: [{ server, name, description, arguments }], resources: [{ server, uri, name, description, mimeType }] }`: the prompt templates and resources of the running MCP servers (read at start when the server has those capabilities). `arguments` lists required ones first. |
| `mcp/getPrompt` / `mcp/readResource` | request | `{ server, name, arguments? }` / `{ server, uri }` → `{ text }` (at most 60,000 characters; binary resource contents are named, not included). |
| `mcp/elicit` | **request runtime → client** | `{ server, params: { message, requestedSchema } }` → `{ action: "accept", content }` \| `{ action: "decline" }` \| `{ action: "cancel" }`. Sent when an MCP server sends `elicitation/create` while it works (stdio, HTTP, and SSE). The runtime offers the `elicitation` capability to servers; no answer or an error counts as `cancel`. |
| `config/sandbox` | request | `{ enabled }` → `{ enabled, available }`. Turns the OS sandbox for `run_command` and the validation tools on or off from the next command (`initialize.sandbox` sets the start value). `available` says whether this machine can apply it. `claude/run` takes `sandbox` (default true) for Claude Code's `sandbox.enabled`. |
| `agent/editSteer` | request | `{ taskId, old, text }` → `true` when a message sent with `agent/steer` was still waiting: the first one equal to `old` becomes `text`, or is removed when `text` is empty. `false` when the task already read it or is not running. |
| `agent/askUser` | **request runtime → client** | `{ taskId, callId, questions: [{ id, text, kind: "radio"\|"checkbox", options, recommended? }] }`. `recommended` lists the options the agent recommends (offered ones only; at most one for radio). For Claude Code's questions it is the option labelled "(Recommended)". When every question has one, a client should offer **Proceed with recommendation**, which answers each question with its `recommended`; the terminal client takes them with Enter. The tool result then says `tookRecommendation: true` per question. The agent is told to ask end-of-reply choices ("should I do A or B?") this way, so the button shows for them too. Answers: → `{ answers: { [questionId]: string[] } \| null, other?: { [questionId]: string } }`. `other` holds the text the user typed for a question; it is trimmed and cut to 1000 characters, and a radio question can have `other` in place of a selected option. Sent when the model calls `ask_user` (top-level tasks only; 1 to 4 questions, 2 to 8 distinct options each), and when Claude Code (`claude/run`) calls `AskUserQuestion`. Claude Code gets the answers as `updatedInput.answers` (question text → chosen labels, then typed text, joined by ", "), or a denial when the user dismisses them; this question never asks for approval. Radio answers keep one option. `answers: null` means the user dismissed the questions. No answer, or an error, counts as dismissed. Options outside the offered list are dropped. The tool result for the model is `{ answered, answers: [{ question, selected, other? }] }`. Old clients that do not handle the request see a dismissal, so the protocol version is unchanged. |
| `agent/tasks` / `agent/task` / `agent/deleteTask` | request | the saved task list / `{ taskId }` → `{ summary, messages, title }` / `{ taskId }` → bool |
| (status) `interrupted` | task status | A task that was still running (or sleeping) when the runtime stopped: `shutdown`, stdin closed (VS Code reloaded or quit), or a crash found at the next `initialize`. It is not `cancelled`, since the user did not stop it. Its conversation is saved; a client shows it from `agent/task` after a restart. `agent/run` with its `taskId` and an empty `prompt` continues it where it stopped (any other task still needs a prompt). A client should offer a **Continue** button for such a task that sends exactly that. The terminal client does this: `chat --resume <id>` (or `--continue`) on an interrupted task shows "⏸ Interrupted: <title>", and Enter on an empty line or `/continue` continues it; `exec --resume <id>` with no prompt continues it too. Earlier runtimes saved such tasks as `cancelled` or `failed`; older clients show the new status as an unknown end status, so the protocol version is unchanged. |
| `tools/list` / `tools/call` | request | the registry with schemas and permission classes / `{ name, input }` → tool result (error code `-32005`, `data` = `{ kind, message }`). `tools/call` refuses a tool the current `policy` denies, and a write or command when the mode is read-only. An `ask` decision still runs, so a user-clicked preview or export does not prompt. The last `agent/run`, `tools/approvals`, or `tools/setApproval` policy is the one used. |
| `tools/approvals` | request | `{ policy }` → `{ tools, servers }`, for an approvals screen. `tools` is every tool, Cortex's own first and then each running MCP server's: `{ name, server?, tool, permission, decision: "allow"\|"ask"\|"deny", why: "denied"\|"allowed"\|"session"\|"mode", rule? }`. `rule` is the `allow` or `deny` entry that decided (`why` `denied` or `allowed`). `session` means the user picked "allow for this session" when it asked, and `mode` means the mode and edit mode decided. MCP tools are checked as network calls, as when they run. `servers` is `{ name, pattern, tools, allowed, asks, denied, allowListed, denyListed }` per server, where `pattern` (`mcp__<server>__*`) is the entry that covers all of its tools. Send the same `policy` as `agent/run`. |
| `tools/setApproval` | request | `{ policy, tool, choice: "allow"\|"ask"\|"deny" }` → `{ allow, deny, coveredBy? }`: the lists after setting `tool` (a tool name or a pattern such as a server's `pattern`). Its own entries leave both lists, and `allow` or `deny` gets it back. Other entries stay. `coveredBy` names another entry that still decides for it: a `deny` pattern over a tool set to allow, or any pattern over a tool set back to ask. The runtime keeps no settings, so the client saves `allow` and `deny` (for example in `Cortex.agent.allowTools` and `denyTools`) and sends them in later `policy` objects. A missing `tool` or `choice`, an empty name, or a bare `*` is `-32602`. |
| `edits/list` / `edits/pending` | request | the operation log with diffs / the net unsettled change for each file `{ path, original, current, added, removed, operations }`. `edits/pending` takes `{ taskId? }`: with it, only the operations of that task and its subagents (`<taskId>-sub…`) count, so a client can show each chat its own changes; operations of no task (the client's own `tools/call`) are left out. |
| `edits/keep` / `edits/revert` | request | `{ paths?, taskId? }` → `{ kept }` / `{ reverted, conflicts }`. `taskId` limits them to that task's changes, as for `edits/pending`. A file that changed after the agent's edit is never reverted. |
| `edits/undo` | request | `{ operation }` → `{ restored, conflicts }` |
| `chrome/status` | request | → `{ connected, paused?, version?, error? }`: whether the Cortex Chrome extension answers on the hub socket (`connected: false` with `error` when it does not). Clients show it on their Chrome mode switch. |
| `ports/list` | request | → `{ supported, ports: [{ port, addresses, pid, name, command, origin: "cortex"\|"workspace", cwd? }] }`: the TCP ports being listened on by processes Cortex started (`cortex`: anything under the runtime, such as `run_command` jobs, Claude Code and its shells, and MCP servers) or by processes whose working directory is inside the open workspace (`workspace`: a dev server started with `&` or `nohup` leaves the process tree). The runtime itself and the processes above it (the editor) are never listed. One entry per port and process, sorted by port; `addresses` holds each local address (`*`, `0.0.0.0`, and `::` mean every interface). `command` is the process's command line, cut to 300 characters; `cwd` is set for `workspace` entries. Sockets come from `lsof` or, on Linux without it, `ss`; with neither, `supported` is false. The VS Code extension polls it every 5 seconds from a runtime that is already running, for its status bar item. |
| `ports/stop` | request | `{ pid }` → `{ stopped, forced, port, name }`: ends a process that `ports/list` lists now, and every process under it, with SIGTERM and, after 3 seconds, SIGKILL (`forced`). A `pid` that is not listed, or a missing one, is `-32602`, so a client can never stop an unrelated process. |
| `procs/list` | request | → `{ procs: [Proc] }`, oldest first: the commands the agent ran through `run_command`, `run_tests`, `check_build`, `run_linter`, and `format_code` (in the agent loop, through `tools/call`, and through Claude Code's Cortex tools), running or ended. A `Proc` is `{ id, taskId?, command, cwd, pid, startedMs, endedMs?, status: "running"\|"exited"\|"failed"\|"stopped"\|"timedOut", exitCode? }`. `command` is the script of `sh -c '…'` or the argv joined with quotes where needed, cut to 500 characters; `exited` means exit code 0, `failed` any other end, `stopped` a `procs/stop` or a cancelled call. The runtime keeps the newest 100 (running ones are never dropped) and the last 512 KiB of each one's output. |
| `procs/output` | request | `{ id }` → `{ proc, data, truncated, to }`: the kept output of one command (stdout and stderr in the order they arrived) up to byte `to` of its output. A notification may arrive before this answer, so a client keeps the notifications that come while it waits, then writes `data` and those with `from >= to`: each byte shows once. `truncated` means the start was dropped. An unknown `id` is `-32602`. |
| `procs/stop` | request | `{ id }` → `{ stopped }`: ends a running command and its process group. The tool call fails with a `cancelled` error that says the user stopped it. `stopped` is false when the command already ended; an unknown `id` is `-32602`. |
| `procs/clear` | request | → `{ cleared }`: drops the ended commands from the list. |
| `procs/started` / `procs/output` / `procs/ended` | notification (runtime → client) | `{ proc }` / `{ id, data, from, to }` / `{ proc }`. `from` and `to` are the byte range of the command's output that `data` covers. `procs/output` carries new output in whole UTF-8 characters, at most every 25 ms per command. When more than 64 KiB arrives between two notifications, only the newest 64 KiB is sent, after a `[… N bytes of output skipped …]` line. The VS Code extension lists them in its Terminals view and opens each one as a terminal on request. |
| `config/hooks` | request | `{ hooks, workspaceTrusted }` → `{ hooks, workspaceHooks }` |
| `mcp/configure` / `mcp/status` / `mcp/start` | request | `{ servers, workspaceTrusted, import?, disabled?, lazy? }` → server status / server status / `{ server }` → server status. A server is `{ type?: "stdio"\|"local"\|"http"\|"sse", command?, args?, env?, cwd?, url?, headers?, timeoutMs?, disabled? }` (`local` is Copilot CLI's word for `stdio`); unknown fields (from Claude or VS Code files) are ignored. Status entries are `{ name, command, disabled, running, onDemand, tools, error }`, where `command` is the URL for a remote server. With `lazy: true`, unchanged running servers stay alive and newly configured servers stay in standby (`running: false, onDemand: true`) until a built-in `agent/run`, `agent/bestOf`, `tools/approvals`, `mcp/getPrompt`, `mcp/readResource`, or `mcp/start` call needs them; stdio MCP servers idle for 10 minutes with no in-flight request are reaped back to standby while keeping their cached tool list. `import` (any of `"claude"`, `"vscode"`, `"copilotCli"`, `"cursor"`, `"gemini"`; others are `-32602`) also loads the servers the user set up for those tools, deduplicating identical package/URL servers registered under different vendor aliases across files. The files, from the most general to the most specific (a later one wins for a name): Claude Desktop's `claude_desktop_config.json`, `~/.claude.json` (user servers, then this project's), `~/.copilot/mcp-config.json`, `~/.cursor/mcp.json`, `~/.gemini/config/mcp_config.json`, `~/.gemini/settings.json`, VS Code's and VS Code Insiders' servers installed from the MCP gallery (`User/mcp/<id>/manifest.json`: an npm package runs with `npx -y <package>@<version>`, a PyPI one with `uvx`, a remote one over HTTP; one that needs a value the user types is skipped with a note, and a container image is not started), their user `mcp.json`, and their `mcp.servers` setting, then, with `workspaceTrusted` only, the workspace's `.mcp.json`, `.gemini/settings.json`, `.vscode/mcp.json`, and `.cursor/mcp.json`. After them come `.cortex/mcp.json` (trusted) and then `servers`. Comments and trailing commas are allowed. `${workspaceFolder}`, `${userHome}`, `${env:NAME}`, `${NAME}`, and `${NAME:-default}` are filled in. An entry that needs `${input:…}` is skipped. A registry-style name such as `io.github.ChromeDevTools/chrome-devtools-mcp` becomes `chrome-devtools`. At most 50 servers are imported. With `import` left out, every source is read but only fills in what the client lacks: servers whose name is not in `servers` and whose canonical command/package fingerprint (or URL) matches none of them. This is for clients that run their own older import, such as the VS Code extension. `import: []` imports nothing. `disabled` names are not started, whatever file has them. With `import`, the status also has `imported: { origins, notes }`: where each server came from, and what was renamed or skipped and why. A server named `vscode` is taken to be the VS Code extension's bridge to VS Code's own tools: of its tools, VS Code's copies of an MCP server that Cortex runs itself (VS Code names them `mcp_<server, maybe cut short>_<tool>`) are left out of the agent's tools and the approvals list. Through VS Code such a call waits for VS Code's own approval, which the agent's chat cannot show; the direct copy follows `policy`. |
| `mcp/discover` | request | the params of `mcp/configure` → `{ servers: [{ name, origin, type, command, args, url, disabled }], notes }`: what `mcp/configure` would start, and from which file, without starting anything. `env` values and `headers` are left out because they hold tokens. |
| `skills/list` / `worktrees/list` | request | the skills found / the Cortex worktree names. A skill entry is `{ name, description, kind, triggers, patterns, tools, params, argumentHint?, source, onDemand }`; `kind` is `skill`, `command` (Claude Code slash commands from `commands/` folders), or `prompt` (Copilot prompt files). Plugin skills and commands are named `<plugin>:<name>`. |
| `skills/resolve` | request | `{ prompt, paths? }` → `{ active: [{ name, reason, source, text }] }`: the skills that apply (a leading `/name`, a trigger word, or a file pattern), with `{{param}}` values filled in. For a command, `$ARGUMENTS` and `$1`…`$9` are filled from the text after `/name`. `/name` also finds a plugin's `<plugin>:name` when only one plugin has it. Clients use it to give skills to another agent, such as the Claude Code CLI. |
| `agents/list` | request | → `[{ name, description, tools, writes, model, maxIterations, source }]`: the custom agents (see [Custom agents](#custom-agents)), workspace agents first, then the user's, then plugin agents (`<plugin>:<name>`). |
| `plugins/list` | request | → `[{ name, id, version, description, path, enabled, source, skills, agents, commands, mcpServers? }]`. `source` is `claude` (installed by Claude Code, enabled per `enabledPlugins` in `~/.claude/settings.json`), `user` (`~/.cortex/plugins/`), `workspace` (`.cortex/plugins/`, turned off by `.cortex/plugins.json` `{ disabled }`), or `client`. |
| `plugins/install` / `plugins/uninstall` / `plugins/update` | request | `{ spec, scope?, force? }` / `{ name, scope? }` / `{ name, scope? }`. `spec` is `name@marketplace`, an https or ssh git URL, `owner/repo`, or an absolute folder; `scope` is `user` (default, `~/.cortex/plugins/`) or `workspace` (`.cortex/plugins/`). install → `{ name, path, scope, version, marketplace }`. |
| `plugins/marketplaces` / `plugins/marketplaceAdd` / `plugins/marketplaceUpdate` / `plugins/marketplaceRemove` | request | → `[{ name, path, owner: "Cortex"\|"claude", plugins: [{ name, description, version, source }] }]` / `{ source }` → the marketplace / `{ name }` → the marketplace / `{ name }` → `{ removed }`. Only Cortex's own marketplaces can be updated or removed. |
| `agent/checkpoints` | request | `{ taskId }` → `[{ index, prompt, messages, operations, createdMs }]`: one per user prompt. `agent/task` also returns `checkpoints` and `forkedFrom`. |
| `agent/rewind` | request | `{ taskId, checkpoint, restoreCode? }` → `{ taskId, checkpoint, messages, undone, conflicts, text }`. Cuts the conversation back to before that prompt and, unless `restoreCode` is false, undoes the edits made since (a file changed after the agent's edit is a conflict and stays). Waits for a running task on the same id. |
| `agent/fork` | request | `{ taskId, checkpoint? }` → `{ taskId, title, messages, forkedFrom }`: a copy under a new id, cut before `checkpoint` when given. The fork owns no edits. |
| `agent/compact` / `agent/cost` | request | `{ taskId }` → `{ pruned, folded, droppedRetrieval, beforeTokens, afterTokens }` / `{ usage, costUsd, unpricedTokens, billedTokens, localTokens, modelCalls, modelMs, toolMs, toolCalls, iterations, prompts, subagents, subagentCostUsd, subagentTokens, compactions }`. |
| `memory/search` / `memory/forget` | request | `{ query, limit? }` → `{ query, entries, results: [{ id, kind, title, text, files, createdMs, score }] }` / `{ id }` → `{ removed }`. See [Memory](#memory-and-the-repository-map). |
| `mcp/authorize` | request | `{ server }` → MCP status. Runs the OAuth sign-in for a remote server (see below). |
| `mcp/openUrl` | **request runtime → client** | `{ server, url }` → `{ opened }`. The client opens the sign-in page. |
| `mcp/authorizeUrl` / `mcp/tokens` | notification (runtime → client) | `{ server, url }` / `{ server, tokens: { accessToken, refreshToken?, expiresAtMs?, clientId, clientSecret?, tokenEndpoint, resource } }`. The client keeps the tokens (SecretStorage) and sends them back as `oauth` on the server in `mcp/configure`. `mcp/status` entries have `authRequired` and `signedIn`. |
| `plugins/configure` | request | `{ dirs?, disabled?, workspaceTrusted? }` → `{ plugins, enabled }`. A workspace plugin's hooks run only with `workspaceTrusted`. `dirs` are extra plugin folders (absolute paths, else `-32602`); `disabled` are plugin names or ids to turn off. The setting applies to every later `agent/run`, `skills/*`, and `agents/list`. |

`policy` is `{ mode, allow, deny, allowAll?, editMode?, allowOutsideEdit? }`. `allow` and `deny` hold tool names; an entry ending in `*` covers every tool whose name starts with the rest, so `mcp__chrome-devtools__*` approves (or refuses) all of one MCP server's tools. A bare `*` matches nothing (use `editMode: "auto"` or `allowAll` for that). MCP tools are named `mcp__<server>__<tool>`. With `allowAll: true`, every tool call runs with no `agent/requestApproval`, destructive tools included; only `deny` refuses a tool. MCP tools are then offered in every mode, and a read-only mode still refuses other writes. Commands stay in the sandbox.

`editMode` (`"auto"`, `"safe"`, or `"ask"`) replaces `allowAll` and the destructive opt-in in every mode except `readOnly`. `deny` still refuses, and `allow` and session grants still skip the question. `auto` runs ordinary tools with no question. Commands that delete files still ask as `run_command:delete`, and Chrome-mode `browser` still asks. `safe` runs reads, writes, deletes, and commands with no question when the OS sandbox is on (all of them stay inside the workspace, and edits and deletes go to the edit log), and asks (`agent/requestApproval`) before anything that can write or delete beyond the workspace: commands when the sandbox is off, installs, git writes, network calls, files from outside the workspace (`external`), and MCP tools. `ask` asks before every call that is not a read. `allowOutsideEdit` (default false) applies only with `editMode: "auto"`: edit tools may then write a path outside the workspace when the current user owns the workspace folder and the file (or its parent, for a new file). Any `.git` directory and system paths (`/etc`, `/usr`, `/System`, and the like) stay closed. Commands still run in the sandbox. A client that leaves `editMode` out keeps the earlier behaviour. A runtime older than this field rejects it as unknown; the extension ships with its own runtime, so the protocol version is unchanged.

`limits.maxIterations` defaults to 60 when the client leaves it out. The VS Code extension sends `Cortex.agent.maxIterations` (default 100). `limits.compactPercent` defaults to 85.

`initialize` also accepts `dataDir` (an absolute path where task files are saved) and `sandbox` (a boolean, default true).

### Background work in `agent/run`

The built-in agent can start `run_tests`, `check_build`, `run_linter` and `get_diagnostics` and continue independent work. The existing approval and validation hooks run before scheduling. Direct `tools/call` and MCP server invocations still return the final result. External CLI engines control their own scheduling.

- The agent sends the model a tool result with `{ background: true, jobId, message }`. The job ID is the call ID. The next available model turn receives a completion report. A normal run waits for outstanding reports before finishing. Cancellation and budget limits can terminate work.
- The client receives `toolStarted`, then `toolBackground { callId, tool, command, state }` when the agent hands off work. The state is `queued` or `running`. A slow foreground call can go directly to `running`. For searches and MCP reads, `command` is the tool name. Group events by task ID and call ID. Use `agent/cancelTool` for one job.
- A single `toolFinished` closes the row. Background completions include `background: true`, elapsed `durationMs` including queue time and `jobState` of `finished`, `failed`, `timedOut`, `cancelled` or `outdated`. An indexed workspace change during a check invalidates its pass. Repeat outdated checks before claiming verification. Earlier runtimes may send an initial `toolFinished` whose JSON output indicates a pending background command.
- In the agent tool schema, these checks and `run_command` accept `dependsOn`, an array of up to 16 prior job IDs from this run. The command starts only after all dependencies succeed. Unknown IDs fail. A failed dependency prevents execution. The runtime bounds heavy work by available CPUs and serializes checks in the same working directory. Specify dependencies for shared outputs across directories.
- Known long commands and commands with a slow runtime history can start in the background. Other commands and selected indexed searches can hand off after two seconds. Set `background: false` to wait for a command. Direct Git and formatter commands stay in the foreground. MCP calls require the normal network policy. Only tools advertising a read-only hint without a destructive hint can hand off, outside Chrome mode.
- Up to eight independent reads in one batch run concurrently, even when that batch includes subagents. Writes and commands retain their ordering barriers. Clients can receive completion events in any order. The model receives tool results in request order.

With `initialize.dataDir`, `workspace/open` can reuse cached Tree-sitter symbols after checking the file content digest. The versioned cache excludes secret paths and stores no source bodies. Context retrieval caches term occurrences in memory and invalidates them on index updates. `explore_code { name, limit? }` combines exact definitions, references, potentially affected files and candidate tests. Its impact and test lists are suggestions based on indexed references and graph edges.

### Token savers

The built-in agent uses `limits.contextBudgetTokens` for automatic repository excerpts. The default is 3,000, with a range of 500 to 100,000. Subagents use at most 1,600. The extension sends `Cortex.context.excerptTokens` and uses the same setting in Preview Context. The repository map and explicit attachments have separate limits.

The `started` event can include `enrichment.excerptTokens`. This is the estimated size of the formatted excerpts after removing duplicates from selections and attachments, rounded up at four bytes per token. The extension shows this estimate with the paths, line ranges and reasons in `enrichment.sources`. Older runtimes and external CLI engines can omit the estimate.

- **Ranked context.** `search_context { query, budgetTokens? }` searches the local index without a model call. It returns `{ excerpts: [{ path, startLine, endLine, text }] }`. The query accepts 1 to 1,000 characters. The default estimate is 800 tokens, clamped to 100–2,500.
- **Change impact.** `change_impact { paths, depth?, limit? }` follows incoming imports and symbol references from 1–20 workspace files. It returns `{ dependents: [{ path, distance, via, kind }], total, missing }`. Each dependent appears once at the shortest distance. The default depth is 2 (1–4) and the result limit is 20 (1–80). `total` counts reachable dependents before truncation. The index can miss dynamic links.


- **Prompt caching.** Anthropic requests mark the last tool, the system prompt, and the newest message as cache breakpoints (`cache_control: ephemeral`), so the next turn reads the repeated prefix from the cache. OpenAI caches long repeated prefixes by itself. `Usage` has `cachedTokens` (prompt tokens read from the cache); `inputTokens` counts all prompt tokens, cached ones included. Cost estimates price cache reads at a tenth of the input price on Anthropic and half elsewhere.
- **Shortened command output.** When a command result (`stdout`/`stderr`, also inside `result`) passes 8,000 characters, the model gets the first lines, the error lines with two lines after each, and the last 40 lines, with `… n lines left out …` markers, plus `shortened: true`, `log`, and `note`. The full output is saved for a day under the system temp folder (`cortex-logs/`), and `read_log { log, start?, end?, grep? }` reads it. The `toolFinished` event still carries the whole output (up to its own limit), so the chat shows it all. The MCP server shortens the same way.
- **Repeated reads.** The agent also checks repeated searches, definitions, references, dependencies and both index tools above. A `read_file`, `read_range`, `read_symbol`, `get_file_outline`, `read_multiple_files`, or `read_log` call whose result equals an earlier call with the same input, while that earlier result is still in the conversation, returns `{ unchanged: true, sameAs, note }` instead of the content.
- **Read defaults.** `read_file` without `offset`, `limit`, or `end` returns the first 300 lines; for a longer file it adds `outline` (`L12-40 kind name` per symbol, at most 80) and a `note`. An explicit `limit` still reads up to 2,000 lines.
- **Batch tools.** `multi_search { searches: [{ pattern, literal?, glob?, caseSensitive? }], limit? }` runs up to 10 searches in one call; `read_symbol` takes `names` (up to 10) besides `name`. A failed search or missing symbol fails alone.
- **Lazy tool list.** With `limits.lazyTools` (default true), the model first gets the core tools (reads, searches, edits, commands, `git_diff`, `read_log`, `remember`, `todo_write`), the agent tools (subagents, `ask_user`, skills, `summarize_file`), and the tools an active skill needs, plus `find_tool { names?, query? }`, whose description names every tool not offered yet. `find_tool` loads matching tools for the next step; calling a deferred tool by name loads and runs it at once. MCP tools are deferred too.
- **`render_svg { path, size?, background?, image? }`.** Renders an SVG file locally (resvg) to a PNG and returns a report: `viewBox`, `elements` (count per tag), `colors`, `contentBox` (the drawn area in % of the canvas), `svgSize`, `rendered`, and `warnings` (no viewBox, clipped at the edge, empty, too small, more than 6 colours, `<text>`, raster `<image>`, external links, scripts, `<foreignObject>`). `size` is the long side in pixels (default 512, 16 to 1024); `background` is `white` (default), `black`, `transparent`, or `#rrggbb`. Unless `image` is false, the PNG reaches the model as an `image` content part, like an image read with `read_file`; the chat events carry only the report. The SVG never loads files or URLs. Permission class `read`. The built-in on-demand skill `vector-design` tells the model to write the SVG with the edit tools and check it with `render_svg`, so any provider can make a logo or icon; a model without vision uses `image: false` and the report.
- **`export_png { path, sizes?, background?, out?, overwrite? }`.** Writes `<name>-<size>.png` for each size (default `[512]`, at most 12, each 16 to 4096; the long side) next to the SVG or in `out` (inside the workspace), with a transparent background unless `background` says otherwise. An existing PNG fails with `conflict` unless `overwrite` is true. The files join the edit log as one operation, as binary files: no diff, and undo removes them. Returns `{ changed, operation, from, files: [{ path, size, bytes }] }`. Permission class `write`. The chat's **Export PNG…** button calls it through `tools/call`, and the SVG preview calls `render_svg` the same way.
- **`web_search { query, count?, site? }`.** Searches the web (DuckDuckGo's HTML results; no key needed) and returns `{ query, results: [{ title, url, snippet }] }`, at most 20. Permission class `network`, like `web_fetch`.
- **`semantic_search { query, limit?, glob? }`.** Offered when `agent/run` has `embeddings` (a `ProviderConfig` for an embedding model; Anthropic has none). The workspace's text files are cut into 60-line chunks (10 lines overlap) and embedded; vectors are kept by chunk hash under `<dataDir>/semantic/`, so later calls embed only the chunks that changed, and another model starts over. Returns `{ query, chunks, results: [{ path, startLine, endLine, score, text }] }`.
- **`docs_search { query, source?, limit? }`.** Offered when docs were indexed (`docs/add`). Searches one docs set or all of them, by embedding when the set has vectors from the same model, else by keywords. Returns `{ query, results: [{ source, url, title, score, text }] }`. In the chat, `@docs:<name>` tells the model to use it.
- **`summarize_file { path, question? }`.** The helper model (else the task's model) reads up to 120,000 characters of the file with line numbers and returns `{ path, lines, summary, model, partial }`; the file itself never enters the conversation. Its tokens and cost count with the subagents'.
- **Project memory.** `remember { note }` adds one fact to `.cortex/memory.md`, and `remember { content }` rewrites it (at most 6,000 characters in all). Every task (and every Claude Code run) starts with the memory in a `<project_memory>` block.
- **Tokens per tool.** `toolFinished` has `tokens`: about how many tokens the result adds to the conversation (characters ÷ 4).

With a `dataDir`, the edit log (checkpoints) is saved per workspace in `dataDir/checkpoints/` after every change and loaded by `workspace/open`. After a restart, `edits/pending`, `edits/undo`, `edits/keep`, and `edits/revert` work on the earlier edits. When the log has more than 500 operations, the contents of old settled operations are dropped; `edits/undo` on one of them fails with "too old to undo".

### Team mode

The VS Code chat stores the built-in task mode per tab. Ask and Plan turn off `policy.allowAll` and skip auto-commit. The selector is hidden for external CLI engines and Loop Mode. Queued messages keep the selected mode.

Each parent shares its `limits.maxParallel` capacity across foreground, background and plan subagents. The limit covers setup through completion. Nested parents have their own slots. When several steps are ready, the scheduler starts the longest remaining dependency chains first. It preserves the original dependency order for merges and reports. Writing subagents inherit the workspace index exclusions.

`chatMode: "team"` gives the lead agent the edit tools, `run_subagent`, `worktree_apply`, `worktree_discard`, and `run_plan`. It needs a git repository with a commit; otherwise a `warning` event says so and the task runs as one agent.

`run_plan` takes `{ steps: [{ id, role, objective, context?, dependsOn? }], merge? }` (1 to 12 steps, roles `research`, `implementation`, `testing`, `review`, `documentation`). A role is matched case-insensitively and accepts the common aliases a model writes (`Research`, `code`, `docs`, `qa`, `reviewer`); anything else fails the call with `-32602`-style `invalidInput` naming the five roles. The runtime starts every step whose dependencies are done, up to `limits.maxParallel` (default 3, at most 8) at a time. A step gets the reports of its direct dependencies, and a writing step starts from the patches of all its writing ancestors (committed in its worktree, so its own patch holds only its changes). A step whose dependency did not complete is skipped. When all steps end, writing steps are merged into the working tree in dependency order through the edit log. A step that conflicts keeps its worktree.

A step can name a custom `agent` in place of `role` (`{ id, agent, objective }`); the agent's mode decides whether it gets a worktree. `roleProviders: [{ role, provider }]` sets the model for subagents of one role. Events:

| type | fields |
|---|---|
| `planStarted` | `callId`, `maxParallel`, `steps: [{ id, role, agent, objective, dependsOn }]` |
| `subagentStarted` | `name` (worktree name), `taskId`, `role`, `agent` (custom agent name or null), `objective`, `kind`, `model`, `dir` (worktree folder or null), `step` |
| `subagent` | `name`, `taskId`, `event` (the subagent's own event) |
| `subagentFinished` | `name`, `taskId`, `role`, `agent`, `status`, `error`, `costUsd`, `unpricedTokens`, `tokens`, `files`, `added`, `removed`, `worktree` |
| `stepSkipped` | `step`, `reason` |
| `merged` | `step`, `name`, `ok`, `files`, `error` |

### Custom agents

A custom agent is a Markdown file in Claude Code's agent format: `.claude/agents/`, `.github/agents/`, and `.cortex/agents/` in the workspace, `~/.claude/agents/`, `~/.copilot/agents/`, and `~/.cortex/agents/`, and the `agents/` folder of each enabled plugin. Front matter: `name`, `description`, `tools` (Claude Code names such as `Read, Grep, Edit, Bash` map to Cortex tools), `mode` (`read` or `write`; without it, an agent whose tools only read is read-only), `model` (a model id, or `sonnet`/`opus`/`haiku` on Anthropic; `inherit` keeps the caller's), and `maxIterations` (1 to 60).

- With agents present, a top-level task in Agent or Team mode gets an `<available_agents>` list, and `run_subagent` and `run_plan` steps take `agent` in place of `role`. An unknown agent fails the call with `invalidInput` naming the agents.
- The subagent gets the agent's instructions in an `<agent>` block, only its tools (plus every read tool), its model, and its turn limit. A writing agent works in its own worktree, as a writing role does.
- A prompt that starts with `@name` (an agent's name) runs the whole task as that agent; `@name` is removed from the request, and the `started` event has `agent`. A read-only agent makes the task read-only.

These fields are additive, so the protocol version is unchanged.

### Subagents in the background and nested subagents

- `run_subagent` takes `background: true`: the call returns at once with `{ background, name, taskId }`, and the subagent's result reaches the lead as a message when it ends. The lead does not finish while background work runs.
- `limits.maxDepth` (default 2, at most 3) sets the levels of subagents: at 2, a writing subagent gets `run_subagent` too and can hand a part of its work to its own subagent, in a worktree of its worktree.

### Memory and the repository map

- A completed top-level task adds `{ id, title, text, files }` to `<dataDir>/memory/<workspace hash>.jsonl` (the newest 1,000 are kept). The `recall { query, limit? }` tool searches it with BM25, with the notes of `.cortex/memory.md`.
- Each top-level task starts with a `<repo_map>` block of at most `limits.repoMapTokens` (default 1,000; 0 = none): the files ranked by PageRank over the project graph (leaning towards the files of the request), each with its main definitions and their lines. The `repo_map { focus?, budgetTokens? }` tool gives a larger one.
- The project graph is saved in `<dataDir>/graphs/<workspace hash>.json` with the engine version and a fingerprint of the indexed files (paths, sizes, times). `workspace/open` reads it back while they match. `graph/project` stats have `cached`.
- `workspace/open` takes `watch: true`: the runtime then looks for changed, new, and deleted files every 2 seconds (one `stat` per known file and folder, and a listing only of folders whose time moved), indexes them once a burst settles, and sends `workspace/progress { phase: "updated", changed, changedCount, by: "watcher" }`.

### Hook events

`config/hooks` accepts the events `userPromptSubmit`, `stop`, `subagentStop`, `preCompact`, and `notification` besides the earlier ones, and Claude Code's names (`PreToolUse`, `Stop`, …). Hooks from `config/hooks` are trusted (they may approve a call); workspace hooks are not. See [extensibility.md](extensibility.md#hooks).

### Best of N

`agent/bestOf` runs the same task as an implementation subagent on each provider at the same time, each in its own worktree. Nothing is merged. Each candidate is `{ name, kind, model, status, report, files, added, removed, validations, costUsd, tokens, dir, patch }` (`patch` is cut at 60000 characters), or `{ name: null, kind, model, status: "failed", error }`. The client applies one with `worktrees/apply` and removes the others with `worktrees/discard`.

### Context compression

`limits.contextWindowTokens` sets the model's window. Without it, `provider.contextWindow` applies when set; otherwise the runtime asks the provider for the model's window and caches the answer for 5 minutes: Ollama from `/api/show` (`model_info.*.context_length`), Anthropic from `/v1/models` (`max_input_tokens`), OpenAI-compatible endpoints from `/v1/models` (`context_length`, `context_window`, or `max_token_size`). When the endpoint does not report one, it falls back to the built-in estimate for the model (Anthropic: 1M for Claude 4.6 and later, otherwise 200K; OpenAI: 1M for gpt-4.1, 272K for gpt-5, otherwise 128K; Ollama and OpenAI-compatible: 32768). `ChatRequest.contextWindow` (falling back to `provider.contextWindow`) passes the window to APIs that take one (Ollama `num_ctx`).

`limits.effort` (`"low"`, `"medium"`, `"high"`, `"xhigh"`, or `"max"`; unset is each model's default) sets the reasoning effort of every model call in the task (`ChatRequest.effort`). Each provider sends it only to models that take it: Anthropic as `output_config.effort` (Claude 4.6 and later, and Opus 4.5; a level the model lacks is lowered, `xhigh` to `high` on the 4.6 models, anything above `high` on Opus 4.5), OpenAI-compatible endpoints as `reasoning_effort` for `gpt-5*` and `o<digit>*` models, and Ollama as `think` for `gpt-oss`. The two upper levels become `high` where the API has only three. Other models ignore it.

Before each model call, the runtime estimates the prompt size (characters ÷ 4, calibrated by the real `inputTokens` of the last response). Above `limits.compactPercent` (default 85, 30 to 95) of the window it compresses in stages and stops as soon as the prompt fits. Repository excerpts from the first request are removed last, and only while the prompt is still above that limit:

1. **Prune** old tool results (all but the last 6 messages; errors are kept): a file read that a later read or edit of the same file replaced, and a result repeated later, become short stubs; an output over 2000 characters keeps its first 1200 and last 400 characters.
2. **Fold** the middle of the history into a progress summary (tool calls, files changed, notes, recent errors).
3. Above 90% of the window, **drop** the repository excerpts added to the first request.

Compressed content starts with `[context compressed]`. Events: `compacted` `{ folded, pruned, droppedRetrieval, beforeTokens, afterTokens, windowTokens }`; and after every model response, `context` `{ usedTokens, windowTokens }`.

### Claude Code engine and the Cortex tools

`claude/run` also takes `approveAll` (default false; when true, every tool Claude Code asks about, MCP tools included, is allowed with no `agent/requestApproval`), `images` (`ImageInput[]`, sent with the prompt as image content blocks), `mcpServers` (more servers in Claude Code's `mcpServers` format, added to `--mcp-config`; the name `Cortex` is reserved), `effort` (the same levels as `limits.effort`, passed as `--effort`), `subagentModel` (the model of Claude Code's subagents, such as `sonnet` or `haiku`, passed as the `CLAUDE_CODE_SUBAGENT_MODEL` environment variable; unset: the main model), `disabledMcp` (server names the user turned off; Claude Code gets them as `permissions.deny` rules `mcp__<name>` and as `disabledMcpjsonServers`, so its own copies from `~/.claude.json`, `.mcp.json`, and plugins do not run either), `chrome` (Chrome mode, as for `agent/run`: the Cortex MCP server's `browser` uses only the user's Chrome, `mcp__Cortex__browser` is never pre-allowed, Claude is told to browse there, and every browser call asks the user even with `approveAll`), `denyTools` (tool names and trailing-`*` patterns that are always refused, even with `approveAll`), and `allowTools` (tool names and trailing-`*` patterns that never ask; `denyTools` still wins, a Chrome-mode `browser` call still asks, and a deleting `Bash` command still asks unless `run_command:delete` is listed).

Each `claude/run` is saved in the task's record like an `agent/run` (`providerKind: "claudeCode"`): the prompt as a new turn with its checkpoint, then Claude's replies, tool calls, and tool results (subagents' own steps are not included), and the run's totals. So `agent/tasks`, `agent/turns`, and `agent/export` work for Claude Code chats. Claude Code keeps the conversation itself (`sessionId`); the record is not sent back to it.

Claude Code always runs with `sandbox.allowUnsandboxedCommands: false`, so a command cannot leave the sandbox. A `Bash` call with `dangerouslyDisableSandbox: true` is denied at once, without asking the user.

`claude/run` takes `allowOutsideEdit` (default false). When it is true, the Cortex MCP server gets `CORTEX_ALLOW_OUTSIDE_EDIT=1`, and its edit tools follow the same outside-write rule as `policy.allowOutsideEdit`.

`claude/run` takes `useTaskTools` (default true). The runtime then starts Claude Code with:

- `--mcp-config` that launches the runtime itself as an MCP server: `cortex-runtime --mcp-server --root <workspace>`. It serves the same tool registry (`tools/list`, `tools/call`) over stdio, so Claude's tools are `mcp__Cortex__read_file`, `mcp__Cortex__replace_text`, and so on, with the same workspace, stale-edit, and sandbox checks. When `CORTEX_APPROVAL` is set, registry tool calls are proxied (`op: "mcp_tool"`) directly into the live runtime's already-indexed workspace, `seen` map, and `EditLog` (emitting live `fileChanged` events as edits happen), without opening a second index. Tools turned off in the Tools chip are passed via `CORTEX_DISABLED_TOOLS`, and `sandbox: false` passes `CORTEX_SANDBOX=0`.
- `--disallowedTools` for Claude Code's own file tools (Read, Edit, MultiEdit, Write, NotebookEdit, Grep, Glob, LS) and for shell commands that rewrite files (`sed -i`, `perl -i`, `cat >`, `cat <<`, `tee`).
- A `PreToolUse` hook (`cortex-runtime --hook-shell-edit`) that blocks the same rewrites anywhere in a command (after `&&`, in a pipe, in `$(…)`). Inline scripts (`node -e`, `python3 -c`, `python3 - <<EOF`, and the like) are blocked only when they call a file-write API (`writeFile`, `open(…, "w")`, `write_text`, `shutil.*`, `os.remove`, …), so read-only checks run. The same hook blocks code searches that start a command (`grep`, `egrep`, `fgrep`, `rg`, `find`, after an optional `cd DIR &&`, piped only to `sort`, `uniq`, `head`, or `wc -l`); its message names the `search_regex`, `search_files_by_content`, or `find_files` call that does the same search. Searches it cannot read (context lines, `-v`, redirects, `-exec`, a filter on another command's output) run as before. It also blocks `sleep` run as a command (at the start, after `;`, `&&`, `|`, or `&`, in `$(…)`, or in a `do`/`then`/`else` body); its message tells Claude to wait with `mcp__Cortex__sleep` (under 2 minutes) or `mcp__Cortex__wait_until` (until a command succeeds).
- `--allowedTools` for the Cortex read tools; the write tools too when the permission mode is `acceptEdits`; the command tools too when Bash is allowed.
- `--append-system-prompt` telling Claude to work on files only through these tools.
- `--agents` with any Cortex built-in agents, so Claude's `Agent` tool can start them. Their tools are the `mcp__Cortex__` versions of the agent's tools plus `read_file`, `read_range`, `find_files`, and `list_files`, and any built-in skills they load are written into their prompt. A built-in agent that an agent file replaces is not sent.
- `--permission-prompt-tool mcp__Cortex__approve`. When a tool call needs permission, Claude Code calls this MCP tool. The MCP server sends the request to the runtime over a loopback TCP connection (address and a random token in the server's `CORTEX_APPROVAL` environment variable). The runtime asks the client with `agent/requestApproval` (`permission` is the Cortex class of the tool) and reports `approvalRequested` and `approvalResolved` events. `allowSession` covers later calls of the same tool in the run. No answer, an error, or a wrong token counts as deny. With `useTaskTools: false`, the MCP server starts with `--no-tools` and serves only this tool.

The first prompt of a session starts with a `<repository_context>` block: the workspace summary and up to 2,500 tokens of index excerpts that match the prompt. A resumed session (`sessionId`) gets excerpts only when the prompt names a file of the index or an identifier it defines (snake_case, camelCase, PascalCase with an inner capital, or in backticks), and no summary: the excerpts stay in the session's history, so every later turn pays for them.

The prompt goes to Claude Code's stdin as a stream-json user message (`--input-format stream-json`). Stdin stays open while the run takes `agent/steer` messages: waiting messages are sent as one more user message, and each is reported by a `steered` event. When Claude Code has answered every message and none waits, the runtime closes stdin and the run ends (see [Wake-ups and waiting](#wake-ups-and-waiting)). Claude Code's background shells (`run_in_background`: a dev server, a watcher) do not keep the run open: when Claude Code has not exited 15 seconds after stdin closed (it waits for those shells), the runtime ends its shells, everything under them, and Claude Code, and sends a `warning` that names the background work. The process gets `MCP_TOOL_TIMEOUT` of 3,900,000 ms, so a `wait_until` call of up to an hour is not cut off, and `CLAUDE_CODE_AUTO_COMPACT_WINDOW` of 200,000: Claude Code compacts its history at that size instead of near the model's own window (up to a million tokens), since every call of a resumed chat sends the whole history again. A variable the environment already sets is kept. The summary's `usage` has `cachedTokens` (Claude Code's `cache_read_input_tokens`), which `inputTokens` includes. The summary has the text of the last answer and the summed token counts.

A `Task` or `Agent` call of Claude Code is reported as `subagentStarted` (`taskId` is the tool-use id, `kind` is `claudeCode`, `agent` is the `subagent_type`, `role` is the closest Cortex role, `dir` and `step` are null), not as `toolStarted`. Lines with a `parent_tool_use_id` are that subagent's steps: their text and tool calls come as `subagent` events. The call's `tool_result` sends `subagentFinished`. A background subagent (`run_in_background`) and any subagent still open end with the next `result` line.

The MCP server can also be used by any MCP client: `cortex-runtime --mcp-server [--root DIR]`.

### Antigravity CLI engine

`agy/run` (request, streaming) runs one request through the Antigravity CLI (`agy`) in the workspace root, the way `claude/run` runs Claude Code. Params (`AgyRunParams`): `prompt` (1..=200 000 characters), `taskId`, `cliPath` (absolute path of `agy`), `model?` (an `agy models` id), `conversationId?` (continue that agy conversation), `chatMode?`, `permissionMode` (`default` | `accept-edits` | `auto`, default `default`), `skipPermissions` (default false), `effort?`, `sandbox?` (`true`/`false`, agy's `--sandbox` and `CORTEX_SANDBOX=0`), `useTaskTools` (default true; registers or removes `"Cortex"` in `~/.gemini/config/mcp_config.json` and sets `CORTEX_TOOLS=0` when false), `disabledTools?` (tool names filtered out via `CORTEX_DISABLED_TOOLS`), `disabledMcp?` (MCP server names turned off in `Cortex.mcp.disabled`, synced with vendor aliases into `~/.gemini/config/mcp_config.json` without overriding servers the user disabled manually via `agy mcp disable`), `chrome` (default false; passes `CORTEX_BROWSER=chrome`, puts `taskId` into Chrome mode, and suspends competing browser MCP servers for the run), `denyTools?` / `allowTools?` (as for `claude/run`; a non-empty `denyTools` turns off skip-permissions), `allowOutsideEdit?` (default false; sets `CORTEX_ALLOW_OUTSIDE_EDIT=1` for the Cortex MCP server), and `images?` (`ImageInput[]`, saved to a per-run temp folder passed via `--add-dir`). Any `chatMode` other than `agent` runs agy's `--mode plan`; then `permissionMode` and `skipPermissions` are ignored. agy cannot ask for approval headless: in `default` mode it denies edits, and the run ends with a `warning` naming the denied actions. Toolless queries (`agy/models`, `agy/usage`, and `cliFallback` completions) run with an isolated config directory that has an empty `mcp_config.json`, so they spawn zero MCP server processes. Unknown fields, unknown permission modes, and values that start with `-` are rejected with `INVALID_PARAMS`.

`codex/run` (request, streaming) runs one request through OpenAI's Codex CLI (`codex exec --json`) in the workspace root and maps its JSONL events onto `agent/event`. Params (`CodexRunParams`): `prompt`, `taskId`, `cliPath` (absolute path of `codex`), `model?`, `sessionId?` (Codex `thread_id` to resume via `codex exec resume`), `chatMode?`, `sandboxMode` (`read-only` | `workspace-write` | `danger-full-access`, default `workspace-write`; non-agent chat modes force `read-only`), `skipPermissions` (default false; passes `--dangerously-bypass-approvals-and-sandbox`), `autoApprove` (default false; passes `-c approval_policy="never"` in agent mode), `effort?` (`-c model_reasoning_effort=...`), `denyTools?` / `allowTools?` (a non-empty `denyTools` turns off skip-permissions and auto-approve; Codex owns its approvals, so `allowTools` cannot skip a prompt), and `images?` (`ImageInput[]`, passed via `-i <file>`). Returns an `AgentSummary` with `engine: 'codex'` and `sessionId`.

`grok/run` (request, streaming) runs one request through the Grok CLI (`grok --output-format stream-json --include-partial-messages`) in the workspace root and maps its JSONL events onto `agent/event`. Params (`GrokRunParams`): `prompt`, `taskId`, `cliPath` (absolute path of `grok`), `model?`, `sessionId?` (Grok session UUID to resume via `--resume`), `chatMode?`, `permissionMode` (`default` | `acceptEdits` | `auto` | `dontAsk` | `bypassPermissions` | `plan`, default `acceptEdits`; non-agent chat modes force `plan`), `alwaysApprove` (default false; passes `--always-approve` and `bypassPermissions`), `sandbox` (default true; passes `--sandbox enabled|disabled`), `effort?` (`--reasoning-effort`), `denyTools?` / `allowTools?` (a non-empty `denyTools` turns off bypass and always-approve; Grok owns its approvals, so `allowTools` cannot skip a prompt), and `images?` (`ImageInput[]`, passed via `--prompt-json`). Returns an `AgentSummary` with `engine: 'grok'` and `sessionId`. The runtime passes `--background-wait-timeout 21600` so Grok waits up to 6 hours for background work after the latest turn. When Grok still ends with exit 1 because that wait ran out, exit could not stop the work, or a later turn failed or hit its output limit, the run stays `completed`, the answer is kept, and the chat gets a `warning`.

The runtime starts `agy --input-format stream-json --output-format stream-json [--model M] [--conversation ID] [--mode …] [--effort E] [--sandbox=true|false] [--add-dir DIR] -p=` with `CORTEX_APPROVAL` pointing to the live runtime's MCP bridge (so `agy`'s `Cortex` MCP calls share the live index and emit `fileChanged` in real time), prepends `<project_guidance>` and `<repository_context>` excerpts, and writes the prompt to stdin as `{"event":"user","message":{"role":"user","content":…}}`. `agent/steer` messages go to stdin the same way while the run is open, each reported by a `steered` event; when agy has answered every message, stdin closes, and agy is ended if it has not exited 30 seconds later. agy's lines become `agent/event`s: `init` → `started` (`engine: "antigravity"`) and `model`; `step_update` of an `agent_response` → `textDelta`; a `tool` step → `toolStarted` (`callId` `agy-<step>`) and, when it is `DONE` or `ERROR`, `toolFinished`; `result` → the token totals. Files agy changed are reported like Claude Code's (`fileChanged`, reviewable with `edits/*`), validation commands are recorded in `validations` / `skippedChecks`, and the run is saved in the task's record with `providerKind: "antigravity"`. The result is an `AgentSummary` with `engine: "antigravity"`, the last answer as `text`, `costUsd: null`, and `conversationId` for the next request. Status is `failed` when agy reports `status: "ERROR"`, sends no result, or exits non-zero.

`agy/usage` (request) `{ cliPath }` → `AgyUsage`: agy's `agy usage --json` and `/credits` (`agy --output-format json -p=/credits`). `{ description?, groups: [{ name, description?, buckets: [{ id, name, window, remainingFraction, resetTime?, description? }] }], credits: { remaining, upgradeUri? } | null }`. `window` is `5h` or `weekly`, `remainingFraction` is 0 to 1, `resetTime` RFC 3339. `credits` is null when `/credits` fails. Each query times out after 60 seconds.

`agy/models` (request) `{ cliPath }` → `{ models: [{ id, label }] }` from `agy models`.

The VS Code extension adds Antigravity CLI to the model menu when `agy` is found (`Cortex.agy.path`, then PATH), shows the limits in the menu and in a status bar item while it is the chat engine, and refreshes them after each run; `Cortex: Show Antigravity CLI Limits` (or `/usage` in the chat) lists every group with its reset times. The terminal chat (`cortex-runtime chat`) has no Antigravity engine.

### Wake-ups and waiting

The built-in runtime waits for outstanding background jobs and subagents. Each report can start another model turn. Without pending work, a final answer closes the task. Claude Code controls its own background shells. Its input stays open for background subagents until their `task_notification` arrives. A notification closes the corresponding lane. If the model stays idle for ten seconds after a notification, the runtime prompts it to continue. After three hours without a report, the runtime marks the remaining subagents as failed and ends the task.

Two tools let the model wait inside its turn without spending a step on every check. A message from the user, or finished background work (a background subagent or command whose report the model has not read yet), ends either wait early: the call then returns `{ interrupted: true, by: "message" | "background", elapsedSecs, message }`, not an error, and the model reads the message or report in its next step instead of after the wait. With Claude Code, the MCP server forwards both tools to the runtime for that reason (`op: "tool"`, below).

| Tool | Permission | What it does |
|---|---|---|
| `sleep` | read | `{ seconds, reason? }`: pauses 0.1 to 120 seconds, then returns `{ slept, seconds, reason }`. The turn waits; Stop (`agent/cancelTool`) ends it. A registry tool, so the MCP server serves it too. |
| `wait_until` | execute | `{ command, cwd?, match?, intervalSecs?: 2..600 (15), timeoutSecs?: 5..3600 (600), reason? }`. Runs `command` (argv, sandboxed, as `run_command`) every `intervalSecs` until it exits 0, or until its stdout or stderr matches the regular expression `match`, or until `timeoutSecs`. The call returns `{ met, attempts, elapsedSecs, command, reason, last: { exitCode, timedOut, output }, message }` when the check passes or the time is up, in the agent loop and through the MCP server alike; Stop ends it. |

`run_command` refuses `sleep` used to wait, for every provider and MCP client: `sleep` at the start of the command, after `;`, `&&`, `|`, or `&`, in `$(…)`, in a `do`/`then`/`else` body, or in `sh -c '…'`. The call fails with a `Forbidden` error (the agent refuses it before it starts, in the background too) whose message names `sleep` and `wait_until`. A word `sleep` in arguments (`echo sleep`, `cargo test sleep_x`) is not refused. A `wait_until` check command may still contain `sleep`. The Claude Code Bash hook refuses the same commands (see above).

The Claude Code system prompt says so: the model should not promise to check back later, and should say what is still pending instead. A reply that promises to come back later is not acted on: nothing is scheduled and the model is not sent back. The agent engine still waits for its own background commands (`run_command` with `background`, builds and tests moved to the background) before it ends, since each has a timeout. A top-level task has no time limit unless the client sets `limits.deadlineSecs`; subagents stop after 15 minutes.

The earlier `schedule_wakeup`, `list_wakeups`, and `cancel_wakeup` tools are no longer offered to any model (they kept tasks open with no end), so tasks no longer reach the **`sleeping`** status; the events below stay in the protocol for older records and clients. At startup, a record left `sleeping` is marked `failed` like one left `running`.

| Event | Fields |
|---|---|
| `wakeupScheduled` | `wakeup: { id, kind, reason, prompt, createdMs, dueMs }` |
| `wakeupFired` | `id`, `kind`, `reason`; `met` (bool) for a `wait_until` check |
| `wakeupCancelled` | `id`, `by`: `model` (`cancel_wakeup`) or `taskEnded` |
| `sleeping` | `untilMs` (the next one due), `pending` (as in `list_wakeups`) |
| `awake` | `by`: `wakeup`, `message`, `nothingPending`, or `cancelled`; `sleptMs`, `pending` (as in `list_wakeups`) |

Clients show a sleeping task with its own status. The terminal client (`cortex-runtime chat`/`exec`) shows a sleeping task as one magenta line redrawn in place every second: the moon goes through its phases (🌑🌒🌓🌔🌕🌖🌗🌘) and the countdown ticks down, as in `🌒 Sleeping · next wake-up in 29m 58s: <reason> (1 pending)`. Any other output clears the line first. On a stream that is not a terminal (logs, pipes, `TERM=dumb`) it prints one static line, `☾ Sleeping · next wake-up in 30m: …`, instead. The wake-up lines use ⏰ in yellow. There is no colour when `NO_COLOR` is set.

With the Claude Code engine, the MCP server lists none of the scheduling tools. It forwards `sleep` and `wait_until` (which follows the command tools in `--allowedTools`) to the runtime, which runs them for the run and ends them early for a user message, and a call of `schedule_wakeup`, `list_wakeups`, or `cancel_wakeup` too, over the approval connection (a line `{ token, op: "tool", name, input }`, answered `{ ok }` or `{ error: { kind, message } }`). The system prompt tells Claude to wait with `sleep` and `wait_until` instead of `sleep` in Bash, and that the task ends with its turn.

The `sleeping` status and these events are additive: older clients ignore unknown event types, so the protocol version is unchanged.

### Timeline and export

Every top-level task (`agent/run` and `claude/run`) leaves a **timeline** in the project: snapshots of the whole workspace in a hidden git repository, `<workspace>/.cortex/timeline.git`, separate from the project's own `.git`. Snapshots are taken before each prompt (`Before: <prompt>`), after each step whose tool calls may change files (`After: <tools>`; the agent's read-only tools do not count), and at the end (`End: <status>`); a step that changed nothing adds no snapshot. Claude Code runs get the before and end snapshots. Because snapshots read the files themselves, they catch changes from edit tools, commands, Claude Code, and the user alike.

- **What stays out:** files the project's `.gitignore` ignores, dependency and cache folders (`node_modules/`, `target/`, `.venv/`, `.next/`, and similar), files over 5 MB, and `.cortex/timeline.git` and `.cortex/exports` themselves. A restore leaves all of these alone. The repository holds a `.gitignore` of `*`, so the project's git never sees it, and the code index skips it. The user's global git settings (hooks, filters, signing) do not apply to it.
- **Only the last 10 tasks:** when a new task takes its first snapshot, the timelines of all but the 10 most recently active tasks are deleted and their data is removed (`git gc --prune=now`). The task records themselves stay.
- **Failures never stop a task:** if git is missing or a snapshot fails, the task goes on and the first failure is a `warning` event.

| Method | Kind | Params → result |
|---|---|---|
| `timeline/tasks` | request | → `{ tasks: [{ taskId, snapshots, lastMs, lastLabel }], keep: 10 }`, most recently active first. |
| `timeline/list` | request | `{ taskId }` → `{ taskId, snapshots: Snapshot[], keep }`, oldest first. Empty for a task whose timeline was deleted. |
| `timeline/diff` | request | `{ taskId, snapshot, against? }` → `{ snapshot, against, diff, truncated }`: the unified diff (with `--stat`) of that snapshot against the one before it, or against `against`. Cut at 400,000 characters. The first snapshot has an empty diff. |
| `timeline/restore` | request | `{ taskId, snapshot }` → `{ taskId, restored, step, backup, files }`. Puts the workspace back to that snapshot: its files are written, and files added since are removed. The current state is saved first: as a new snapshot (`Before restoring step <n>`) when it differs from the newest one, else the newest one stands for it. Its id is `backup`, and restoring `backup` undoes the restore. Refused (`-32600`) while any task runs. The workspace is reindexed afterwards, and files must be read again before they are edited. |
| `agent/turns` | request | `{ taskId }` → `{ taskId, turns: Turn[] }`: the turns an export can start and end at. `Turn` is `{ n, prompt, createdMs }`, `n` counting from 1. A turn is one user prompt and everything up to the next one (the task's checkpoints). A record without checkpoints has one turn. |
| `agent/export` | request | `{ taskId, path?, from?, to? }` → `{ taskId, path, bytes, from, to, turns }`. Writes turns `from` to `to` (inclusive; default the first and the last) as one HTML file: a header with status and stat cards, a contents list of the turns, the prompts (context blocks folded away), the answers (Markdown, with framed and aligned tables), every tool call with its input and result, a table of the files those turns changed (lines added and removed) with their diffs, and the timeline snapshots taken during those turns. A range outside `1..turns` is `-32602`. The page has no scripts and loads nothing (`Content-Security-Policy: default-src 'none'`), so it opens anywhere, offline; it follows the system's light or dark theme, and a CSS-only switch picks Auto, Light, or Dark. `path` must end in `.html`; a relative one is inside the workspace. Default: `<workspace>/.cortex/exports/<date>-<title>-<taskId>.html`, with `-turns-<from>-<to>` (or `-turn-<n>`) before `.html` for a part of the task. Token and cost figures are always the whole task's. Only a saved task record (`agent/run`) can be exported. |

`Snapshot` is `{ id, taskId, step, label, timeMs, base, files: [{ path, status: "added"|"modified"|"deleted"|"typeChanged" }] }`. `step` 0 is the first snapshot (`base: true`, the state before the task, with no `files`); `files` of a later one are its changes since the snapshot before. The `timelineSnapshot` event `{ snapshot }` reports each new snapshot while a task runs.

In the terminal client: `/timeline` lists the current task's snapshots, `/restore <step>` restores one, and `/export [turns] [file.html]` writes the HTML page and prints its path. Without a range it lists the turns and asks where to start and where to end (Enter keeps the first and the last); a range is `3`, `2-5`, `2-`, `-4`, or `all`. With no terminal it exports every turn. `/approvals` lists the MCP servers with each tool's decision, and Cortex's own tools that ask or are refused. `/allow`, `/ask`, and `/deny <name>` change the session's lists: a server name stands for all of its tools, and a tool's short name stands for its full name when only one server has it. `/agents` shows every agent of the session (the lead and its subagents) with what each is doing; the same board prints whenever a subagent starts or ends. **Ctrl-C** while a task runs cancels the task: it is saved as cancelled, and its running commands are stopped. A second Ctrl-C during that task, or one at the prompt, quits. An approval or question prompt waiting for input still needs Enter after the first Ctrl-C.

In the VS Code extension: **Export Chat** offers **Export as HTML…** (pick the start and end turn, then open the page in a browser) beside the Markdown choices, and `Cortex: Export Chat as HTML…` goes straight to it. **Timeline** lists the tasks with snapshots, then a task's snapshots; one opens as a diff or is restored (with a modal confirmation and an **Undo Restore** that restores `backup`). **Tool Approvals** lists the MCP servers (by `pattern`) and every tool with its decision; a pick sets allow, ask, or deny through `tools/setApproval` and saves `Cortex.agent.allowTools` / `denyTools` where they are set now. **Show Active Agents** lists `agent/active`. In the chat, `/export`, `/timeline`, `/restore <step>`, `/approvals`, and `/agents-active` open the same screens, for either engine and while a task runs. Question cards mark `recommended` options and show **Proceed with recommendation** when every question has one; `sleeping` and `awake` show as notes, and an `interrupted` task offers **Continue**.

These methods and the event are additive; the protocol version is unchanged.

### Costs

`metrics` in a summary has `costUsd` (subagents included), `unpricedTokens` (billed tokens of models with no price), `subagents`, `subagentCostUsd`, and `subagentTokens`. Prices are per million tokens and match a model id by prefix: `prices: [{ model, inputPerMtok, outputPerMtok }]` first, then built-in Anthropic first-party rates. Local providers cost nothing. The `usage` event also carries `costUsd`.

### Review findings

A review answer can end with a fenced code block whose language is `cortex-findings`: a JSON array of `{ path, line, severity: "error"|"warning"|"info", message }`. The extension shows these in the Problems panel. The review subagent role asks for this block.

### `$/cancelRequest` (notification)

Params: `{ "id": <request id> }`. The cancelled request replies with error `-32800` and `data.kind = "cancelled"`. An unknown id is ignored.

### `shutdown` (request), `exit` (notification)

See [Lifecycle](#lifecycle).

## Types

### ProviderConfig

| field       | type   | notes |
|-------------|--------|-------|
| `kind`      | `"anthropic" \| "openai" \| "openaiCompatible" \| "ollama"` | required |
| `model`     | string | required, 1–256 characters, no control characters |
| `baseUrl`   | string | optional, except for `openaiCompatible`. Must be `http` or `https` and contain no credentials |
| `apiKey`    | string | required for `anthropic`, `openai`, and `openaiCompatible`; optional for `ollama`. Never logged. Rejected over plain `http` unless the host is loopback |
| `timeoutMs` | number | default 120000, clamped to 1000–600000. Applies to the wait for headers and to each idle gap in a stream |
| `contextWindow` | number | optional, 512–10000000. Context window size in tokens (used for Ollama `num_ctx` and context sizing instead of querying the model API) |

Unknown fields are rejected.

### EditorContext

`agent/run` takes `editor: { activeFile?, selection?: { path, startLine, endLine, text }, openFiles, diagnostics, mentions? }`. `mentions` holds files and folders the user referenced with `@path` (at most 10). The runtime attaches each file's indexed text (40000 characters each, 120000 in total) or each folder's file list. Excluded files are not in the index, so they are never attached.

### ChatRequest

| field         | type          | notes |
|---------------|---------------|-------|
| `system`      | string        | optional |
| `messages`    | `Message[]`   | required, not empty, first role must be `user` |
| `tools`       | `ToolSpec[]`  | optional. `inputSchema` must be a JSON Schema object |
| `maxTokens`   | number        | default 4096 |
| `temperature` | number        | 0–2 |

`Message` is `{ "role": "user" | "assistant", "content": ContentPart[] }`. A `ContentPart` is one of:

- `{ "type": "text", "text": "..." }`
- `{ "type": "toolUse", "id": "...", "name": "...", "input": { ... } }`
- `{ "type": "toolResult", "toolUseId": "...", "toolName": "...", "content": "...", "isError": false }`
- `{ "type": "image", "mediaType": "image/png", "data": "<base64>" }`

### Images

`ImageInput` is `{ mediaType, data }`. `mediaType` is `image/png`, `image/jpeg`, `image/gif`, or `image/webp`; `data` is base64 without a `data:` prefix, at most 7 000 000 characters. A prompt takes at most 8 images; anything else fails with `-32602`. The images join the user message as `image` content parts. Anthropic gets `image` blocks, OpenAI-compatible endpoints get `image_url` data URLs, and Ollama gets the message's `images` list. For context compression an image counts as about 1600 tokens. A tool result that carries an image (`read_file` on an image, `render_svg`) keeps its image data whole: the 60,000-character result limit applies to the rest of the result only.

## Errors

| code     | meaning |
|----------|---------|
| `-32700` | Parse error (the reply id is `null`) |
| `-32600` | Invalid request (bad `jsonrpc`, bad id, duplicate in-flight id, or the runtime is shutting down) |
| `-32601` | Unknown method |
| `-32602` | Invalid params |
| `-32603` | Internal error |
| `-32001` | Provider error. `data` is a `ProviderError` |
| `-32002` | Protocol version mismatch |
| `-32003` | Not initialized |
| `-32004` | No workspace is open |
| `-32005` | Tool error |
| `-32800` | Request cancelled |

`ProviderError`:

```json
{ "kind": "rateLimited", "message": "...", "status": 429, "retryable": true, "retryAfterMs": 7000 }
```

`kind` is one of `invalidConfig`, `invalidRequest`, `auth`, `permissionDenied`, `notFound`, `rateLimited`, `overloaded`, `server`, `network`, `timeout`, `cancelled`, `protocol`, `badToolCall`. `retryable` is `true` for `rateLimited`, `overloaded`, `server`, `network`, and `timeout`. `retryAfterMs` is the wait the provider asked for (`retry-after-ms`, or `Retry-After` in seconds; at most 2 minutes). An error object inside an OpenAI-style stream is classed by its `type` and `code`: a too-long prompt is `invalidRequest` and a spent quota `permissionDenied`, so neither is retried. `badToolCall` means the model's tool call could not be read (its arguments were cut off at the output limit, or are not JSON). `chat/send` does not retry a stream by itself.

**In `agent/run`:**
- **Retries.** A retryable error is tried again up to twice. The wait is `retryAfterMs` when the provider gave one, else 1 s, then 2 s, with up to 25% jitter. The `retry` event is `{ attempt, reason, waitMs, discardText }`; with `discardText: true`, the text streamed before the failure is not part of the answer, and a client should drop it.
- **Output size.** Unset `limits.maxOutputTokens` lets each turn write as much as the model allows for an agent turn: Claude 4.6 and later, Sonnet 3.7 / 4 / 4.5, Opus 4.5, and Haiku 4.5 64 000; Opus 4 and 4.1 32 000; Claude 3.5 8192; Claude 3 4096; OpenAI reasoning models (`gpt-5`, `o1`/`o3`/`o4`) 32 768; GPT-4o and 4.1 16 384; older GPT-4 and 3.5 4096; Ollama 16 384; other OpenAI-compatible servers 8192.
- **Cut-off replies.** A reply that stops at that limit is recovered up to three times per task. Cut-off text gets a "continue where it stopped" message, and the parts join into one answer. A `badToolCall` gets a note that the call did not run and should be sent again, smaller. Each recovery sends a `warning` event.
- **Budget.** `limits.maxTotalTokens` is one budget for the lead and all of its subagents (parallel and background ones too): every model call adds to it as it happens, and each agent checks it before its next model call. When it is spent, every agent stops at its next step (status `budgetExceeded`); only the lead makes one more call, without tools, to summarize. A task that ends with the budget spent does not sleep for pending wake-ups, and stop hooks cannot send it back to work. A reply that is already streaming is not cut off, so the total can pass the budget by that reply.
- **Crashes.** If the agent loop crashes, the task ends `failed`: it is saved, and the client gets `error` and `done`. A background command or subagent that crashes reports that to the model instead of leaving the task waiting for it. A request handler that crashes answers `-32603`.

## Compatibility

The client and runtime must agree on `protocolVersion`. Additive changes (new optional fields, new methods, new event types) do not change the version. Clients must ignore unknown event types and unknown result fields.

## Editor LSP & Diagnostics Bridge (runtime → client)

When connected to a VS Code client, the runtime can query the editor's live language servers and Problems diagnostics directly without spawning duplicate LSP processes:

### `editor/diagnostics` (request, runtime → client)

Params: `{ "paths"?: string[], "settle"?: boolean }`. When `paths` is omitted or empty, returns workspace-wide errors and warnings (up to 80). Otherwise returns diagnostics for the given paths.
Result: `{ "diagnostics": [{ "path", "line", "col", "severity": "error"|"warning", "source", "message" }] }`.
The runtime calls this automatically after file-mutating tool calls (1.5 s timeout) and also exposes it on demand via `get_editor_diagnostics`.

### `editor/lsp` (request, runtime → client)

Params: `{ "kind": "references"|"definition"|"implementation"|"callHierarchy"|"hover"|"rename"|"codeActions", "path": string, "line": number, "character": number, "newName"?: string, "applyTitle"?: string }` (`line` and `character` are 0-based).
Result: `{ "locations": [{ "path", "line", "col" }], "callers"?: [...], "callees"?: [...], "hover"?: string, "renamed"?: { "applied", "files" }, "codeActions"?: string[], "appliedAction"?: string, "error"?: string }`.
The `lsp_query` agent tool accepts a `symbol` name, resolves its 0-based coordinates in Rust via Tree-sitter, and invokes `editor/lsp`.

### `editor/openEditors` (request, runtime → client)

Params: `{ "includeUnsaved"?: boolean }`.
Result: `{ "active"?: { "path", "line", "col", "dirty", "selection"? }, "tabs": [{ "path", "dirty", "active", "unsavedText"? }] }`. Exposed to the LLM as `get_open_editors`.

### `editor/terminalOutput` (request, runtime → client)

Params: `{}`.
Result: `{ "available": boolean, "command"?: string, "cwd"?: string, "exitCode"?: number, "output"?: string }`. Returns the latest command captured by VS Code Terminal Shell Integration (`get_terminal_output`).

### Native Gemini provider (`kind: "gemini"`)

Default base URL: `https://generativelanguage.googleapis.com/v1beta`, authenticated with `x-goog-api-key`. Supports `streamGenerateContent?alt=sse`, `thinkingLevel`, and canonical `thoughtSignature` preservation via `ContentPart::Reasoning` (foreign reasoning signatures are automatically stripped when switching models mid-session).

## Workspace task storage

With an absolute `dataDir`, `initialize` accepts an optional `taskScope` of 64 hexadecimal characters. The extension uses SHA-256 of the canonical workspace root. The runtime stores task records under `tasks-<taskScope>` and checks for interrupted tasks in that directory. Omitting the field keeps the original `tasks` directory. Invalid scopes return `-32602`. Other resources retain their existing storage paths.

## Local service v1

`cortex-runtime daemon <socket>` accepts newline-delimited JSON-RPC on a Unix socket in a private directory. Only peers with the service user's UID may connect. The same message size limit applies as on stdio. The service coordinates windows. Each window keeps a separate stdio connection for workspace methods. These additions keep protocol version 1.

Send `client/attach` within five seconds with `{protocolVersion:1, windowId}`. Use a unique `win_` identifier of at most 80 characters. Success returns `{version:1,pid}`. A bad handshake closes the connection. Disconnecting releases window registrations, pending leases and job slots. Invalid service requests return `-32602`.

| Method | Parameters | Result and events |
|---|---|---|
| `runtime/status` | {} | `{pid,windows,jobs,relays,workspaces}` with window activity summaries |
| `window/update` | `{name,running,waiting,subagents,queued}` | Replaces the local summary. The name is empty unless enabled. |
| `cache/acquire` | `{key,ttl,force}` with a SHA-256 resource digest and milliseconds | `{value,age}`, `{value,age,stale:true,lease?}` (stale-while-revalidate), `{wait:true}` or `{lease}`. Leases expire after 100 seconds. Forced refreshes reuse the first second of results. |
| `cache/publish` | `{key,lease,value?}` | Only the owner can publish. Omit the value on failure. Results up to 512 KiB persist to `shared-cache.json` and broadcast `cache/changed {key}`. |
| `provider/models`, `provider/contextWindow`, `agy/models`, `grok/models` | Same request shapes as stdio runtime | Direct daemon model/window discovery so newly opened windows never wait on per-window workspace indexing or MCP startup. |
| `limits/configure` | `{engines:{claudeCode?,antigravity?,codex?,grok?}}` mapping enabled CLI engine IDs to absolute executable paths | Updates the daemon's active CLI roster (disabled engines are omitted and never polled), returns `{entries}`, and starts initial background polls for stale/missing engines. |
| `limits/get`, `limits/poll` | `{}` / `{engine?,force?}` | Reads cached CLI usage limits or triggers a deduplicated poll. While clients are attached, the daemon automatically polls all enabled CLI engines every 5 minutes, persists `cli-limits.json`, and broadcasts `limits/changed {entries}` to every connected window. |
| `jobs/acquire` | `{kind,key}` with kind `agent` or `index` | Boolean. Retry when false. A window can reacquire its own slot with the same key. |
| `jobs/release` | `{key}` | Releases the caller's slot. |
| `usage/record` | `{run,project,task?,counts}` with 64-digit hex digests | Returns false for a duplicate run that day. With a task digest, counts are cumulative and only increases are added. Sends `usage/changed` on success. |
| `usage/summary` | `{project}` | `{total,project}` for the UTC day. Each has `input,output,cached,subagents,unpriced,runs,cost`. Cost is estimated USD. |
| `relay/attach` | `{url,token,summary}` | Opens a virtual window on a connection shared by relay URL and machine token. Use WSS or local loopback WS. |
| `relay/send` | A window frame | The service sets the window ID. Incoming frames arrive as `relay/message`. A disconnect sends `relay/closed {code}`. |
| `relay/detach` | No fields | Removes this window from the relay. |
| `review/start` | `{key,root,name,machine,exclude,params:{prompt,provider,limits,policy:{deny}}}` | Starts a sandboxed, isolated Ask worker with a one-hour deadline. The key is a fresh 32-byte random capability encoded as hex. |
| `review/status` | `{key}` | `{status,text?,usage?}`. Unknown or expired keys return `unavailable`. |
| `review/cancel`, `review/forget` | `{key}` | Cancel an active review or discard a finished report. Results expire after 24 hours in service memory. |

Cache keys and values must exclude credentials and prompt text. The credential holder performs provider lookups. Never log attach tokens, review capabilities, provider keys, prompts or document contents.

## Mobile relay extensions

A machine can open `/ws` with `{type:"hello",role:"runtime",token}` and receive `runtimeReady`. It sends `window:open {windowId,summary}` and `window:close {windowId}` for up to 128 concurrent sessions. Each open gets a window `ready` reply. Use `windowId` on routed frames including commands, subscriptions, snapshots, events, documents and notifications. Closing the socket removes its registrations. A superseded connection cannot update or close its replacement. Existing `window` and `mobile` roles remain available.

Summaries can include `runningProcs`, `runningSubagents`, `tokens` for open chats, `daily` for project usage and `usageLimits` with label and optional five-hour and weekly limits. Tabs have `idle`, `queued`, `running`, `attention` or `sleeping` status. Exclude `review_` sessions from VS Code window counts. The `selectModel` command accepts `scope` of `global`, `workspace` or `chat` (default for older mobile clients). `refreshUsage` requests a provider refresh.

A mobile connection subscribed to the target window can send `cmd` with action `openMarkdown` and payload `{requestId,tabId,path}`, including in read-only mode. The relay adds the requesting mobile ID. The host returns a `document` frame with `mobileId,requestId` and either `path,text` or `error`. The relay adds the window ID and checks the subscription again before delivery. The app matches the window and request ID and times out after 12 seconds.

The host checks workspace trust and requires a file entry, assistant reference or current change for the chat. Documents must be regular UTF-8 Markdown files within the workspace and at most 256 KiB. Hidden paths, traversal, node_modules, link aliases, binary files and external URLs are rejected.
