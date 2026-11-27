//! HTTP client against a tiny hand-written HTTP/1.1 server on 127.0.0.1.

use async_trait::async_trait;
use kaer_mcp::*;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// (method, headers) of every request the test server saw.
type RequestLog = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;

struct Req {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Req {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

async fn read_request(stream: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let len: usize = headers.as_slice().header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some(Req { method, path, headers, body })
}

async fn respond(stream: &mut TcpStream, status: u16, headers: &[(String, String)], body: &[u8]) {
    let mut out = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
}

fn sse_body(messages: &[Value]) -> Vec<u8> {
    let mut s = String::from(": stream start\n\n");
    for m in messages {
        s.push_str(&format!("event: message\ndata: {m}\n\n"));
    }
    s.into_bytes()
}

fn sse_headers() -> Vec<(String, String)> {
    vec![("Content-Type".into(), "text/event-stream".into())]
}

async fn serve<F, Fut>(handler: F) -> SocketAddr
where
    F: Fn(Req, TcpStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                if let Some(req) = read_request(&mut stream).await {
                    handler(req, stream).await;
                }
            });
        }
    });
    addr
}

struct Echo;

#[async_trait]
impl ToolHandler for Echo {
    async fn list_tools(&self, _s: &SessionInfo) -> Vec<Tool> {
        (0..5).map(|i| Tool::new(format!("t{i}"), "tool", json!({"type": "object"}))).collect()
    }
    async fn call_tool(&self, s: &SessionInfo, name: &str, args: Value, _p: ProgressSink, _c: CancellationToken) -> CallToolResult {
        if name == "slow" {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        CallToolResult::text(format!("{name} by {}", s.agent_name.clone().unwrap_or_default()))
            .with_structured(json!({"args": args}))
            .with_content(Content::image("AAAA", "image/webp"))
    }
    async fn has_tool(&self, _s: &SessionInfo, name: &str) -> bool {
        name.starts_with('t') || name == "slow"
    }
}

fn http_spec(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> TransportSpec {
    let headers: BTreeMap<String, String> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    TransportSpec::Http { url: format!("http://{addr}{path}"), headers }
}

async fn wait_for(mut cond: impl FnMut() -> bool) {
    for _ in 0..300 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn streamable_http_json_round_trip() {
    let server = Arc::new(McpServer::new(Implementation::new("http-test", "1"), Arc::new(Echo)).with_page_size(2));
    let seen: RequestLog = Arc::default();
    let (srv, log) = (server.clone(), seen.clone());
    let addr = serve(move |req, mut stream| {
        let (srv, log) = (srv.clone(), log.clone());
        async move {
            log.lock().push((req.method.clone(), req.headers.clone()));
            let reply = srv.handle_http(&req.method, &req.headers, &req.body).await;
            respond(&mut stream, reply.status, &reply.headers, &reply.body).await;
        }
    })
    .await;

    let spec = http_spec(addr, "/mcp", &[("Authorization", "Bearer secret-token"), ("X-Kaer-Agent", "Remote Agent")]);
    assert!(!format!("{spec:?}").contains("secret-token"));
    let client = McpClient::connect(&spec, ClientOptions::default()).await.unwrap();
    assert_eq!(client.server_info().name, "http-test");
    let sid = client.session_id().unwrap();
    assert_eq!(sid.len(), 32);
    assert_eq!(server.sessions().list()[0].id, sid);

    let tools = client.list_tools().await.unwrap();
    assert_eq!(tools.len(), 5, "follows cursors across pages");
    let r = client.call_tool("t1", json!({"n": 1}), None).await.unwrap();
    assert_eq!(r.joined_text(), "t1 by Remote Agent");
    assert_eq!(r.structured_content, Some(json!({"args": {"n": 1}})));
    assert!(matches!(&r.content[1], Content::Image(i) if i.mime_type == "image/webp"));
    let r = client.call_tool("x9", json!({}), None).await.unwrap();
    assert!(r.is_error());
    client.ping().await.unwrap();

    let err = client.call_tool("slow", json!({}), Some(Duration::from_millis(200))).await.unwrap_err();
    assert!(matches!(err, McpError::Timeout { .. }), "{err:?}");

    {
        let log = seen.lock();
        assert!(log.iter().all(|(_, h)| h.as_slice().header("authorization").as_deref() == Some("Bearer secret-token")));
        let accept = log[0].1.as_slice().header("accept").unwrap();
        assert!(accept.contains("application/json") && accept.contains("text/event-stream"));
        assert!(log[0].1.as_slice().header("mcp-session-id").is_none());
        let later = &log[1].1;
        assert_eq!(later.as_slice().header("mcp-session-id").as_deref(), Some(sid.as_str()));
        assert_eq!(later.as_slice().header("mcp-protocol-version").as_deref(), Some(LATEST_PROTOCOL_VERSION));
    }

    client.close().await;
    assert!(client.is_closed());
    assert!(server.sessions().is_empty(), "DELETE ended the session");
    assert!(seen.lock().iter().any(|(m, _)| m == "DELETE"));
}

#[tokio::test]
async fn streamable_http_sse_responses() {
    let posted: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = posted.clone();
    let addr = serve(move |req, mut stream| {
        let log = log.clone();
        async move {
            let body = req.json();
            log.lock().push(body.clone());
            let session = vec![("Mcp-Session-Id".to_string(), "sess-abc".to_string())];
            let method = body.get("method").and_then(Value::as_str).unwrap_or("").to_string();
            let id = body.get("id").cloned().unwrap_or(Value::Null);
            match method.as_str() {
                "initialize" => {
                    let mut headers = sse_headers();
                    headers.extend(session);
                    let msgs = [
                        json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": "hello"}}),
                        json!({"jsonrpc": "2.0", "id": id, "result": {"protocolVersion": "2025-03-26",
                            "capabilities": {"tools": {}}, "serverInfo": {"name": "sse-server", "version": "9"},
                            "instructions": "be nice"}}),
                    ];
                    respond(&mut stream, 200, &headers, &sse_body(&msgs)).await;
                }
                "tools/list" => {
                    let page = if body["params"]["cursor"] == "p2" {
                        json!({"tools": [{"name": "b", "inputSchema": {"type": "object"}}]})
                    } else {
                        json!({"tools": [{"name": "a", "inputSchema": {"type": "object"}}], "nextCursor": "p2"})
                    };
                    let resp = json!({"jsonrpc": "2.0", "id": id, "result": page});
                    let headers = vec![("Content-Type".to_string(), "application/json".to_string())];
                    respond(&mut stream, 200, &headers, resp.to_string().as_bytes()).await;
                }
                "tools/call" => {
                    let msgs = [
                        json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": 1, "progress": 0.5}}),
                        json!({"jsonrpc": "2.0", "id": "srv-1", "method": "ping"}),
                        json!({"jsonrpc": "2.0", "id": "srv-2", "method": "sampling/createMessage", "params": {}}),
                        json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": "ok"}],
                            "structuredContent": {"v": 1}}}),
                        json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {"data": "after"}}),
                    ];
                    respond(&mut stream, 200, &sse_headers(), &sse_body(&msgs)).await;
                }
                _ => respond(&mut stream, 202, &[], b"").await,
            }
        }
    })
    .await;

    let notes: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = notes.clone();
    let options = ClientOptions {
        on_notification: Some(Arc::new(move |n: &JsonRpcNotification| sink.lock().push(n.method.clone()))),
        ..Default::default()
    };
    let client = McpClient::connect(&http_spec(addr, "/mcp", &[]), options).await.unwrap();
    assert_eq!(client.server_info().name, "sse-server");
    assert_eq!(client.protocol_version(), "2025-03-26");
    assert_eq!(client.instructions(), Some("be nice"));
    assert_eq!(client.session_id().as_deref(), Some("sess-abc"));
    let names: Vec<String> = client.list_tools().await.unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["a", "b"]);
    let r = client.call_tool("anything", json!({}), None).await.unwrap();
    assert_eq!(r.joined_text(), "ok");
    assert_eq!(r.structured_content, Some(json!({"v": 1})));
    // Server-to-client requests got answers POSTed back.
    let log = posted.clone();
    wait_for(|| log.lock().iter().filter(|v| v.get("id").is_some_and(|i| i == "srv-1" || i == "srv-2")).count() == 2).await;
    let replies: Vec<Value> = posted.lock().iter().filter(|v| v.get("method").is_none()).cloned().collect();
    let ping = replies.iter().find(|v| v["id"] == "srv-1").unwrap();
    assert_eq!(ping["result"], json!({}));
    let sampling = replies.iter().find(|v| v["id"] == "srv-2").unwrap();
    assert_eq!(sampling["error"]["code"], json!(METHOD_NOT_FOUND));
    let seen = notes.lock().clone();
    assert_eq!(seen[0], "notifications/message");
    assert!(seen.contains(&"notifications/progress".to_string()));
    assert!(posted.lock().iter().any(|v| v["method"] == "notifications/initialized"));
}

#[tokio::test]
async fn http_errors() {
    let addr = serve(|req, mut stream| async move {
        match req.path.as_str() {
            "/auth" => respond(&mut stream, 401, &[], b"missing token").await,
            "/gone" => {
                let body = req.json();
                if body["method"] == "initialize" {
                    let resp = json!({"jsonrpc": "2.0", "id": body["id"], "result": {"protocolVersion": "2025-06-18",
                        "capabilities": {}, "serverInfo": {"name": "g", "version": "1"}}});
                    let headers = vec![
                        ("Content-Type".to_string(), "application/json".to_string()),
                        ("Mcp-Session-Id".to_string(), "s1".to_string()),
                    ];
                    respond(&mut stream, 200, &headers, resp.to_string().as_bytes()).await;
                } else if body["method"] == "notifications/initialized" {
                    respond(&mut stream, 202, &[], b"").await;
                } else {
                    respond(&mut stream, 404, &[], b"").await;
                }
            }
            "/old" => {
                let body = req.json();
                let resp = json!({"jsonrpc": "2.0", "id": body["id"], "result": {"protocolVersion": "1999-01-01",
                    "capabilities": {}, "serverInfo": {"name": "old", "version": "1"}}});
                let headers = vec![("Content-Type".to_string(), "application/json".to_string())];
                respond(&mut stream, 200, &headers, resp.to_string().as_bytes()).await;
            }
            _ => respond(&mut stream, 500, &[], b"kaboom").await,
        }
    })
    .await;

    let err = McpClient::connect(&http_spec(addr, "/auth", &[]), ClientOptions::default()).await.unwrap_err();
    assert!(matches!(err, McpError::Http { status: 401, .. }), "{err:?}");
    assert!(err.to_string().contains("check the connection's headers / token"), "{err}");

    let err = McpClient::connect(&http_spec(addr, "/boom", &[]), ClientOptions::default()).await.unwrap_err();
    assert_eq!(err, McpError::Http { status: 500, message: "kaboom".into() });

    let err = McpClient::connect(&http_spec(addr, "/old", &[]), ClientOptions::default()).await.unwrap_err();
    assert!(matches!(err, McpError::Protocol(ref m) if m.contains("1999-01-01")), "{err:?}");

    let client = McpClient::connect(&http_spec(addr, "/gone", &[]), ClientOptions::default()).await.unwrap();
    let err = client.ping().await.unwrap_err();
    assert_eq!(err, McpError::SessionExpired);
    assert!(client.is_closed());
    assert_eq!(client.exit_error(), Some(McpError::SessionExpired));

    // Nothing listening.
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead.local_addr().unwrap();
    drop(dead);
    let err = McpClient::connect(&http_spec(dead_addr, "/mcp", &[]), ClientOptions::default()).await.unwrap_err();
    assert!(matches!(err, McpError::Network { .. }), "{err:?}");

    let bad = TransportSpec::Http { url: "ftp://x".into(), headers: BTreeMap::new() };
    assert!(matches!(McpClient::connect(&bad, ClientOptions::default()).await, Err(McpError::Config(_))));
}

#[tokio::test]
async fn legacy_sse_transport() {
    let server = Arc::new(McpServer::new(Implementation::new("legacy", "1"), Arc::new(Echo)));
    let session = Session::new("legacy-session", Some("Old Agent".into()), None);
    let stream_tx: Arc<Mutex<Option<mpsc::UnboundedSender<String>>>> = Arc::default();
    let (srv, sess, chan) = (server.clone(), session.clone(), stream_tx.clone());
    let addr = serve(move |req, mut stream| {
        let (srv, sess, chan) = (srv.clone(), sess.clone(), chan.clone());
        async move {
            if req.method == "GET" && req.path == "/sse" {
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                *chan.lock() = Some(tx);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                if stream.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let _ = stream.write_all(b"event: endpoint\ndata: /messages?sessionId=1\n\n").await;
                let _ = stream.flush().await;
                while let Some(ev) = rx.recv().await {
                    if stream.write_all(ev.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                        break;
                    }
                }
            } else if req.method == "POST" && req.path.starts_with("/messages") {
                if let Some(reply) = srv.handle(&sess, req.json()).await {
                    let tx = chan.lock().clone();
                    if let Some(tx) = tx {
                        let _ = tx.send(format!("event: message\ndata: {reply}\n\n"));
                    }
                }
                respond(&mut stream, 202, &[], b"Accepted").await;
            } else {
                respond(&mut stream, 404, &[], b"").await;
            }
        }
    })
    .await;
    let spec = TransportSpec::Sse { url: format!("http://{addr}/sse"), headers: BTreeMap::new() };
    let client = McpClient::connect(&spec, ClientOptions::default()).await.unwrap();
    assert_eq!(client.server_info().name, "legacy");
    assert_eq!(client.list_tools().await.unwrap().len(), 5);
    let r = client.call_tool("t3", json!({"z": true}), None).await.unwrap();
    assert_eq!(r.joined_text(), "t3 by Old Agent");
    client.close().await;
    assert!(client.is_closed());
}

/// (method, `Mcp-Session-Id` it carried) of every POST.
type PostLog = Arc<Mutex<Vec<(String, Option<String>)>>>;

fn init_result(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
        "serverInfo": {"name": "restartable", "version": "1"}}})
}

fn json_headers(session: Option<&str>) -> Vec<(String, String)> {
    let mut h = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(s) = session {
        h.push(("Mcp-Session-Id".to_string(), s.to_string()));
    }
    h
}

#[tokio::test]
async fn close_and_notify_are_bounded_on_a_stalled_server() {
    let addr = serve(|req, mut stream| async move {
        let body = req.json();
        if req.method == "DELETE" || body["method"] == "notifications/stall" {
            // Take the request and never answer it.
            tokio::time::sleep(Duration::from_secs(60)).await;
            drop(stream);
        } else if body["method"] == "initialize" {
            respond(&mut stream, 200, &json_headers(Some("s-stall")), init_result(&body["id"]).to_string().as_bytes()).await;
        } else {
            respond(&mut stream, 202, &[], b"").await;
        }
    })
    .await;
    let options = ClientOptions { request_timeout: Duration::from_millis(300), ..Default::default() };
    let client = McpClient::connect(&http_spec(addr, "/mcp", &[]), options).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(5), client.notify("notifications/stall", None))
        .await
        .expect("notify gives up after the request timeout")
        .unwrap_err();
    assert!(matches!(err, McpError::Timeout { .. }), "{err:?}");
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(10), client.close()).await.expect("close does not wait for the DELETE forever");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(client.is_closed());
}

#[tokio::test]
async fn expired_http_session_is_initialized_again() {
    // Session ids s1, s2, …; clearing `live` is a server restart.
    let live: Arc<Mutex<(u32, Vec<String>)>> = Arc::default();
    let seen: PostLog = Arc::default();
    let (state, log) = (live.clone(), seen.clone());
    let addr = serve(move |req, mut stream| {
        let (state, log) = (state.clone(), log.clone());
        async move {
            let body = req.json();
            let method = body["method"].as_str().unwrap_or("").to_string();
            let sid = req.headers.as_slice().header("mcp-session-id");
            log.lock().push((method.clone(), sid.clone()));
            if method == "initialize" {
                let new = {
                    let mut s = state.lock();
                    s.0 += 1;
                    let id = format!("s{}", s.0);
                    s.1.push(id.clone());
                    id
                };
                respond(&mut stream, 200, &json_headers(Some(&new)), init_result(&body["id"]).to_string().as_bytes()).await;
                return;
            }
            let known = sid.as_ref().is_some_and(|s| state.lock().1.contains(s));
            if !known {
                respond(&mut stream, 404, &[], b"").await;
            } else if body.get("id").is_none() {
                respond(&mut stream, 202, &[], b"").await;
            } else {
                // Slow enough that concurrent calls overlap the restart.
                tokio::time::sleep(Duration::from_millis(50)).await;
                let text = format!("{method} via {}", sid.unwrap_or_default());
                let resp = json!({"jsonrpc": "2.0", "id": body["id"], "result": {"content": [{"type": "text", "text": text}]}});
                respond(&mut stream, 200, &json_headers(None), resp.to_string().as_bytes()).await;
            }
        }
    })
    .await;
    let notes: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = notes.clone();
    let options = ClientOptions {
        on_notification: Some(Arc::new(move |n: &JsonRpcNotification| sink.lock().push(n.method.clone()))),
        ..Default::default()
    };
    let client = McpClient::connect(&http_spec(addr, "/mcp", &[]), options).await.unwrap();
    assert_eq!(client.session_id().as_deref(), Some("s1"));
    assert_eq!(client.call_tool("a", json!({}), None).await.unwrap().joined_text(), "tools/call via s1");

    // The server restarted and forgot the session: the next calls start a
    // new one (once, however many calls hit the 404) and still succeed.
    live.lock().1.clear();
    let (a, b) = tokio::join!(client.call_tool("a", json!({}), None), client.call_tool("b", json!({}), None));
    assert_eq!(a.unwrap().joined_text(), "tools/call via s2");
    assert_eq!(b.unwrap().joined_text(), "tools/call via s2");
    assert_eq!(client.session_id().as_deref(), Some("s2"));
    assert!(!client.is_closed());
    let log = seen.lock().clone();
    let inits: Vec<&Option<String>> = log.iter().filter(|(m, _)| m == "initialize").map(|(_, s)| s).collect();
    assert_eq!(inits, [&None, &None], "a new initialize, without the dead session id: {log:?}");
    assert_eq!(log.iter().filter(|(m, _)| m == "notifications/initialized").count(), 2, "{log:?}");
    // The tools may have changed with the server: listeners are told to re-list.
    assert!(notes.lock().iter().any(|m| m == "notifications/tools/list_changed"));
}

/// Sessions of [`restarting_server`].
#[derive(Default)]
struct Restarting {
    /// Sessions created so far (ids s1, s2, …).
    created: u32,
    /// Sessions the server knows; a restart clears them.
    live: Vec<String>,
    /// Sessions whose `notifications/initialized` arrived.
    ready: Vec<String>,
}

/// A server that, like servers enforcing the MCP lifecycle, refuses
/// requests in a session before its `notifications/initialized`. Clearing
/// `live` is a restart. Initialize number `n` sends its headers (with the
/// new session id) at once and its body after `delay(n)`.
async fn restarting_server(delay: fn(u32) -> Duration) -> (SocketAddr, Arc<Mutex<Restarting>>) {
    let state: Arc<Mutex<Restarting>> = Arc::default();
    let shared = state.clone();
    let addr = serve(move |req, mut stream| {
        let state = shared.clone();
        async move {
            let body = req.json();
            let method = body["method"].as_str().unwrap_or("").to_string();
            let sid = req.headers.as_slice().header("mcp-session-id");
            if method == "initialize" {
                let (new, n) = {
                    let mut s = state.lock();
                    s.created += 1;
                    let id = format!("s{}", s.created);
                    s.live.push(id.clone());
                    (id, s.created)
                };
                let reply = init_result(&body["id"]).to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\
                     Mcp-Session-Id: {new}\r\n\r\n",
                    reply.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.flush().await;
                tokio::time::sleep(delay(n)).await;
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.flush().await;
                return;
            }
            let (known, ready) = {
                let s = state.lock();
                let has = |list: &[String]| sid.as_ref().is_some_and(|x| list.contains(x));
                (has(&s.live), has(&s.ready))
            };
            if !known {
                respond(&mut stream, 404, &[], b"").await;
            } else if body.get("id").is_none() {
                if method == "notifications/initialized" {
                    state.lock().ready.extend(sid);
                }
                respond(&mut stream, 202, &[], b"").await;
            } else {
                let resp = if ready {
                    let text = format!("{method} via {}", sid.unwrap_or_default());
                    json!({"jsonrpc": "2.0", "id": body["id"], "result": {"content": [{"type": "text", "text": text}]}})
                } else {
                    json!({"jsonrpc": "2.0", "id": body["id"],
                        "error": {"code": -32602, "message": "request before initialization was complete"}})
                };
                respond(&mut stream, 200, &json_headers(None), resp.to_string().as_bytes()).await;
            }
        }
    })
    .await;
    (addr, state)
}

/// Waits until initialize number `n` reached the server, and a moment more
/// for its headers to reach the client.
async fn initialize_answering(state: &Mutex<Restarting>, n: u32) {
    wait_for(|| state.lock().created >= n).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn calls_during_a_new_session_wait_for_its_handshake() {
    let (addr, state) = restarting_server(|n| Duration::from_millis(if n == 2 { 300 } else { 0 })).await;
    let client = McpClient::connect(&http_spec(addr, "/mcp", &[]), ClientOptions::default()).await.unwrap();
    assert_eq!(client.call_tool("a", json!({}), None).await.unwrap().joined_text(), "tools/call via s1");
    // The server restarts. A call made while the new session's initialize
    // is still being answered waits for that handshake instead of using the
    // new session early.
    state.lock().live.clear();
    let c = client.clone();
    let first = tokio::spawn(async move { c.call_tool("a", json!({}), None).await });
    initialize_answering(&state, 2).await;
    let second = client.call_tool("b", json!({}), None).await;
    assert_eq!(second.unwrap().joined_text(), "tools/call via s2");
    assert_eq!(first.await.unwrap().unwrap().joined_text(), "tools/call via s2");
    assert!(!client.is_closed());
}

#[tokio::test]
async fn a_new_session_whose_handshake_was_cut_short_is_not_used() {
    // Nobody waits for the end of initialize number 2.
    let (addr, state) = restarting_server(|n| Duration::from_millis(if n == 2 { 5000 } else { 0 })).await;
    let client = McpClient::connect(&http_spec(addr, "/mcp", &[]), ClientOptions::default()).await.unwrap();
    state.lock().live.clear();
    let c = client.clone();
    let abandoned = tokio::spawn(async move { c.call_tool("a", json!({}), None).await });
    initialize_answering(&state, 2).await;
    // The caller gives up during the new session's handshake: the next call
    // starts another session instead of using the half-made one.
    abandoned.abort();
    let _ = abandoned.await;
    assert_eq!(client.call_tool("c", json!({}), None).await.unwrap().joined_text(), "tools/call via s3");
    assert!(!client.is_closed());
}
