//! Codex CLI engine: runs OpenAI's `codex exec --json` headless in the workspace and maps its
//! JSONL event stream onto the same `agent/event` stream as the built-in agent, Claude Code, and
//! Antigravity engines. File edits are recorded in the edit log so they can be reviewed or undone.

use crate::agent::store;
use crate::cli_common::{ChangeTracker, Host, ProcTracker, clip, record_changes, save_turn, snap, snapshot};
use crate::provider::{ContentPart, Message, Role};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// The record's `providerKind` and the summary's `engine`.
pub const KIND: &str = "codex";
const SANDBOX_MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];
const MAX_TOOL_OUTPUT: usize = 120_000;
const MAX_RECORD_OUTPUT: usize = 20_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Params {
    pub prompt: String,
    pub task_id: String,
    /// Absolute path of the `codex` executable.
    pub cli_path: PathBuf,
    #[serde(default)]
    pub model: Option<String>,
    /// Codex thread ID to resume (`sessionId` returned by an earlier run).
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub chat_mode: Option<String>,
    /// `read-only`, `workspace-write`, or `danger-full-access`.
    #[serde(default = "default_sandbox")]
    pub sandbox_mode: String,
    /// `--dangerously-bypass-approvals-and-sandbox`: skips confirmations and sandboxing.
    #[serde(default)]
    pub skip_permissions: bool,
    #[serde(default)]
    pub effort: Option<crate::provider::types::Effort>,
    /// Images attached to the prompt; saved to a temp folder and passed via `-i <FILE>`.
    #[serde(default)]
    pub images: Vec<crate::provider::types::ImageInput>,
}

fn default_sandbox() -> String {
    "workspace-write".into()
}

/// A value passed as a CLI argument: never empty, never read as a flag.
fn safe_arg(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.len() <= 256 && !s.contains('\0')
}

fn effort_value(e: crate::provider::types::Effort) -> &'static str {
    match e {
        crate::provider::types::Effort::Low => "low",
        crate::provider::types::Effort::Medium => "medium",
        crate::provider::types::Effort::High => "high",
        crate::provider::types::Effort::Xhigh | crate::provider::types::Effort::Max => "xhigh",
    }
}

/// Builds the `codex exec` argument list; the prompt is piped via stdin (`-`).
fn args(p: &Params, image_paths: &[PathBuf]) -> Vec<String> {
    let mut a = vec!["exec".to_owned()];
    let resuming = p.session_id.as_deref().filter(|s| safe_arg(s));
    if resuming.is_some() {
        a.push("resume".into());
    }
    a.push("--json".into());
    a.push("--skip-git-repo-check".into());
    if let Some(m) = p.model.as_deref().filter(|m| safe_arg(m) && *m != "default") {
        a.push("-m".into());
        a.push(m.to_owned());
    }
    if let Some(e) = p.effort {
        a.push("-c".into());
        a.push(format!("model_reasoning_effort=\"{}\"", effort_value(e)));
    }
    if p.skip_permissions {
        a.push("--dangerously-bypass-approvals-and-sandbox".into());
    } else if resuming.is_none() {
        let mode = if p.chat_mode.as_deref().is_some_and(|m| m != "agent") {
            "read-only"
        } else if SANDBOX_MODES.contains(&p.sandbox_mode.as_str()) {
            p.sandbox_mode.as_str()
        } else {
            "workspace-write"
        };
        a.push("-s".into());
        a.push(mode.to_owned());
    }
    for path in image_paths {
        a.push("-i".into());
        a.push(path.to_string_lossy().into_owned());
    }
    if let Some(sid) = resuming {
        a.push(sid.to_owned());
    }
    a.push("-".into());
    a
}

struct TempImageDir(PathBuf);

impl Drop for TempImageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn save_images(images: &[crate::provider::types::ImageInput]) -> Option<(TempImageDir, Vec<PathBuf>)> {
    if images.is_empty() {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("task-x-codex-img-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut paths = Vec::new();
    for (i, img) in images.iter().take(4).enumerate() {
        let Some(bytes) = decode_base64(&img.data) else { continue };
        let ext = match img.media_type.as_str() {
            "image/png" => "png",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "jpg",
        };
        let path = dir.join(format!("img-{i}.{ext}"));
        if std::fs::write(&path, bytes).is_ok() {
            paths.push(path);
        }
    }
    (!paths.is_empty()).then_some((TempImageDir(dir), paths))
}

#[derive(Default)]
struct Mapper {
    session_id: Option<String>,
    text: String,
    tool_calls: usize,
    iterations: usize,
    input_tokens: u64,
    cached_tokens: u64,
    output_tokens: u64,
    error: Option<String>,
    started_tools: HashMap<String, String>,
    seen_text: HashMap<String, usize>,
    transcript: Vec<Message>,
}

impl Mapper {
    fn feed(&mut self, v: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        match v["type"].as_str().unwrap_or_default() {
            "thread.started" => {
                if let Some(id) = v["thread_id"].as_str().filter(|s| !s.is_empty()) {
                    self.session_id = Some(id.to_owned());
                }
            }
            "turn.started" => {
                self.iterations += 1;
                out.push(json!({ "type": "iteration", "n": self.iterations }));
            }
            "item.started" => {
                let item = &v["item"];
                self.handle_item_started(item, &mut out);
            }
            "item.updated" => {
                let item = &v["item"];
                if item["type"].as_str() == Some("agent_message")
                    && let Some(id) = item["id"].as_str()
                    && let Some(txt) = item["text"].as_str()
                {
                    let prev = self.seen_text.get(id).copied().unwrap_or(0);
                    if txt.len() > prev && txt.is_char_boundary(prev) {
                        let delta = &txt[prev..];
                        self.seen_text.insert(id.to_owned(), txt.len());
                        out.push(json!({ "type": "delta", "text": delta }));
                    }
                }
            }
            "item.completed" => {
                let item = &v["item"];
                self.handle_item_completed(item, &mut out);
            }
            "turn.completed" => {
                let u = &v["usage"];
                self.input_tokens = self.input_tokens.saturating_add(u["input_tokens"].as_u64().unwrap_or(0));
                self.cached_tokens = self.cached_tokens.saturating_add(u["cached_input_tokens"].as_u64().unwrap_or(0));
                self.output_tokens = self.output_tokens.saturating_add(u["output_tokens"].as_u64().unwrap_or(0));
                out.push(json!({
                    "type": "usage",
                    "usage": {
                        "inputTokens": self.input_tokens,
                        "outputTokens": self.output_tokens,
                        "cacheReadTokens": self.cached_tokens,
                        "cacheWriteTokens": 0,
                    },
                    "costUsd": 0.0,
                }));
            }
            "turn.failed" => {
                let msg = v["error"]["message"].as_str().unwrap_or("Codex turn failed").to_owned();
                self.error = Some(msg.clone());
                out.push(json!({ "type": "error", "error": { "kind": "server", "message": msg } }));
            }
            "error" => {
                let msg = v["message"].as_str().unwrap_or("Codex error").to_owned();
                self.error = Some(msg.clone());
                out.push(json!({ "type": "error", "error": { "kind": "server", "message": msg } }));
            }
            _ => {}
        }
        out
    }

    fn handle_item_started(&mut self, item: &Value, out: &mut Vec<Value>) {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        match item["type"].as_str().unwrap_or_default() {
            "command_execution" => {
                let cmd = item["command"].as_str().unwrap_or_default();
                self.tool_calls += 1;
                self.started_tools.insert(id.clone(), "run_command".into());
                out.push(json!({
                    "type": "toolStarted",
                    "callId": id,
                    "tool": "run_command",
                    "input": { "command": cmd },
                }));
            }
            "mcp_tool_call" => {
                let server = item["server"].as_str().unwrap_or("mcp");
                let tool = item["tool"].as_str().unwrap_or("call");
                let name = format!("mcp__{server}__{tool}");
                self.tool_calls += 1;
                self.started_tools.insert(id.clone(), name.clone());
                out.push(json!({
                    "type": "toolStarted",
                    "callId": id,
                    "tool": name,
                    "input": item["arguments"].clone(),
                }));
            }
            "web_search" => {
                let query = item["query"].as_str().unwrap_or_default();
                self.tool_calls += 1;
                self.started_tools.insert(id.clone(), "web_search".into());
                out.push(json!({
                    "type": "toolStarted",
                    "callId": id,
                    "tool": "web_search",
                    "input": { "query": query },
                }));
            }
            "file_change" => {
                self.tool_calls += 1;
                self.started_tools.insert(id.clone(), "edit_file".into());
                out.push(json!({
                    "type": "toolStarted",
                    "callId": id,
                    "tool": "edit_file",
                    "input": { "changes": item["changes"].clone() },
                }));
            }
            _ => {}
        }
    }

    fn handle_item_completed(&mut self, item: &Value, out: &mut Vec<Value>) {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        match item["type"].as_str().unwrap_or_default() {
            "reasoning" => {
                if let Some(txt) = item["text"].as_str().filter(|s| !s.is_empty()) {
                    out.push(json!({ "type": "thinkingDelta", "text": txt }));
                }
            }
            "agent_message" => {
                let txt = item["text"].as_str().unwrap_or_default();
                let prev = self.seen_text.get(&id).copied().unwrap_or(0);
                if txt.len() > prev && txt.is_char_boundary(prev) {
                    out.push(json!({ "type": "delta", "text": &txt[prev..] }));
                    self.seen_text.insert(id, txt.len());
                }
                if !txt.is_empty() {
                    if !self.text.is_empty() {
                        self.text.push_str("\n\n");
                    }
                    self.text.push_str(txt);
                    out.push(json!({ "type": "assistantMessage", "text": txt, "toolCalls": 0 }));
                    self.transcript.push(Message {
                        role: Role::Assistant,
                        content: vec![ContentPart::Text { text: txt.to_owned() }],
                    });
                }
            }
            "command_execution" => {
                if !self.started_tools.contains_key(&id) {
                    self.handle_item_started(item, out);
                }
                let exit = item["exit_code"].as_i64();
                let ok = exit.map_or(item["status"].as_str() != Some("failed"), |c| c == 0);
                let raw_out = item["aggregated_output"].as_str().unwrap_or_default();
                let clipped = clip(raw_out, MAX_TOOL_OUTPUT);
                self.started_tools.remove(&id);
                out.push(json!({
                    "type": "toolFinished",
                    "callId": id,
                    "tool": "run_command",
                    "ok": ok,
                    "output": clipped,
                }));
                if !raw_out.is_empty() {
                    self.transcript.push(Message {
                        role: Role::User,
                        content: vec![ContentPart::ToolResult {
                            tool_use_id: id,
                            tool_name: Some("run_command".into()),
                            content: clip(raw_out, MAX_RECORD_OUTPUT),
                            is_error: !ok,
                        }],
                    });
                }
            }
            "file_change" => {
                if !self.started_tools.contains_key(&id) {
                    self.handle_item_started(item, out);
                }
                let ok = item["status"].as_str() != Some("failed");
                let summary = item["changes"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|c| {
                                let p = c["path"].as_str()?;
                                let k = c["kind"].as_str().unwrap_or("update");
                                Some(format!("{k}: {p}"))
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                self.started_tools.remove(&id);
                out.push(json!({
                    "type": "toolFinished",
                    "callId": id,
                    "tool": "edit_file",
                    "ok": ok,
                    "output": summary,
                }));
            }
            "mcp_tool_call" => {
                if !self.started_tools.contains_key(&id) {
                    self.handle_item_started(item, out);
                }
                let name = self.started_tools.remove(&id).unwrap_or_else(|| "mcp_tool".into());
                let ok = item["error"].is_null() && item["status"].as_str() != Some("failed");
                let output = if !item["error"].is_null() {
                    item["error"].to_string()
                } else {
                    item["result"].to_string()
                };
                out.push(json!({
                    "type": "toolFinished",
                    "callId": id,
                    "tool": name,
                    "ok": ok,
                    "output": clip(&output, MAX_TOOL_OUTPUT),
                }));
            }
            "web_search" => {
                if !self.started_tools.contains_key(&id) {
                    self.handle_item_started(item, out);
                }
                self.started_tools.remove(&id);
                out.push(json!({
                    "type": "toolFinished",
                    "callId": id,
                    "tool": "web_search",
                    "ok": true,
                    "output": item["query"].as_str().unwrap_or_default(),
                }));
            }
            _ => {}
        }
    }
}

pub async fn run(host: Host, p: Params, cancel: CancellationToken) -> Result<Value, String> {
    if p.prompt.trim().is_empty() && p.images.is_empty() {
        return Err("prompt is empty".into());
    }
    if !p.cli_path.is_absolute() || !p.cli_path.is_file() {
        return Err(format!("Codex CLI not found at {}", p.cli_path.display()));
    }
    let root = {
        let g = host.workspace.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.as_ref().map(|w| w.index.root().to_path_buf()).ok_or_else(|| "no workspace open".to_owned())?
    };

    let started_ms = store::now_ms();
    let before = snapshot(&host.workspace);
    let start_op = host.edits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).operations.len();
    snap(&root, &p.task_id, format!("Before: {}", clip(&p.prompt, 120)), &host).await;

    let saved_images = save_images(&p.images);
    let img_paths: Vec<PathBuf> = saved_images.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
    let cli_args = args(&p, &img_paths);

    let mut prefix = crate::cli_common::instruction_note(&host, &["AGENTS.md"]);
    prefix.push_str(&crate::cli_common::repo_context(&host, &p.prompt, p.session_id.is_some(), 2_500));
    let full_prompt = format!("{prefix}{}", p.prompt);

    let mut cmd = Command::new(&p.cli_path);
    cmd.args(&cli_args)
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd.spawn().map_err(|e| format!("could not start Codex CLI: {e}"))?;
    let _tree_guard = crate::tools::exec::ProcessTreeGuard(child.id());

    let mut proc_tracker = ProcTracker::new(&p.task_id, &root);
    proc_tracker.set_root(child.id());
    let mut change_tracker = ChangeTracker::with_start_op(&p.task_id, &root, start_op);

    if let Some(mut stdin) = child.stdin.take() {
        let prompt_bytes = full_prompt.into_bytes();
        tokio::spawn(async move {
            let _ = stdin.write_all(&prompt_bytes).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let mut s = String::new();
        if let Some(e) = stderr {
            let mut lines = BufReader::new(e).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if s.len() < 8_000 {
                    s.push_str(&l);
                    s.push('\n');
                }
            }
        }
        s
    });

    let mut lines = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
    let mut mapper = Mapper {
        session_id: p.session_id.clone(),
        ..Default::default()
    };
    let mut cancelled = false;

    loop {
        tokio::select! {
            () = cancel.cancelled() => {
                cancelled = true;
                if let Some(pid) = child.id() {
                    crate::tools::exec::kill_pid_tree(pid);
                }
                let _ = child.kill().await;
                break;
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(l)) => {
                        let trimmed = l.trim();
                        if trimmed.is_empty() { continue; }
                        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                            for ev in mapper.feed(&v) {
                                proc_tracker.observe(&ev);
                                change_tracker.observe(&ev);
                                (host.emit)(&p.task_id, ev);
                            }
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }

    let status = child.wait().await.ok();
    let stderr_text = stderr_task.await.unwrap_or_default();

    let (changed, operations) = record_changes(&host, &p.task_id, &before, "codex_cli", &change_tracker).await?;
    let failed = !cancelled && (mapper.error.is_some() || status.is_some_and(|s| !s.success()));
    let status_name = if cancelled {
        "cancelled"
    } else if failed {
        "failed"
    } else {
        "completed"
    };
    snap(&root, &p.task_id, format!("End: {status_name}"), &host).await;

    let error = (status_name == "failed").then(|| {
        let msg = mapper
            .error
            .clone()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| stderr_text.trim().lines().last().unwrap_or("Codex CLI exited with an error").to_owned());
        clip(&msg, 2_000)
    });

    let validations = change_tracker.validations();
    let validation_ran = !validations.is_empty();
    let skipped_checks = change_tracker.skipped_checks(&host.workspace, &changed);
    let summary = json!({
        "taskId": p.task_id,
        "status": status_name,
        "chatMode": p.chat_mode.as_deref().unwrap_or("agent"),
        "text": mapper.text,
        "changedFiles": changed,
        "operations": operations,
        "validations": validations,
        "validationRan": validation_ran,
        "skippedChecks": skipped_checks,
        "usage": {
            "inputTokens": mapper.input_tokens,
            "outputTokens": mapper.output_tokens,
            "cacheReadTokens": mapper.cached_tokens,
            "cacheWriteTokens": 0,
        },
        "iterations": mapper.iterations.max(1),
        "toolCalls": mapper.tool_calls,
        "error": error,
        "engine": KIND,
        "sessionId": mapper.session_id,
    });
    let _ = save_turn(&host.store, &p.task_id, &p.prompt, KIND, started_ms, mapper.transcript, &summary);
    (host.emit)(&p.task_id, json!({ "type": "done", "summary": summary }));
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_params() -> Params {
        Params {
            prompt: "fix bug".into(),
            task_id: "t1".into(),
            cli_path: PathBuf::from("/usr/local/bin/codex"),
            model: Some("gpt-5.3-codex".into()),
            session_id: None,
            chat_mode: Some("agent".into()),
            sandbox_mode: "workspace-write".into(),
            skip_permissions: false,
            effort: Some(crate::provider::types::Effort::High),
            images: Vec::new(),
        }
    }

    #[test]
    fn builds_exec_and_resume_args() {
        let p = sample_params();
        let a = args(&p, &[PathBuf::from("/tmp/a.png")]);
        assert_eq!(
            a,
            vec![
                "exec",
                "--json",
                "--skip-git-repo-check",
                "-m",
                "gpt-5.3-codex",
                "-c",
                "model_reasoning_effort=\"high\"",
                "-s",
                "workspace-write",
                "-i",
                "/tmp/a.png",
                "-",
            ]
        );

        let mut r = p;
        r.session_id = Some("019abc-thread".into());
        r.skip_permissions = true;
        let ra = args(&r, &[]);
        assert_eq!(
            ra,
            vec![
                "exec",
                "resume",
                "--json",
                "--skip-git-repo-check",
                "-m",
                "gpt-5.3-codex",
                "-c",
                "model_reasoning_effort=\"high\"",
                "--dangerously-bypass-approvals-and-sandbox",
                "019abc-thread",
                "-",
            ]
        );
    }

    #[test]
    fn maps_codex_jsonl_events() {
        let mut m = Mapper::default();
        assert!(m.feed(&json!({ "type": "thread.started", "thread_id": "thr_123" })).is_empty());
        assert_eq!(m.session_id.as_deref(), Some("thr_123"));

        let started = m.feed(&json!({
            "type": "item.started",
            "item": { "id": "c1", "type": "command_execution", "command": "cargo test" }
        }));
        assert_eq!(started[0]["type"], "toolStarted");
        assert_eq!(started[0]["tool"], "run_command");

        let finished = m.feed(&json!({
            "type": "item.completed",
            "item": { "id": "c1", "type": "command_execution", "command": "cargo test", "aggregated_output": "ok", "exit_code": 0, "status": "completed" }
        }));
        assert_eq!(finished[0]["type"], "toolFinished");
        assert_eq!(finished[0]["ok"], true);

        let msg = m.feed(&json!({
            "type": "item.completed",
            "item": { "id": "m1", "type": "agent_message", "text": "All green." }
        }));
        assert_eq!(msg[0]["type"], "delta");
        assert_eq!(msg[1]["type"], "assistantMessage");
        assert_eq!(m.text, "All green.");

        let done = m.feed(&json!({
            "type": "turn.completed",
            "usage": { "input_tokens": 100, "cached_input_tokens": 20, "output_tokens": 30 }
        }));
        assert_eq!(done[0]["type"], "usage");
        assert_eq!(m.input_tokens, 100);
        assert_eq!(m.output_tokens, 30);
    }
}
