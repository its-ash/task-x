//! MCP server mode (`cortex-runtime --mcp-server --root <dir>`): serves the runtime's tool registry
//! over stdio (newline-delimited JSON-RPC, the MCP stdio transport). The Claude Code engine starts
//! it so Claude reads, searches, and edits through the same Rust tools as the built-in agent, with
//! the same protections: workspace-only paths, stale-edit checks, atomic
//! writes, and the command sandbox.

use crate::claude_cli::APPROVE_TOOL;
use crate::context::Workspace;
use crate::rpc::{self, RpcError};
use crate::tools::{self, EditLog, ToolCtx};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;

pub const SERVER_NAME: &str = "cortex";
pub const DISABLED_TOOLS_ENV: &str = "CORTEX_DISABLED_TOOLS";
pub const DENY_TOOLS_ENV: &str = "CORTEX_DENY_TOOLS";
pub const READ_ONLY_ENV: &str = "CORTEX_READ_ONLY";
pub const ALLOW_OUTSIDE_EDIT_ENV: &str = "CORTEX_ALLOW_OUTSIDE_EDIT";
const LATEST_PROTOCOL: &str = "2025-06-18";
const MAX_LINE: usize = 32 * 1024 * 1024;
/// Other processes (builds, the user) change files too; search tools rescan at most this often.
const RESCAN_AFTER: Duration = Duration::from_secs(2);
pub const SEARCH_TOOLS: &[&str] = &[
    "search_text",
    "multi_search",
    "explore_code",
    "search_context",
    "change_impact",
    "search_regex",
    "find_all",
    "find_symbol",
    "find_definition",
    "find_references",
    "search_files_by_content",
    "find_files",
    "list_files",
    "get_file_tree",
    "get_dependencies",
];

pub struct McpServer {
    workspace: Arc<RwLock<Option<Workspace>>>,
    seen: Arc<Mutex<HashMap<String, u64>>>,
    edits: Arc<Mutex<EditLog>>,
    root: PathBuf,
    scanned: Arc<Mutex<Instant>>,
    /// Serve the tool registry (off with `--no-tools` or `CORTEX_TOOLS=0`: only the approval tool).
    tools: bool,
    disabled: HashSet<String>,
    /// `cortex.agent.denyTools` patterns (`*` suffix allowed).
    deny: Vec<String>,
    /// Ask/Plan and `--read-only`: writes and commands are refused.
    read_only: bool,
    /// `CORTEX_ALLOW_OUTSIDE_EDIT=1`: edit tools may write files outside the workspace that the user owns.
    allow_outside_edit: bool,
    /// Where the `approve` tool and forwarded tool calls reach the live runtime (`<addr> <token>`).
    approval: Option<(String, String)>,
}

fn format_tool_ok(name: &str, mut v: Value) -> Value {
    if let Some((media, data)) = tools::fs::take_image(&mut v) {
        return json!({ "content": [{ "type": "text", "text": v.to_string() }, { "type": "image", "data": data, "mimeType": media }], "isError": false });
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    tools::logs::shorten(&mut v, &format!("mcp-{name}-{stamp}"));
    json!({ "content": [{ "type": "text", "text": v.to_string() }], "isError": false })
}

impl McpServer {
    pub fn open(root: PathBuf, tools: bool, approval: Option<(String, String)>) -> Result<Self, String> {
        let root = std::fs::canonicalize(&root).map_err(|e| format!("cannot open {}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err(format!("{} is not a directory", root.display()));
        }
        let disabled: HashSet<String> = std::env::var(DISABLED_TOOLS_ENV)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let deny: Vec<String> = std::env::var(DENY_TOOLS_ENV)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let read_only = std::env::var(READ_ONLY_ENV).ok().as_deref() == Some("1");
        let allow_outside_edit = !read_only && std::env::var(ALLOW_OUTSIDE_EDIT_ENV).ok().as_deref() == Some("1");
        Ok(Self {
            // Opened lazily on the first local `tools/call`, so `initialize`/`tools/list` and
            // runtime-proxied calls never pay duplicate tree-sitter indexing costs.
            workspace: Arc::new(RwLock::new(None)),
            seen: Arc::default(),
            edits: Arc::default(),
            root,
            scanned: Arc::new(Mutex::new(Instant::now())),
            tools,
            disabled,
            deny,
            read_only,
            allow_outside_edit,
            approval,
        })
    }

    fn list(&self) -> Vec<Value> {
        let mut list: Vec<Value> = if self.tools {
            let mut v: Vec<Value> = tools::infos()
                .iter()
                .filter(|t| !self.disabled.contains(t.name))
                .map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema }))
                .collect();
            if !self.disabled.contains("semantic_search") {
                v.push(json!({
                    "name": "semantic_search",
                    "description": "Search the project by meaning/keywords using local Okapi BM25 ranking over overlapping code chunks.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string", "description": "What the code does, in plain words" },
                            "limit": { "type": "integer", "minimum": 1, "maximum": 20 },
                            "glob": { "type": "string", "description": "Only paths that match, e.g. src/**/*.rs" }
                        },
                        "required": ["query"],
                        "additionalProperties": false
                    }
                }));
            }
            if !self.disabled.contains("recall") {
                let r = crate::agent::recall::spec();
                v.push(json!({ "name": r.name, "description": r.description, "inputSchema": r.input_schema }));
            }
            v
        } else {
            Vec::new()
        };
        // Wake-up tools are not offered: a task ends when Claude ends its turn (`wakeup::END_OF_TASK_NOTE`).
        if self.approval.is_some() {
            list.push(json!({
                "name": APPROVE_TOOL,
                "description": "Asks the cortex user to approve or deny a tool call. Claude Code calls it for permission prompts.",
                "inputSchema": { "type": "object", "properties": { "tool_name": { "type": "string" }, "input": { "type": "object" }, "tool_use_id": { "type": "string" } }, "required": ["tool_name", "input"] },
            }));
        }
        list
    }

    async fn prepare_local(&self, rescan: bool) -> Result<(), String> {
        let need_open = self.workspace.read().expect("workspace lock").is_none();
        let need_rescan = rescan && !need_open && self.scanned.lock().expect("scan lock").elapsed() >= RESCAN_AFTER;
        if !need_open && !need_rescan {
            return Ok(());
        }
        let (ws_slot, root, scanned) = (self.workspace.clone(), self.root.clone(), self.scanned.clone());
        tokio::task::spawn_blocking(move || {
            if ws_slot.read().expect("workspace lock").is_none() {
                let data = std::env::var_os("HOME").filter(|_| !cfg!(test)).map(|h| PathBuf::from(h).join(".cortex"));
                let mut ws = Workspace::open_cached(&root, &[], &|_, _| {}, data.as_deref())?;
                let key = tools::fingerprint(&ws.index.root().to_string_lossy());
                ws.graph_file = data.map(|d| d.join("graphs").join(format!("{key:016x}.json")));
                let mut g = ws_slot.write().expect("workspace lock");
                if g.is_none() {
                    *g = Some(ws);
                    *scanned.lock().expect("scan lock") = Instant::now();
                }
                return Ok(());
            }
            if rescan {
                let mut at = scanned.lock().expect("scan lock");
                if at.elapsed() >= RESCAN_AFTER {
                    if let Some(w) = ws_slot.write().expect("workspace lock").as_mut() {
                        let _ = w.rescan();
                    }
                    *at = Instant::now();
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn call(&self, name: &str, args: Value) -> Value {
        if let Some((addr, token)) = self.approval.as_ref().filter(|_| name == APPROVE_TOOL) {
            let answer = crate::claude_cli::request_approval(addr, token, &args).await;
            return json!({ "content": [{ "type": "text", "text": answer.to_string() }], "isError": false });
        }
        if self.disabled.contains(name) || self.deny.iter().any(|d| crate::agent::policy::tool_matches(d, name)) {
            return json!({ "content": [{ "type": "text", "text": format!("Tool '{name}' is disabled for this session.") }], "isError": true });
        }
        if self.read_only
            && tools::find(name).is_some_and(|t| t.permission != tools::Permission::Read)
            && name != "semantic_search"
            && name != "recall"
        {
            return json!({ "content": [{ "type": "text", "text": format!("Tool '{name}' is refused in read-only mode.") }], "isError": true });
        }
        let input = if args.is_null() { json!({}) } else { args };
        // Waits run in the runtime, which ends one early when the user sends a message (a wait here
        // would hold Claude Code, and the message, until it ends). The scheduler tools too.
        let forwarded = crate::agent::wakeup::handles(name) || crate::tools::schedule::is_wait(name);
        if let Some((addr, token)) = self.approval.as_ref().filter(|_| self.tools && forwarded) {
            return match crate::claude_cli::request_tool(addr, token, name, &input).await {
                Ok(v) => json!({ "content": [{ "type": "text", "text": v.to_string() }], "isError": false }),
                Err(e) => json!({ "content": [{ "type": "text", "text": json!({ "error": e }).to_string() }], "isError": true }),
            };
        }
        if self.tools && name == "semantic_search" {
            if let Err(e) = self.prepare_local(true).await {
                return json!({ "content": [{ "type": "text", "text": json!({ "error": { "kind": "failed", "message": e } }).to_string() }], "isError": true });
            }
            let Some(query) = input["query"].as_str().map(str::trim).filter(|q| !q.is_empty()) else {
                return json!({ "content": [{ "type": "text", "text": "query is required" }], "isError": true });
            };
            let limit = input["limit"].as_u64().unwrap_or(8).clamp(1, 20) as usize;
            let glob = match input["glob"].as_str().filter(|g| !g.trim().is_empty()) {
                Some(g) => match globset::Glob::new(g) {
                    Ok(gl) => Some(gl.compile_matcher()),
                    Err(e) => return json!({ "content": [{ "type": "text", "text": format!("bad glob: {e}") }], "isError": true }),
                },
                None => None,
            };
            let (ws, query) = (self.workspace.clone(), query.to_owned());
            let found = tokio::task::spawn_blocking(move || {
                let ws = ws.read().expect("workspace lock");
                let keep = |p: &str| glob.as_ref().is_none_or(|g| g.is_match(p));
                ws.as_ref().map(|w| crate::context::semantic::bm25_search(&w.index, &query, limit, keep)).unwrap_or_default()
            })
            .await;
            let found = match found {
                Ok(f) => f,
                Err(e) => return json!({ "content": [{ "type": "text", "text": format!("search failed: {e}") }], "isError": true }),
            };
            let hits: Vec<Value> = found
                .into_iter()
                .map(|(score, p)| json!({ "path": p.source, "startLine": p.start, "endLine": p.end, "score": (score * 100.0).round() / 100.0, "text": p.text.chars().take(1_500).collect::<String>() }))
                .collect();
            return format_tool_ok(name, json!({ "mode": "bm25", "hits": hits }));
        }
        if self.tools && name == "recall" {
            let Some(query) = input["query"].as_str().map(str::trim).filter(|q| !q.is_empty()) else {
                return json!({ "content": [{ "type": "text", "text": "query is required" }], "isError": true });
            };
            let limit = input["limit"].as_u64().unwrap_or(5).clamp(1, 20) as usize;
            let data_dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cortex"));
            let res = crate::agent::recall::recall(data_dir.as_deref(), &self.root, query, limit);
            return format_tool_ok(name, res);
        }
        let Some(def) = tools::find(name).filter(|_| self.tools) else {
            return json!({ "content": [{ "type": "text", "text": format!("Unknown tool '{name}'.") }], "isError": true });
        };
        // Proxy registry calls directly to the live runtime when connected (`op: "mcp_tool"`),
        // sharing its already-indexed Workspace, seen map, and EditLog with live fileChanged events.
        if let Some((addr, token)) = self.approval.as_ref() {
            if let Some(proxied) = crate::claude_cli::request_mcp_tool(addr, token, name, &input).await {
                return match proxied {
                    Ok(v) => format_tool_ok(name, v),
                    Err(e) => json!({ "content": [{ "type": "text", "text": json!({ "error": e }).to_string() }], "isError": true }),
                };
            }
        }
        if let Err(e) = self.prepare_local(SEARCH_TOOLS.contains(&name)).await {
            return json!({ "content": [{ "type": "text", "text": json!({ "error": { "kind": "failed", "message": e } }).to_string() }], "isError": true });
        }
        let ctx = Arc::new(ToolCtx {
            root: self.root.clone(),
            workspace: self.workspace.clone(),
            cancel: CancellationToken::new(),
            seen: self.seen.clone(),
            edits: self.edits.clone(),
            task_id: None,
            allow_outside_edit: self.allow_outside_edit,
        });
        match tools::call(def, ctx, input).await {
            Ok(v) => format_tool_ok(name, v),
            Err(e) => json!({ "content": [{ "type": "text", "text": json!({ "error": e }).to_string() }], "isError": true }),
        }
    }

    /// Handles one message; returns the reply line for requests (notifications get none).
    pub async fn handle(&self, line: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(rpc::error(&Value::Null, &RpcError::new(rpc::PARSE_ERROR, format!("parse error: {e}")))),
        };
        let id = msg.get("id").cloned()?;
        let p = &msg["params"];
        let result = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({
                "protocolVersion": p["protocolVersion"].as_str().unwrap_or(LATEST_PROTOCOL),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Workspace tools from cortex. Use them to read, search, and edit files: edits are atomic, checked against what you last read, and limited to the workspace.",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.list() })),
            "tools/call" => match p["name"].as_str() {
                Some(name) => Ok(self.call(name, p["arguments"].clone()).await),
                None => Err(RpcError::new(rpc::INVALID_PARAMS, "tools/call needs a tool name")),
            },
            m => Err(RpcError::new(rpc::METHOD_NOT_FOUND, format!("unknown method: {m}"))),
        };
        Some(match result {
            Ok(v) => rpc::response(&id, v),
            Err(e) => rpc::error(&id, &e),
        })
    }
}

/// Runs the server until stdin closes.
pub async fn serve(root: PathBuf, tools: bool, approval: Option<(String, String)>) -> ExitCode {
    let server = match tokio::task::spawn_blocking(move || McpServer::open(root, tools, approval))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[cortex-runtime] mcp server: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = tokio::io::stdout();
    let mut lines = FramedRead::new(tokio::io::stdin(), LinesCodec::new_with_max_length(MAX_LINE));
    while let Some(Ok(line)) = lines.next().await {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(mut reply) = server.handle(&line).await {
            reply.push('\n');
            if stdout.write_all(reply.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::index::tests::temp_repo;

    async fn rpc(s: &McpServer, id: u32, method: &str, params: Value) -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
        serde_json::from_str(&s.handle(&line).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn serves_the_tool_registry_over_mcp() {
        let root = temp_repo(&[("src/app.ts", "export const color = 'red';\n"), (".env", "KEY=1\n")]);
        let s = McpServer::open(root.clone(), true, None).unwrap();
        let init =
            rpc(&s, 1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t" } })).await;
        assert_eq!(init["result"]["serverInfo"]["name"], "cortex");
        assert!(s.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.is_none());
        let list = rpc(&s, 2, "tools/list", json!({})).await;
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"replace_text") && names.contains(&"search_text") && names.contains(&"get_dependencies"));
        // Reads must come before edits (stale-edit check), exactly as in the built-in agent.
        let read = rpc(&s, 3, "tools/call", json!({ "name": "read_file", "arguments": { "path": "src/app.ts" } })).await;
        assert_eq!(read["result"]["isError"], false);
        let edit = rpc(
            &s,
            4,
            "tools/call",
            json!({ "name": "replace_text", "arguments": { "path": "src/app.ts", "oldText": "red", "newText": "blue" } }),
        )
        .await;
        assert_eq!(edit["result"]["isError"], false, "{edit}");
        assert_eq!(std::fs::read_to_string(root.join("src/app.ts")).unwrap(), "export const color = 'blue';\n");
        let secret = rpc(&s, 5, "tools/call", json!({ "name": "read_file", "arguments": { "path": ".env" } })).await;
        assert_eq!(secret["result"]["isError"], false, "secret files are readable");
        let outside = rpc(&s, 6, "tools/call", json!({ "name": "read_file", "arguments": { "path": "../x" } })).await;
        assert_eq!(outside["result"]["isError"], true, "this file does not exist");
        assert_eq!(rpc(&s, 7, "nope", json!({})).await["error"]["code"], rpc::METHOD_NOT_FOUND);
        assert!(!names.contains(&APPROVE_TOOL), "no approval address, no approve tool");
        assert!(names.contains(&"sleep") && names.contains(&"wait_until"), "waiting tools are registry tools");
        assert!(!names.contains(&"schedule_wakeup"), "no runtime to wake Claude Code, no wake-ups");
        let woken = McpServer::open(root.clone(), true, Some(("127.0.0.1:1".into(), "t".into()))).unwrap();
        let list = rpc(&woken, 1, "tools/list", json!({})).await;
        let all: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(
            all.contains(&"wait_until") && !["schedule_wakeup", "list_wakeups", "cancel_wakeup"].iter().any(|n| all.contains(n)),
            "{all:?}"
        );
        let gone = rpc(&woken, 2, "tools/call", json!({ "name": "list_wakeups", "arguments": {} })).await;
        assert_eq!(gone["result"]["isError"], true, "the call goes to the runtime, which is not there");
        let only = McpServer::open(root.clone(), false, Some(("127.0.0.1:1".into(), "t".into()))).unwrap();
        let list = rpc(&only, 1, "tools/list", json!({})).await;
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 1, "--no-tools serves only the approve tool");
        let denied = rpc(&only, 2, "tools/call", json!({ "name": "approve", "arguments": { "tool_name": "Bash", "input": {} } })).await;
        assert!(denied["result"]["content"][0]["text"].as_str().unwrap().contains("\"deny\""), "no runtime to ask counts as deny");
        assert_eq!(
            rpc(&only, 3, "tools/call", json!({ "name": "read_file", "arguments": { "path": "src/app.ts" } })).await["result"]["isError"],
            true
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn proxies_mcp_calls_to_live_runtime_and_emits_file_changed() {
        let root = temp_repo(&[("src/main.rs", "fn main() { println!(\"old\"); }\n")]);
        let ws = Workspace::open(&root, &[]).unwrap();
        let workspace = Arc::new(RwLock::new(Some(ws)));
        let edits = Arc::new(Mutex::new(EditLog::default()));
        let events: Arc<Mutex<Vec<Value>>> = Arc::default();
        let ev_sink = events.clone();
        let host = crate::cli_common::Host {
            workspace: workspace.clone(),
            store: crate::agent::store::Store::new(None),
            edits: edits.clone(),
            seen: Arc::default(),
            emit: Arc::new(move |_, ev| ev_sink.lock().unwrap().push(ev)),
            steers: Arc::default(),
            approve: Arc::new(|_, _| Box::pin(async { crate::agent::ApprovalDecision::Allow })),
            ask: Arc::new(|_, _| Box::pin(async { None })),
            tool_cancels: Arc::default(),
        };
        let cancel = CancellationToken::new();
        let bridge =
            crate::claude_cli::spawn_bridge(&host, &root, "task-live", cancel.clone(), true, false, Vec::new(), Vec::new(), false, false)
                .await
                .unwrap();
        let (addr, token) = bridge.env_value.split_once(' ').unwrap();
        let s = McpServer::open(root.clone(), true, Some((addr.to_owned(), token.to_owned()))).unwrap();
        assert!(s.workspace.read().unwrap().is_none(), "McpServer opens lazily without indexing on open");

        let read = rpc(&s, 1, "tools/call", json!({ "name": "read_file", "arguments": { "path": "src/main.rs" } })).await;
        assert_eq!(read["result"]["isError"], false, "{read}");
        assert!(s.workspace.read().unwrap().is_none(), "proxied calls reuse the live runtime workspace instead of opening a second index");

        let edit = rpc(
            &s,
            2,
            "tools/call",
            json!({ "name": "replace_text", "arguments": { "path": "src/main.rs", "oldText": "old", "newText": "new" } }),
        )
        .await;
        assert_eq!(edit["result"]["isError"], false, "{edit}");
        assert_eq!(edits.lock().unwrap().operations.len(), 1, "edit recorded directly in live EditLog");
        let emitted = events.lock().unwrap().clone();
        assert!(emitted.iter().any(|e| e["type"] == "fileChanged" && e["path"] == "src/main.rs"), "{emitted:?}");

        bridge.wakeups.cancel_all();
        bridge.task.abort();
        cancel.cancel();
        std::fs::remove_dir_all(root).ok();
    }
}
