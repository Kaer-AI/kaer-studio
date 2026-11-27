//! Providers against a tiny HTTP/1.1 server on 127.0.0.1 (no real network):
//! streaming, headers, retry policy, cancellation.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kaer_agent::{
    AnthropicConfig, AnthropicProvider, Block, ErrorKind, Message, OpenAiConfig, OpenAiProvider, Provider,
    RetryPolicy, Secret, StopReason, StreamEvent, ToolSpec, TurnRequest,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// One scripted response.
#[derive(Clone)]
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    chunks: Vec<Vec<u8>>,
    chunk_delay: Duration,
    /// Close the connection without answering.
    drop_connection: bool,
    /// Read the request, then keep the connection open without answering.
    stall: bool,
}

impl Reply {
    fn sse(body: &str) -> Self {
        // split into uneven chunks so events straddle reads
        let bytes = body.as_bytes();
        let mut chunks = Vec::new();
        let mut i = 0;
        let mut size = 3;
        while i < bytes.len() {
            let end = (i + size).min(bytes.len());
            chunks.push(bytes[i..end].to_vec());
            i = end;
            size = size % 17 + 5;
        }
        Self {
            status: 200,
            headers: vec![("content-type", "text/event-stream".to_string())],
            chunks,
            chunk_delay: Duration::from_millis(1),
            drop_connection: false,
            stall: false,
        }
    }

    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            headers: vec![("content-type", "application/json".to_string())],
            chunks: vec![body.to_string().into_bytes()],
            chunk_delay: Duration::ZERO,
            drop_connection: false,
            stall: false,
        }
    }

    fn header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }

    fn dropped() -> Self {
        Self {
            status: 0,
            headers: vec![],
            chunks: vec![],
            chunk_delay: Duration::ZERO,
            drop_connection: true,
            stall: false,
        }
    }

    fn stalled() -> Self {
        Self {
            stall: true,
            ..Self::dropped()
        }
    }
}

#[derive(Debug, Clone)]
struct Recorded {
    head: String,
    body: Vec<u8>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct TestServer {
    base: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl TestServer {
    async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        tokio::spawn(async move {
            for reply in replies {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let rec = read_request(&mut sock).await;
                log.lock().unwrap().push(rec);
                if reply.stall {
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        drop(sock);
                    });
                    continue;
                }
                if reply.drop_connection {
                    drop(sock);
                    continue;
                }
                write_reply(&mut sock, &reply).await;
            }
        });
        Self { base, requests }
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

async fn read_request(sock: &mut TcpStream) -> Recorded {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break buf.len();
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    Recorded { head, body }
}

async fn write_reply(sock: &mut TcpStream, reply: &Reply) {
    let mut head = format!("HTTP/1.1 {} Status\r\nconnection: close\r\n", reply.status);
    for (k, v) in &reply.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    if sock.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    for c in &reply.chunks {
        if sock.write_all(c).await.is_err() {
            return;
        }
        let _ = sock.flush().await;
        if !reply.chunk_delay.is_zero() {
            tokio::time::sleep(reply.chunk_delay).await;
        }
    }
    let _ = sock.shutdown().await;
}

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|e| format!("event: {}\ndata: {}\n\n", e["type"].as_str().unwrap_or("x"), e))
        .collect()
}

fn ok_stream() -> String {
    sse(&[
        json!({"type": "message_start", "message": {"id": "msg_1", "model": "claude-opus-5-5", "usage": {"input_tokens": 7, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello "}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "there"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "toolu_9", "name": "edit", "input": {}}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "{\"scene\":"}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": " \"main\"}"}}),
        json!({"type": "content_block_stop", "index": 1}),
        json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 30}}),
        json!({"type": "message_stop"}),
    ])
}

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(10),
        max_delay: Duration::from_millis(40),
        max_retry_after: Duration::from_secs(5),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn anthropic(base: &str) -> AnthropicProvider {
    let mut cfg = AnthropicConfig::new("sk-test-secret");
    cfg.base_url = base.to_string();
    cfg.retry = fast_retry();
    AnthropicProvider::with_http_client(cfg, client()).unwrap()
}

fn tools() -> Vec<ToolSpec> {
    vec![ToolSpec::new(
        "edit",
        "Edit a scene",
        json!({"type": "object", "properties": {"scene": {"type": "string"}}, "required": ["scene"]}),
    )]
}

struct Events(Mutex<Vec<StreamEvent>>);

impl Events {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }
    fn push(&self, e: StreamEvent) {
        self.0.lock().unwrap().push(e);
    }
    fn take(&self) -> Vec<StreamEvent> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

async fn call(p: &dyn Provider, events: &Events) -> kaer_agent::Result<kaer_agent::AssistantTurn> {
    let tools = tools();
    let msgs = vec![Message::user_text("draw")];
    let req = TurnRequest::new("claude-opus-5-5", "You draw.", &tools, &msgs, 64_000);
    let sink = |e: StreamEvent| events.push(e);
    p.stream_turn(req, &sink, CancellationToken::new()).await
}

#[tokio::test]
async fn anthropic_streams_a_turn_over_http() {
    let server = TestServer::start(vec![Reply::sse(&ok_stream())]).await;
    let p = anthropic(&server.base);
    let events = Events::new();
    let turn = call(&p, &events).await.unwrap();
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(
        turn.blocks,
        vec![
            Block::text("Hello there"),
            Block::ToolUse {
                id: "toolu_9".into(),
                name: "edit".into(),
                input: json!({"scene": "main"})
            }
        ]
    );
    assert_eq!(turn.usage.input_tokens, 7);
    assert_eq!(turn.usage.output_tokens, 30);
    let ev = events.take();
    assert_eq!(ev[0], StreamEvent::TextDelta("Hello ".into()));

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert!(r.head.starts_with("POST /v1/messages "));
    assert_eq!(r.header("x-api-key").as_deref(), Some("sk-test-secret"));
    assert_eq!(r.header("anthropic-version").as_deref(), Some("2026-10-21"));
    assert_eq!(r.header("content-type").as_deref(), Some("application/json"));
    // custom host: no official-only betas
    assert_eq!(r.header("anthropic-beta"), None);
    let body = r.json();
    assert_eq!(body["stream"], true);
    assert_eq!(body["model"], "claude-opus-5-5");
    assert!(body.get("temperature").is_none());
    assert!(body["tools"][0].get("eager_input_streaming").is_none());
}

#[tokio::test]
async fn retries_overloaded_529_then_succeeds() {
    let server = TestServer::start(vec![
        Reply::json(529, json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})),
        Reply::sse(&ok_stream()),
    ])
    .await;
    let p = anthropic(&server.base);
    let events = Events::new();
    let turn = call(&p, &events).await.unwrap();
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(server.requests().len(), 2);
    let retrying: Vec<_> = events
        .take()
        .into_iter()
        .filter(|e| matches!(e, StreamEvent::Retrying { .. }))
        .collect();
    assert_eq!(retrying.len(), 1);
}

#[tokio::test]
async fn honours_retry_after_on_429() {
    let server = TestServer::start(vec![
        Reply::json(429, json!({"type": "error", "error": {"type": "rate_limit_error", "message": "slow down"}}))
            .header("retry-after", "1"),
        Reply::sse(&ok_stream()),
    ])
    .await;
    let p = anthropic(&server.base);
    let events = Events::new();
    let start = Instant::now();
    call(&p, &events).await.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(950), "waited {:?}", start.elapsed());
    assert!(events
        .take()
        .iter()
        .any(|e| matches!(e, StreamEvent::Retrying { delay_ms: 1000, .. })));
}

#[tokio::test]
async fn gives_up_after_three_tries() {
    let server = TestServer::start(vec![
        Reply::json(503, json!({"error": {"message": "unavailable"}})),
        Reply::json(502, json!({"error": {"message": "bad gateway"}})),
        Reply::json(500, json!({"error": {"message": "internal"}})),
        Reply::sse(&ok_stream()),
    ])
    .await;
    let p = anthropic(&server.base);
    let err = call(&p, &Events::new()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Server);
    assert_eq!(err.status(), Some(500));
    assert_eq!(server.requests().len(), 3);
}

#[tokio::test]
async fn does_not_retry_auth_errors() {
    let server = TestServer::start(vec![
        Reply::json(401, json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}})),
        Reply::sse(&ok_stream()),
    ])
    .await;
    let p = anthropic(&server.base);
    let err = call(&p, &Events::new()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Auth);
    assert!(err.message().contains("Settings > Assistant"), "{}", err.message());
    assert!(!err.message().contains("sk-test-secret"));
    assert_eq!(server.requests().len(), 1);

    for (status, kind) in [(400, ErrorKind::InvalidRequest), (403, ErrorKind::Permission), (404, ErrorKind::NotFound), (413, ErrorKind::TooLarge)] {
        let server = TestServer::start(vec![
            Reply::json(status, json!({"type": "error", "error": {"type": "x", "message": "nope"}})),
            Reply::sse(&ok_stream()),
        ])
        .await;
        let err = call(&anthropic(&server.base), &Events::new()).await.unwrap_err();
        assert_eq!(err.kind(), kind);
        assert_eq!(server.requests().len(), 1, "status {status}");
    }
}

#[tokio::test]
async fn retries_dropped_connections() {
    let server = TestServer::start(vec![Reply::dropped(), Reply::sse(&ok_stream())]).await;
    let p = anthropic(&server.base);
    let turn = call(&p, &Events::new()).await.unwrap();
    assert_eq!(turn.blocks.len(), 2);
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn stalled_response_headers_time_out_and_are_retried() {
    // the first connection never answers; the retry gets a normal stream
    let server = TestServer::start(vec![Reply::stalled(), Reply::sse(&ok_stream())]).await;
    let mut cfg = AnthropicConfig::new("sk-test-secret");
    cfg.base_url = server.base.clone();
    cfg.retry = fast_retry();
    cfg.idle_timeout = Duration::from_millis(300);
    let p = AnthropicProvider::with_http_client(cfg, client()).unwrap();
    let events = Events::new();
    let turn = tokio::time::timeout(Duration::from_secs(10), call(&p, &events))
        .await
        .expect("waiting for response headers must not hang")
        .unwrap();
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(server.requests().len(), 2);
    assert!(events.take().iter().any(|e| matches!(e, StreamEvent::Retrying { .. })));
}

#[tokio::test]
async fn openai_stalled_response_headers_fail_after_idle_timeout() {
    let server = TestServer::start(vec![Reply::stalled()]).await;
    let mut cfg = OpenAiConfig::new(format!("{}/v1", server.base));
    cfg.retry = RetryPolicy {
        max_attempts: 1,
        ..fast_retry()
    };
    cfg.idle_timeout = Duration::from_millis(300);
    let p = OpenAiProvider::with_http_client(cfg, client()).unwrap();
    let tools = tools();
    let msgs = vec![Message::user_text("go")];
    let req = TurnRequest::new("local-model", "", &tools, &msgs, 1000);
    let noop = |_e: StreamEvent| {};
    let start = Instant::now();
    let err = tokio::time::timeout(Duration::from_secs(10), p.stream_turn(req, &noop, CancellationToken::new()))
        .await
        .expect("waiting for response headers must not hang")
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Network);
    assert!(err.is_retryable());
    assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
}

#[tokio::test]
async fn retries_overloaded_event_before_any_content() {
    let early_error = sse(&[
        json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    ]);
    let server = TestServer::start(vec![Reply::sse(&early_error), Reply::sse(&ok_stream())]).await;
    let p = anthropic(&server.base);
    let turn = call(&p, &Events::new()).await.unwrap();
    assert_eq!(turn.id.as_deref(), Some("msg_1"));
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn does_not_retry_after_content_streamed() {
    let late_error = sse(&[
        json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Half"}}),
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    ]);
    let server = TestServer::start(vec![Reply::sse(&late_error), Reply::sse(&ok_stream())]).await;
    let p = anthropic(&server.base);
    let err = call(&p, &Events::new()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Overloaded);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn truncated_stream_after_content_is_an_error() {
    let cut = sse(&[
        json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Half"}}),
    ]);
    let server = TestServer::start(vec![Reply::sse(&cut), Reply::sse(&ok_stream())]).await;
    let err = call(&anthropic(&server.base), &Events::new()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Network);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn cancel_stops_a_slow_stream() {
    let mut slow = Reply::sse(&ok_stream());
    slow.chunk_delay = Duration::from_millis(200);
    let server = TestServer::start(vec![slow]).await;
    let p = anthropic(&server.base);
    let tools = tools();
    let msgs = vec![Message::user_text("draw")];
    let req = TurnRequest::new("claude-opus-5-5", "", &tools, &msgs, 1000);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c2.cancel();
    });
    let start = Instant::now();
    let noop = |_e: StreamEvent| {};
    let err = p.stream_turn(req, &noop, cancel).await.unwrap_err();
    assert!(err.is_cancelled());
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn openai_compatible_stream_over_http() {
    let chunks = [
        json!({"id": "c", "model": "local-model", "choices": [{"index": 0, "delta": {"role": "assistant", "content": "Sure"}}]}),
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "edit", "arguments": "{\"sc"}}]}}]}),
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "function": {"arguments": "ene\": \"b\"}"}}]}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
        json!({"choices": [], "usage": {"prompt_tokens": 12, "completion_tokens": 4}}),
    ];
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\r\n\r\n")).collect();
    body.push_str("data: [DONE]\r\n\r\n");
    let server = TestServer::start(vec![
        Reply::json(503, json!({"error": {"message": "warming up"}})),
        Reply::sse(&body),
    ])
    .await;
    let mut cfg = OpenAiConfig::new(format!("{}/v1/", server.base));
    cfg.api_key = Some(Secret::new("local-key"));
    cfg.retry = fast_retry();
    let p = OpenAiProvider::with_http_client(cfg, client()).unwrap();
    assert_eq!(p.id(), "openai");
    let tools = tools();
    let msgs = vec![Message::user_text("go")];
    let req = TurnRequest::new("local-model", "sys", &tools, &msgs, 1000);
    let noop = |_e: StreamEvent| {};
    let turn = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(
        turn.blocks,
        vec![
            Block::text("Sure"),
            Block::ToolUse {
                id: "call_1".into(),
                name: "edit".into(),
                input: json!({"scene": "b"})
            }
        ]
    );
    assert_eq!(turn.usage.input_tokens, 12);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[1].head.starts_with("POST /v1/chat/completions "));
    assert_eq!(reqs[1].header("authorization").as_deref(), Some("Bearer local-key"));
    let body = reqs[1].json();
    assert_eq!(body["stream_options"], json!({"include_usage": true}));
    assert_eq!(body["messages"][0], json!({"role": "system", "content": "sys"}));
}
