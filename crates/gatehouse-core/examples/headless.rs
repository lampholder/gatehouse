//! Runs the core's socket server without the Tauri shell, for testing the
//! sidecar and MCP Inspector on machines without a display:
//!
//!     cargo run -p gatehouse-core --example headless
//!
//! Listens on the same socket path as the app and reads the same
//! profiles.json. It has no Google client, so Drive tools say to sign in,
//! and there's no way to start a session: use it for the protocol, not for
//! Drive. Ctrl-C to stop.

use gatehouse_core::secrets::MemoryStore;
use gatehouse_core::services::Services;
use gatehouse_core::socket::SocketServer;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let dir = gatehouse_shared::paths::app_support_dir().expect("home directory");
    let services = Services::new(
        None,
        std::sync::Arc::new(MemoryStore::default()),
        Some(dir.clone()),
        gatehouse_shared::paths::default_audit_dir(),
    )
    .await;
    services.start().await;
    let server = SocketServer::start(services.gate.clone(), &dir)
        .await
        .expect("socket server");
    eprintln!("listening on {}", server.path().display());
    let _ = tokio::signal::ctrl_c().await;
    server.shutdown().await;
}
