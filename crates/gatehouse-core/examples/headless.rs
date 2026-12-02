//! Runs the core's socket server without the Tauri shell, for testing the
//! sidecar and MCP Inspector on machines without a display:
//!
//!     cargo run -p gatehouse-core --example headless
//!
//! Listens on the same socket path as the app. Ctrl-C to stop.

use gatehouse_core::{Core, socket::SocketServer};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let dir = gatehouse_shared::paths::app_support_dir().expect("home directory");
    let server = SocketServer::start(Core::new(), &dir)
        .await
        .expect("socket server");
    eprintln!("listening on {}", server.path().display());
    let _ = tokio::signal::ctrl_c().await;
    server.shutdown().await;
}
