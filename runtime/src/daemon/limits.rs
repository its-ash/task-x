use crate::rpc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

use super::Shared;

pub const POLL_INTERVAL_MS: u64 = 5 * 60_000;
const ALLOWED_ENGINES: &[&str] = &["claudeCode", "antigravity", "codex", "grok"];

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub updated_ms: u64,
}

#[derive(Default)]
pub struct CliLimits {
    pub engines: HashMap<String, PathBuf>,
    pub entries: HashMap<String, LimitEntry>,
    pub inflight: HashSet<String>,
    pub path: PathBuf,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl CliLimits {
    pub fn load(path: PathBuf) -> Self {
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<String, LimitEntry>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(k, _)| ALLOWED_ENGINES.contains(&k.as_str()))
            .collect();
        Self { engines: HashMap::new(), entries, inflight: HashSet::new(), path }
    }

    pub fn save(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let Ok(bytes) = serde_json::to_vec(&self.entries) else { return };
        let tmp = self.path.with_extension("limits.tmp");
        if let Ok(mut f) = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)
            && std::io::Write::write_all(&mut f, &bytes).is_ok()
        {
            let _ = fs::rename(&tmp, &self.path);
        }
    }

    pub fn snapshot(&self) -> Value {
        let filtered: HashMap<&String, &LimitEntry> = self
            .entries
            .iter()
            .filter(|(k, _)| self.engines.is_empty() || self.engines.contains_key(*k))
            .collect();
        json!({ "entries": filtered })
    }
}

pub fn configure(shared: &Shared, p: &Value) -> Option<Value> {
    let map = p.get("engines")?.as_object()?;
    let mut next = HashMap::new();
    for (k, v) in map {
        if !ALLOWED_ENGINES.contains(&k.as_str()) {
            continue;
        }
        if let Some(s) = v.as_str() {
            let pb = PathBuf::from(s);
            if pb.is_absolute() && pb.is_file() {
                next.insert(k.clone(), pb);
            }
        }
    }
    let snap = {
        let mut st = shared.lock().unwrap();
        st.cli_limits.engines = next;
        st.cli_limits.snapshot()
    };
    poll_due(shared, false, None);
    Some(snap)
}

pub fn poll_due(shared: &Shared, force: bool, only_engine: Option<&str>) {
    let now = now_ms();
    let jobs: Vec<(String, PathBuf)> = {
        let mut st = shared.lock().unwrap();
        let candidates: Vec<(String, PathBuf)> = st
            .cli_limits
            .engines
            .iter()
            .filter(|(eng, _)| only_engine.is_none_or(|target| target == eng.as_str()))
            .filter(|(eng, _)| !st.cli_limits.inflight.contains(*eng))
            .filter(|(eng, _)| {
                force
                    || st
                        .cli_limits
                        .entries
                        .get(*eng)
                        .is_none_or(|e| e.data.is_none() || now.saturating_sub(e.updated_ms) >= POLL_INTERVAL_MS)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (eng, _) in &candidates {
            st.cli_limits.inflight.insert(eng.clone());
        }
        candidates
    };

    for (engine, cli_path) in jobs {
        let shared = shared.clone();
        tokio::spawn(async move {
            let res = fetch_engine_limits(&engine, &cli_path).await;
            let mut st = shared.lock().unwrap();
            st.cli_limits.inflight.remove(&engine);
            let prev = st.cli_limits.entries.get(&engine).and_then(|e| e.data.clone());
            let entry = match res {
                Ok(data) => LimitEntry { data: Some(data), error: None, updated_ms: now_ms() },
                Err(err) => LimitEntry { data: prev, error: Some(err), updated_ms: now_ms() },
            };
            st.cli_limits.entries.insert(engine, entry);
            st.cli_limits.save();
            if st.cli_limits.engines.is_empty() {
                return;
            }
            let payload = st.cli_limits.snapshot();
            let note = rpc::notification("limits/changed", payload);
            for client in st.clients.values() {
                let _ = client.tx.try_send(note.clone());
            }
        });
    }
}

async fn fetch_engine_limits(engine: &str, cli_path: &Path) -> Result<Value, String> {
    match engine {
        "antigravity" => crate::agy_cli::usage(crate::agy_cli::QueryParams { cli_path: cli_path.to_path_buf() }, None).await,
        "claudeCode" => fetch_claude_limits(cli_path).await,
        "codex" => fetch_codex_limits(cli_path).await,
        "grok" => fetch_grok_limits(cli_path).await,
        _ => Err("unsupported CLI engine".into()),
    }
}

async fn fetch_claude_limits(cli_path: &Path) -> Result<Value, String> {
    let mut cmd = Command::new(cli_path);
    cmd.args(["-p", "/usage", "--output-format", "stream-json", "--verbose", "--no-session-persistence"])
        .env("TASK_X_TOOLS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "Timed out reading Claude limits.".to_owned())?
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_claude_usage_report(&stdout).ok_or_else(|| "No rate limits returned by Claude CLI.".into())
}

pub fn parse_claude_usage_report(stdout: &str) -> Option<Value> {
    for line in stdout.lines() {
        let t = line.trim();
        if !t.starts_with('{') || !t.contains("usage_report") {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(t) else { continue };
        let Some(raw) = parsed.pointer("/usage_report/rate_limits/limits").and_then(Value::as_array) else { continue };
        let mut out = serde_json::Map::new();
        for l in raw {
            let Some(percent) = l.get("percent").and_then(Value::as_f64).filter(|n| n.is_finite()) else { continue };
            let pct = percent.clamp(0.0, 100.0);
            let scope = l
                .pointer("/scope/model/display_name")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join("_"))
                .filter(|s| !s.is_empty());
            let kind = l.get("kind").and_then(Value::as_str).unwrap_or("");
            let group = l.get("group").and_then(Value::as_str).unwrap_or("");
            let key = if kind == "session" || group == "session" {
                "five_hour".to_owned()
            } else if kind == "weekly_all" {
                "seven_day".to_owned()
            } else if kind == "weekly_scoped"
                && let Some(sc) = scope
            {
                format!("seven_day_{sc}")
            } else if !kind.is_empty() {
                kind.to_owned()
            } else if !group.is_empty() {
                group.to_owned()
            } else {
                "limit".to_owned()
            };
            let mut info = serde_json::Map::new();
            info.insert("rateLimitType".into(), json!(key));
            info.insert("status".into(), json!(if pct >= 100.0 { "rejected" } else { "allowed" }));
            info.insert("utilization".into(), json!(pct / 100.0));
            if let Some(r) = l.get("resets_at").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                info.insert("resetsAt".into(), json!(r));
            }
            out.insert(key, Value::Object(info));
        }
        if !out.is_empty() {
            return Some(Value::Object(out));
        }
    }
    None
}

async fn fetch_codex_limits(cli_path: &Path) -> Result<Value, String> {
    let mut cmd = Command::new(cli_path);
    cmd.arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or_else(|| "Codex stdin unavailable".to_owned())?;
    let stdout = child.stdout.take().ok_or_else(|| "Codex stdout unavailable".to_owned())?;
    let payload = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"task-x","version":"0.1.0"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"account/rateLimits/read","params":{}}"#,
        "\n"
    );
    let io_task = async move {
        stdin.write_all(payload.as_bytes()).await.map_err(|e| e.to_string())?;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(trimmed) else { continue };
            if msg.get("id").and_then(Value::as_i64) != Some(2) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                let text = err.get("message").and_then(Value::as_str).unwrap_or("Codex rate-limit query failed.");
                return Err(text.to_owned());
            }
            return msg.get("result").cloned().ok_or_else(|| "No rate limits returned by Codex CLI.".to_owned());
        }
        Err("Codex app-server exited before returning limits.".to_owned())
    };
    let res = tokio::time::timeout(Duration::from_secs(15), io_task)
        .await
        .map_err(|_| "Timed out reading Codex limits.".to_owned())?;
    let _ = child.kill().await;
    res
}

async fn fetch_grok_limits(cli_path: &Path) -> Result<Value, String> {
    let mut cmd = Command::new(cli_path);
    cmd.args(["usage", "--json"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "Timed out reading Grok limits.".to_owned())?
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let trimmed = stdout.trim();
    let start = trimmed.find('{').ok_or_else(|| "No usage data returned by Grok CLI.".to_owned())?;
    let end = trimmed.rfind('}').filter(|&e| e > start).ok_or_else(|| "No usage data returned by Grok CLI.".to_owned())?;
    serde_json::from_str::<Value>(&trimmed[start..=end]).map_err(|_| "Invalid usage JSON from Grok CLI.".to_owned())
}

pub async fn fetch_grok_models(cli_path: &Path) -> Result<Value, String> {
    if !cli_path.is_absolute() {
        return Err("cliPath must be an absolute path".into());
    }
    let mut cmd = Command::new(cli_path);
    cmd.arg("models").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "Timed out listing Grok models.".to_owned())?
        .map_err(|e| e.to_string())?;
    Ok(json!({ "stdout": String::from_utf8_lossy(&out.stdout) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_usage_report_stream_line() {
        let sample = concat!(
            "noise\n",
            r#"{"type":"system","usage_report":{"rate_limits":{"limits":[{"kind":"session","percent":25,"resets_at":"2026-12-29T18:00:00Z"},{"kind":"weekly_all","percent":40,"resets_at":"2026-12-31T00:00:00Z"},{"kind":"weekly_scoped","percent":100,"scope":{"model":{"display_name":"Claude Opus"}}}]}}}"#,
            "\n"
        );
        let v = parse_claude_usage_report(sample).expect("parsed usage");
        assert_eq!(v["five_hour"]["utilization"], 0.25);
        assert_eq!(v["five_hour"]["status"], "allowed");
        assert_eq!(v["seven_day"]["utilization"], 0.4);
        assert_eq!(v["seven_day_claude_opus"]["status"], "rejected");
    }
}
