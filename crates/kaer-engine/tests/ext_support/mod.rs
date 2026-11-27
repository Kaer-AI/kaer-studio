//! Shared helpers for the `ext_*` tests: an in-process MCP server over plain
//! HTTP on 127.0.0.1 (built on `kaer_mcp::McpServer`) and event helpers.
#![allow(dead_code)]

use async_trait::async_trait;
use base64::Engine as _;
use kaer_engine::{Caller, Engine, Event};
use kaer_mcp::{CallToolResult, CancellationToken, Content, Implementation, McpServer, ProgressSink, SessionInfo, Tool, ToolHandler};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

/// Tools: `echo {text}`, `pixel {size?}` (a red PNG), `fail` (an error result).
struct TestTools;

/// A small solid PNG.
pub fn red_png(size: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(size, size, image::Rgba([220, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("png");
    out.into_inner()
}

#[async_trait]
impl ToolHandler for TestTools {
    async fn list_tools(&self, _session: &SessionInfo) -> Vec<Tool> {
        vec![
            Tool::new(
                "echo",
                "Echo the text back",
                json!({"type": "object", "properties": {"text": {"type": "string", "description": "What to echo"}}, "required": ["text"]}),
            ),
            Tool::new("pixel", "A red square PNG", json!({"type": "object", "properties": {"size": {"type": "integer"}}})),
            Tool::new("fail", "Always fails", json!({"type": "object", "properties": {}})),
        ]
    }

    async fn call_tool(&self, _s: &SessionInfo, name: &str, args: Value, _p: ProgressSink, _c: CancellationToken) -> CallToolResult {
        match name {
            "echo" => CallToolResult::text(format!("echo: {}", args["text"].as_str().unwrap_or(""))),
            "pixel" => {
                let size = args["size"].as_u64().unwrap_or(8).clamp(1, 512) as u32;
                let b64 = base64::engine::general_purpose::STANDARD.encode(red_png(size));
                CallToolResult::text("here is a red square").with_content(Content::image(b64, "image/png"))
            }
            "fail" => CallToolResult::error("boom: the test server always fails"),
            other => CallToolResult::error(format!("unknown tool {other}")),
        }
    }

    fn instructions(&self) -> Option<String> {
        Some("Test server for Kaer Studio.".into())
    }
}

/// A running test server; aborted on drop.
pub struct TestServer {
    pub url: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Start the test MCP server on an ephemeral loopback port (call inside a tokio runtime).
pub async fn serve() -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = Arc::new(McpServer::new(Implementation::new("kaer-test", "0.1.0"), Arc::new(TestTools)));
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let server = server.clone();
            tokio::spawn(async move {
                let _ = connection(server, stream).await;
            });
        }
    });
    TestServer { url: format!("http://127.0.0.1:{port}/mcp"), task }
}

/// One keep-alive HTTP/1.1 connection: requests with Content-Length bodies.
async fn connection(server: Arc<McpServer>, mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let head_end = loop {
            if let Some(i) = find(&buf, b"\r\n\r\n") {
                break i;
            }
            let mut chunk = [0u8; 8192];
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut lines = head.split("\r\n");
        let method = lines.next().unwrap_or("").split(' ').next().unwrap_or("").to_string();
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let len: usize = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(0);
        let body_start = head_end + 4;
        while buf.len() < body_start + len {
            let mut chunk = [0u8; 8192];
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let body = buf[body_start..body_start + len].to_vec();
        buf.drain(..body_start + len);
        let reply = server.handle_http(&method, &headers, &body).await;
        let mut out = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\n", reply.status, reply.body.len());
        for (k, v) in &reply.headers {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
        out.push_str("\r\n");
        stream.write_all(out.as_bytes()).await?;
        stream.write_all(&reply.body).await?;
        stream.flush().await?;
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Call a tool as the person on the async path (needed for ext: the handler
/// waits on the runtime).
pub async fn person(engine: &Arc<Engine>, tool: &str, args: Value) -> kaer_engine::ToolOutput {
    let out = engine.call(&Caller::person(), tool, args.clone()).await;
    assert!(!out.is_error(), "{tool} {args} failed: {}", out.text);
    out
}

/// The connection row for `id` in the engine state snapshot.
pub fn connection_row(engine: &Engine, id: &str) -> Option<Value> {
    let state = engine.state().expect("state");
    state["connections"].as_array()?.iter().find(|r| r["id"] == json!(id)).cloned()
}

/// Wait until connection `id` reaches `state` (or fail after `secs`).
pub async fn wait_state(engine: &Engine, id: &str, state: &str, secs: u64) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let row = connection_row(engine, id);
        if let Some(r) = &row {
            if r["state"] == json!(state) {
                return r.clone();
            }
        }
        assert!(Instant::now() < deadline, "{id} never reached {state}: {row:?}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Add the test server as connection `id` and wait until it is ready.
pub async fn connect(engine: &Arc<Engine>, server: &TestServer, name: &str, trusted: bool) -> String {
    let out = person(engine, "ext", json!({"action": "add", "name": name, "url": server.url, "trusted": trusted})).await;
    let id = out.data["connection"]["id"].as_str().expect("connection id").to_string();
    wait_state(engine, &id, "ready", 20).await;
    id
}

/// Assistant events of `thread` (as JSON) until its `done`, or fail after `secs`.
pub async fn assistant_events(rx: &mut broadcast::Receiver<Event>, thread: &str, secs: u64) -> Vec<Value> {
    collect(rx, secs, |v| v["type"] == "assistant" && v["thread"] == json!(thread), |v| v["event"] == "done").await
}

/// Events matching `keep` until one matches `stop` (included).
pub async fn collect(rx: &mut broadcast::Receiver<Event>, secs: u64, keep: impl Fn(&Value) -> bool, stop: impl Fn(&Value) -> bool) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out; events so far: {out:#?}");
        match tokio::time::timeout(left, rx.recv()).await {
            Ok(Ok(ev)) => {
                let v = serde_json::to_value(&ev).expect("event json");
                if keep(&v) {
                    let last = stop(&v);
                    out.push(v);
                    if last {
                        return out;
                    }
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(e)) => panic!("event bus closed: {e}"),
            Err(_) => panic!("timed out; events so far: {out:#?}"),
        }
    }
}

/// The event names in order.
pub fn kinds(events: &[Value]) -> Vec<String> {
    events.iter().map(|e| e["event"].as_str().unwrap_or("").to_string()).collect()
}
