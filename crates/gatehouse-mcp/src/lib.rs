//! `gatehouse-mcp`: the sidecar Claude Desktop launches (spec 3.2).
//!
//! It holds no secrets and makes no network requests. It reads no files except
//! the socket path, and it never touches the Keychain.
//!
//! - **Connected**: every newline-delimited JSON-RPC message is forwarded
//!   unchanged between stdio and the app's socket. The sidecar only peeks at
//!   each message to remember which requests are still waiting for an answer
//!   and to keep a copy of the client's `initialize` request.
//! - **Fallback** (app closed, or the connection dropped): a minimal built-in
//!   server answers `initialize`, `ping` and `tools/list` with the shared tool
//!   list, and every `tools/call` with `isError: true` and
//!   [`messages::NOT_RUNNING`]. Requests still waiting when the connection
//!   dropped get the same fallback answer, so Claude is never left hanging.
//! - **Reconnect**: before answering a request in fallback, the sidecar
//!   tries the socket again. If the app is back, it replays the client's
//!   `initialize` under its own id, swallows the reply, sends
//!   `notifications/initialized`, and then forwards as usual. So opening
//!   Gatehouse after Claude Desktop works without restarting Claude.
//!   It then tells the client `notifications/tools/list_changed`: the app
//!   may be a newer version with more tools than the list the client has.
//!   (This goes beyond spec 3.2, which only asks for the fallback.)

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gatehouse_shared::{SERVER_NAME, SERVER_VERSION, messages, tools};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

/// Id used when replaying `initialize` on reconnect. Clients don't use string
/// ids with this prefix, and the reply is swallowed, never forwarded.
const REINIT_ID: &str = "gatehouse-sidecar-reinit";

/// Sent to the client after a reconnect, so it asks for the tool list again.
const LIST_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;

/// Protocol version the fallback offers if the client didn't name one.
const FALLBACK_PROTOCOL_VERSION: &str = "2025-06-18";

/// How long to wait for the app to answer a replayed `initialize`.
const REINIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Why the sidecar refused to use the socket. Every case means fallback mode.
#[derive(Debug)]
pub enum ConnectError {
    Missing,
    NotOwnedByUs,
    NotASocket,
    PeerNotUs,
    Io(io::Error),
}

fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and can't fail.
    unsafe { libc::getuid() }
}

/// Connects to the app, checking that the socket file is a socket owned by
/// us and that the process listening on it runs as us.
pub async fn connect(path: &Path) -> Result<UnixStream, ConnectError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ConnectError::Missing),
        Err(e) => return Err(ConnectError::Io(e)),
    };
    if !meta.file_type().is_socket() {
        return Err(ConnectError::NotASocket);
    }
    if meta.uid() != current_uid() {
        return Err(ConnectError::NotOwnedByUs);
    }
    let stream = UnixStream::connect(path).await.map_err(ConnectError::Io)?;
    match stream.peer_cred() {
        Ok(c) if c.uid() == current_uid() => Ok(stream),
        Ok(_) => Err(ConnectError::PeerNotUs),
        Err(e) => Err(ConnectError::Io(e)),
    }
}

struct Connection {
    reader: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Connection {
    fn new(stream: UnixStream) -> Self {
        let (r, w) = stream.into_split();
        Self {
            reader: BufReader::new(r).lines(),
            writer: w,
        }
    }

    async fn send(&mut self, line: &str) -> io::Result<()> {
        self.writer.write_all(line.as_bytes()).await?;
        self.writer.write_all(b"\n").await?;
        self.writer.flush().await
    }
}

/// Requests forwarded to the app and not yet answered, keyed by their id's
/// JSON text. The value is the request, so fallback can answer it if the
/// connection drops.
type Pending = HashMap<String, Value>;

struct Sidecar<W> {
    socket_path: PathBuf,
    out: W,
    conn: Option<Connection>,
    pending: Pending,
    /// The client's `initialize` request, kept for replay on reconnect.
    init_request: Option<Value>,
}

/// Runs the sidecar until stdin closes.
pub async fn run<R, W>(socket_path: PathBuf, input: R, output: W) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut input = BufReader::new(input).lines();
    let mut sc = Sidecar {
        socket_path,
        out: output,
        conn: None,
        pending: Pending::new(),
        init_request: None,
    };
    // At startup the client hasn't initialised yet, so a plain connect is enough.
    if let Ok(stream) = connect(&sc.socket_path).await {
        sc.conn = Some(Connection::new(stream));
    }

    loop {
        // Borrow the socket reader only for the select, so the handlers below
        // can take &mut self freely.
        enum Event {
            Stdin(io::Result<Option<String>>),
            Socket(io::Result<Option<String>>),
        }
        let event = match sc.conn.as_mut() {
            Some(conn) => tokio::select! {
                line = input.next_line() => Event::Stdin(line),
                line = conn.reader.next_line() => Event::Socket(line),
            },
            None => Event::Stdin(input.next_line().await),
        };
        match event {
            Event::Stdin(Ok(Some(line))) => sc.on_client_line(line).await?,
            Event::Stdin(Ok(None)) => return Ok(()),
            Event::Stdin(Err(e)) => return Err(e),
            Event::Socket(Ok(Some(line))) => sc.on_app_line(line).await?,
            Event::Socket(Ok(None) | Err(_)) => sc.connection_lost().await?,
        }
    }
}

impl<W: AsyncWrite + Unpin> Sidecar<W> {
    async fn write_out(&mut self, msg: &str) -> io::Result<()> {
        self.out.write_all(msg.as_bytes()).await?;
        self.out.write_all(b"\n").await?;
        self.out.flush().await
    }

    async fn on_client_line(&mut self, line: String) -> io::Result<()> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let parsed: Option<Value> = serde_json::from_str(&line).ok();
        let is_request = parsed
            .as_ref()
            .is_some_and(|v| v.get("method").is_some() && v.get("id").is_some());
        if let Some(v) = parsed.as_ref().filter(|v| v["method"] == "initialize") {
            self.init_request = Some(v.clone());
        }

        if self.conn.is_none() && is_request {
            self.try_reconnect(parsed.as_ref()).await?;
        }

        if let Some(conn) = self.conn.as_mut() {
            if conn.send(&line).await.is_ok() {
                if let Some(v) = parsed.filter(|_| is_request) {
                    self.pending.insert(v["id"].to_string(), v);
                }
                return Ok(());
            }
            // Write failed: the app went away. Answer what was in flight,
            // then handle this message in fallback.
            self.connection_lost().await?;
        }

        match parsed {
            Some(v) if is_request => {
                let reply = fallback_reply(&v);
                self.write_out(&reply.to_string()).await
            }
            Some(_) => Ok(()), // notifications and client responses: nothing to do
            None => {
                let reply = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}});
                self.write_out(&reply.to_string()).await
            }
        }
    }

    async fn on_app_line(&mut self, line: String) -> io::Result<()> {
        if let Ok(v) = serde_json::from_str::<Value>(&line)
            && v.get("method").is_none()
            && let Some(id) = v.get("id")
        {
            self.pending.remove(&id.to_string());
        }
        self.write_out(&line).await
    }

    /// The socket closed or errored: drop it and answer every pending request
    /// from the fallback, so the client is never left waiting.
    async fn connection_lost(&mut self) -> io::Result<()> {
        self.conn = None;
        let pending: Vec<Value> = self.pending.drain().map(|(_, v)| v).collect();
        for req in pending {
            let reply = fallback_reply(&req);
            self.write_out(&reply.to_string()).await?;
        }
        Ok(())
    }

    /// Tries to reach the app again. If the client has already initialised
    /// with someone else (us, in fallback), replays its `initialize` so the
    /// app's server is in the same state the client thinks it is.
    async fn try_reconnect(&mut self, current: Option<&Value>) -> io::Result<()> {
        let Ok(stream) = connect(&self.socket_path).await else {
            return Ok(());
        };
        let mut conn = Connection::new(stream);
        let current_is_init = current.is_some_and(|v| v["method"] == "initialize");
        if !current_is_init {
            let Some(init) = self.init_request.clone() else {
                // Client never initialised; let the app see whatever comes next.
                self.conn = Some(conn);
                return Ok(());
            };
            if replay_initialize(&mut conn, init).await.is_err() {
                return Ok(());
            }
            self.conn = Some(conn);
            // The app may have been upgraded while it was away, and the
            // client's tool list may be ours or an older app's.
            return self.write_out(LIST_CHANGED).await;
        }
        self.conn = Some(conn);
        Ok(())
    }
}

async fn replay_initialize(conn: &mut Connection, mut init: Value) -> Result<(), ()> {
    init["id"] = json!(REINIT_ID);
    conn.send(&init.to_string()).await.map_err(|_| ())?;
    let wait = async {
        loop {
            match conn.reader.next_line().await {
                Ok(Some(line)) => {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if v["id"] == REINIT_ID {
                        return if v.get("result").is_some() {
                            Ok(())
                        } else {
                            Err(())
                        };
                    }
                }
                _ => return Err(()),
            }
        }
    };
    tokio::time::timeout(REINIT_TIMEOUT, wait)
        .await
        .map_err(|_| ())??;
    conn.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())
        .await
        .map_err(|_| ())
}

/// The built-in server's answer to a request (spec 3.2).
pub fn fallback_reply(req: &Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => {
            // Echo the client's version: the fallback uses nothing that
            // differs between protocol versions.
            let version = req["params"]["protocolVersion"]
                .as_str()
                .unwrap_or(FALLBACK_PROTOCOL_VERSION);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": true } },
                "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
                "instructions": messages::SERVER_INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::tool_list() }),
        "tools/call" => json!({
            "content": [{ "type": "text", "text": messages::NOT_RUNNING }],
            "isError": true,
        }),
        other => {
            return json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("Method not found: {other}")}});
        }
    };
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_call_is_an_error_with_the_spec_text() {
        let r = fallback_reply(
            &json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"gatehouse_status"}}),
        );
        assert_eq!(r["id"], 7);
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], messages::NOT_RUNNING);
    }

    #[test]
    fn fallback_lists_the_shared_tools() {
        let r = fallback_reply(&json!({"jsonrpc":"2.0","id":"a","method":"tools/list"}));
        assert_eq!(r["result"]["tools"], json!(tools::tool_list()));
    }

    #[test]
    fn fallback_initialize_echoes_the_protocol_version() {
        let r = fallback_reply(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], SERVER_NAME);
    }

    #[test]
    fn fallback_rejects_unknown_methods() {
        let r = fallback_reply(&json!({"jsonrpc":"2.0","id":1,"method":"resources/list"}));
        assert_eq!(r["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn refuses_a_regular_file_at_the_socket_path() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("mcp.sock");
        std::fs::write(&p, b"x").unwrap();
        assert!(matches!(connect(&p).await, Err(ConnectError::NotASocket)));
    }

    #[tokio::test]
    async fn missing_socket_means_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(matches!(
            connect(&tmp.path().join("nope")).await,
            Err(ConnectError::Missing)
        ));
    }
}
