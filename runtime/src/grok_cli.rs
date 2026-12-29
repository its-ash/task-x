//! Grok CLI engine: runs `grok --output-format stream-json --include-partial-messages` headless
//! in the workspace and maps its JSONL event stream onto the same `agent/event` stream as the
//! built-in agent, Claude Code, Antigravity, and Codex engines. File edits are detected and
//! recorded in the edit log so they can be reviewed, kept, or undone like any other agent edit.

use crate::cli_common::{
    DriverOutcome, Host, StreamingCliDriver, StreamingCliSpec, SubagentTracker, clip, is_subagent_tool, run_streaming_cli,
};
use crate::provider::{ContentPart, Message, Role};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

/// The record's `providerKind` and the summary's `engine`.
pub const KIND: &str = "grok";

/// Grok headless exits 1 after a finished turn for leftover background work or a later turn.
/// The prompt's answer is already in the stream, so the run can keep it.
pub fn is_post_turn_exit(text: &str) -> bool {
    text.contains("the wait for background work ran out after")
        || text.contains("the exit could not stop its background work")
        || text.contains("a turn the agent ran after the prompt failed")
        || text.contains("a turn the agent ran after the prompt stopped at its output limit")
}

/// The post-turn exit line from Grok's stderr or from a mapped error, if that is what ended the run.
pub fn post_turn_warning(stderr: &str, error: Option<&str>) -> Option<String> {
    error
        .filter(|e| is_post_turn_exit(e))
        .or_else(|| stderr.lines().rev().map(str::trim).find(|l| is_post_turn_exit(l)))
        .map(|line| line.trim().trim_start_matches("Error: ").trim().to_owned())
        .filter(|line| !line.is_empty())
}

/// Chat warning for a recovered post-turn exit.
pub fn post_turn_notice(message: &str) -> String {
    if message.contains("the wait for background work ran out after") || message.contains("the exit could not stop its background work") {
        format!("Grok stopped background work that was still running. The answer is kept. {message}")
    } else {
        format!("Grok ended after a later turn did not finish. The earlier answer is kept. {message}")
    }
}

/// True when the finished answer can be kept: the wait line is on stderr or in the mapped error,
/// and any mapped error is that wait line or Grok's generic exit text.
pub fn can_keep_answer(stderr: &str, error: Option<&str>) -> bool {
    post_turn_warning(stderr, error).is_some()
        && error.is_none_or(|e| {
            let e = e.trim();
            e.is_empty() || is_post_turn_exit(e) || e == "Grok CLI returned an error" || e == "Grok CLI error"
        })
}

/// Seconds Grok may wait for background work after the latest turn. The CLI default is 600.
const BACKGROUND_WAIT_SECS: &str = "21600";

const PERMISSION_MODES: &[&str] = &["default", "acceptEdits", "auto", "dontAsk", "bypassPermissions", "plan"];
const MAX_TOOL_OUTPUT: usize = 120_000;
const MAX_RECORD_OUTPUT: usize = 20_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Params {
    pub prompt: String,
    pub task_id: String,
    /// Absolute path of the `grok` executable.
    pub cli_path: PathBuf,
    #[serde(default)]
    pub model: Option<String>,
    /// Grok session UUID to resume (`sessionId` returned by an earlier run).
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub chat_mode: Option<String>,
    /// `default`, `acceptEdits`, `auto`, `dontAsk`, `bypassPermissions`, or `plan`.
    #[serde(default = "default_permission_mode")]
    pub permission_mode: String,
    /// `--always-approve`: auto-approve all tool executions.
    #[serde(default)]
    pub always_approve: bool,
    /// `--sandbox enabled|disabled`.
    #[serde(default = "yes")]
    pub sandbox: bool,
    #[serde(default)]
    pub effort: Option<crate::provider::types::Effort>,
    /// Images attached to the prompt; passed via `--prompt-json` content blocks.
    #[serde(default)]
    pub images: Vec<crate::provider::types::ImageInput>,
    /// `task-x.agent.denyTools`. A non-empty list turns off `bypassPermissions` and `--always-approve`.
    #[serde(default)]
    pub deny_tools: Vec<String>,
    /// `task-x.agent.allowTools`. Grok owns its approvals, so this list cannot skip a prompt.
    /// A non-empty `denyTools` still turns bypass and always-approve off.
    #[serde(default)]
    #[expect(dead_code, reason = "Grok owns approvals; allowTools is accepted from the client")]
    pub allow_tools: Vec<String>,
}

fn default_permission_mode() -> String {
    "acceptEdits".into()
}

fn yes() -> bool {
    true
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

/// Builds the `grok` headless argument list.
fn args(p: &Params, prompt_file: Option<&Path>, prompt_json: Option<&str>) -> Vec<String> {
    let mut a = vec![
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--include-partial-messages".to_owned(),
        "--background-wait-timeout".to_owned(),
        BACKGROUND_WAIT_SECS.to_owned(),
    ];
    if let Some(m) = p.model.as_deref().filter(|m| safe_arg(m) && *m != "default") {
        a.push("-m".into());
        a.push(m.to_owned());
    }
    if let Some(sid) = p.session_id.as_deref().filter(|s| safe_arg(s)) {
        a.push("--resume".into());
        a.push(sid.to_owned());
    }
    if let Some(e) = p.effort {
        a.push("--reasoning-effort".into());
        a.push(effort_value(e).into());
    }
    let read_only = p.chat_mode.as_deref().is_some_and(|m| m != "agent");
    let bypass = p.always_approve && p.deny_tools.is_empty();
    let perm = if read_only {
        "plan"
    } else if bypass {
        "bypassPermissions"
    } else if PERMISSION_MODES.contains(&p.permission_mode.as_str()) && p.permission_mode != "bypassPermissions" {
        p.permission_mode.as_str()
    } else if p.permission_mode == "bypassPermissions" && p.deny_tools.is_empty() {
        "bypassPermissions"
    } else {
        "acceptEdits"
    };
    a.push("--permission-mode".into());
    a.push(perm.into());
    if bypass && !read_only {
        a.push("--always-approve".into());
    }
    if !bypass || read_only {
        a.push("--sandbox".into());
        a.push(if p.sandbox { "enabled" } else { "disabled" }.into());
    }
    if let Some(json_str) = prompt_json {
        a.push("--prompt-json".into());
        a.push(json_str.to_owned());
    } else if let Some(path) = prompt_file {
        a.push("--prompt-file".into());
        a.push(path.to_string_lossy().into_owned());
    }
    a
}

struct TempPromptFile(PathBuf);

impl Drop for TempPromptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_prompt_file(task_id: &str, text: &str) -> Result<TempPromptFile, String> {
    let safe_id: String = task_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    let path = std::env::temp_dir().join(format!("task-x-grok-{}-{}.txt", std::process::id(), safe_id));
    std::fs::write(&path, text).map_err(|e| format!("could not write prompt file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(TempPromptFile(path))
}

fn build_prompt_json(text: &str, images: &[crate::provider::types::ImageInput]) -> String {
    let mut blocks = Vec::with_capacity(images.len() + 1);
    if !text.is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }
    for img in images.iter().take(4) {
        blocks.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.media_type,
                "data": img.data,
            }
        }));
    }
    Value::Array(blocks).to_string()
}

fn normalize_tool_name(raw: &str) -> String {
    match raw {
        "readToolCall" | "read_file" | "Read" => "read_file".into(),
        "editToolCall" | "strReplaceToolCall" | "edit_file" | "Edit" => "edit_file".into(),
        "writeToolCall" | "create_file" | "Write" => "create_file".into(),
        "deleteToolCall" | "delete_file" => "delete_file".into(),
        "shellToolCall" | "bashToolCall" | "terminalToolCall" | "run_command" | "bash" | "Bash" | "shell" => "run_command".into(),
        "grepToolCall" | "rg" | "grep" | "Grep" => "search_regex".into(),
        "globToolCall" | "glob" | "Glob" => "find_files".into(),
        "lsToolCall" | "list_dir" | "LS" => "list_files".into(),
        "webSearchToolCall" | "web_search" => "web_search".into(),
        "webFetchToolCall" | "web_fetch" => "web_fetch".into(),
        other => other.strip_suffix("ToolCall").unwrap_or(other).to_owned(),
    }
}

fn extract_tool_info(tc: &Value) -> (String, Value, Option<(bool, String)>) {
    let Some(obj) = tc.as_object() else {
        return ("tool".into(), json!({}), None);
    };
    if let Some(f) = obj.get("function").and_then(Value::as_object) {
        let name = normalize_tool_name(f.get("name").and_then(Value::as_str).unwrap_or("tool"));
        let input = match f.get("arguments") {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({ "raw": s })),
            Some(v) => v.clone(),
            None => json!({}),
        };
        let res = f.get("result").map(format_tool_result);
        return (name, input, res);
    }
    for (k, v) in obj {
        if k == "startedAtMs" || k == "completedAtMs" {
            continue;
        }
        if let Some(inner) = v.as_object() {
            let name = normalize_tool_name(k);
            let input = inner.get("args").cloned().unwrap_or_else(|| json!({}));
            let res = inner.get("result").map(format_tool_result);
            return (name, input, res);
        }
    }
    ("tool".into(), json!({}), None)
}

fn format_tool_result(res: &Value) -> (bool, String) {
    if let Some(err) = res.get("error").or_else(|| res.get("rejected")) {
        let msg = err.as_str().map(str::to_owned).unwrap_or_else(|| err.to_string());
        return (false, msg);
    }
    if let Some(ok) = res.get("success") {
        if let Some(s) = ok.as_str() {
            return (true, s.to_owned());
        }
        if let Some(s) = ok.get("content").and_then(Value::as_str) {
            return (true, s.to_owned());
        }
        if let Some(s) = ok.get("Content").and_then(|c| c.get("content")).and_then(Value::as_str) {
            return (true, s.to_owned());
        }
        if let Some(s) = ok.get("stdout").and_then(Value::as_str) {
            let stderr = ok.get("stderr").and_then(Value::as_str).unwrap_or_default();
            let combined = if stderr.is_empty() { s.to_owned() } else { format!("{s}\n{stderr}") };
            let code = ok.get("exitCode").or_else(|| ok.get("exit_code")).and_then(Value::as_i64);
            return (code.is_none_or(|c| c == 0), combined);
        }
        return (true, ok.to_string());
    }
    (true, res.to_string())
}

fn extract_subagent_result(tc: &Value) -> (bool, String, Option<String>, Option<String>) {
    let res = tc.get("function").and_then(|f| f.get("result")).or_else(|| {
        tc.as_object().and_then(|o| {
            o.iter().find(|(k, v)| *k != "startedAtMs" && *k != "completedAtMs" && v.is_object()).and_then(|(_, v)| v.get("result"))
        })
    });
    let Some(res) = res else {
        return (true, String::new(), None, None);
    };
    if let Some(err) = res.get("error").or_else(|| res.get("rejected")) {
        let msg = err.get("error").and_then(Value::as_str).or_else(|| err.as_str()).map(str::to_owned).unwrap_or_else(|| err.to_string());
        return (false, String::new(), Some(msg), None);
    }
    if let Some(ok) = res.get("success") {
        let output = ok
            .get("output")
            .and_then(Value::as_str)
            .or_else(|| ok.get("content").and_then(Value::as_str))
            .or_else(|| ok.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| ok.to_string());
        let worktree = ok.get("worktree_path").and_then(Value::as_str).map(str::to_owned);
        return (true, output, None, worktree);
    }
    (true, res.to_string(), None, None)
}

#[derive(Default)]
struct Mapper {
    session_id: Option<String>,
    model: String,
    text: String,
    turn_text: String,
    tool_calls: usize,
    iterations: usize,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    cost_usd: Option<f64>,
    error: Option<String>,
    started_tools: HashMap<String, String>,
    subagents: SubagentTracker,
    transcript: Vec<Message>,
}

impl Mapper {
    fn flush_turn_text(&mut self, out: &mut Vec<Value>) {
        if self.turn_text.is_empty() {
            return;
        }
        let finished = std::mem::take(&mut self.turn_text);
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(&finished);
        out.push(json!({ "type": "assistantMessage", "text": finished, "toolCalls": 0 }));
        self.transcript.push(Message { role: Role::Assistant, content: vec![ContentPart::Text { text: finished }] });
    }

    fn feed(&mut self, v: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
            self.session_id = Some(sid.to_owned());
        }
        match v["type"].as_str().unwrap_or_default() {
            "system" => {
                if let Some(m) = v["model"].as_str().filter(|s| !s.is_empty()) {
                    self.model = m.to_owned();
                }
                if v["subtype"].as_str() == Some("init") && self.iterations == 0 {
                    self.iterations = 1;
                    out.push(json!({ "type": "iteration", "n": 1 }));
                }
            }
            "thinking" => {
                if v["subtype"].as_str() == Some("delta")
                    && let Some(t) = v["text"].as_str()
                    && !t.is_empty()
                {
                    if !self.turn_text.is_empty() {
                        self.flush_turn_text(&mut out);
                    }
                    out.push(json!({ "type": "thinkingDelta", "text": t }));
                }
            }
            "assistant" => {
                if let Some(parts) = v["message"]["content"].as_array() {
                    let mut combined = String::new();
                    for part in parts {
                        if part["type"].as_str() == Some("text")
                            && let Some(t) = part["text"].as_str()
                        {
                            combined.push_str(t);
                        }
                    }
                    if !combined.is_empty() {
                        if !self.turn_text.is_empty() && combined == self.turn_text {
                            // Final flush of already-streamed partial deltas.
                        } else if !self.turn_text.is_empty()
                            && combined.starts_with(&self.turn_text)
                            && combined.len() > self.turn_text.len()
                        {
                            let delta = &combined[self.turn_text.len()..];
                            out.push(json!({ "type": "delta", "text": delta }));
                            self.turn_text = combined;
                        } else {
                            out.push(json!({ "type": "delta", "text": combined }));
                            self.turn_text.push_str(&combined);
                        }
                    }
                }
            }
            "tool_call" => {
                self.flush_turn_text(&mut out);
                let call_id = v["call_id"].as_str().unwrap_or_default().to_owned();
                let (name, input, result) = extract_tool_info(&v["tool_call"]);
                let is_sub = is_subagent_tool(&name) || self.subagents.contains(&call_id);
                match v["subtype"].as_str().unwrap_or_default() {
                    "started" => {
                        self.tool_calls += 1;
                        if is_sub {
                            out.push(self.subagents.start(&call_id, KIND, &input, &self.model));
                        } else {
                            self.started_tools.insert(call_id.clone(), name.clone());
                            out.push(json!({
                                "type": "toolStarted",
                                "callId": call_id,
                                "tool": name,
                                "input": input,
                            }));
                        }
                    }
                    "completed" => {
                        if is_sub {
                            if !self.subagents.contains(&call_id) {
                                self.tool_calls += 1;
                                out.push(self.subagents.start(&call_id, KIND, &input, &self.model));
                            }
                            let (ok, output, err, worktree) = extract_subagent_result(&v["tool_call"]);
                            out.extend(self.subagents.finish(&call_id, ok, &output, err.clone(), worktree));
                            let rec_out = if !output.is_empty() { output } else { err.unwrap_or_default() };
                            if !rec_out.is_empty() {
                                self.transcript.push(Message {
                                    role: Role::User,
                                    content: vec![ContentPart::ToolResult {
                                        tool_use_id: call_id,
                                        tool_name: Some(name),
                                        content: clip(&rec_out, MAX_RECORD_OUTPUT),
                                        is_error: !ok,
                                    }],
                                });
                            }
                        } else {
                            let tool_name = self.started_tools.remove(&call_id).unwrap_or_else(|| {
                                self.tool_calls += 1;
                                out.push(json!({
                                    "type": "toolStarted",
                                    "callId": call_id,
                                    "tool": name,
                                    "input": input,
                                }));
                                name
                            });
                            let (ok, raw_out) = result.unwrap_or((true, String::new()));
                            let clipped = clip(&raw_out, MAX_TOOL_OUTPUT);
                            out.push(json!({
                                "type": "toolFinished",
                                "callId": call_id,
                                "tool": tool_name,
                                "ok": ok,
                                "output": clipped,
                            }));
                            if !raw_out.is_empty() {
                                self.transcript.push(Message {
                                    role: Role::User,
                                    content: vec![ContentPart::ToolResult {
                                        tool_use_id: call_id,
                                        tool_name: Some(tool_name),
                                        content: clip(&raw_out, MAX_RECORD_OUTPUT),
                                        is_error: !ok,
                                    }],
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            "result" => {
                self.flush_turn_text(&mut out);
                let is_err = v["is_error"].as_bool().unwrap_or(false) || v["subtype"].as_str() == Some("error");
                out.extend(self.subagents.close_open(if is_err { "failed" } else { "completed" }));
                let u = &v["usage"];
                self.input_tokens = u["inputTokens"].as_u64().or_else(|| u["input_tokens"].as_u64()).unwrap_or(self.input_tokens);
                self.output_tokens = u["outputTokens"].as_u64().or_else(|| u["output_tokens"].as_u64()).unwrap_or(self.output_tokens);
                self.cache_read_tokens =
                    u["cacheReadTokens"].as_u64().or_else(|| u["cache_read_input_tokens"].as_u64()).unwrap_or(self.cache_read_tokens);
                self.cache_write_tokens =
                    u["cacheWriteTokens"].as_u64().or_else(|| u["cache_creation_input_tokens"].as_u64()).unwrap_or(self.cache_write_tokens);
                if let Some(c) = v["total_cost_usd"].as_f64().or_else(|| v["cost_usd"].as_f64()) {
                    self.cost_usd = Some(c);
                }
                out.push(json!({
                    "type": "usage",
                    "usage": {
                        "inputTokens": self.input_tokens,
                        "outputTokens": self.output_tokens,
                        "cacheReadTokens": self.cache_read_tokens,
                        "cacheWriteTokens": self.cache_write_tokens,
                    },
                    "costUsd": self.cost_usd.unwrap_or(0.0),
                }));
                if is_err {
                    let msg = v["result"].as_str().or_else(|| v["error"].as_str()).unwrap_or("Grok CLI returned an error").to_owned();
                    self.error = Some(msg.clone());
                    if !is_post_turn_exit(&msg) {
                        out.push(json!({ "type": "error", "error": { "kind": "server", "message": msg } }));
                    }
                } else if self.text.is_empty()
                    && let Some(res_text) = v["result"].as_str().filter(|s| !s.is_empty())
                {
                    self.text = res_text.to_owned();
                    out.push(json!({ "type": "delta", "text": res_text }));
                    out.push(json!({ "type": "assistantMessage", "text": res_text, "toolCalls": 0 }));
                    self.transcript.push(Message { role: Role::Assistant, content: vec![ContentPart::Text { text: res_text.to_owned() }] });
                }
            }
            "error" => {
                let msg = v["message"].as_str().or_else(|| v["error"].as_str()).unwrap_or("Grok CLI error").to_owned();
                self.error = Some(msg.clone());
                if !is_post_turn_exit(&msg) {
                    out.push(json!({ "type": "error", "error": { "kind": "server", "message": msg } }));
                }
            }
            _ => {}
        }
        out
    }
}

impl StreamingCliDriver for Mapper {
    fn feed(&mut self, v: &Value) -> Vec<Value> {
        Mapper::feed(self, v)
    }

    fn close_open(&mut self, status: &str) -> Vec<Value> {
        let mut out = Vec::new();
        let ok = status == "completed";
        for (call_id, tool) in self.started_tools.drain() {
            out.push(json!({
                "type": "toolFinished",
                "callId": call_id,
                "tool": tool,
                "ok": ok,
                "output": "",
            }));
        }
        out.extend(self.subagents.close_open(status));
        out
    }

    fn finish(mut self) -> DriverOutcome {
        // A wait timeout can end the process before a `result` line flushes the streamed answer.
        self.flush_turn_text(&mut Vec::new());
        DriverOutcome {
            text: self.text,
            session_id: self.session_id,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            cost_usd: self.cost_usd,
            iterations: self.iterations,
            tool_calls: self.tool_calls,
            error: self.error,
            transcript: self.transcript,
        }
    }
}

pub async fn run(host: Host, p: Params, cancel: CancellationToken) -> Result<Value, String> {
    if p.prompt.trim().is_empty() && p.images.is_empty() {
        return Err("prompt is empty".into());
    }
    let mut prefix = crate::cli_common::instruction_note(&host, &["CLAUDE.md", "AGENTS.md"]);
    prefix.push_str(&crate::cli_common::repo_context(&host, &p.prompt, p.session_id.is_some(), 2_500));
    let full_prompt = format!("{prefix}{}", p.prompt);

    let (_prompt_file, prompt_json) = if p.images.is_empty() {
        (Some(write_prompt_file(&p.task_id, &full_prompt)?), None)
    } else {
        (None, Some(build_prompt_json(&full_prompt, &p.images)))
    };
    let cli_args = args(&p, _prompt_file.as_ref().map(|f| f.0.as_path()), prompt_json.as_deref());

    let spec = StreamingCliSpec {
        kind: KIND,
        label: "Grok CLI",
        tool_source: "grok_cli",
        task_id: p.task_id,
        prompt: p.prompt,
        chat_mode: p.chat_mode,
        cli_path: p.cli_path,
        args: cli_args,
        stdin_bytes: None,
    };
    let mut driver = Some(Mapper { session_id: p.session_id, ..Default::default() });
    run_streaming_cli(host, spec, &mut driver, cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_params() -> Params {
        Params {
            prompt: "fix bug".into(),
            task_id: "t1".into(),
            cli_path: PathBuf::from("/usr/local/bin/grok"),
            model: Some("grok-4.7".into()),
            session_id: None,
            chat_mode: Some("agent".into()),
            permission_mode: "acceptEdits".into(),
            always_approve: false,
            sandbox: true,
            effort: Some(crate::provider::types::Effort::High),
            images: Vec::new(),
            deny_tools: Vec::new(),
            allow_tools: Vec::new(),
        }
    }

    #[test]
    fn builds_headless_and_resume_args() {
        let p = sample_params();
        let a = args(&p, Some(Path::new("/tmp/p.txt")), None);
        assert_eq!(
            a,
            vec![
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--background-wait-timeout",
                "21600",
                "-m",
                "grok-4.7",
                "--reasoning-effort",
                "high",
                "--permission-mode",
                "acceptEdits",
                "--sandbox",
                "enabled",
                "--prompt-file",
                "/tmp/p.txt",
            ]
        );

        let mut p2 = sample_params();
        p2.session_id = Some("6a533c6b-ad05-4927-bbd9-7fec530eb443".into());
        p2.always_approve = true;
        let a2 = args(&p2, Some(Path::new("/tmp/p.txt")), None);
        assert!(a2.contains(&"--resume".to_owned()));
        assert!(a2.contains(&"--always-approve".to_owned()));
        assert!(a2.contains(&"bypassPermissions".to_owned()));
        p2.deny_tools = vec!["run_command".into()];
        let a_deny = args(&p2, Some(Path::new("/tmp/p.txt")), None);
        assert!(
            !a_deny.contains(&"--always-approve".to_owned()) && !a_deny.contains(&"bypassPermissions".to_owned()),
            "denyTools keeps approvals"
        );

        let mut p3 = sample_params();
        p3.chat_mode = Some("ask".into());
        p3.always_approve = true;
        let a3 = args(&p3, Some(Path::new("/tmp/p.txt")), None);
        assert!(a3.contains(&"plan".to_owned()));
        assert!(!a3.contains(&"--always-approve".to_owned()));
    }

    #[test]
    fn background_wait_timeout_is_recognized() {
        let line = "Error: the wait for background work ran out after 600s and exit stopped 1 background task (199500), and a turn the agent ran after the prompt was still running, which exit stops unless the run shares Grok's background service with other windows. Pass --background-wait-timeout <secs> to wait longer, or --no-wait-for-background to exit as soon as the prompt's turn ends";
        let plural = "the wait for background work ran out after 600s and exit stopped 2 background tasks (11, 12). Pass --background-wait-timeout <secs> to wait longer, or --no-wait-for-background to exit as soon as the prompt's turn ends";
        let stuck = "the wait for background work ran out after 30s and the exit could not stop its background work: still running";
        let later = "a turn the agent ran after the prompt failed: model overloaded";
        let cut = "a turn the agent ran after the prompt stopped at its output limit, so its reply is cut short";
        assert!(
            is_post_turn_exit(line)
                && is_post_turn_exit(plural)
                && is_post_turn_exit(stuck)
                && is_post_turn_exit(later)
                && is_post_turn_exit(cut)
        );
        assert!(!is_post_turn_exit("Grok CLI returned an error"));
        let warning = post_turn_warning(&format!("note\n{line}\n"), None).unwrap();
        assert!(warning.starts_with("the wait for background work ran out after 600s"), "{warning}");
        assert_eq!(post_turn_warning("", Some(line)).as_deref(), Some(warning.as_str()));
        assert!(post_turn_notice(&warning).contains("background work"));
        assert!(post_turn_notice(later).contains("later turn"));
        assert!(can_keep_answer(&format!("{line}\n"), None));
        assert!(can_keep_answer(&format!("{line}\n"), Some("Grok CLI returned an error")));
        assert!(!can_keep_answer(&format!("{line}\n"), Some("model overloaded")));
        let mut streamed = Mapper::default();
        streamed.feed(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "kept" }] } }));
        assert_eq!(streamed.finish().text, "kept", "an unfinished stream still keeps the answer");
        let mut m = Mapper::default();
        m.feed(&json!({ "type": "result", "subtype": "success", "is_error": false, "result": "done" }));
        let evs = m.feed(&json!({ "type": "error", "message": line }));
        assert!(evs.is_empty(), "the wait timeout is not a chat error: {evs:?}");
        assert!(m.error.as_deref().is_some_and(is_post_turn_exit));
        assert_eq!(m.text, "done");
        let evs = m.feed(&json!({ "type": "result", "subtype": "error", "is_error": true, "result": later }));
        assert!(evs.iter().all(|e| e["type"] != "error"), "a later-turn failure is not a chat error: {evs:?}");
    }

    #[test]
    fn maps_stream_json_events_without_duplicating_deltas() {
        let mut m = Mapper::default();
        let evs = m.feed(&json!({ "type": "system", "subtype": "init", "session_id": "s-1", "model": "grok-4.7" }));
        assert_eq!(m.session_id.as_deref(), Some("s-1"));
        assert_eq!(evs[0]["type"], "iteration");

        let evs = m.feed(&json!({ "type": "thinking", "subtype": "delta", "text": "plan" }));
        assert_eq!(evs[0]["type"], "thinkingDelta");
        assert_eq!(evs[0]["text"], "plan");

        let d1 =
            m.feed(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "Hel" }] } }));
        let d2 = m.feed(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "lo" }] } }));
        let flush =
            m.feed(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "Hello" }] } }));
        assert_eq!(d1[0]["text"], "Hel");
        assert_eq!(d2[0]["text"], "lo");
        assert!(flush.is_empty());

        let t1 = m.feed(&json!({
            "type": "tool_call",
            "subtype": "started",
            "call_id": "c1",
            "tool_call": { "readToolCall": { "args": { "path": "Makefile" } } }
        }));
        assert_eq!(t1[0]["type"], "assistantMessage");
        assert_eq!(t1[1]["type"], "toolStarted");
        assert_eq!(t1[1]["tool"], "read_file");

        let t2 = m.feed(&json!({
            "type": "tool_call",
            "subtype": "completed",
            "call_id": "c1",
            "tool_call": { "readToolCall": { "args": { "path": "Makefile" }, "result": { "success": { "content": "RUNTIME := runtime" } } } }
        }));
        assert_eq!(t2[0]["type"], "toolFinished");
        assert_eq!(t2[0]["ok"], true);
        assert_eq!(t2[0]["output"], "RUNTIME := runtime");

        let r = m.feed(&json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": "Hello",
            "usage": { "inputTokens": 100, "outputTokens": 20, "cacheReadTokens": 10, "cacheWriteTokens": 0 }
        }));
        assert_eq!(r[0]["type"], "usage");
        assert_eq!(m.input_tokens, 100);
        assert_eq!(m.output_tokens, 20);
        assert_eq!(m.cache_read_tokens, 10);
        assert_eq!(m.tool_calls, 1);
    }

    #[test]
    fn maps_spawn_subagent_into_subagent_viewer_events() {
        let mut m = Mapper::default();
        m.feed(&json!({ "type": "system", "subtype": "init", "session_id": "s-2", "model": "grok-4.7" }));

        let start = m.feed(&json!({
            "type": "tool_call",
            "subtype": "started",
            "call_id": "sub-1",
            "tool_call": {
                "function": {
                    "name": "spawn_subagent",
                    "arguments": r#"{"description":"Explore tests","prompt":"List test files","subagent_type":"explore"}"#
                }
            }
        }));
        assert_eq!(start.len(), 1);
        assert_eq!(start[0]["type"], "subagentStarted");
        assert_eq!(start[0]["taskId"], "sub-1");
        assert_eq!(start[0]["name"], "Explore tests");
        assert_eq!(start[0]["role"], "research");
        assert_eq!(start[0]["kind"], "grok");
        assert_eq!(start[0]["model"], "grok-4.7");

        let done = m.feed(&json!({
            "type": "tool_call",
            "subtype": "completed",
            "call_id": "sub-1",
            "tool_call": {
                "function": {
                    "name": "spawn_subagent",
                    "arguments": r#"{"description":"Explore tests","prompt":"List test files"}"#,
                    "result": {
                        "success": {
                            "type": "SubagentCompleted",
                            "output": "Found 12 tests",
                            "worktree_path": null
                        }
                    }
                }
            }
        }));
        assert_eq!(done.len(), 2);
        assert_eq!(done[0]["type"], "subagent");
        assert_eq!(done[0]["event"]["type"], "textDelta");
        assert_eq!(done[0]["event"]["text"], "Found 12 tests");
        assert_eq!(done[1]["type"], "subagentFinished");
        assert_eq!(done[1]["status"], "completed");
    }
}
