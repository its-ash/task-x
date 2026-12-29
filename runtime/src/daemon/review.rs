use super::*;
use std::process::Stdio;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub(super) struct Review {
    pub result: Value,
    pub cancel: CancellationToken,
    pub finished: Option<Instant>,
}

pub(super) fn start(state: &mut State, shared: &Shared, id: &str, key: &str, p: &Value) -> Option<Value> {
    let params = p["params"].as_object()?;
    let root = PathBuf::from(p["root"].as_str()?);
    if !root.is_absolute()
        || !root.is_dir()
        || !params.get("prompt")?.is_string()
        || !params.get("provider")?.is_object()
        || key.len() != 64
        || !key.bytes().all(|c| c.is_ascii_hexdigit())
        || state.reviews.contains_key(key)
        || state.reviews.len() >= 64
        || state.jobs.values().filter(|v| *v == "agent").count() >= 4
    {
        return None;
    }
    let cancel = CancellationToken::new();
    let tag = format!("review_{}", &key[..16]);
    state.jobs.insert((tag.clone(), tag.clone()), "agent".to_owned());
    state.reviews.insert(key.to_owned(), Review { result: json!({"status":"running"}), cancel: cancel.clone(), finished: None });
    let link = state.clients.get(id)?.relay.clone();
    let (tx, _rx) = mpsc::channel(1);
    if let Some(ref k) = link {
        let summary = json!({"machineName":p["machine"],"workspaceName":p["name"],"busy":true,"readOnly":true,"runningSubagents":0,"model":p["params"]["provider"]["model"],"tabs":[{"id":"review","title":"Background review","status":"running","active":true}]});
        if let Some(sender) = state.links.get(k) {
            let _ = sender.try_send(json!({"type":"window:open","windowId":tag,"summary":summary}));
        }
        state.clients.insert(tag.clone(), Client { tx, summary: json!({"running":1}), relay: link });
    }
    let project = p["project"].as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or(key).to_owned();
    let (shared, key, p) = (shared.clone(), key.to_owned(), p.clone());
    tokio::spawn(async move {
        let result = tokio::select! {
            _=cancel.cancelled()=>json!({"status":"cancelled"}),
            res=tokio::time::timeout(Duration::from_secs(3600),run(root,p))=>res.ok().and_then(Result::ok).unwrap_or_else(||json!({"status":"failed"})),
        };
        let mut state = shared.lock().unwrap();
        state.jobs.remove(&(tag.clone(), tag.clone()));
        if let Some(u) = result.get("usage").filter(|u| u.is_object()) {
            let usage_path = state.usage_path.clone();
            let rec = json!({
                "run": key,
                "project": project,
                "counts": {
                    "input": u["inputTokens"].as_u64().unwrap_or(0),
                    "output": u["outputTokens"].as_u64().unwrap_or(0),
                    "cached": u["cachedTokens"].as_u64().unwrap_or(0),
                },
            });
            if state.ledger.record(&rec, &usage_path) == Some(true) {
                for client in state.clients.values() {
                    let _ = client.tx.try_send(rpc::notification("usage/changed", json!({})));
                }
            }
        }
        if let Some(review) = state.reviews.get_mut(&key) {
            review.result = result;
            review.finished = Some(Instant::now());
        }
        if let Some(sender) = state.clients.get(&tag).and_then(|c| c.relay.as_ref()).and_then(|link| state.links.get(link)) {
            let _=sender.try_send(json!({"type":"notify","windowId":tag,"kind":"info","title":"Background review ended","body":"Open Background Reviews in task-x to see its status."}));
        }
        state.detach(&tag);
        state.clients.remove(&tag);
    });
    Some(json!(true))
}

async fn run(root: PathBuf, p: Value) -> io::Result<Value> {
    let mut worker = Command::new(std::env::current_exe()?)
        .current_dir(&root)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = worker.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let mut lines =
        FramedRead::new(worker.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?, LinesCodec::new_with_max_length(crate::MAX_MESSAGE_BYTES));
    let a = &p["params"];
    let calls = [
        ("initialize", json!({"protocolVersion":rpc::PROTOCOL_VERSION,"sandbox":true})),
        ("workspace/open", json!({"root":root,"watch":false,"exclude":p["exclude"]})),
        (
            "agent/run",
            json!({"chatMode":"ask","isolated":true,"prompt":a["prompt"],"provider":a["provider"],"limits":a["limits"],
           "policy":{"mode":"readOnly","deny":a["policy"]["deny"]}}),
        ),
    ];
    for (id, (method, params)) in calls.into_iter().enumerate() {
        let frame = json!({"jsonrpc":"2.0","method":method,"id":id,"params":params});
        input.write_all(format!("{frame}\n").as_bytes()).await?;
        loop {
            let raw = lines.next().await.and_then(Result::ok).ok_or(io::ErrorKind::UnexpectedEof)?;
            let msg: Value = serde_json::from_str(&raw)?;
            if msg.get("id").is_none() {
                continue;
            }
            if msg.get("method").is_some() {
                input
                    .write_all(
                        format!("{}\n", rpc::error(&msg["id"], &rpc::RpcError::new(rpc::REQUEST_CANCELLED, "No editor attached")))
                            .as_bytes(),
                    )
                    .await?;
                continue;
            }
            if msg["id"] != id || msg.get("error").is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if method == "agent/run" {
                let r = &msg["result"];
                let report = r["text"].as_str().unwrap_or("").chars().take(128000).collect::<String>();
                return Ok(json!({"status":r["status"],"text":report,"usage":r["usage"]}));
            }
            break;
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}
