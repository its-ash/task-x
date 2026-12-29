use super::*;
use futures_util::SinkExt;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub(super) async fn run(
    shared: Shared,
    key: String,
    url: String,
    token: String,
    link: mpsc::WeakSender<Value>,
    mut rx: mpsc::Receiver<Value>,
) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut code = 1006;
    if let Ok(Ok((mut ws, _))) = tokio::time::timeout(Duration::from_secs(10), connect_async(url)).await {
        let hello = json!({"type":"hello","role":"runtime","token":token});
        if ws.send(Message::Text(hello.to_string().into())).await.is_ok() {
            let mut ping = tokio::time::interval(Duration::from_secs(30));
            ping.tick().await;
            let mut last_rx = Instant::now();
            loop {
                tokio::select! {
                    out=rx.recv()=>{
                        let Some(msg)=out else {break};
                        if !matches!(tokio::time::timeout(Duration::from_secs(10),ws.send(Message::Text(msg.to_string().into()))).await,Ok(Ok(()))){break}
                    }
                    input=ws.next()=>{
                        match input {
                            Some(Ok(Message::Close(frame)))=>{if let Some(f)=frame{code=u16::from(f.code) as i32;}break}
                            Some(Ok(Message::Text(raw)))=>{
                                last_rx = Instant::now();
                                let Ok(msg)=serde_json::from_str::<Value>(&raw) else {continue};
                                if msg["type"]=="runtimeReady"{continue}
                                if msg["type"]=="ping" {if ws.send(Message::Text(json!({"type":"pong"}).to_string().into())).await.is_err(){break}continue}
                                let state=shared.lock().unwrap();
                                if !state.links.get(&key).is_some_and(|s|link.upgrade().is_some_and(|t|s.same_channel(&t))){break}
                                for (id,c) in &state.clients{
                                    if c.relay.as_ref()==Some(&key) && (msg["windowId"]==*id || msg["type"]=="mobilesOnline"){
                                        if id.starts_with("review_") && msg["type"]=="subscribe" {
                                            if let Some(tx)=state.links.get(&key){
                                                let _=tx.try_send(json!({"type":"snapshot","windowId":id,"mobileId":msg["mobileId"],"tabId":"review","busy":true,"items":[{"kind":"assistant","text":"Read-only review is running. Open Background Reviews in VS Code for the full report."}]}));
                                            }
                                        } else {let _=c.tx.try_send(rpc::notification("relay/message",msg.clone()));}
                                    }
                                }
                            }
                            Some(Ok(_))=>{last_rx = Instant::now(); continue}
                            _=>break
                        }
                    }
                    _=ping.tick()=>{
                        if last_rx.elapsed() > Duration::from_secs(100) { break; }
                        if !matches!(tokio::time::timeout(Duration::from_secs(10), ws.send(Message::Ping(Vec::new().into()))).await, Ok(Ok(()))) { break; }
                    }
                }
            }
        }
        let _ = ws.close(None).await;
    }
    let mut state = shared.lock().unwrap();
    if state.links.get(&key).is_some_and(|tx| link.upgrade().is_some_and(|t| tx.same_channel(&t))) {
        state.links.remove(&key);
        for c in state.clients.values_mut().filter(|c| c.relay.as_ref() == Some(&key)) {
            c.relay = None;
            let _ = c.tx.try_send(rpc::notification("relay/closed", json!({"code":code})));
        }
    }
}
