//! Server <-> client over in-memory pipes (stdio framing), batches,
//! cancellation, and the Streamable HTTP handler.

use async_trait::async_trait;
use kaer_mcp::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Default)]
struct TestHandler {
    /// Set once `slow` saw its cancellation token fire.
    cancelled: Arc<AtomicBool>,
    /// Set when `slow` starts.
    started: AtomicBool,
    initialized: AtomicBool,
    ended: AtomicBool,
}

fn schema() -> Value {
    json!({"type": "object"})
}

#[async_trait]
impl ToolHandler for TestHandler {
    async fn list_tools(&self, _session: &SessionInfo) -> Vec<Tool> {
        let mut tools = vec![
            Tool::new("echo", "Echo args", schema()),
            Tool::new("image", "Return an image", schema()),
            Tool::new("fail", "Always fails", schema()),
            Tool::new("slow", "Waits for cancellation", schema()),
            Tool::new("progress", "Reports progress", schema()),
            Tool::new("whoami", "Session info", schema()),
        ];
        for i in 0..3 {
            tools.push(Tool::new(format!("filler{i}"), "Filler", schema()));
        }
        tools
    }

    async fn call_tool(
        &self,
        session: &SessionInfo,
        name: &str,
        args: Value,
        progress: ProgressSink,
        cancel: CancellationToken,
    ) -> CallToolResult {
        match name {
            "echo" => CallToolResult::text(format!("echo {}", args)).with_structured(json!({"args": args})),
            "image" => CallToolResult::text("an image").with_content(Content::image("iVBORw0KGgo=", "image/png")),
            "fail" => CallToolResult::error("bad things at ops[3]: nope — hint: try again"),
            "slow" => {
                self.started.store(true, Ordering::SeqCst);
                // Also watch the token from its own task, like a handler that
                // runs the work on a blocking thread: that work sees the
                // cancellation even when this future is dropped.
                let (token, flag) = (cancel.clone(), self.cancelled.clone());
                tokio::spawn(async move {
                    token.cancelled().await;
                    flag.store(true, Ordering::SeqCst);
                });
                tokio::select! {
                    _ = cancel.cancelled() => self.cancelled.store(true, Ordering::SeqCst),
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                }
                CallToolResult::text("finished")
            }
            "progress" => {
                progress.report(1.0, Some(2.0), Some("half"));
                progress.report(2.0, Some(2.0), None);
                CallToolResult::text("done")
            }
            "whoami" => CallToolResult::text("me").with_structured(serde_json::to_value(session).unwrap()),
            _ => CallToolResult::error("unexpected"),
        }
    }

    fn instructions(&self) -> Option<String> {
        Some("Use the tools.".into())
    }

    async fn on_initialized(&self, _session: &SessionInfo) {
        self.initialized.store(true, Ordering::SeqCst);
    }

    fn on_session_end(&self, _session: &SessionInfo) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

fn make_server(handler: Arc<TestHandler>, page: usize) -> Arc<McpServer> {
    Arc::new(McpServer::new(Implementation::new("kaer-test", "0.0.1"), handler).with_page_size(page))
}

struct Pair {
    client: McpClient,
    handler: Arc<TestHandler>,
    notes: Arc<parking_lot::Mutex<Vec<JsonRpcNotification>>>,
    server_task: tokio::task::JoinHandle<std::io::Result<()>>,
}

async fn pair(page: usize) -> Pair {
    let handler = Arc::new(TestHandler::default());
    let server = make_server(handler.clone(), page);
    let (client_io, server_io) = tokio::io::duplex(1 << 16);
    let (sr, sw) = tokio::io::split(server_io);
    let server_task = tokio::spawn(serve_stdio(server, sr, sw));
    let (cr, cw) = tokio::io::split(client_io);
    let notes = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let sink = notes.clone();
    let options = ClientOptions {
        on_notification: Some(Arc::new(move |n: &JsonRpcNotification| sink.lock().push(n.clone()))),
        ..Default::default()
    };
    let client = McpClient::connect_io(cr, cw, options).await.expect("handshake");
    Pair { client, handler, notes, server_task }
}

async fn wait_for(mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn handshake_and_initialized() {
    let p = pair(0).await;
    assert_eq!(p.client.server_info().name, "kaer-test");
    assert_eq!(p.client.instructions(), Some("Use the tools."));
    assert_eq!(p.client.protocol_version(), LATEST_PROTOCOL_VERSION);
    assert_eq!(p.client.capabilities().tools.as_ref().and_then(|t| t.list_changed), Some(true));
    assert!(p.client.capabilities().logging.is_some());
    assert!(p.client.capabilities().resources.is_none());
    let handler = p.handler.clone();
    wait_for(|| handler.initialized.load(Ordering::SeqCst)).await;
    p.client.ping().await.unwrap();
    let who = p.client.call_tool("whoami", json!({}), None).await.unwrap();
    let info = who.structured_content.unwrap();
    assert_eq!(info["client_name"], "kaer-studio");
    assert_eq!(info["agent_name"], "kaer-studio");
    assert_eq!(info["protocol_version"], LATEST_PROTOCOL_VERSION);
    assert_eq!(info["id"].as_str().unwrap().len(), 32);
}

#[tokio::test]
async fn tools_list_pagination() {
    let p = pair(2).await;
    let first = p.client.request("tools/list", Some(json!({})), None).await.unwrap();
    assert_eq!(first["tools"].as_array().unwrap().len(), 2);
    let cursor = first["nextCursor"].as_str().unwrap().to_string();
    let second = p.client.request("tools/list", Some(json!({"cursor": cursor})), None).await.unwrap();
    assert_eq!(second["tools"][0]["name"], "fail");
    let bad = p.client.request("tools/list", Some(json!({"cursor": "zzz"})), None).await.unwrap_err();
    assert!(matches!(bad, McpError::Rpc(ref e) if e.code == INVALID_PARAMS), "{bad:?}");
    let all = p.client.list_tools().await.unwrap();
    let names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["echo", "image", "fail", "slow", "progress", "whoami", "filler0", "filler1", "filler2"]);
    assert_eq!(all[0].input_schema, schema());
}

#[tokio::test]
async fn tools_call_results() {
    let p = pair(0).await;
    let r = p.client.call_tool("echo", json!({"x": 1}), None).await.unwrap();
    assert!(!r.is_error());
    assert_eq!(r.joined_text(), "echo {\"x\":1}");
    assert_eq!(r.structured_content, Some(json!({"args": {"x": 1}})));

    let r = p.client.call_tool("echo", Value::Null, None).await.unwrap();
    assert_eq!(r.structured_content, Some(json!({"args": {}})));

    let r = p.client.call_tool("image", json!({}), None).await.unwrap();
    assert_eq!(r.content.len(), 2);
    match &r.content[1] {
        Content::Image(img) => {
            assert_eq!(img.mime_type, "image/png");
            assert_eq!(img.data, "iVBORw0KGgo=");
        }
        other => panic!("expected image, got {other:?}"),
    }

    let r = p.client.call_tool("fail", json!({}), None).await.unwrap();
    assert!(r.is_error());
    assert!(r.joined_text().contains("hint"));

    let r = p.client.call_tool("ecoh", json!({}), None).await.unwrap();
    assert!(r.is_error());
    let text = r.joined_text();
    assert!(text.contains("unknown tool \"ecoh\""), "{text}");
    assert!(text.contains("Did you mean \"echo\"?"), "{text}");

    let r = p.client.call_tool("zzzzzzzzzz", json!({}), None).await.unwrap();
    assert!(r.is_error());
    assert!(!r.joined_text().contains("Did you mean"));

    for params in [json!({"name": 5}), json!({"name": "echo", "arguments": "nope"}), json!({})] {
        let e = p.client.request("tools/call", Some(params), None).await.unwrap_err();
        assert!(matches!(e, McpError::Rpc(ref e) if e.code == INVALID_PARAMS), "{e:?}");
    }
    let e = p.client.request("nope/nothing", None, None).await.unwrap_err();
    assert!(matches!(e, McpError::Rpc(ref e) if e.code == METHOD_NOT_FOUND), "{e:?}");
    let e = p.client.request("resources/list", None, None).await.unwrap_err();
    assert!(matches!(e, McpError::Rpc(ref e) if e.code == METHOD_NOT_FOUND), "{e:?}");
    p.client.request("logging/setLevel", Some(json!({"level": "warning"})), None).await.unwrap();
    let e = p.client.request("logging/setLevel", Some(json!({"level": "loud"})), None).await.unwrap_err();
    assert!(matches!(e, McpError::Rpc(ref e) if e.code == INVALID_PARAMS), "{e:?}");
}

#[tokio::test]
async fn concurrent_calls() {
    let p = pair(0).await;
    let futs = (0..20).map(|i| {
        let c = p.client.clone();
        async move { c.call_tool("echo", json!({"i": i}), None).await.unwrap() }
    });
    let results = futures::future::join_all(futs).await;
    for (i, r) in results.iter().enumerate() {
        assert_eq!(r.structured_content.as_ref().unwrap()["args"]["i"], json!(i));
    }
}

#[tokio::test]
async fn progress_notifications() {
    let p = pair(0).await;
    let params = json!({"name": "progress", "arguments": {}, "_meta": {"progressToken": "tok-1"}});
    let r = p.client.request("tools/call", Some(params), None).await.unwrap();
    assert_eq!(r["content"][0]["text"], "done");
    let notes = p.notes.clone();
    wait_for(|| notes.lock().len() >= 2).await;
    let notes = p.notes.lock().clone();
    assert_eq!(notes[0].method, "notifications/progress");
    let params = notes[0].params.clone().unwrap();
    assert_eq!(params, json!({"progressToken": "tok-1", "progress": 1.0, "total": 2.0, "message": "half"}));
}

#[tokio::test]
async fn cancellation_by_timeout() {
    let p = pair(0).await;
    let err = p.client.call_tool("slow", json!({}), Some(Duration::from_millis(200))).await.unwrap_err();
    assert!(matches!(err, McpError::Timeout { .. }), "{err:?}");
    let handler = p.handler.clone();
    wait_for(|| handler.cancelled.load(Ordering::SeqCst)).await;
    // The connection is still usable.
    p.client.ping().await.unwrap();
}

#[tokio::test]
async fn abandoned_call_is_cancelled_on_the_server() {
    let p = pair(0).await;
    let client = p.client.clone();
    let call = tokio::spawn(async move { client.call_tool("slow", json!({}), None).await });
    let handler = p.handler.clone();
    wait_for(|| handler.started.load(Ordering::SeqCst)).await;
    // The caller stops waiting (an agent cancelled its call): the request is
    // withdrawn and the server told, so it stops working on it.
    call.abort();
    wait_for(|| handler.cancelled.load(Ordering::SeqCst)).await;
    p.client.ping().await.unwrap();
}

#[tokio::test]
async fn clean_eof_ends_session() {
    let p = pair(0).await;
    let handler = p.handler.clone();
    p.client.close().await;
    let res = tokio::time::timeout(Duration::from_secs(5), p.server_task).await.expect("server ends").unwrap();
    assert!(res.is_ok(), "{res:?}");
    assert!(handler.ended.load(Ordering::SeqCst));
    assert!(matches!(p.client.ping().await, Err(McpError::Closed)));
}

#[tokio::test]
async fn raw_stdio_framing() {
    let handler = Arc::new(TestHandler::default());
    let server = make_server(handler, 0);
    let (client_io, server_io) = tokio::io::duplex(1 << 16);
    let (sr, sw) = tokio::io::split(server_io);
    let task = tokio::spawn(serve_stdio(server, sr, sw));
    let (cr, mut cw) = tokio::io::split(client_io);
    let mut lines = BufReader::new(cr).lines();
    cw.write_all(b"this is not json\n\n").await.unwrap();
    let line = lines.next_line().await.unwrap().unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["error"]["code"], json!(PARSE_ERROR));
    assert_eq!(v["id"], Value::Null);
    // Requests piped then EOF: answers still arrive.
    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "ping"},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": "two", "method": "tools/call", "params": {"name": "echo", "arguments": {"a": 1}}}
    ]);
    cw.write_all(format!("{batch}\n").as_bytes()).await.unwrap();
    cw.shutdown().await.unwrap();
    drop(cw);
    let line = lines.next_line().await.unwrap().unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0], json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
    assert_eq!(arr[1]["id"], "two");
    assert_eq!(arr[1]["result"]["structuredContent"]["args"]["a"], 1);
    assert!(lines.next_line().await.unwrap().is_none(), "clean EOF");
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn batches_and_invalid_messages() {
    let handler = Arc::new(TestHandler::default());
    let server = make_server(handler, 0);
    let session = Session::new("s1", Some("Tester".into()), None);
    let out = server.handle(&session, json!([])).await.unwrap();
    assert_eq!(out["error"]["code"], json!(INVALID_REQUEST));
    let out = server
        .handle(&session, json!([{"jsonrpc": "2.0", "method": "notifications/initialized"}]))
        .await;
    assert!(out.is_none());
    let out = server
        .handle(&session, json!([1, {"jsonrpc": "2.0", "id": 9, "method": "ping"}, {"jsonrpc": "2.0", "id": 10}]))
        .await
        .unwrap();
    let arr = out.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(arr[0]["error"]["code"], json!(INVALID_REQUEST));
    assert_eq!(arr[1]["result"], json!({}));
    assert_eq!(arr[2]["id"], json!(10));
    assert_eq!(arr[2]["error"]["code"], json!(INVALID_REQUEST));
    // A response from the client is accepted silently.
    assert!(server.handle(&session, json!({"jsonrpc": "2.0", "id": 4, "result": {}})).await.is_none());
    // Version negotiation and agent name from the header win over clientInfo.
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "2.0"}}});
    let out = server.handle(&session, init).await.unwrap();
    assert_eq!(out["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(out["result"]["serverInfo"]["name"], "kaer-test");
    let info = session.info();
    assert_eq!(info.agent_name.as_deref(), Some("Tester"));
    assert_eq!(info.client_name.as_deref(), Some("claude-code"));
    let bad = json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": 3}});
    assert_eq!(server.handle(&session, bad).await.unwrap()["error"]["code"], json!(INVALID_PARAMS));
}

#[tokio::test]
async fn cancelled_request_gets_no_response() {
    let handler = Arc::new(TestHandler::default());
    let server = make_server(handler.clone(), 0);
    let session = Session::new("s2", None, None);
    let call = json!({"jsonrpc": "2.0", "id": 77, "method": "tools/call", "params": {"name": "slow"}});
    let s2 = server.clone();
    let sess = session.clone();
    let task = tokio::spawn(async move { s2.handle(&sess, call).await });
    wait_for(|| session.inflight_count() == 1).await;
    let cancel = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 77, "reason": "x"}});
    assert!(server.handle(&session, cancel).await.is_none());
    let out = tokio::time::timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
    assert!(out.is_none());
    assert!(handler.cancelled.load(Ordering::SeqCst));
    assert_eq!(session.inflight_count(), 0);
}

// ---------------------------------------------------------------------------
// Streamable HTTP handler
// ---------------------------------------------------------------------------

fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn init_body() -> Vec<u8> {
    serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agent-x", "version": "1"}}}))
    .unwrap()
}

#[tokio::test]
async fn http_session_lifecycle() {
    let handler = Arc::new(TestHandler::default());
    let server = make_server(handler.clone(), 0);
    let ping = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).unwrap();

    // No session yet.
    let r = server.handle_http("POST", &h(&[]), &ping).await;
    assert_eq!(r.status, 400);
    // Bad JSON.
    let r = server.handle_http("POST", &h(&[]), b"{oops").await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json_body().unwrap()["error"]["code"], json!(PARSE_ERROR));
    // GET is not offered.
    let r = server.handle_http("GET", &h(&[]), b"").await;
    assert_eq!(r.status, 405);
    assert_eq!(r.header("allow"), Some("POST, DELETE"));

    // Initialize creates a session.
    let r = server.handle_http("POST", &h(&[("X-Kaer-Agent", "Painter Bot")]), &init_body()).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("application/json"));
    let sid = r.header("mcp-session-id").unwrap().to_string();
    assert_eq!(sid.len(), 32);
    assert!(sid.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(r.json_body().unwrap()["result"]["protocolVersion"], "2025-06-18");
    let list = server.sessions().list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].agent_name.as_deref(), Some("Painter Bot"));
    assert_eq!(list[0].client_name.as_deref(), Some("agent-x"));

    let note = serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
    let r = server.handle_http("POST", &h(&[("mcp-session-id", sid.as_str())]), &note).await;
    assert_eq!(r.status, 202);
    assert!(r.body.is_empty());
    wait_for(|| handler.initialized.load(Ordering::SeqCst)).await;

    let hdrs = h(&[("Mcp-Session-Id", sid.as_str()), ("MCP-Protocol-Version", "2025-06-18")]);
    let r = server.handle_http("POST", &hdrs, &ping).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json_body().unwrap(), json!({"jsonrpc": "2.0", "id": 2, "result": {}}));

    let call = serde_json::to_vec(&json!([{"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "echo", "arguments": {"k": "v"}}}])).unwrap();
    let r = server.handle_http("POST", &hdrs, &call).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json_body().unwrap()[0]["result"]["structuredContent"]["args"]["k"], "v");

    // Unsupported protocol version header.
    let r = server.handle_http("POST", &h(&[("Mcp-Session-Id", sid.as_str()), ("MCP-Protocol-Version", "1999-01-01")]), &ping).await;
    assert_eq!(r.status, 400);
    // Unknown session.
    let r = server.handle_http("POST", &h(&[("Mcp-Session-Id", "0123")]), &ping).await;
    assert_eq!(r.status, 404);

    // DELETE ends the session.
    assert_eq!(server.handle_http("DELETE", &h(&[]), b"").await.status, 400);
    assert_eq!(server.handle_http("DELETE", &h(&[("Mcp-Session-Id", "nope")]), b"").await.status, 404);
    let r = server.handle_http("DELETE", &h(&[("Mcp-Session-Id", sid.as_str())]), b"").await;
    assert_eq!(r.status, 200);
    assert!(handler.ended.load(Ordering::SeqCst));
    assert_eq!(server.handle_http("POST", &hdrs, &ping).await.status, 404);
    assert!(server.sessions().is_empty());
}

#[tokio::test]
async fn http_failed_initialize_keeps_no_session_and_idle_expiry() {
    let handler = Arc::new(TestHandler::default());
    let server = Arc::new(
        McpServer::new(Implementation::new("kaer-test", "0.0.1"), handler).with_session_idle(Duration::from_millis(30)),
    );
    let bad = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})).unwrap();
    let r = server.handle_http("POST", &h(&[]), &bad).await;
    assert_eq!(r.status, 200);
    assert!(r.header("mcp-session-id").is_none());
    assert_eq!(r.json_body().unwrap()["error"]["code"], json!(INVALID_PARAMS));
    assert!(server.sessions().is_empty());

    let r = server.handle_http("post", &h(&[]), &init_body()).await;
    let sid = r.header("mcp-session-id").unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let ping = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).unwrap();
    assert_eq!(server.handle_http("POST", &h(&[("Mcp-Session-Id", sid.as_str())]), &ping).await.status, 404);

    let r = server.handle_http("POST", &h(&[]), &init_body()).await;
    assert!(r.header("mcp-session-id").is_some());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(server.sessions().sweep().len(), 1);
    assert!(server.sessions().is_empty());
}

#[tokio::test]
async fn http_request_dropped_mid_call_is_cancelled_and_released() {
    let handler = Arc::new(TestHandler::default());
    let server = Arc::new(
        McpServer::new(Implementation::new("kaer-test", "0.0.1"), handler.clone())
            .with_session_idle(Duration::from_millis(50)),
    );
    let r = server.handle_http("POST", &h(&[]), &init_body()).await;
    let sid = r.header("mcp-session-id").unwrap().to_string();
    let call = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "slow"}}))
        .unwrap();
    let headers = h(&[("Mcp-Session-Id", sid.as_str())]);
    let srv = server.clone();
    let task = tokio::spawn(async move { srv.handle_http("POST", &headers, &call).await });
    wait_for(|| handler.started.load(Ordering::SeqCst)).await;
    // The HTTP client went away: the web server drops the request future.
    task.abort();
    let _ = task.await;
    // Nobody can receive the answer any more, so the work is cancelled ...
    wait_for(|| handler.cancelled.load(Ordering::SeqCst)).await;
    // ... and the call no longer counts as in flight: the idle session expires.
    tokio::time::sleep(Duration::from_millis(120)).await;
    let ended = server.sweep_sessions();
    assert_eq!(ended.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [sid.as_str()]);
}

#[test]
fn did_you_mean_suggestions() {
    use kaer_mcp::server::did_you_mean;
    let names = ["render", "read", "edit", "animate", "project"];
    assert_eq!(did_you_mean("rendr", names), Some("render"));
    assert_eq!(did_you_mean("EDIT", names), Some("edit"));
    assert_eq!(did_you_mean("animation", names), Some("animate"));
    assert_eq!(did_you_mean("qqqqqq", names), None);
}
