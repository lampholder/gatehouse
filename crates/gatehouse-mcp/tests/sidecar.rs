//! End-to-end tests: sidecar <-> real core socket server, over in-memory stdio.

use std::path::{Path, PathBuf};
use std::time::Duration;

use std::sync::Arc;

use gatehouse_core::gate::Gate;
use gatehouse_core::secrets::MemoryStore;
use gatehouse_core::services::Services;
use gatehouse_core::socket::SocketServer;
use gatehouse_shared::messages;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::net::UnixListener;

struct Client {
    to_sidecar: DuplexStream,
    from_sidecar: Lines<BufReader<DuplexStream>>,
    next_id: i64,
}

impl Client {
    fn start(socket: PathBuf) -> Self {
        let (to_sidecar, sidecar_in) = tokio::io::duplex(64 * 1024);
        let (sidecar_out, from_sidecar) = tokio::io::duplex(64 * 1024);
        tokio::spawn(gatehouse_mcp::run(socket, sidecar_in, sidecar_out));
        Self {
            to_sidecar,
            from_sidecar: BufReader::new(from_sidecar).lines(),
            next_id: 1,
        }
    }

    async fn send(&mut self, v: Value) {
        self.to_sidecar
            .write_all(format!("{v}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(10), self.from_sidecar.next_line())
            .await
            .expect("a message in time")
            .unwrap()
            .expect("a line");
        serde_json::from_str(&line).unwrap()
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await;
        let line = tokio::time::timeout(Duration::from_secs(10), self.from_sidecar.next_line())
            .await
            .expect("reply in time")
            .unwrap()
            .expect("a line");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], id, "reply matches request: {v}");
        v
    }

    async fn initialize(&mut self) -> Value {
        let r = self
            .request("initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}))
            .await;
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await;
        r
    }

    async fn status_text(&mut self) -> (bool, String) {
        let r = self
            .request(
                "tools/call",
                json!({"name":"gatehouse_status","arguments":{}}),
            )
            .await;
        let res = &r["result"];
        (
            res["isError"] == true,
            res["content"][0]["text"].as_str().unwrap().to_owned(),
        )
    }
}

/// The app's gate, with no Google client and nothing on disk.
async fn gate() -> Arc<Gate> {
    Services::new(None, Arc::new(MemoryStore::default()), None, None)
        .await
        .gate
}

fn dir(tmp: &Path) -> PathBuf {
    tmp.join("Gatehouse")
}

#[tokio::test]
async fn app_running_calls_reach_the_app() {
    let tmp = tempfile::tempdir().unwrap();
    let gate = gate().await;
    let server = SocketServer::start(gate.clone(), &dir(tmp.path()))
        .await
        .unwrap();
    let mut c = Client::start(server.path().to_owned());
    let init = c.initialize().await;
    assert_eq!(init["result"]["serverInfo"]["name"], "gatehouse");
    let list = c.request("tools/list", json!({})).await;
    assert_eq!(list["result"]["tools"][0]["name"], "gatehouse_status");
    let (is_err, text) = c.status_text().await;
    assert!(!is_err);
    assert!(text.contains("No active profile"), "{text}");
    // Drive tools reach the app too, which refuses them with no session.
    let r = c
        .request(
            "tools/call",
            json!({"name": "drive_read_file", "arguments": {"file_id": "abc"}}),
        )
        .await;
    assert_eq!(r["result"]["isError"], true);
    assert_eq!(r["result"]["content"][0]["text"], messages::NO_SESSION);
    // ...and the refusal is in the audit log.
    let last = &gate.audit().recent()[0].entry;
    assert_eq!(last.event, "tool_call");
    assert_eq!(last.tool.as_deref(), Some("drive_read_file"));
    assert_eq!(last.decision.as_deref(), Some("refused_no_session"));
    assert_eq!(last.file_ids, Vec::<String>::new());
    server.shutdown().await;
}

#[tokio::test]
async fn app_closed_lists_tools_and_refuses_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let mut c = Client::start(dir(tmp.path()).join("mcp.sock"));
    let init = c.initialize().await;
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let list = c.request("tools/list", json!({})).await;
    assert_eq!(
        list["result"]["tools"],
        json!(gatehouse_shared::tools::tool_list())
    );
    let (is_err, text) = c.status_text().await;
    assert!(is_err);
    assert_eq!(text, messages::NOT_RUNNING);
}

#[tokio::test]
async fn opening_the_app_later_reconnects_without_restarting_claude() {
    let tmp = tempfile::tempdir().unwrap();
    let d = dir(tmp.path());
    let mut c = Client::start(d.join("mcp.sock"));
    c.initialize().await;
    assert!(c.status_text().await.0);

    let server = SocketServer::start(gate().await, &d).await.unwrap();
    // The next request reconnects, and the client hears that the tool list
    // may have changed (the app could be a newer version) before the reply.
    c.send(json!({"jsonrpc":"2.0","id":99,"method":"tools/list","params":{}}))
        .await;
    let note = c.next().await;
    assert_eq!(note["method"], "notifications/tools/list_changed");
    let list = c.next().await;
    assert_eq!(list["id"], 99);
    assert_eq!(
        list["result"]["tools"],
        json!(gatehouse_shared::tools::tool_list())
    );
    let (is_err, text) = c.status_text().await;
    assert!(!is_err, "{text}");
    assert!(text.contains("No active profile"));
    server.shutdown().await;
}

#[tokio::test]
async fn both_servers_say_the_tool_list_can_change() {
    let tmp = tempfile::tempdir().unwrap();
    let mut c = Client::start(dir(tmp.path()).join("mcp.sock"));
    let init = c.initialize().await;
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    let server = SocketServer::start(gate().await, &dir(tmp.path()))
        .await
        .unwrap();
    let mut c = Client::start(server.path().to_owned());
    let init = c.initialize().await;
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    server.shutdown().await;
}

#[tokio::test]
async fn quitting_the_app_mid_session_switches_to_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let server = SocketServer::start(gate().await, &dir(tmp.path()))
        .await
        .unwrap();
    let mut c = Client::start(server.path().to_owned());
    c.initialize().await;
    assert!(!c.status_text().await.0);
    server.shutdown().await;
    let (is_err, text) = c.status_text().await;
    assert!(is_err);
    assert_eq!(text, messages::NOT_RUNNING);
}

#[tokio::test]
async fn a_request_in_flight_when_the_app_dies_still_gets_an_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let d = dir(tmp.path());
    std::fs::create_dir(&d).unwrap();
    let path = d.join("mcp.sock");
    // A fake app that answers initialize, then dies on the first tool call.
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&line).unwrap();
            match v["method"].as_str() {
                Some("initialize") => {
                    let reply = json!({"jsonrpc":"2.0","id":v["id"],"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"gatehouse","version":"0"}}});
                    w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                }
                Some("tools/call") => return, // drop the connection without answering
                _ => {}
            }
        }
    });
    let mut c = Client::start(path);
    c.initialize().await;
    let (is_err, text) = c.status_text().await;
    assert!(is_err);
    assert_eq!(text, messages::NOT_RUNNING);
}
