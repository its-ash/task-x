# Shared runtime for VS Code

The first Cortex window starts a local Rust service. Windows in the same VS Code profile share provider lookups, usage totals, job limits and a relay connection for each machine identity. Each window runs its workspace tools in an isolated worker.

```text
VS Code A + worker ─┐
VS Code B + worker ─┼─ local Rust service ── WSS ── cortex.itsash.in ── paired phone
VS Code C + worker ─┘                                    │
                                 Another paired machine ─┘
```

## 60 Model selection

Use the model picker in chat. The status bar shows the provider and model. Hover over it to see which setting applies.

| Selection | Effect |
|---|---|
| This chat and new chats | Set the profile default and clear the current workspace override. Other workspaces keep their overrides. |
| This workspace | Set the workspace override and apply it to the selected idle chat. |
| This chat only | Keep the choice in that tab. |
| Use global default for this workspace | Remove the workspace override. Preserve existing conversations. |

A saved chat choice takes priority over the workspace override, then the profile default, then the configured engine. Starting a conversation pins its model. Existing conversations without a saved choice use their previous configuration during migration. Set the default once to replace the previous Claude fallback. A missing custom provider requires a new selection.

## 61 Local service

Automatic mode uses a private Unix socket under `~/.cortex/service`. A lock protects startup. The service checks peer ownership and stops after 30 minutes with no clients or retained reviews. If the service is unavailable, local chat can continue in standalone mode. Set `Cortex.runtime.mode` to `standalone` and reload the window to opt out. Other windows remain connected.

## 62 Models and usage

Open **Limits** to view reported provider quotas, daily Cortex totals and project totals. The centralized Rust service automatically polls usage limits every 5 minutes for all enabled CLI engines (`claudeCode`, `antigravity`, `codex`, `grok`), skips any engine turned off in settings, persists snapshots across restarts, and bubbles `limits/changed` updates to every connected VS Code window automatically (no manual Refresh button needed). Model lists and context windows are queried directly on the centralized service with stale-while-revalidate and `globalState` hydration so newly opened VS Code windows populate instantly without waiting on workspace indexing. API keys remain in VS Code SecretStorage and never enter cached values.

Daily counters use UTC. They cover reported chat and background task summaries received by the service. Native conversations use changes since the last recorded cumulative total. The first record for an older conversation can include prior turns. Detached reviews report their own usage. Costs depend on configured prices. Provider quotas can include work outside Cortex. Missing quota values remain unknown.

## 63 Workspace isolation

The service routes window messages by ID. Each worker owns its editor callbacks, terminal output, approval requests, file edits and workspace tools. The extension scopes task records to the canonical workspace root. On first use it copies matching legacy records from saved chats and history without replacing newer records. Two windows on the same folder still share its on-disk files.

## 64 Resource management

The service admits up to four scheduled agent jobs and two index jobs at once. Waiting chat tabs display a queued state. Cancelling a pending request or disconnecting a client releases its reservation. Workspace workers keep separate live indexes and watchers. Machine-wide memory and CPU savings have not been measured.

A local macOS ARM64 check called the lookup helper from simultaneous Node clients using the release service, one resource key, a 60-second cache lifetime and a mock loader with a 40 ms delay.

| Clients | Initial standalone calls | Initial shared calls | Service resident memory |
|---|---|---|---|
| 1 | 1 | 1 | 5,920 KiB |
| 5 | 5 | 1 | 6,080 KiB |
| 10 | 10 | 1 | 6,240 KiB |

A second batch within the cache lifetime made zero shared calls. The measurements exclude VS Code, workspace workers, provider-specific caches and real network requests.

## 65 Reconnection

Use **Cortex: Background Reviews** in a trusted workspace with an API or local provider. This explicitly starts a read-only review that can continue for one hour after VS Code closes. Reopen the workspace and run the same command to view, stop or remove a review. Reports stay in memory for up to 24 hours and are lost if the daemon quits. A paired phone can see a running review and a completion alert.

Regular interactive tasks and CLI sessions still depend on their window. There is no login service or automatic replay of edits. Use the existing Continue action for supported interrupted conversations.

## 66 Runtime view

Expand **Runtime** under **Agents** to see the service PID, connected windows, job count and relay connections. Enable `Cortex.runtime.showProjects` to show project names and activity in this local view. Remote pairing uses separate controls under `Cortex.remote`.

## 67 Other clients

The relay accepts one outbound connection for multiple windows and keeps the existing per-window protocol. A phone connects through the relay. The phone has no direct access to the local socket. Terminal slash commands and the Chrome native messaging bridge keep their existing transports.

## 68 Machines and mobile documents

1. Update the relay at `https://cortex.itsash.in` first. The new server also accepts older extensions.
2. Install the VSIX built for the desktop platform and reload all VS Code windows. Install the matching Android APK. Existing pairings can stay in place.
3. To add a computer, create a fresh pairing code on a connected computer. Run **Cortex: Join Another Machine’s Pairing Group** on the new computer. The paired phones gain the remote access configured there.
4. In the app, use the machine list to inspect connected windows, running and waiting agents, subagents, commands, approvals, usage and available limits. Select a window to open its chat. Only connected Cortex windows count.
5. Tap an assistant Markdown link, a file entry, a detected filename or the document action in Changes. The host reads the current saved file. Read-only phones can preview supported files. The workspace must be trusted and online. The 256 KiB limit and file checks are in the [protocol](protocol.md#mobile-relay-extensions). The preview suppresses remote images.

## Verification

The local suites cover selection precedence, scoped task records, five simultaneous clients sharing a lookup, slot release, duplicate usage records, review reattachment, relay routing, Markdown file restrictions and mobile rendering. A local relay check connected two window clients through one service connection and requested a document from the second window as a read-only mobile client. Desktop and phone UI checks on real devices and production rollout remain outstanding.
