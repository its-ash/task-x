mod limits;
mod relay;
mod review;
mod usage;
use crate::{
    provider::{self, ProviderConfig, Providers},
    rpc,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncWriteExt,
    net::{UnixListener, UnixStream},
    sync::mpsc,
};
use tokio_util::{
    codec::{FramedRead, LinesCodec},
    sync::CancellationToken,
};

type Sender = mpsc::Sender<String>;
type Shared = Arc<Mutex<State>>;

struct Client {
    tx: Sender,
    summary: Value,
    relay: Option<String>,
}

struct Cache {
    owner: String,
    at_ms: u64,
    lease_ms: u64,
    data: Option<Value>,
    revision: u64,
}

#[derive(Serialize, Deserialize)]
struct DiskCacheEntry {
    at_ms: u64,
    data: Value,
}

#[derive(Default)]
struct State {
    clients: HashMap<String, Client>,
    links: HashMap<String, mpsc::Sender<Value>>,
    cache: HashMap<String, Cache>,
    cache_path: PathBuf,
    jobs: HashMap<(String, String), String>,
    reviews: HashMap<String, review::Review>,
    ledger: usage::Ledger,
    usage_path: PathBuf,
    cli_limits: limits::CliLimits,
    next: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderReq {
    provider: ProviderConfig,
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn load_disk_cache(path: &PathBuf) -> HashMap<String, Cache> {
    let now = limits::now_ms();
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, DiskCacheEntry>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, e)| k.len() == 64 && now.saturating_sub(e.at_ms) < 86_400_000)
        .take(256)
        .map(|(k, e)| (k, Cache { owner: String::new(), at_ms: e.at_ms, lease_ms: 0, data: Some(e.data), revision: 0 }))
        .collect()
}

fn snapshot_disk_cache(path: &std::path::Path, cache: &HashMap<String, Cache>) -> Option<(PathBuf, HashMap<String, DiskCacheEntry>)> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let map: HashMap<String, DiskCacheEntry> = cache
        .iter()
        .filter_map(|(k, c)| c.data.as_ref().map(|d| (k.clone(), DiskCacheEntry { at_ms: c.at_ms, data: d.clone() })))
        .collect();
    Some((path.to_path_buf(), map))
}

fn write_disk_cache(path: &std::path::Path, map: &HashMap<String, DiskCacheEntry>) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Ok(bytes) = serde_json::to_vec(map) else { return };
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("cache.{}.{seq}.tmp", std::process::id()));
    if let Ok(mut f) = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)
        && io::Write::write_all(&mut f, &bytes).is_ok()
    {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

pub async fn serve(path: PathBuf) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if !dir.exists()
        && let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path.with_extension("lock"))?;
    if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::ErrorKind::AddrInUse.into());
    }
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() || meta.uid() != uid() || UnixStream::connect(&path).await.is_ok() {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    let providers = Providers::new().map_err(io::Error::other)?;
    let usage_path = path.with_extension("usage.json");
    let cache_path = dir.join("shared-cache.json");
    let limits_path = dir.join("cli-limits.json");
    let state = Arc::new(Mutex::new(State {
        cache: load_disk_cache(&cache_path),
        cache_path,
        ledger: usage::Ledger::load(&usage_path),
        usage_path,
        cli_limits: limits::CliLimits::load(limits_path),
        ..Default::default()
    }));
    let mut tick = tokio::time::interval(Duration::from_secs(15));
    let mut limits_tick = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(300), Duration::from_secs(300));
    let mut last = Instant::now();
    loop {
        tokio::select! {
            res = listener.accept() => {
                let (stream, _) = res?;
                if stream.peer_cred()?.uid() == uid() {
                    last = Instant::now();
                    tokio::spawn(handle(stream, state.clone(), providers.clone()));
                }
            }
            _ = limits_tick.tick() => {
                let has_clients = !state.lock().unwrap().clients.is_empty();
                if has_clients {
                    limits::poll_due(&state, true, None);
                }
            }
            _ = tick.tick() => {
                let mut st = state.lock().unwrap();
                let now = limits::now_ms();
                st.reviews.retain(|_, review| review.finished.is_none_or(|t| t.elapsed().as_secs() < 86400));
                st.cache.retain(|_, c| now.saturating_sub(c.at_ms) < 86_400_000);
                if !st.clients.is_empty() || !st.reviews.is_empty() {
                    last = Instant::now();
                } else if last.elapsed().as_secs() >= 1800 {
                    break;
                }
            }
        }
    }
    fs::remove_file(path)
}

impl State {
    fn detach(&mut self, id: &str) {
        if let Some(key) = self.clients.get_mut(id).and_then(|c| c.relay.take()) {
            if let Some(tx) = self.links.get(&key) {
                let _ = tx.try_send(json!({"type":"window:close","windowId":id}));
            }
            if !self.clients.values().any(|c| c.relay.as_ref() == Some(&key)) {
                self.links.remove(&key);
            }
        }
    }

    fn request(&mut self, shared: &Shared, id: &str, method: &str, p: &Value) -> Option<Value> {
        let key = p["key"].as_str().unwrap_or("");
        match method {
            "usage/summary" => Some(self.ledger.summary(p)),
            "usage/record" => {
                let changed = self.ledger.record(p, &self.usage_path)?;
                if changed {
                    for client in self.clients.values() {
                        let _ = client.tx.try_send(rpc::notification("usage/changed", json!({})));
                    }
                }
                Some(json!(changed))
            }
            "limits/get" => Some(self.cli_limits.snapshot()),
            "review/start" => review::start(self, shared, id, key, p),
            "review/status" => Some(self.reviews.get(key).map_or(json!({"status":"unavailable"}), |r| r.result.clone())),
            "review/cancel" => {
                self.reviews.get(key)?.cancel.cancel();
                Some(json!(true))
            }
            "review/forget" => {
                self.reviews.get(key)?.finished?;
                self.reviews.remove(key);
                Some(json!(true))
            }
            "runtime/status" => Some(
                json!({"pid":std::process::id(),"windows":self.clients.keys().filter(|k|k.starts_with("win_")).count(),"jobs":self.jobs.len(),"relays":self.links.len(),"workspaces":self.clients.values().map(|c| &c.summary).collect::<Vec<_>>()}),
            ),
            "window/update" => {
                self.clients.get_mut(id)?.summary = json!({"name":p["name"].as_str().unwrap_or("").chars().take(120).collect::<String>(),"running":p["running"].as_u64(),"waiting":p["waiting"].as_u64(),"subagents":p["subagents"].as_u64(),"queued":p["queued"].as_u64()});
                Some(json!(true))
            }
            "relay/attach" => {
                self.detach(id);
                let url = p["url"].as_str()?;
                let token = p["token"].as_str()?;
                if token.is_empty()
                    || !(url.starts_with("wss://") || url.starts_with("ws://127.0.0.1:") || url.starts_with("ws://localhost:"))
                {
                    return None;
                }
                let key = format!("{}:{}", url.len(), url.to_owned() + token);
                let tx = self.links.entry(key.clone()).or_insert_with(|| {
                    let (tx, rx) = mpsc::channel(256);
                    tokio::spawn(relay::run(shared.clone(), key.clone(), url.to_owned(), token.to_owned(), tx.downgrade(), rx));
                    tx
                });
                tx.try_send(json!({"type":"window:open","windowId":id,"summary":p["summary"]})).ok()?;
                self.clients.get_mut(id)?.relay = Some(key);
                Some(json!(true))
            }
            "relay/send" => {
                let tx = self.links.get(self.clients.get(id)?.relay.as_ref()?)?;
                let mut msg = p.clone();
                if !matches!(
                    msg["type"].as_str()?,
                    "window:update" | "snapshot" | "event" | "notify" | "notifyDismiss" | "document" | "pong"
                ) {
                    return None;
                }
                msg["windowId"] = json!(id);
                tx.try_send(msg).ok()?;
                Some(json!(true))
            }
            "relay/detach" => {
                self.detach(id);
                Some(json!(true))
            }
            "cache/acquire" if key.len() == 64 => {
                let ttl = p["ttl"].as_u64()?.clamp(1, 3_600_000);
                let force = p["force"].as_bool().unwrap_or(false);
                let now = limits::now_ms();
                if let Some(c) = self.cache.get_mut(key) {
                    let age = now.saturating_sub(c.at_ms);
                    if let Some(value) = c.data.clone() {
                        if age < ttl && (!force || age < 1_000) {
                            return Some(json!({"value": value, "age": age}));
                        }
                        if !force {
                            // Stale-while-revalidate: serve the cached value in <1 ms while one client refreshes.
                            let lease_busy = !c.owner.is_empty() && now.saturating_sub(c.lease_ms) < 100_000;
                            if !lease_busy {
                                self.next += 1;
                                c.owner = id.to_owned();
                                c.revision = self.next;
                                c.lease_ms = now;
                                return Some(json!({"value": value, "age": age, "stale": true, "lease": c.revision}));
                            }
                            return Some(json!({"value": value, "age": age, "stale": true}));
                        }
                    } else if now.saturating_sub(c.lease_ms) < 100_000 {
                        return Some(json!({"wait": true}));
                    }
                }
                if self.cache.len() >= 256 && !self.cache.contains_key(key) {
                    let old = self.cache.iter().filter(|(_, c)| c.data.is_some()).min_by_key(|(_, c)| c.at_ms).map(|(k, _)| k.clone())?;
                    self.cache.remove(&old);
                }
                self.next += 1;
                self.cache
                    .insert(key.to_owned(), Cache { owner: id.to_owned(), at_ms: now, lease_ms: now, data: None, revision: self.next });
                Some(json!({"lease": self.next}))
            }
            "cache/publish" => {
                let c = self.cache.get_mut(key)?;
                if c.owner != id || c.revision != p["lease"].as_u64()? {
                    return None;
                }
                let was_revalidation = c.data.is_some();
                if p["value"].is_null() || p["value"].to_string().len() > 512 * 1024 {
                    if !was_revalidation {
                        self.cache.remove(key);
                    } else {
                        c.owner.clear();
                    }
                } else {
                    let changed = c.data.as_ref() != Some(&p["value"]);
                    c.at_ms = limits::now_ms();
                    c.owner.clear();
                    c.data = Some(p["value"].clone());
                    if let Some((path, snap)) = snapshot_disk_cache(&self.cache_path, &self.cache) {
                        tokio::task::spawn_blocking(move || write_disk_cache(&path, &snap));
                    }
                    if changed {
                        for (other, client) in &self.clients {
                            if was_revalidation || other != id {
                                let _ = client.tx.try_send(rpc::notification("cache/changed", json!({"key": key})));
                            }
                        }
                    }
                }
                Some(json!(true))
            }
            "jobs/acquire" if !key.is_empty() && key.len() < 128 => {
                let kind = p["kind"].as_str()?;
                let max = match kind {
                    "index" => 2,
                    "agent" => 4,
                    _ => return None,
                };
                let slot = (id.to_owned(), key.to_owned());
                if !self.jobs.contains_key(&slot) && self.jobs.values().filter(|v| *v == kind).count() >= max {
                    return Some(json!(false));
                }
                self.jobs.insert(slot, kind.to_owned());
                Some(json!(true))
            }
            "jobs/release" => {
                self.jobs.remove(&(id.to_owned(), key.to_owned()));
                Some(json!(true))
            }
            _ => None,
        }
    }
}

async fn async_rpc(providers: Providers, method: String, params: Value) -> Result<Value, rpc::RpcError> {
    let token = CancellationToken::new();
    match method.as_str() {
        "provider/models" => {
            let req: ProviderReq =
                serde_json::from_value(params).map_err(|e| rpc::RpcError::new(rpc::INVALID_PARAMS, format!("invalid params: {e}")))?;
            let models = tokio::time::timeout(Duration::from_secs(25), providers.model_infos(&req.provider, &token))
                .await
                .map_err(|_| rpc::RpcError::new(rpc::PROVIDER_ERROR, "Timed out listing provider models."))?
                .map_err(|e| rpc::RpcError::new(rpc::PROVIDER_ERROR, e.message.clone()).with_data(json!(e)))?;
            Ok(json!({ "models": models }))
        }
        "provider/contextWindow" => {
            let req: ProviderReq =
                serde_json::from_value(params).map_err(|e| rpc::RpcError::new(rpc::INVALID_PARAMS, format!("invalid params: {e}")))?;
            let tokens = tokio::time::timeout(Duration::from_secs(15), provider::context_window_dynamic(&providers, &req.provider, &token))
                .await
                .map_err(|_| rpc::RpcError::new(rpc::PROVIDER_ERROR, "Timed out reading context window."))?
                .map_err(|e| rpc::RpcError::new(rpc::PROVIDER_ERROR, e.message.clone()).with_data(json!(e)))?;
            Ok(json!({ "tokens": tokens }))
        }
        "agy/models" => {
            let q: crate::agy_cli::QueryParams =
                serde_json::from_value(params).map_err(|e| rpc::RpcError::new(rpc::INVALID_PARAMS, format!("invalid params: {e}")))?;
            crate::agy_cli::models(q).await.map_err(|e| rpc::RpcError::new(rpc::INTERNAL_ERROR, e))
        }
        "grok/models" => {
            let path = params
                .get("cliPath")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .ok_or_else(|| rpc::RpcError::new(rpc::INVALID_PARAMS, "missing cliPath"))?;
            limits::fetch_grok_models(&path).await.map_err(|e| rpc::RpcError::new(rpc::INTERNAL_ERROR, e))
        }
        _ => Err(rpc::RpcError::new(rpc::INVALID_PARAMS, "invalid service request")),
    }
}

async fn handle(stream: UnixStream, shared: Shared, providers: Providers) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = FramedRead::new(reader, LinesCodec::new_with_max_length(crate::MAX_MESSAGE_BYTES));
    let (tx, mut rx) = mpsc::channel::<String>(256);
    let mut sink = tokio::spawn(async move {
        while let Some(s) = rx.recv().await {
            writer.write_all(s.as_bytes()).await?;
            writer.write_all(b"\n").await?;
        }
        io::Result::Ok(())
    });
    let mut id = String::new();
    loop {
        let line = tokio::select! {
            row = lines.next() => row,
            _ = &mut sink => break,
            _ = tokio::time::sleep(Duration::from_secs(5)), if id.is_empty() => break
        };
        let Some(Ok(line)) = line else { break };
        let Ok(msg) = serde_json::from_str::<rpc::Incoming>(&line) else { break };
        let Some(method) = msg.method else { break };
        if msg.jsonrpc != "2.0" {
            break;
        }
        if !id.is_empty() && matches!(method.as_str(), "provider/models" | "provider/contextWindow" | "agy/models" | "grok/models") {
            if let Some(rid) = msg.id {
                let (providers, tx, params) = (providers.clone(), tx.clone(), msg.params);
                tokio::spawn(async move {
                    let out = match async_rpc(providers, method, params).await {
                        Ok(v) => rpc::response(&rid, v),
                        Err(e) => rpc::error(&rid, &e),
                    };
                    let _ = tx.send(out).await;
                });
            }
            continue;
        }
        if !id.is_empty() && method == "limits/configure" {
            let result = limits::configure(&shared, &msg.params);
            if let Some(rid) = msg.id {
                let out = match result {
                    Some(v) => rpc::response(&rid, v),
                    None => rpc::error(&rid, &rpc::RpcError::new(rpc::INVALID_PARAMS, "invalid service request")),
                };
                if tx.try_send(out).is_err() {
                    break;
                }
            }
            continue;
        }
        if !id.is_empty() && method == "limits/poll" {
            let force = msg.params["force"].as_bool().unwrap_or(true);
            let eng = msg.params["engine"].as_str();
            limits::poll_due(&shared, force, eng);
            if let Some(rid) = msg.id
                && tx.try_send(rpc::response(&rid, json!(true))).is_err()
            {
                break;
            }
            continue;
        }
        let mut state = shared.lock().unwrap();
        let result = if id.is_empty() {
            let Some(w) = msg.params["windowId"].as_str() else { break };
            if method != "client/attach"
                || msg.params["protocolVersion"] != rpc::PROTOCOL_VERSION
                || !w.starts_with("win_")
                || w.len() > 80
                || state.clients.contains_key(w)
            {
                break;
            }
            id = w.to_owned();
            state.clients.insert(id.clone(), Client { tx: tx.clone(), summary: json!({}), relay: None });
            Some(json!({"version":1,"pid":std::process::id()}))
        } else {
            state.request(&shared, &id, &method, &msg.params)
        };
        if let Some(rid) = msg.id {
            let out = match result {
                Some(v) => rpc::response(&rid, v),
                None => rpc::error(&rid, &rpc::RpcError::new(rpc::INVALID_PARAMS, "invalid service request")),
            };
            if tx.try_send(out).is_err() {
                break;
            }
        } else if result.is_none() && method == "relay/send" {
            break;
        }
    }
    sink.abort();
    let mut state = shared.lock().unwrap();
    state.detach(&id);
    state.clients.remove(&id);
    state.cache.retain(|_, c| c.owner != id || c.data.is_some());
    for c in state.cache.values_mut() {
        if c.owner == id {
            c.owner.clear();
        }
    }
    state.jobs.retain(|(owner, _), _| owner != &id);
}
