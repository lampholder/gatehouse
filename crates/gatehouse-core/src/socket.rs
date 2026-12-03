//! The Unix domain socket the sidecar connects to (spec 3.3).
//!
//! - The directory is created with mode 0700 and must be a real directory
//!   owned by the current user.
//! - The socket is created with mode 0600. It is bound before the chmod, but
//!   it's inside the 0700 directory, so no other user can reach it meanwhile.
//! - Each accepted connection's peer uid (`getpeereid` on macOS,
//!   `SO_PEERCRED` on Linux, via tokio) must match ours, or it is closed.
//! - This is the app's only long-lived listener. There is no TCP listener.
//!
//! Later hardening (not v1): check the peer process's code signature matches
//! our own Team ID.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rmcp::ServiceExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use std::sync::Arc;

use crate::gate::Gate;
use crate::mcp_server::GatehouseMcp;
use crate::state::Core;

/// `sun_path` is 104 bytes on macOS (108 on Linux), including the NUL.
const MAX_SOCKET_PATH_BYTES: usize = 103;

#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    #[error("{path} is not a directory owned by you with no symlinks; refusing to use it")]
    UnsafeDirectory { path: PathBuf },
    #[error("{path} exists and isn't a socket; refusing to replace it")]
    NotASocket { path: PathBuf },
    #[error("another Gatehouse is already listening on {path}")]
    AlreadyRunning { path: PathBuf },
    #[error("socket path is too long for a Unix socket: {path}")]
    PathTooLong { path: PathBuf },
    #[error("socket I/O error at {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> SocketError + '_ {
    move |source| SocketError::Io {
        path: path.to_owned(),
        source,
    }
}

/// A running socket server. Dropping it without [`SocketServer::shutdown`]
/// stops accepting but leaves the socket file for the next start to clean up.
pub struct SocketServer {
    path: PathBuf,
    ct: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl SocketServer {
    /// Prepares `dir`, binds `dir/mcp.sock` and starts accepting connections.
    pub async fn start(gate: Arc<Gate>, dir: &Path) -> Result<Self, SocketError> {
        let core = gate.core().clone();
        ensure_private_dir(dir)?;
        let path = dir.join(gatehouse_shared::paths::SOCKET_FILE_NAME);
        if path.as_os_str().len() > MAX_SOCKET_PATH_BYTES {
            return Err(SocketError::PathTooLong { path });
        }
        remove_stale_socket(&path).await?;

        let listener = UnixListener::bind(&path).map_err(io_err(&path))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(io_err(&path))?;

        let ct = CancellationToken::new();
        let task = tokio::spawn(accept_loop(listener, gate, ct.clone()));
        let shown = path.display().to_string();
        core.update(|s| {
            s.socket_path = Some(shown);
            s.socket_error = None;
        });
        tracing::info!(path = %path.display(), "socket server listening");
        Ok(Self {
            path,
            ct,
            task: Some(task),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops accepting, closes every open connection and removes the socket file.
    pub async fn shutdown(mut self) {
        self.ct.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        let _ = fs::remove_file(&self.path);
        tracing::info!("socket server stopped");
    }
}

impl Drop for SocketServer {
    fn drop(&mut self) {
        self.ct.cancel();
    }
}

fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and can't fail.
    unsafe { libc::getuid() }
}

/// Creates `dir` if needed, then checks it is a real directory (not a
/// symlink) owned by us, and sets it to 0700.
fn ensure_private_dir(dir: &Path) -> Result<(), SocketError> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_err(dir)(e)),
    }
    let meta = fs::symlink_metadata(dir).map_err(io_err(dir))?;
    if !meta.file_type().is_dir() || meta.uid() != current_uid() {
        return Err(SocketError::UnsafeDirectory {
            path: dir.to_owned(),
        });
    }
    if meta.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(io_err(dir))?;
    }
    Ok(())
}

/// Removes a socket left behind by a crash. Refuses to touch anything that
/// isn't a socket, and refuses to start if something is still listening.
async fn remove_stale_socket(path: &Path) -> Result<(), SocketError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_err(path)(e)),
    };
    if !meta.file_type().is_socket() {
        return Err(SocketError::NotASocket {
            path: path.to_owned(),
        });
    }
    if UnixStream::connect(path).await.is_ok() {
        return Err(SocketError::AlreadyRunning {
            path: path.to_owned(),
        });
    }
    fs::remove_file(path).map_err(io_err(path))
}

async fn accept_loop(listener: UnixListener, gate: Arc<Gate>, ct: CancellationToken) {
    let uid = current_uid();
    loop {
        let stream = tokio::select! {
            _ = ct.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(e) => {
                    tracing::warn!(error = %e, "accept failed");
                    // Avoid a hot loop if accept keeps failing (e.g. out of fds).
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        match stream.peer_cred() {
            Ok(cred) if cred.uid() == uid => {}
            Ok(cred) => {
                tracing::warn!(
                    peer_uid = cred.uid(),
                    "refused socket connection from another user"
                );
                continue;
            }
            Err(e) => {
                tracing::warn!(error = %e, "refused socket connection: peer uid unavailable");
                continue;
            }
        }
        tokio::spawn(serve_connection(stream, gate.clone(), ct.child_token()));
    }
}

/// Decrements the connection count however the connection ends.
struct ConnectionGuard(Core);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.connection_closed();
    }
}

async fn serve_connection(stream: UnixStream, gate: Arc<Gate>, ct: CancellationToken) {
    let core = gate.core().clone();
    core.connection_opened();
    let _guard = ConnectionGuard(core.clone());
    tracing::info!("Claude connected");
    let server = match GatehouseMcp::new(gate).serve_with_ct(stream, ct).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "MCP initialisation failed");
            return;
        }
    };
    let _ = server.waiting().await;
    tracing::info!("Claude disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_server::tests::gate;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn creates_private_dir_and_socket() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Gatehouse");
        let server = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .unwrap();
        let dmode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let smode = fs::symlink_metadata(server.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dmode, 0o700);
        assert_eq!(smode, 0o600);
        server.shutdown().await;
        assert!(!dir.join("mcp.sock").exists());
    }

    #[tokio::test]
    async fn tightens_an_existing_loose_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Gatehouse");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let server = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        server.shutdown().await;
    }

    #[tokio::test]
    async fn refuses_a_symlinked_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("Gatehouse");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let err = SocketServer::start(gate(Core::new()).await, &link)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, SocketError::UnsafeDirectory { .. }), "{err}");
    }

    #[tokio::test]
    async fn refuses_to_replace_a_regular_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Gatehouse");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("mcp.sock"), b"not a socket").unwrap();
        let err = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, SocketError::NotASocket { .. }), "{err}");
    }

    #[tokio::test]
    async fn replaces_a_stale_socket_but_not_a_live_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Gatehouse");
        let first = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .unwrap();
        let err = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, SocketError::AlreadyRunning { .. }), "{err}");
        // Simulate a crash: stop listening but leave the file behind.
        drop(first);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(dir.join("mcp.sock").exists());
        let second = SocketServer::start(gate(Core::new()).await, &dir)
            .await
            .unwrap();
        second.shutdown().await;
    }

    #[tokio::test]
    async fn serves_mcp_and_tracks_connections() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Core::new();
        let server = SocketServer::start(gate(core.clone()).await, &tmp.path().join("G"))
            .await
            .unwrap();

        let stream = UnixStream::connect(server.path()).await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut lines = BufReader::new(r).lines();
        let send = |v: serde_json::Value| format!("{v}\n");

        w.write_all(send(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}})).as_bytes()).await.unwrap();
        let init: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "gatehouse");
        w.write_all(
            send(serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .as_bytes(),
        )
        .await
        .unwrap();

        w.write_all(
            send(serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).as_bytes(),
        )
        .await
        .unwrap();
        let list: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "gatehouse_status");

        w.write_all(send(serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"gatehouse_status","arguments":{}}})).as_bytes()).await.unwrap();
        let call: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert!(
            call["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("No active profile")
        );
        assert_eq!(core.snapshot().claude_connections, 1);

        drop(w);
        drop(lines);
        for _ in 0..50 {
            if core.snapshot().claude_connections == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(core.snapshot().claude_connections, 0);
        server.shutdown().await;
    }
}
