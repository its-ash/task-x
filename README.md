# Cortex

Cortex is a coding agent for VS Code that works with any model provider. A Rust runtime indexes the repository, builds context, runs tools, and drives the agent loop. A TypeScript extension gives the chat, approvals, diffs, and editor commands.

## Install

Download the extension from the [latest release](https://github.com/its-ash/cortex/releases/latest) and install it in VS Code.

**With make** (from a clone of this repository):

```sh
make add    # download cortex.vsix from the latest release and install it
```

**By hand:**

1. Download `cortex.vsix` from the [latest release](https://github.com/its-ash/cortex/releases/latest).
2. Install it:
   - In a terminal: `code --install-extension cortex.vsix`
   - Or in VS Code: open the Extensions view, click **…** (Views and More Actions), select **Install from VSIX…**, and select the file.
3. Reload the VS Code window.

The `.vsix` holds a runtime built for the machine that published it (now macOS on Apple silicon). On another platform, build it from source (see [Quick start](#quick-start), or [Windows](#windows) below).

### Windows

The release `.vsix` does not run on Windows, so build the runtime on your machine. You need [git](https://git-scm.com/download/win), [Rust](https://rustup.rs) with the MSVC toolchain (the Visual Studio C++ Build Tools), [Node.js](https://nodejs.org) 22 or later, and VS Code with `code` on the `PATH`.

In PowerShell:

```powershell
git clone https://github.com/its-ash/cortex.git
cd Cortex
.\scripts\install-windows.ps1
```

The script builds `cortex-runtime.exe`, packages the extension with it, and installs it into VS Code. Use `-Code code-insiders` for VS Code Insiders. If PowerShell blocks the script, run it once with `powershell -ExecutionPolicy Bypass -File .\scripts\install-windows.ps1`. Then reload the VS Code window.

On Windows, commands run without an OS sandbox: Cortex uses `sandbox-exec` on macOS and `bwrap` on Linux only. The workspace and permission checks still apply.

**To use it:**

1. Open the **Cortex** view in the activity bar.
2. Click **Add provider…** in the model picker, or run **Cortex: Add LLM Provider…**. Select a provider on the left, fill in the base URL and key, select a model in the list, then click **Save and use**. Ollama models show without any setup. To use Claude, install the Claude Code CLI and run `claude auth login`.
3. Type a request and press Enter. To show the agent a screenshot or a design, paste the image into the input, drop it on the input, or click the image button.
4. Review the changed files in the panel above the input: open the diff, then click **Keep** or **Undo**.

### In a terminal

The runtime is also a command-line agent. Run it in a project folder:

```sh
cortex-runtime chat                                   # interactive session
cortex-runtime exec "fix the failing test in src/auth" # one task, then exit (0 when it completes)
git diff | cortex-runtime exec --read-only --json -    # read the prompt from stdin, print the summary as JSON
```

- The model comes from `--provider` and `--model`, or from `CORTEX_PROVIDER` and `CORTEX_MODEL`. With neither, Cortex uses Anthropic when `ANTHROPIC_API_KEY` is set, OpenAI when `OPENAI_API_KEY` is set, and a local Ollama otherwise.
- `--edit safe` (default), `auto`, or `ask` sets what runs without asking; `--read-only` only reads. A call that needs approval asks on the terminal. Without a terminal it is refused, unless you give `--yes`.
- In `chat`, `/cost`, `/compact`, `/checkpoints`, `/rewind <n>`, `/fork [n]`, and `/new` act on the conversation. Every skill and command works too, such as `/init`, `/review`, `/create-skill`, and `/create-agent`.
- Tasks, the edit log, the project graph, and the memory are kept in `~/.cortex/cli`. `--continue` picks up the newest task, and `--resume <id>` picks up a given one.
- The folder's `.cortex/hooks.json` and `.cortex/mcp.json` apply, as do its skills, commands, agents, and plugins. MCP sign-in (OAuth) is only in VS Code; in the terminal, put a token in the server's `headers`.

Run `cortex-runtime --help` for every option.

## Features

### Chat

- With a built-in provider, select **Ask** for questions, **Plan** for a read-only plan, **Agent** for changes, or **Team** for parallel work in a Git repository. Each tab keeps its selection. The setting `Cortex.team.maxParallel` controls concurrent subagents per parent.
- Expand **indexed files** in a reply to inspect the source ranges and estimated token count. Set `Cortex.context.excerptTokens` to adjust automatic retrieval. The agent can request more code with `search_context` and trace dependents with `change_impact`.

- **Settings dialog** (the button beside the model picker, labelled with the edit mode): the edit mode, Loop Mode, and Auto-commit.
- **Edit mode** (`Cortex.agent.editMode`). Commands always run in the OS sandbox where one is available, so they can write only inside the workspace, temp folders, and build caches.
  - *Auto* (default): ordinary tools run without asking, MCP tools included. Commands that delete files still ask, and Chrome-mode `browser` calls still ask. **Allow outside edit** (off by default) lets edit tools change files outside the project when you own the workspace and the file. `.git` and system paths stay closed.
  - *Safe*: free inside the project (edits, deletes, and sandboxed commands; edits and deletes can be undone). Asks before anything that can write or delete beyond it: installs, git writes, network calls, files from outside the workspace, MCP tools, and commands when the OS sandbox is off (always on Windows).
  - *Ask*: asks before every edit, delete, and command.
  - In every mode, `Cortex.agent.denyTools` refuses a tool and `Cortex.agent.allowTools` never asks. With Claude Code as the engine, Ask sends each edit and command to you; Safe keeps Claude Code's own sandbox and asks before MCP tools.
- **Loop Mode** (in the settings dialog): for free or local models that drop or delay requests. When a run does not finish (error, stall, or limit), the last request runs again with a delay that grows from 15 s to 5 min, with no limit on retries. A run with no progress for 10 minutes is stopped and started again; waiting for an approval or an answer does not count. Turning Loop Mode on, or reloading the window, starts an unfinished last request again. Stop, New chat, or turning it off ends it.
  - While Loop Mode is on, the toolbar shows the Think and Loop models in place of the model picker, and Auto-commit is always on.
  - *Think* (shown when Loop Mode is on): a stronger model, or Claude Code, that reads the code and splits each request into a checklist in `todo.md` at the workspace root (at most 50 items). Unset, or if it fails: the Loop model works on the whole request.
  - *Loop*: the free model that works on the first open item of `todo.md` in each run. When a run completes, Cortex checks the item off and starts the next one, until all items are done. A run that does not finish is retried on the same item. Each item is committed as `Cortex: Todo n/total: <item>`. You can edit `todo.md` while the loop runs. Unset: the chat model.
- **Refine** (sparkle button beside Send): rewrites the typed prompt so the agent can act on it, with repository excerpts for the prompt, `@` mentions, and the active file. It uses the `Cortex.routing` provider for the prompt's task kind, else the active provider model. The result replaces the input; Ctrl+Z (Cmd+Z) restores your text. With Claude Code as the engine, Refine needs a provider model or a routing entry.
- **Auto-commit** (in the settings dialog): when a task ends, commits the files that task changed, with the message `Cortex: <first line of your request>`. Other staged or unstaged work in the repository is left alone. A failed commit, such as one blocked by a pre-commit hook, is reported in the chat and does not fail the task.
- **Live edit cards:** each file edit appears in the timeline as it happens, with its `+/-` counts and an expandable diff. Keep or Undo a single edit from its card.
- **Changed-files panel** above the input: open a file's diff, then Keep or Undo it, or Keep or Undo all changes.
- **Model picker:** providers on the left, their models on the right, with each model's context size and capabilities (tools, vision, thinking). It lists the models of every configured provider at once, keeps the lists for 5 minutes (the refresh button loads them again), and searches every word you type across model ids, providers, sizes, and capabilities. *All models* starts with the last five models you used. Claude Code models show when the `claude` CLI is installed.
- **Streaming Markdown** with syntax highlighting, copy buttons, and a tool timeline. Command output can be copied or opened in an editor.
- **Input:** `@path` mentions for files and folders, `/` for skills, file and selection chips for the active editor (toggle whether they are sent), and queued messages while a task runs.
- **Images:** paste, drop, or attach PNG, JPEG, GIF, or WebP images (up to 8, 5 MB each). They go to the model with the message: Anthropic, OpenAI, and OpenAI-compatible endpoints, Ollama vision models, and Claude Code. The model must support images.
- **Task history** per workspace; stop a running task, or continue it when it reaches the turn limit.
- **Context meter** and automatic compression for long tasks.
- **Busy indicator:** an animated border runs around the input while the agent works, and the running chat's tab shows its elapsed time and a Stop button.
- **Settings dialog models:** a *Refine model* for the sparkle button, and a *Helper model* (small and cheap) for file summaries and research subagents.

### Fewer tokens

- **Prompt caching:** with the Anthropic API, the tools, the system prompt, and the history are cached between turns, so repeated input costs a tenth. OpenAI caches long prompts by itself. The token note shows how many input tokens came from the cache.
- **Short command output:** a long test or build log reaches the model as its error lines and its last lines. The chat still shows all of it, and the model reads the rest with `read_log` when it needs to.
- **No repeated reads:** reading the same file range again, while the first result is still in the conversation, returns a short note in place of the same text.
- **Smaller first reads:** `read_file` returns 300 lines, and a longer file also lists its symbols with line numbers, so the model reads only the part it needs.
- **Batch tools:** `multi_search` runs up to 10 searches in one call, and `read_symbol` reads up to 10 symbols. Fewer turns means less repeated context.
- **Lazy tool list** (`Cortex.agent.lazyTools`, on by default): the model starts with the core tools and loads others (git history, the browser, MCP tools) when it needs them.
- **Summaries from the helper model:** `summarize_file` gives the agent a short summary of a large file, so the file itself never enters the conversation.
- **Project memory:** the agent keeps lasting facts (build and test commands, layout, conventions) in `.cortex/memory.md` with `remember`, and every new task starts with them.
- **Tokens per tool:** each tool row in the chat shows about how many tokens its result adds; large ones are highlighted.

### Agent work

- **Team mode:** the lead agent plans a dependency graph. Ready steps run as parallel subagents, each writer in its own git worktree. Finished work merges in dependency order through the edit log, so it can be reviewed and undone. Each subagent has a lane in the chat with its role, model, live steps, cost, and Stop, Apply, or Discard.
- **Best of N:** two to four models do the same task in separate worktrees. The Compare panel shows the results side by side, and Keep applies one and discards the rest.
- **Background tasks:** run a task outside the chat. The status bar counts running tasks, and a notification opens the result when it finishes.
- **Review Changes:** a review of your changes, with findings listed in the Problems panel.
- **Token counts:** input and output tokens for each model turn, and the task total. No price is shown; `Cortex.pricing` only feeds the internal cost figures.
- **Copy and move files:** `copy_file` and `move_file` bring a file into the workspace from anywhere on the machine (an absolute path such as `~/Downloads/logo.png`), or move files between folders inside it. Reading a file from outside the workspace asks first; the destination is always inside it.
- **Project graph and index:** a project and file dependency graph, Tree-sitter symbols, and an index status button in the toolbar.

### Providers

- **OpenAI, OpenAI-compatible endpoints, and Ollama.** **Add LLM Provider…** lists the providers on the left. On the right, set the base URL and key, then pick a model from the list (with its size, context size, and capabilities) and **Save and use**. API keys are stored in VS Code SecretStorage.
- **Ollama is found by itself:** the dialog lists the installed models from the Ollama server, or from `ollama list` when the server is not running (it then says how to start it).
- **Claude through Claude Code:** with the `claude` CLI installed and signed in (`claude auth login` in a terminal), its models appear in the model picker, and chat runs through Claude Code (`Cortex.engine`). `Cortex.claudeCode.useCortexTools` gives it Cortex's tools.
- **Routing and fallback:** pick a model per task kind (`Cortex.routing`), and optionally fall back to other providers when one fails (`Cortex.fallbackProviders`).

### Context and instructions

- The workspace index follows `.gitignore`, always excludes secrets, and retrieves snippets within a token budget. Exclusions can be added with `Cortex.index.exclude`.
- Cortex sends one instruction file: `CLAUDE.md`, else `.github/copilot-instructions.md` (in Cortex projects they are the same file, through a symlink). It also reads Copilot and Claude skills and `.github/prompts`.

### Safety

- Workspace-only file access. Edits match exactly, detect stale files, and are written atomically with rollback.
- Undo keeps your own concurrent edits. Every agent edit is recorded in a per-workspace edit log, which survives a restart.
- A permission policy (`Cortex.agent.allowTools`, `Cortex.agent.denyTools`). Destructive tools run only when explicitly allowed. Repository text cannot change the policy.
- Commands always run in a sandbox.

### Extensibility

- **Skills** from `.github/skills`, `.claude/skills`, and `~/.claude/skills`, invoked with `/name`.
- **Hooks** (`Cortex.hooks`) and **MCP servers** (`Cortex.mcpServers`). Check MCP status with `Cortex.mcpStatus`.
- **MCP servers from Claude and Copilot:** Cortex also starts the servers you set up in Claude Desktop, Claude Code (`~/.claude.json`, `.mcp.json`), GitHub Copilot in VS Code (`mcp.json`, `.vscode/mcp.json`), and the Copilot CLI, such as Figma and Chrome DevTools. Local (stdio) and remote (HTTP and SSE) servers work. Choose the sources with `Cortex.mcp.import`. Remote servers that need a browser sign-in (OAuth) need an `Authorization` header in `Cortex.mcpServers` instead.

### Editor commands

| Command | What it does |
|---|---|
| `Cortex.openChat` | Open the chat |
| `Cortex.newChat`, `Cortex.clearChat`, `Cortex.openTask`, `Cortex.showTasks` | Start, clear, reopen, or list chats |
| `Cortex.askAgent` | Ask about the selection |
| `Cortex.explainSelection`, `Cortex.fixSelection`, `Cortex.refactorSelection`, `Cortex.generateTests` | Act on the selection |
| `Cortex.explainError` | Explain a diagnostic |
| `Cortex.reviewChanges` | Review your changes |
| `Cortex.continueTask`, `Cortex.cancel` | Continue or stop the current task |
| `Cortex.runInBackground`, `Cortex.bestOf` | Run a task in the background, or best of N |
| `Cortex.undoLast`, `Cortex.undoAll`, `Cortex.keepAll` | Undo or keep agent edits |
| `Cortex.selectProvider`, `Cortex.addProvider`, `Cortex.testConnection` | Choose and test providers |
| `Cortex.setApiKey`, `Cortex.clearApiKey`, `Cortex.signIn`, `Cortex.signOut` | Manage credentials |
| `Cortex.inspectContext`, `Cortex.previewContext`, `Cortex.reindex` | Inspect the context and index |
| `Cortex.showGraph`, `Cortex.showFileGraph` | Show the project graph |
| `Cortex.listSkills`, `Cortex.mcpStatus` | List skills; show MCP status |
| `Cortex.showLogs`, `Cortex.clearLogs`, `Cortex.restartRuntime` | Logs panel and runtime |
| `Cortex.copySelection`, `Cortex.clearFindings` | Copy the selection; clear review findings |

The Logs panel (`Cortex Logs`) shows extension, runtime, and agent logs, filterable by level, source, and text.

### Status

The status of each phase is in [ROADMAP.md](ROADMAP.md). Some parts, such as Team mode against real models and the Logs panel inside VS Code, have been tested only with mock providers so far.

## Layout

```
runtime/     Rust runtime (cortex-runtime): JSON-RPC server, providers, context, tools, agent
extension/   VS Code extension: chat view, approvals, provider dialog, commands
docs/        Protocol, providers, context, security, extensibility
```

## Requirements

- Rust 1.85 or later (on Windows, the MSVC toolchain)
- Node.js (see `.nvmrc`)
- VS Code 1.100 or later
- git (for worktree subagents and auto-commit)
- `make` for the commands below (macOS and Linux); on Windows use `scripts\install-windows.ps1`

## Quick start

```sh
make run      # build the debug runtime and the extension, then open an Extension Development Host
```

In the development window:

1. Open the **Cortex** view in the activity bar.
2. Click **Add provider…** in the model picker, or run **Cortex: Add LLM Provider…**. Pick the type, base URL, key, and model, then **Test connection** and **Save and use**.
3. Choose **Ask**, **Plan**, or **Agent** next to the input and send a request.
4. Review the changed files in the panel above the input: open the diff, then **Keep** or **Undo**.

## Build, test, package, release

```sh
make build                                        # release runtime → extension/bin, compile extension
cargo test --manifest-path runtime/Cargo.toml     # Rust unit, protocol, and performance tests
npm --prefix extension test                       # client and end-to-end tests against the built runtime
npm --prefix extension run package                # build a .vsix (bundles the runtime in extension/bin)
make install                                      # build the .vsix and install it into VS Code
make deploy                                       # build, push main, and publish the .vsix on GitHub
make add                                          # install the .vsix of the latest GitHub release
```

`make deploy` needs the GitHub CLI (`gh auth login`). It publishes `cortex-<version>.vsix` and `cortex.vsix` on the release `v<version>`, where the version comes from `extension/package.json`. If that release exists, its files are replaced. To publish a new version, increase `version` first.

The tests use mock providers and local git repositories. They do not need API keys or network access.

## Documentation

- [Landing page](docs/index.html) — served by GitHub Pages from `docs/`
- [Runtime protocol](docs/protocol.md)
- [Providers](docs/providers.md)
- [Workspace context](docs/context.md)
- [Permissions and security](docs/security.md)
- [Skills, instructions, hooks, and MCP](docs/extensibility.md)
