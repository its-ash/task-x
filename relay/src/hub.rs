use crate::db::{DeviceRow, now_ms};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;

const MAX_ALERTS: usize = 50;

#[derive(Debug, Clone)]
pub enum Outbound {
    Text(String),
    Close(u16, &'static str),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSummary {
    pub window_id: String,
    pub device_id: String,
    pub machine_name: String,
    pub workspace_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub busy: bool,
    pub pending_approvals: u32,
    pub pending_questions: u32,
    pub running_procs: u32,
    pub running_subagents: Option<u32>,
    pub tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_response: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_tool: Option<String>,
    pub usage_limits: Value,
    pub daily: Value,
    pub tabs: Vec<Value>,
    pub connected_at: i64,
    pub updated_at: i64,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertItem {
    pub id: String,
    pub window_id: String,
    pub workspace_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub ts: i64,
}

struct WindowConn {
    conn_seq: u64,
    tx: mpsc::Sender<Outbound>,
    device: DeviceRow,
    summary: WindowSummary,
}

struct MobileConn {
    tx: mpsc::Sender<Outbound>,
    device: DeviceRow,
    subscribed_window: Option<String>,
}

#[derive(Default)]
struct GroupState {
    windows: HashMap<String, WindowConn>,
    mobiles: HashMap<String, MobileConn>,
    alerts: Vec<AlertItem>,
}

#[derive(Default)]
struct HubInner {
    next_seq: u64,
    groups: HashMap<String, GroupState>,
}

pub struct RelayHub {
    inner: Mutex<HubInner>,
}

fn rand_hex(len: usize) -> String {
    let mut b = vec![0u8; len];
    rand::rng().fill_bytes(&mut b);
    hex::encode(b)
}

fn send_json(tx: &mpsc::Sender<Outbound>, val: &Value) {
    if tx.try_send(Outbound::Text(val.to_string())).is_err() {
        eprintln!("cortex-relay: dropped an outbound message (queue full or closed)");
    }
}

impl Default for RelayHub {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayHub {
    pub fn new() -> Self {
        Self { inner: Mutex::new(HubInner::default()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn broadcast_sessions(g: &GroupState) {
        let mut sessions: Vec<&WindowSummary> = g.windows.values().map(|w| &w.summary).collect();
        sessions.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        let payload = json!({ "type": "sessions", "sessions": sessions, "ts": now_ms() });
        for m in g.mobiles.values() {
            send_json(&m.tx, &payload);
        }
    }

    pub fn register_window(
        &self,
        device: DeviceRow,
        window_id: String,
        init: &Value,
        tx: mpsc::Sender<Outbound>,
    ) -> u64 {
        let mut inner = self.lock();
        inner.next_seq += 1;
        let seq = inner.next_seq;
        let group_id = device.group_id.clone();
        let g = inner.groups.entry(group_id.clone()).or_default();
        if g.windows.get(&window_id).is_some_and(|w| w.device.id != device.id) {
            let _ = tx.try_send(Outbound::Close(4002, "Window identity conflict"));
            return seq;
        }
        if let Some(prev) = g.windows.remove(&window_id) {
            let _ = prev.tx.try_send(Outbound::Close(4001, "Replaced by new connection"));
        }
        let now = now_ms();
        let summary = WindowSummary {
            window_id: window_id.clone(),
            device_id: device.id.clone(),
            machine_name: init["machineName"].as_str().unwrap_or(&device.name).to_owned(),
            workspace_name: init["workspaceName"].as_str().unwrap_or("VS Code").to_owned(),
            workspace_path: init["workspacePath"].as_str().map(str::to_owned),
            engine: init["engine"].as_str().map(str::to_owned),
            model: init["model"].as_str().map(str::to_owned),
            busy: init["busy"].as_bool().unwrap_or(false),
            pending_approvals: init["pendingApprovals"].as_u64().unwrap_or(0) as u32,
            pending_questions: init["pendingQuestions"].as_u64().unwrap_or(0) as u32,
            running_procs: init["runningProcs"].as_u64().unwrap_or(0) as u32,
            running_subagents: init["runningSubagents"].as_u64().and_then(|n| n.try_into().ok()),
            tokens: init["tokens"].as_u64().unwrap_or(0),
            last_prompt: init["lastPrompt"].as_str().map(|s| s.chars().take(240).collect()),
            last_response: init["lastResponse"].as_str().map(|s| s.chars().take(320).collect()),
            active_tool: init["activeTool"].as_str().map(|s| s.chars().take(160).collect()),
            daily: init["daily"].clone(),
            usage_limits: init["usageLimits"].clone(),
            tabs: init["tabs"].as_array().cloned().unwrap_or_default(),
            connected_at: now,
            updated_at: now,
            read_only: init["readOnly"].as_bool().unwrap_or(false),
        };
        let ready = json!({
            "type": "ready",
            "role": "window",
            "windowId": window_id,
            "groupId": group_id,
            "deviceId": device.id,
            "mobilesOnline": g.mobiles.len(),
        });
        send_json(&tx, &ready);
        g.windows.insert(window_id, WindowConn { conn_seq: seq, tx, device, summary });
        Self::broadcast_sessions(g);
        seq
    }

    pub fn unregister_window(&self, group_id: &str, window_id: &str, seq: u64) {
        let mut inner = self.lock();
        let remove_group = if let Some(g) = inner.groups.get_mut(group_id) {
            if g.windows.get(window_id).is_some_and(|w| w.conn_seq == seq) {
                g.windows.remove(window_id);
                Self::broadcast_sessions(g);
            }
            g.windows.is_empty() && g.mobiles.is_empty()
        } else {
            false
        };
        if remove_group {
            inner.groups.remove(group_id);
        }
    }

    pub fn register_mobile(&self, device: DeviceRow, tx: mpsc::Sender<Outbound>) -> String {
        let mut inner = self.lock();
        let conn_id = rand_hex(6);
        let group_id = device.group_id.clone();
        let g = inner.groups.entry(group_id.clone()).or_default();
        let mut sessions: Vec<&WindowSummary> = g.windows.values().map(|w| &w.summary).collect();
        sessions.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        let ready = json!({
            "type": "ready",
            "role": "mobile",
            "groupId": group_id,
            "deviceId": device.id,
            "sessions": sessions,
            "alerts": g.alerts,
        });
        send_json(&tx, &ready);
        g.mobiles.insert(conn_id.clone(), MobileConn { tx, device, subscribed_window: None });
        let count_msg = json!({ "type": "mobilesOnline", "count": g.mobiles.len() });
        for w in g.windows.values() {
            send_json(&w.tx, &count_msg);
        }
        conn_id
    }

    pub fn unregister_mobile(&self, group_id: &str, conn_id: &str) {
        let mut inner = self.lock();
        let remove_group = if let Some(g) = inner.groups.get_mut(group_id) {
            if g.mobiles.remove(conn_id).is_some() {
                let count_msg = json!({ "type": "mobilesOnline", "count": g.mobiles.len() });
                for w in g.windows.values() {
                    send_json(&w.tx, &count_msg);
                }
            }
            g.windows.is_empty() && g.mobiles.is_empty()
        } else {
            false
        };
        if remove_group {
            inner.groups.remove(group_id);
        }
    }

    pub fn handle_window_message(&self, group_id: &str, window_id: &str, seq:u64, mut msg: Value) {
        let mut inner = self.lock();
        let Some(g) = inner.groups.get_mut(group_id) else { return };
        if !g.windows.get(window_id).is_some_and(|w|w.conn_seq == seq) { return; }
        let Some(kind) = msg["type"].as_str().map(str::to_owned) else { return };
        match kind.as_str() {
            "window:update" => {
                let patch = if msg["summary"].is_object() { &msg["summary"] } else { &msg };
                if let Some(win) = g.windows.get_mut(window_id) {
                    if let Some(v) = patch["workspaceName"].as_str() { win.summary.workspace_name = v.to_owned(); }
                    if let Some(v) = patch["machineName"].as_str() { win.summary.machine_name = v.to_owned(); }
                    if let Some(v) = patch["engine"].as_str() { win.summary.engine = Some(v.to_owned()); }
                    if let Some(v) = patch["model"].as_str() { win.summary.model = Some(v.to_owned()); }
                    if let Some(v) = patch["busy"].as_bool() { win.summary.busy = v; }
                    if let Some(v) = patch["pendingApprovals"].as_u64() { win.summary.pending_approvals = v as u32; }
                    if let Some(v) = patch["pendingQuestions"].as_u64() { win.summary.pending_questions = v as u32; }
                    if let Some(v) = patch["runningProcs"].as_u64() { win.summary.running_procs = v as u32; }
                    if let Some(v) = patch["readOnly"].as_bool() { win.summary.read_only = v; }
                    if let Some(v) = patch["runningSubagents"].as_u64() { win.summary.running_subagents = v.try_into().ok(); }
                    if let Some(v) = patch["tokens"].as_u64() { win.summary.tokens = v; }
                    win.summary.last_prompt = patch["lastPrompt"].as_str().map(|s| s.chars().take(240).collect());
                    win.summary.last_response = patch["lastResponse"].as_str().map(|s| s.chars().take(320).collect());
                    win.summary.active_tool = patch["activeTool"].as_str().map(|s| s.chars().take(160).collect());
                    if patch["daily"].is_object() { win.summary.daily = patch["daily"].clone(); }
                    if patch["usageLimits"].is_array() { win.summary.usage_limits = patch["usageLimits"].clone(); }
                    if let Some(v) = patch["tabs"].as_array() { win.summary.tabs = v.clone(); }
                    win.summary.updated_at = now_ms();
                    Self::broadcast_sessions(g);
                }
            }
            "document" => {
                if let Some(m) = msg["mobileId"].as_str().and_then(|id| g.mobiles.get(id))
                    .filter(|m| m.subscribed_window.as_deref() == Some(window_id)) {
                    msg["windowId"] = json!(window_id);
                    send_json(&m.tx, &msg);
                }
            }
            "snapshot" => {
                if let Some(obj) = msg.as_object_mut() {
                    obj.insert("windowId".into(), Value::String(window_id.to_owned()));
                }
                if let Some(target_id) = msg["mobileId"].as_str() {
                    if let Some(m) = g.mobiles.get(target_id) {
                        send_json(&m.tx, &msg);
                    }
                } else {
                    for m in g.mobiles.values() {
                        if m.subscribed_window.as_deref() == Some(window_id) {
                            send_json(&m.tx, &msg);
                        }
                    }
                }
            }
            "event" => {
                if let Some(obj) = msg.as_object_mut() {
                    obj.insert("windowId".into(), Value::String(window_id.to_owned()));
                }
                for m in g.mobiles.values() {
                    if m.subscribed_window.as_deref() == Some(window_id) {
                        send_json(&m.tx, &msg);
                    }
                }
            }
            "notify" => {
                let workspace_name = g
                    .windows
                    .get(window_id)
                    .map(|w| w.summary.workspace_name.clone())
                    .unwrap_or_else(|| "VS Code".to_owned());
                let raw_kind = msg["kind"].as_str().unwrap_or("info");
                let alert_kind = if matches!(raw_kind, "approval" | "question" | "done" | "error" | "info") {
                    raw_kind.to_owned()
                } else {
                    "info".to_owned()
                };
                let alert = AlertItem {
                    id: rand_hex(6),
                    window_id: window_id.to_owned(),
                    workspace_name: workspace_name.clone(),
                    tab_id: msg["tabId"].as_str().map(str::to_owned),
                    kind: alert_kind,
                    title: msg["title"].as_str().unwrap_or(&workspace_name).chars().take(160).collect(),
                    body: msg["body"].as_str().unwrap_or("").chars().take(400).collect(),
                    ts: now_ms(),
                };
                let payload = json!({ "type": "notify", "alert": alert });
                g.alerts.insert(0, alert);
                if g.alerts.len() > MAX_ALERTS {
                    g.alerts.truncate(MAX_ALERTS);
                }
                for m in g.mobiles.values() {
                    send_json(&m.tx, &payload);
                }
            }
            "notifyDismiss" => {
                let payload = json!({ "type": "notifyDismiss", "windowId": window_id, "callId": msg["callId"] });
                for m in g.mobiles.values() {
                    send_json(&m.tx, &payload);
                }
            }
            _ => {}
        }
    }

    pub fn handle_mobile_message(&self, group_id: &str, mobile_id: &str, msg: Value) {
        let mut inner = self.lock();
        let Some(g) = inner.groups.get_mut(group_id) else { return };
        let Some(kind) = msg["type"].as_str() else { return };
        match kind {
            "listSessions" => {
                let mut sessions: Vec<&WindowSummary> = g.windows.values().map(|w| &w.summary).collect();
                sessions.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
                if let Some(m) = g.mobiles.get(mobile_id) {
                    send_json(&m.tx, &json!({ "type": "sessions", "sessions": sessions, "ts": now_ms() }));
                }
            }
            "subscribe" => {
                let window_id = msg["windowId"].as_str().unwrap_or("").to_owned();
                let exists = g.windows.contains_key(&window_id);
                if let Some(m) = g.mobiles.get_mut(mobile_id) {
                    m.subscribed_window = exists.then(|| window_id.clone());
                    if !exists {
                        send_json(&m.tx, &json!({ "type": "error", "code": "WINDOW_OFFLINE", "message": "VS Code window is offline.", "windowId": window_id }));
                        return;
                    }
                }
                if let Some(w) = g.windows.get(&window_id) {
                    send_json(&w.tx, &json!({ "type": "subscribe", "windowId": window_id, "mobileId": mobile_id, "tabId": msg["tabId"] }));
                }
            }
            "unsubscribe" => {
                if let Some(m) = g.mobiles.get_mut(mobile_id) {
                    m.subscribed_window = None;
                }
            }
            "cmd" => {
                let action = msg["action"].as_str().unwrap_or("");
                if action == "cancelAllWindows" {
                    for w in g.windows.values() {
                        if !w.summary.read_only {
                            send_json(&w.tx, &json!({ "type": "cmd", "windowId": w.summary.window_id, "mobileId": mobile_id, "action": "cancelAll", "payload": {} }));
                        }
                    }
                    return;
                }
                let sub_wid = g.mobiles.get(mobile_id).and_then(|m| m.subscribed_window.clone());
                let window_id = msg["windowId"].as_str().map(str::to_owned).or(sub_wid).unwrap_or_default();
                let Some(w) = g.windows.get(&window_id) else {
                    if let Some(m) = g.mobiles.get(mobile_id) {
                        send_json(&m.tx, &json!({ "type": "error", "code": "WINDOW_OFFLINE", "message": "VS Code window is offline.", "windowId": window_id }));
                    }
                    return;
                };
                if action == "openMarkdown" && g.mobiles.get(mobile_id).and_then(|m| m.subscribed_window.as_ref()) != Some(&window_id) { return; }
                if w.summary.read_only && action != "openMarkdown" && action != "refreshUsage" {
                    if let Some(m) = g.mobiles.get(mobile_id) {
                        send_json(&m.tx, &json!({ "type": "error", "code": "READ_ONLY", "message": "This VS Code window is in read-only mode.", "windowId": window_id }));
                    }
                    return;
                }
                let payload = if msg["payload"].is_object() { msg["payload"].clone() } else { json!({}) };
                send_json(&w.tx, &json!({ "type": "cmd", "windowId": w.summary.window_id, "mobileId": mobile_id, "action": action, "payload": payload }));
            }
            _ => {}
        }
    }

    pub fn disconnect_device(&self, group_id: &str, device_id: &str) {
        let mut inner = self.lock();
        let remove_group = if let Some(g) = inner.groups.get_mut(group_id) {
            let w_ids: Vec<String> = g.windows.iter().filter(|(_, w)| w.device.id == device_id).map(|(k, _)| k.clone()).collect();
            for k in w_ids {
                if let Some(w) = g.windows.remove(&k) {
                    let _ = w.tx.try_send(Outbound::Close(4003, "Device revoked"));
                }
            }
            let m_ids: Vec<String> = g.mobiles.iter().filter(|(_, m)| m.device.id == device_id).map(|(k, _)| k.clone()).collect();
            for k in m_ids {
                if let Some(m) = g.mobiles.remove(&k) {
                    let _ = m.tx.try_send(Outbound::Close(4003, "Device revoked"));
                }
            }
            Self::broadcast_sessions(g);
            g.windows.is_empty() && g.mobiles.is_empty()
        } else {
            false
        };
        if remove_group {
            inner.groups.remove(group_id);
        }
    }

    pub fn ping_all(&self) {
        let inner = self.lock();
        let ping = json!({ "type": "ping", "ts": now_ms() });
        for g in inner.groups.values() {
            for w in g.windows.values() { send_json(&w.tx, &ping); }
            for m in g.mobiles.values() { send_json(&m.tx, &ping); }
        }
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        let inner = self.lock();
        let mut windows = 0;
        let mut mobiles = 0;
        for g in inner.groups.values() {
            windows += g.windows.len();
            mobiles += g.mobiles.len();
        }
        (inner.groups.len(), windows, mobiles)
    }
}
