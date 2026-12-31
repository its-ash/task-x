use super::*;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Weak};
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

type Gate = tokio::sync::Mutex<()>;
static DIRECTORIES: LazyLock<Mutex<HashMap<PathBuf, Weak<Gate>>>> = LazyLock::new(Mutex::default);
static HEAVY: LazyLock<Arc<Semaphore>> = LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(2, usize::from);
    Arc::new(Semaphore::new((n / 2).clamp(1, 4)))
});
static HISTORY: LazyLock<Mutex<HashMap<u64, Duration>>> = LazyLock::new(Mutex::default);

pub(super) fn key(root: &Path, command: &str) -> u64 {
    tools::fingerprint(&format!("{}\0{command}", root.display()))
}

pub(super) fn remember(key: u64, elapsed: Duration) {
    let mut history = HISTORY.lock().expect("duration history");
    if history.len() >= 512 {
        history.clear();
    }
    history.entry(key).and_modify(|avg| *avg = (*avg * 3 + elapsed) / 4).or_insert(elapsed);
}

pub(super) fn slow(key: u64) -> bool {
    HISTORY.lock().expect("duration history").get(&key).is_some_and(|t| *t >= COMMAND_HANDOFF)
}

pub(super) async fn acquire(dir: PathBuf) -> (OwnedMutexGuard<()>, OwnedSemaphorePermit) {
    let gate = {
        let mut dirs = DIRECTORIES.lock().expect("job directories");
        dirs.retain(|_, g| g.strong_count() > 0);
        dirs.get(&dir).and_then(Weak::upgrade).unwrap_or_else(|| {
            let g = Arc::new(Gate::new(()));
            dirs.insert(dir, Arc::downgrade(&g));
            g
        })
    };
    let guard = gate.lock_owned().await;
    (guard, HEAVY.clone().acquire_owned().await.expect("job slots"))
}

pub(super) fn validation(tool: &str, v: &Value) -> ValidationRun {
    let r = if v["result"].is_object() { &v["result"] } else { v };
    let success = r["success"].as_bool().unwrap_or(false) && r["timedOut"] != true && v["outdated"] != true;
    let command =
        r["argv"].as_array().or(v["command"].as_array()).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
    let summary = if v["outdated"] == true {
        "outdated; rerun after edits".into()
    } else if r["timedOut"] == true {
        "timed out".into()
    } else if let Some(d) = v["diagnostics"].as_array() {
        format!("{} diagnostics", d.len())
    } else if success {
        "passed".into()
    } else {
        format!("failed (exit {})", r["exitCode"])
    };
    ValidationRun { tool: tool.to_owned(), command, success, summary }
}

type Outcome = tokio::sync::watch::Receiver<Option<bool>>;

#[derive(Default)]
pub(super) struct Dependencies(Mutex<HashMap<String, Outcome>>);

impl Dependencies {
    pub(super) fn register(
        &self,
        id: &str,
        input: &mut Value,
    ) -> Result<(Vec<Outcome>, tokio::sync::watch::Sender<Option<bool>>), tools::ToolError> {
        let mut jobs = self.0.lock().expect("dependencies");
        let mut previous = Vec::new();
        if let Some(ids) = input.as_object_mut().and_then(|o| o.remove("dependsOn")) {
            let ids = ids
                .as_array()
                .filter(|ids| ids.len() <= 16)
                .ok_or_else(|| tools::ToolError::invalid("dependsOn expects up to 16 previous job IDs"))?;
            for prior in ids {
                let job = prior
                    .as_str()
                    .filter(|s| *s != id)
                    .and_then(|key| jobs.get(key))
                    .ok_or_else(|| tools::ToolError::invalid("dependsOn must name previous jobs from this run"))?;
                previous.push(job.clone());
            }
        }
        let (tx, rx) = tokio::sync::watch::channel(None);
        jobs.insert(id.to_owned(), rx);
        Ok((previous, tx))
    }
}

pub(super) async fn ready(deps: Vec<Outcome>, stop: &CancellationToken) -> Result<(), tools::ToolError> {
    for mut dep in deps {
        let success = tokio::select! {
            _=stop.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
            result=dep.wait_for(Option::is_some)=>result.is_ok_and(|v|*v==Some(true))
        };
        if !success {
            return Err(tools::ToolError::new(ToolErrorKind::Failed, "Skipped because a required job did not pass"));
        }
    }
    Ok(())
}

pub(super) async fn mcp_read(run: &Run, client: Arc<mcp::Client>, tool: mcp::McpTool, call: &ToolCall) -> tools::ToolResult {
    static SLOTS: Semaphore = Semaphore::const_new(4);
    let stop = run.cancel.child_token();
    let cancels = run.host.tool_cancels.clone();
    let key = format!("{}:{}", run.rec.id, call.id);
    cancels.lock().expect("tool cancels").insert(key.clone(), stop.clone());
    let input = call.input.clone();
    let cancel = stop.clone();
    let mut read = Box::pin(async move {
        let _slot = tokio::select! {
            _=cancel.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
            slot=SLOTS.acquire()=>slot.expect("external read slots")
        };
        client
            .call(&tool, input, &cancel)
            .await
            .map(tools::limit_output)
            .map_err(|e| tools::ToolError::new(if cancel.is_cancelled() { ToolErrorKind::Cancelled } else { ToolErrorKind::Failed }, e))
    });
    let start = Instant::now();
    if let Ok(result) = tokio::time::timeout(COMMAND_HANDOFF, &mut read).await {
        cancels.lock().expect("tool cancels").remove(&key);
        return result;
    }
    let (task, bg, emit, original) = (run.rec.id.clone(), run.background.clone(), run.host.emit.clone(), call.clone());
    let guard = BackgroundJob::start(&bg, format!("MCP read {}", call.name));
    run.emit(json!({"type":"toolBackground","tool":call.name,"callId":call.id,"command":call.name,"state":"running"}));
    tokio::spawn(async move {
        let result = read.await;
        cancels.lock().expect("tool cancels").remove(&key);
        let ok = result.is_ok();
        let state = if stop.is_cancelled() {
            "cancelled"
        } else if ok {
            "finished"
        } else {
            "failed"
        };
        let output = match result {
            Ok(v) => v.to_string(),
            Err(e) => json!({"error":e}).to_string(),
        };
        emit(
            &task,
            json!({"type":"toolFinished","tool":original.name,"callId":original.id,"ok":ok,"background":true,"jobState":state,"durationMs":start.elapsed().as_millis() as u64,"output":truncate(&output,MAX_EVENT_OUTPUT_CHARS)}),
        );
        let report = format!(
            "Background tool {} (call {}) {state}. Tool output:\n{}",
            original.name,
            original.id,
            truncate(&output, MAX_BACKGROUND_REPORT_CHARS)
        );
        bg.finished.lock().expect("finished checks").push((original, ok, None));
        bg.done.lock().expect("background lock").push(report);
        guard.done();
    });
    Ok(
        json!({"jobId":call.id,"background":true,"message":"Read in progress. Continue independent work. The result will arrive automatically."}),
    )
}

pub(super) fn exclusive(cmd: &str) -> bool {
    matches!(cmd.split_whitespace().next(), Some("git" | "rustfmt" | "prettier")) || cmd.starts_with("cargo fmt")
}
pub(super) fn service(cmd: &str) -> bool {
    cmd.split_whitespace().any(|w| matches!(w, "dev" | "serve" | "start" | "watch" | "--watch"))
}
pub(super) fn verification(cmd: &str) -> bool {
    cmd.split_whitespace().any(|w| matches!(w, "build" | "test" | "check" | "lint" | "clippy" | "jest" | "pytest" | "vitest" | "tsc"))
}

pub(super) async fn index_read(def: &'static tools::ToolDef, ctx: Arc<ToolCtx>, input: Value) -> tools::ToolResult {
    static READS: Semaphore = Semaphore::const_new(8);
    let mut retries = 0;
    loop {
        let slot = tokio::select! {
            _=ctx.cancel.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
            slot=READS.acquire()=>slot.expect("read slots")
        };
        let local = Arc::new(ToolCtx {
            cancel: ctx.cancel.child_token(),
            root: ctx.root.clone(),
            workspace: ctx.workspace.clone(),
            seen: ctx.seen.clone(),
            edits: ctx.edits.clone(),
            task_id: ctx.task_id.clone(),
            allow_outside_edit: ctx.allow_outside_edit,
        });
        let result = tools::call(def, local, input.clone()).await;
        drop(slot);
        let Err(e) = &result else { return result };
        let failure = errors::Error { retry_count: retries, ..errors::Error::from_tool(def.name, e) };
        if !failure.is_retryable() {
            return result;
        }
        retries = failure.retry().retry_count;
        tokio::select! {
            _=ctx.cancel.cancelled()=>return Err(tools::ToolError::new(ToolErrorKind::Cancelled,"cancelled")),
            _=tokio::time::sleep(tools::retry_backoff(retries,store::now_ms()))=>{}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn dependencies_only_release_on_success() {
        let deps = Dependencies::default();
        let (_, a) = deps.register("a", &mut json!({})).unwrap();
        let (wait, b) = deps.register("b", &mut json!({"dependsOn":["a"]})).unwrap();
        let (next, _) = deps.register("c", &mut json!({"dependsOn":["b"]})).unwrap();
        assert!(deps.register("d", &mut json!({"dependsOn":["missing"]})).is_err());
        let cancel = CancellationToken::new();
        a.send(Some(true)).unwrap();
        ready(wait, &cancel).await.unwrap();
        b.send(Some(false)).unwrap();
        assert!(ready(next, &cancel).await.is_err());
    }
}
