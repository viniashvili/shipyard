//! Bind first, then load state: a second instance fails before it touches run files.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Result;
use tokio::net::TcpListener;

use crate::api::{self, AppState, DesktopHooks};
use crate::chat::ChatManager;
use crate::engine::Engine;
use crate::paths::{ensure_dir, orch_home};
use crate::store::Store;

/// Loopback only: the API is never exposed to the network.
pub const HOST: &str = "127.0.0.1";

/// `$PORT` if set and valid, else 4317.
pub fn default_port() -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(4317)
}

/// Start the HTTP + WebSocket server on 127.0.0.1:`port` in the background.
/// Fails with an `io::ErrorKind::AddrInUse` error (and no side effects) if the port is taken.
pub async fn start(port: u16, desktop: Option<Arc<DesktopHooks>>) -> Result<Arc<Engine>> {
    ensure_dir(orch_home())?;
    // Lock in the fresh-install or existing-user decision before anything can create projects.json.
    let _ = crate::settings::get();
    let listener = TcpListener::bind((HOST, port)).await?;
    serve(listener, desktop).await
}

/// Like [`start`], on the usual port ([`default_port`]) when it's free, so the CLI and other tools find the app's
/// server instead of starting a second one on the same data; else on a free port chosen by the OS. Returns the
/// engine and the port.
pub async fn start_on_free_port(desktop: Option<Arc<DesktopHooks>>) -> Result<(Arc<Engine>, u16)> {
    ensure_dir(orch_home())?;
    let _ = crate::settings::get();
    let listener = match TcpListener::bind((HOST, default_port())).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind((HOST, 0)).await?,
    };
    let port = listener.local_addr()?.port();
    Ok((serve(listener, desktop).await?, port))
}

async fn serve(listener: TcpListener, desktop: Option<Arc<DesktopHooks>>) -> Result<Arc<Engine>> {
    let store = Arc::new(Store::new());
    store.load();
    for project in crate::projects::list_projects() {
        if let Err(e) = crate::library::migrate_project(&project) {
            eprintln!("[library] could not migrate {}: {e}", project.name);
        }
    }
    crate::skills::global::ensure_migrated();
    let engine = Engine::new(store);
    {
        let engine = engine.clone();
        tokio::spawn(async move { engine.prune_merged_worktrees().await });
    }
    let chats = ChatManager::new(engine.clone(), listener.local_addr()?.port());
    chats.load();
    let app = api::router(AppState {
        engine: engine.clone(),
        chats,
        desktop,
    });
    tokio::spawn(async move {
        if let Err(e) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        {
            eprintln!("server stopped: {e}");
        }
    });
    Ok(engine)
}

/// True if a Shipyard server already answers on this port.
pub async fn is_running(port: u16) -> bool {
    let Ok(mut stream) = tokio::net::TcpStream::connect((HOST, port)).await else {
        return false;
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let req =
        format!("GET /api/projects HTTP/1.1\r\nHost: {HOST}:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).await.is_err() {
        return false;
    }
    let mut buf = vec![0u8; 64];
    matches!(tokio::time::timeout(std::time::Duration::from_millis(1500), stream.read(&mut buf)).await, Ok(Ok(n)) if String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"))
}
