use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::Path;
use cortex_relay::server::{AppState, router};
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn next_json<S>(stream: &mut S) -> Value
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    while let Some(Ok(msg)) = stream.next().await {
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).expect("valid json");
        }
    }
    panic!("stream closed before json message");
}

#[tokio::test]
async fn pairing_multi_window_subscribe_cmd_notify_and_revoke() {
    let state = AppState::new(Path::new(":memory:")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router(state, None).into_make_service_with_connect_info::<std::net::SocketAddr>()).await;
    });

    let base = format!("http://{addr}");
    let ws_url = format!("ws://{addr}/ws");
    let http = reqwest::Client::new();

    // 1. Register machine & create pairing code
    let machine: Value = http
        .post(format!("{base}/api/machine/register"))
        .json(&json!({ "name": "MacBook Pro" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let m_token = machine["token"].as_str().unwrap();

    let pair: Value = http
        .post(format!("{base}/api/pair/create"))
        .bearer_auth(m_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = pair["code"].as_str().unwrap();
    assert_eq!(code.len(), 6);

    // 2. Claim pairing code from mobile
    let mobile: Value = http
        .post(format!("{base}/api/pair/claim"))
        .json(&json!({ "code": code, "deviceName": "Pixel 9" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mob_token = mobile["token"].as_str().unwrap();
    let mob_id = mobile["deviceId"].as_str().unwrap();
    assert_eq!(mobile["groupId"], machine["groupId"]);

    // Reusing code fails
    let reuse = http
        .post(format!("{base}/api/pair/claim"))
        .json(&json!({ "code": code, "deviceName": "Other" }))
        .send()
        .await
        .unwrap();
    assert_eq!(reuse.status(), 400);

    // 3. Connect 2 VS Code windows
    let (mut w1, _) = connect_async(&ws_url).await.unwrap();
    let (mut w2, _) = connect_async(&ws_url).await.unwrap();
    w1.send(Message::Text(json!({ "type": "hello", "role": "window", "token": m_token, "windowId": "win-1", "workspaceName": "agent" }).to_string().into())).await.unwrap();
    w2.send(Message::Text(json!({ "type": "hello", "role": "window", "token": m_token, "windowId": "win-2", "workspaceName": "theme" }).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut w1).await["type"], "ready");
    assert_eq!(next_json(&mut w2).await["type"], "ready");

    // 4. Connect mobile -> sees both windows
    let (mut mob, _) = connect_async(&ws_url).await.unwrap();
    mob.send(Message::Text(json!({ "type": "hello", "role": "mobile", "token": mob_token }).to_string().into())).await.unwrap();
    let ready = next_json(&mut mob).await;
    assert_eq!(ready["type"], "ready");
    assert_eq!(ready["sessions"].as_array().unwrap().len(), 2);

    // 5. Subscribe to win-1 & receive snapshot
    mob.send(Message::Text(json!({ "type": "subscribe", "windowId": "win-1" }).to_string().into())).await.unwrap();
    let mut w1_msg = next_json(&mut w1).await;
    if w1_msg["type"] == "mobilesOnline" {
        w1_msg = next_json(&mut w1).await;
    }
    assert_eq!(w1_msg["type"], "subscribe");
    let sub_mobile_id = w1_msg["mobileId"].as_str().unwrap();

    w1.send(Message::Text(json!({ "type": "snapshot", "mobileId": sub_mobile_id, "tabId": "t1", "items": [{ "kind": "user", "text": "hi" }] }).to_string().into())).await.unwrap();
    let snap = next_json(&mut mob).await;
    assert_eq!(snap["type"], "snapshot");
    assert_eq!(snap["windowId"], "win-1");

    // 6. Command from mobile -> win-1
    mob.send(Message::Text(json!({ "type": "cmd", "windowId": "win-1", "action": "send", "payload": { "text": "run tests" } }).to_string().into())).await.unwrap();
    let cmd = next_json(&mut w1).await;
    assert_eq!(cmd["type"], "cmd");
    assert_eq!(cmd["action"], "send");

    mob.send(Message::Text(json!({"type":"cmd","action":"openMarkdown","payload":{"path":"notes.md"}}).to_string().into())).await.unwrap();
    let cmd = next_json(&mut w1).await;
    assert_eq!(cmd["action"], "openMarkdown");
    w1.send(Message::Text(json!({"type":"document","mobileId":cmd["mobileId"],"text":"# Notes"}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut mob).await["text"],"# Notes");

    let (mut shared, _) = connect_async(&ws_url).await.unwrap();
    shared.send(Message::Text(json!({"type":"hello","role":"runtime","token":m_token}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut shared).await["type"],"runtimeReady");
    for id in ["win-3","win-4"] {
        shared.send(Message::Text(json!({"type":"window:open","windowId":id,"summary":{"runningSubagents":3}}).to_string().into())).await.unwrap();
        assert_eq!(next_json(&mut shared).await["windowId"],id);
        let list = next_json(&mut mob).await;
        assert!(list["sessions"].as_array().unwrap().iter().any(|w| w["windowId"]==id && w["runningSubagents"]==3));
    }
    mob.send(Message::Text(json!({"type":"cmd","windowId":"win-4","action":"cancel"}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut shared).await["windowId"],"win-4");
    shared.send(Message::Text(json!({"type":"window:close","windowId":"win-4"}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut mob).await["sessions"].as_array().unwrap().len(),3);
    // 7. Notification win-1 -> mobile
    w1.send(Message::Text(json!({ "type": "notify", "kind": "approval", "title": "Approve bash", "body": "cargo test" }).to_string().into())).await.unwrap();
    let notif = next_json(&mut mob).await;
    assert_eq!(notif["type"], "notify");

    // 8. Revoke mobile device -> socket closes with 4003
    let rev = http
        .post(format!("{base}/api/devices/{mob_id}/revoke"))
        .bearer_auth(m_token)
        .send()
        .await
        .unwrap();
    assert_eq!(rev.status(), 200);
    let close_msg = mob.next().await.unwrap().unwrap();
    match close_msg {
        Message::Close(Some(frame)) => assert_eq!(u16::from(frame.code), 4003),
        other => panic!("expected close 4003, got {other:?}"),
    }

    server.abort();
}

async fn serve() -> (String, tokio::task::JoinHandle<()>) {
    let state = AppState::new(Path::new(":memory:")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router(state, None).into_make_service_with_connect_info::<std::net::SocketAddr>()).await;
    });
    (format!("http://{addr}"), server)
}

#[tokio::test]
async fn cors_allows_known_origins_only() {
    let (base, server) = serve().await;
    let http = reqwest::Client::new();
    let allowed = http
        .get(format!("{base}/health"))
        .header("Origin", "https://cortex.itsash.in")
        .send()
        .await
        .unwrap();
    assert_eq!(
        allowed.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()),
        Some("https://cortex.itsash.in")
    );
    let denied = http
        .get(format!("{base}/health"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert!(denied.headers().get("access-control-allow-origin").is_none());
    server.abort();
}

#[tokio::test]
async fn register_is_rate_limited_and_ignores_forwarded_for() {
    let (base, server) = serve().await;
    let http = reqwest::Client::new();
    for i in 0..6 {
        let res = http
            .post(format!("{base}/api/machine/register"))
            .header("X-Forwarded-For", format!("203.0.113.{i}"))
            .json(&json!({ "name": format!("m{i}") }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 201, "register {i}");
    }
    let blocked = http
        .post(format!("{base}/api/machine/register"))
        .header("X-Forwarded-For", "198.51.100.9")
        .json(&json!({ "name": "again" }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 429);
    server.abort();
}
