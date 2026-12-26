use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use task_x_relay::server::{AppState, router};

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(9790);
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let data_dir = std::env::var("DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"));
    let db_path = data_dir.join("relay.sqlite");
    let static_dir = std::env::var("STATIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let local = PathBuf::from("public");
            if local.is_dir() { local } else { PathBuf::from("../docs") }
        });

    let state = AppState::new(&db_path).expect("failed to open relay SQLite database");

    // Periodic heartbeat pings to keep mobile/NAT sockets alive
    let ping_state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(25));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            ping_state.hub.ping_all();
        }
    });

    let addr: SocketAddr = format!("{host}:{port}").parse().expect("invalid HOST:PORT");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind listener");
    println!(
        "task-x-relay listening on http://{addr} (db: {}, static: {})",
        db_path.display(),
        static_dir.display()
    );

    axum::serve(listener, router(state, Some(&static_dir)).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
