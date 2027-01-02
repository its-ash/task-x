use crate::db::{DeviceKind, DeviceRow, RelayDb, now_ms};
use crate::hub::{Outbound, RelayHub};
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::services::ServeDir;

const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CLAIM_PER_MIN: u32 = 12;
const MAX_REGISTER_PER_MIN: u32 = 6;

struct RateEntry {
    count: u32,
    reset_at: i64,
}

pub struct AppState {
    pub db: RelayDb,
    pub hub: RelayHub,
    claim_rates: Mutex<HashMap<String, RateEntry>>,
    register_rates: Mutex<HashMap<String, RateEntry>>,
}

impl AppState {
    pub fn new(db_path: &Path) -> rusqlite::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            db: RelayDb::open(db_path)?,
            hub: RelayHub::new(),
            claim_rates: Mutex::new(HashMap::new()),
            register_rates: Mutex::new(HashMap::new()),
        }))
    }

    fn check_rate(&self, ip: &str) -> bool {
        Self::hit(&self.claim_rates, ip, MAX_CLAIM_PER_MIN)
    }

    fn check_register(&self, ip: &str) -> bool {
        Self::hit(&self.register_rates, ip, MAX_REGISTER_PER_MIN)
    }

    fn hit(map: &Mutex<HashMap<String, RateEntry>>, ip: &str, max: u32) -> bool {
        let now = now_ms();
        let mut map = map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        map.retain(|_, e| e.reset_at >= now);
        let entry = map.entry(ip.to_owned()).or_insert(RateEntry { count: 0, reset_at: now + 60_000 });
        if entry.count >= max {
            return false;
        }
        entry.count += 1;
        true
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim)
}

fn trust_proxy() -> bool {
    std::env::var("RELAY_TRUST_PROXY").ok().as_deref() == Some("1")
}

fn client_ip_with(trust: bool, headers: &HeaderMap, addr: SocketAddr) -> String {
    if trust && addr.ip().is_loopback() {
        // Prefer X-Real-IP (set by nginx from $remote_addr, not client-spoofable).
        if let Some(ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return ip.to_owned();
        }
        // Fallback: rightmost entry in X-Forwarded-For appended by the trusted proxy.
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.rsplit(',').map(str::trim).find(|p| !p.is_empty()))
        {
            return ip.to_owned();
        }
    }
    addr.ip().to_string()
}

fn client_ip(headers: &HeaderMap, addr: SocketAddr) -> String {
    client_ip_with(trust_proxy(), headers, addr)
}

fn allowed_origin(origin: &HeaderValue) -> bool {
    let Ok(o) = origin.to_str() else { return false };
    o == "https://agent.itsash.in"
        || o == "https://cortex.itsash.in"
        || o.starts_with("http://127.0.0.1:")
        || o.starts_with("http://localhost:")
        || o.starts_with("http://[::1]:")
        || o.starts_with("https://127.0.0.1:")
        || o.starts_with("https://localhost:")
        || o.starts_with("vscode-webview://")
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response()
}

fn db_error() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "database error" }))).into_response()
}

fn authed(st: &AppState, headers: &HeaderMap) -> Result<DeviceRow, Response> {
    let Some(token) = bearer(headers) else { return Err(unauthorized()) };
    match st.db.auth_token(token) {
        Ok(Some(dev)) => Ok(dev),
        Ok(None) => Err(unauthorized()),
        Err(_) => Err(db_error()),
    }
}

pub fn router(state: Arc<AppState>, static_dir: Option<&Path>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| allowed_origin(origin)))
        .allow_methods(Any)
        .allow_headers(Any);

    let r = Router::new()
        .route("/health", get(health))
        .route("/api/machine/register", post(register_machine))
        .route("/api/pair/create", post(create_pairing))
        .route("/api/pair/claim", post(claim_pairing))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/{id}/revoke", post(revoke_device))
        .route("/api/push/register", post(register_push))
        .route("/ws", get(ws_upgrade))
        .layer(cors)
        .with_state(state);

    if let Some(dir) = static_dir {
        r.fallback_service(ServeDir::new(dir).append_index_html_on_directories(true))
    } else {
        r
    }
}

async fn health(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (groups, windows, mobiles) = st.hub.stats();
    Json(json!({ "ok": true, "groups": groups, "windows": windows, "mobiles": mobiles, "ts": now_ms() }))
}

#[derive(Deserialize, Default)]
struct RegisterBody {
    #[serde(default)]
    name: String,
}

async fn register_machine(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Option<Json<RegisterBody>>,
) -> impl IntoResponse {
    if !st.check_register(&client_ip(&headers, addr)) {
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "Too many registrations. Wait a minute." }))).into_response();
    }
    let name = body.map(|b| b.0.name).unwrap_or_default();
    match st.db.register_machine(&name) {
        Ok(reg) => (StatusCode::CREATED, Json(json!(reg))).into_response(),
        Err(_) => db_error(),
    }
}

async fn create_pairing(State(st): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    let dev = match authed(&st, &headers) {
        Ok(d) => d,
        Err(r) => return r,
    };
    match st.db.create_pairing(&dev.group_id, &dev.id) {
        Ok(pair) => (StatusCode::CREATED, Json(json!(pair))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimBody {
    #[serde(default)]
    code: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    kind: String,
}

async fn claim_pairing(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<ClaimBody>,
) -> impl IntoResponse {
    if !st.check_rate(&client_ip(&headers, addr)) {
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "Too many pairing attempts. Wait a minute." }))).into_response();
    }
    let kind = if body.kind == "machine" { DeviceKind::Machine } else { DeviceKind::Mobile };
    match st.db.claim_pairing(&body.code, &body.device_name, kind) {
        Some(claimed) => (StatusCode::CREATED, Json(json!(claimed))).into_response(),
        None => (StatusCode::BAD_REQUEST, Json(json!({ "error": "Invalid or expired pairing code." }))).into_response(),
    }
}

async fn list_devices(State(st): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    let dev = match authed(&st, &headers) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let devices = st.db.list_devices(&dev.group_id);
    Json(json!({ "selfId": dev.id, "groupId": dev.group_id, "devices": devices })).into_response()
}

async fn revoke_device(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(target_id): AxumPath<String>,
) -> impl IntoResponse {
    let dev = match authed(&st, &headers) {
        Ok(d) => d,
        Err(r) => return r,
    };
    if !st.db.revoke_device(&dev.group_id, &target_id) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
    }
    st.hub.disconnect_device(&dev.group_id, &target_id);
    Json(json!({ "ok": true, "revokedId": target_id })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PushBody {
    push_token: Option<String>,
}

async fn register_push(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<PushBody>,
) -> impl IntoResponse {
    let dev = match authed(&st, &headers) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let tok = body.push_token.as_deref().map(str::trim).filter(|s| !s.is_empty());
    st.db.set_push_token(&dev.id, tok);
    Json(json!({ "ok": true })).into_response()
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let header_device = match bearer(&headers) {
        Some(t) => match st.db.auth_token(t) {
            Ok(d) => d,
            Err(_) => return db_error(),
        },
        None => None,
    };
    ws.max_message_size(10 * 1024 * 1024)
        .on_upgrade(move |socket| handle_socket(socket, st, header_device))
}

async fn handle_socket(socket: WebSocket, st: Arc<AppState>, header_device: Option<DeviceRow>) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<Outbound>(256);

    let writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            let res = match out {
                Outbound::Text(t) => sink.send(Message::Text(t.into())).await,
                Outbound::Close(code, reason) => {
                    let _ = sink
                        .send(Message::Close(Some(CloseFrame { code, reason: reason.into() })))
                        .await;
                    break;
                }
            };
            if res.is_err() {
                break;
            }
        }
    });

    // Wait for hello frame within AUTH_TIMEOUT
    let hello = match tokio::time::timeout(AUTH_TIMEOUT, next_json(&mut stream)).await {
        Ok(Some(v)) if v["type"].as_str() == Some("hello") => v,
        _ => {
            let _ = tx.try_send(Outbound::Close(4001, "Auth timeout"));
            drop(tx);
            let _ = writer.await;
            return;
        }
    };

    let device = match header_device {
        Some(d) => Some(d),
        None => match hello["token"].as_str() {
            Some(t) => match st.db.auth_token(t) {
                Ok(d) => d,
                Err(_) => {
                    let _ = tx.try_send(Outbound::Close(1011, "database error"));
                    drop(tx);
                    let _ = writer.await;
                    return;
                }
            },
            None => None,
        },
    };
    let Some(device) = device else {
        let _ = tx.try_send(Outbound::Close(4003, "Invalid token"));
        drop(tx);
        let _ = writer.await;
        return;
    };

    let group_id = device.group_id.clone();
    match (hello["role"].as_str(), device.kind) {
        (Some("window"), DeviceKind::Machine) => {
            let wid: String = hello["windowId"].as_str().unwrap_or("").trim().chars().take(128).collect();
            if wid.is_empty() {
                let _ = tx.try_send(Outbound::Close(4002, "Missing windowId"));
                drop(tx);
                let _ = writer.await;
                return;
            }
            let seq = st.hub.register_window(device, wid.clone(), &hello, tx);
            while let Some(msg) = next_json(&mut stream).await {
                st.hub.handle_window_message(&group_id, &wid, seq, msg);
            }
            st.hub.unregister_window(&group_id, &wid, seq);
        }
        (Some("runtime"), DeviceKind::Machine) => {
            let mut windows = HashMap::new();
            let _ = tx.try_send(Outbound::Text(json!({"type":"runtimeReady"}).to_string()));
            while let Some(msg) = next_json(&mut stream).await {
                let Some(id) = msg["windowId"].as_str().filter(|id| !id.is_empty() && id.len() <= 128) else {continue};
                match msg["type"].as_str() {
                    Some("window:open") if windows.len() < 128 && !windows.contains_key(id) => {
                        if !matches!(st.db.auth_token(hello["token"].as_str().unwrap_or("")),Ok(Some(ref d)) if d.id == device.id) {
                            let _ = tx.try_send(Outbound::Close(4003, "Device revoked"));
                            break;
                        }
                        let seq = st.hub.register_window(device.clone(), id.to_owned(), &msg["summary"], tx.clone());
                        windows.insert(id.to_owned(),seq);
                    }
                    Some("window:close") => {
                        if let Some(seq) = windows.remove(id) { st.hub.unregister_window(&group_id,id,seq); }
                    }
                    _ => if let Some(&seq) = windows.get(id) {
                        let id = id.to_owned();
                        st.hub.handle_window_message(&group_id, &id, seq, msg);
                    }
                }
            }
            for (id,seq) in windows {st.hub.unregister_window(&group_id,&id,seq);}
        }
        (Some("mobile"), DeviceKind::Mobile) => {
            let mob_id = st.hub.register_mobile(device, tx);
            while let Some(msg) = next_json(&mut stream).await {
                st.hub.handle_mobile_message(&group_id, &mob_id, msg);
            }
            st.hub.unregister_mobile(&group_id, &mob_id);
        }
        _ => {
            let _ = tx.try_send(Outbound::Close(4003, "Role mismatch"));
        }
    }
    let _ = writer.await;
}

async fn next_json(stream: &mut futures_util::stream::SplitStream<WebSocket>) -> Option<Value> {
    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(t) => {
                if let Ok(v) = serde_json::from_str::<Value>(&t)
                    && v.is_object()
                {
                    return Some(v);
                }
            }
            Message::Close(_) => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn proxy_client_ip_prefers_real_ip_and_ignores_spoofed_prefix() {
        let local = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 12345);
        let remote = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)), 12345);
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4, 203.0.113.7"));
        assert_eq!(client_ip_with(true, &h, local), "203.0.113.7", "uses proxy-appended rightmost IP");
        assert_eq!(client_ip_with(true, &h, remote), "198.51.100.9", "ignores headers from non-loopback peers");
        h.insert("x-real-ip", HeaderValue::from_static("203.0.113.8"));
        assert_eq!(client_ip_with(true, &h, local), "203.0.113.8", "prefers X-Real-IP over X-Forwarded-For");
        assert_eq!(client_ip_with(false, &h, local), "127.0.0.1", "ignores proxy headers when trust is off");
    }
}
