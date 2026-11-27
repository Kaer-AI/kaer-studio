//! MCP client over stdio (spawned process or any byte stream), Streamable
//! HTTP and the legacy HTTP+SSE transport.

use crate::error::{McpError, McpResult};
use crate::http::{PROTOCOL_VERSION_HEADER, SESSION_HEADER};
use crate::protocol::*;
use crate::sse::{SseEvent, SseParser};
use crate::stdio::{read_line_limited, write_loop};
use futures::StreamExt;
use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Default per-request timeout.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Default time allowed for connecting + the initialize handshake.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// Lines of stderr kept per stdio server.
pub const STDERR_TAIL_LINES: usize = 200;
const MAX_STDERR_LINE: usize = 2000;
/// Bytes of one stderr line kept: room for `MAX_STDERR_LINE` characters.
const MAX_STDERR_BYTES: usize = MAX_STDERR_LINE * 4;
const MAX_LIST_PAGES: usize = 1000;
/// How long closing waits for the server (stdio exit, HTTP session DELETE).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// Limit for background POSTs (replies to server requests, cancellations).
const BACKGROUND_POST_TIMEOUT: Duration = Duration::from_secs(30);

/// Called for every server notification.
pub type NotificationCallback = Arc<dyn Fn(&JsonRpcNotification) + Send + Sync>;
/// Called for every stderr line of a stdio server.
pub type StderrCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// How to reach a server (the `transport` of a connection spec).
/// JSON: `{"type":"stdio","command":…,"args":[…],"env":{…},"cwd":…}`,
/// `{"type":"http","url":…,"headers":{…}}` or `{"type":"sse","url":…,"headers":{…}}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TransportSpec {
    /// Spawn a local process and speak newline-delimited JSON on its stdio.
    Stdio {
        /// Program to run.
        command: String,
        /// Arguments.
        #[serde(default)]
        args: Vec<String>,
        /// Extra environment variables (secrets: redacted in Debug).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        /// Working directory.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// Streamable HTTP (MCP 2025-03-26+).
    Http {
        /// Endpoint URL.
        url: String,
        /// Extra request headers (secrets: redacted in Debug).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
    },
    /// Legacy HTTP+SSE (MCP 2024-11-05): GET an event stream, POST to the
    /// endpoint it announces.
    Sse {
        /// Event stream URL.
        url: String,
        /// Extra request headers (secrets: redacted in Debug).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
    },
}

/// `***` for every value of a map.
fn redacted_map(map: &BTreeMap<String, String>) -> BTreeMap<&str, &'static str> {
    map.keys().map(|k| (k.as_str(), "***")).collect()
}

/// A URL with password and query string hidden.
pub fn redact_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut u) => {
            if u.password().is_some() {
                let _ = u.set_password(Some("***"));
            }
            if u.query().is_some() {
                u.set_query(Some("***"));
            }
            u.to_string()
        }
        Err(_) => match url.find('?') {
            Some(i) => format!("{}?***", &url[..i]),
            None => url.to_string(),
        },
    }
}

impl fmt::Debug for TransportSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportSpec::Stdio { command, args, env, cwd } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", args)
                .field("env", &redacted_map(env))
                .field("cwd", cwd)
                .finish(),
            TransportSpec::Http { url, headers } => f
                .debug_struct("Http")
                .field("url", &redact_url(url))
                .field("headers", &redacted_map(headers))
                .finish(),
            TransportSpec::Sse { url, headers } => f
                .debug_struct("Sse")
                .field("url", &redact_url(url))
                .field("headers", &redacted_map(headers))
                .finish(),
        }
    }
}

impl TransportSpec {
    /// `stdio`, `http` or `sse`.
    pub fn kind(&self) -> &'static str {
        match self {
            TransportSpec::Stdio { .. } => "stdio",
            TransportSpec::Http { .. } => "http",
            TransportSpec::Sse { .. } => "sse",
        }
    }

    /// One-line description without secrets (command line or redacted URL).
    pub fn summary(&self) -> String {
        match self {
            TransportSpec::Stdio { command, args, .. } => {
                let mut s = command.clone();
                for a in args {
                    s.push(' ');
                    s.push_str(a);
                }
                s
            }
            TransportSpec::Http { url, .. } | TransportSpec::Sse { url, .. } => redact_url(url),
        }
    }

    /// A copy with env and header values replaced by `***`.
    pub fn redacted(&self) -> TransportSpec {
        let hide = |m: &BTreeMap<String, String>| m.keys().map(|k| (k.clone(), "***".to_string())).collect();
        match self {
            TransportSpec::Stdio { command, args, env, cwd } => TransportSpec::Stdio {
                command: command.clone(),
                args: args.clone(),
                env: hide(env),
                cwd: cwd.clone(),
            },
            TransportSpec::Http { url, headers } => TransportSpec::Http { url: redact_url(url), headers: hide(headers) },
            TransportSpec::Sse { url, headers } => TransportSpec::Sse { url: redact_url(url), headers: hide(headers) },
        }
    }

    /// Checks the spec can be used (non-empty command, http(s) URL, valid headers).
    pub fn validate(&self) -> McpResult<()> {
        match self {
            TransportSpec::Stdio { command, .. } => {
                if command.trim().is_empty() {
                    return Err(McpError::Config("stdio connection needs a command".into()));
                }
                Ok(())
            }
            TransportSpec::Http { url, headers } | TransportSpec::Sse { url, headers } => {
                parse_http_url(url)?;
                header_map(headers).map(|_| ())
            }
        }
    }
}

fn parse_http_url(url: &str) -> McpResult<reqwest::Url> {
    let u = reqwest::Url::parse(url.trim())
        .map_err(|e| McpError::Config(format!("invalid URL {}: {e}", redact_url(url))))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err(McpError::Config(format!("URL must start with http:// or https://: {}", redact_url(url))));
    }
    Ok(u)
}

fn header_map(headers: &BTreeMap<String, String>) -> McpResult<HeaderMap> {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        let name = HeaderName::from_bytes(k.trim().as_bytes())
            .map_err(|_| McpError::Config(format!("invalid header name: {k}")))?;
        let mut value = HeaderValue::from_str(v.trim())
            .map_err(|_| McpError::Config(format!("invalid value for header {k}")))?;
        value.set_sensitive(true);
        map.insert(name, value);
    }
    Ok(map)
}

/// Client settings.
#[derive(Clone)]
pub struct ClientOptions {
    /// Sent as `clientInfo` (default `kaer-studio` + crate version).
    pub client_info: Implementation,
    /// Default per-request timeout (120 s).
    pub request_timeout: Duration,
    /// Limit for connecting + handshake (60 s).
    pub connect_timeout: Duration,
    /// Server notifications (progress, logs, list changes). Also called with
    /// `notifications/tools/list_changed` after the client started a new
    /// HTTP session because the server forgot the old one: its tools may
    /// have changed.
    pub on_notification: Option<NotificationCallback>,
    /// stderr lines of stdio servers.
    pub on_stderr: Option<StderrCallback>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            client_info: Implementation::new("kaer-studio", env!("CARGO_PKG_VERSION")),
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            on_notification: None,
            on_stderr: None,
        }
    }
}

impl fmt::Debug for ClientOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientOptions")
            .field("client_info", &self.client_info)
            .field("request_timeout", &self.request_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Shared correlation state
// ---------------------------------------------------------------------------

/// Last N lines of a process's stderr.
#[derive(Debug, Default)]
struct StderrRing {
    lines: Mutex<VecDeque<String>>,
}

impl StderrRing {
    fn push(&self, line: String) {
        let mut l = self.lines.lock();
        if l.len() == STDERR_TAIL_LINES {
            l.pop_front();
        }
        l.push_back(line);
    }

    fn tail(&self) -> Vec<String> {
        self.lines.lock().iter().cloned().collect()
    }
}

type PendingMap = HashMap<i64, oneshot::Sender<McpResult<Value>>>;

struct Shared {
    next_id: AtomicI64,
    pending: Mutex<PendingMap>,
    on_notification: Option<NotificationCallback>,
    dead: CancellationToken,
    death: Mutex<Option<McpError>>,
    stderr: StderrRing,
}

impl Shared {
    fn new(on_notification: Option<NotificationCallback>) -> Arc<Shared> {
        Arc::new(Shared {
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            on_notification,
            dead: CancellationToken::new(),
            death: Mutex::new(None),
            stderr: StderrRing::default(),
        })
    }

    fn next_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn death(&self) -> McpError {
        self.death.lock().clone().unwrap_or(McpError::Closed)
    }

    /// Marks the connection dead and fails every pending request.
    fn fail_all(&self, err: McpError) {
        {
            let mut d = self.death.lock();
            if d.is_none() {
                *d = Some(err);
            }
        }
        self.dead.cancel();
        let err = self.death();
        let drained: Vec<_> = self.pending.lock().drain().map(|(_, tx)| tx).collect();
        for tx in drained {
            let _ = tx.send(Err(err.clone()));
        }
    }

    /// Registers a pending request; fails when the connection is dead.
    fn register(&self, id: i64) -> McpResult<oneshot::Receiver<McpResult<Value>>> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        if self.dead.is_cancelled() {
            self.pending.lock().remove(&id);
            return Err(self.death());
        }
        Ok(rx)
    }

    fn is_pending(&self, id: i64) -> bool {
        self.pending.lock().contains_key(&id)
    }

    /// Routes incoming messages: responses to waiters, requests to `reply`,
    /// notifications to the callback.
    fn dispatch(&self, v: Value, reply: &dyn Fn(Value)) {
        match v {
            Value::Array(items) => {
                for item in items {
                    self.dispatch_one(item, reply);
                }
            }
            other => self.dispatch_one(other, reply),
        }
    }

    fn dispatch_one(&self, v: Value, reply: &dyn Fn(Value)) {
        let answer = answer_parts(&v);
        match JsonRpcMessage::from_value(v) {
            Ok(JsonRpcMessage::Response(r)) => {
                if let Some(RequestId::Number(n)) = r.id {
                    let waiter = self.pending.lock().remove(&n);
                    if let Some(tx) = waiter {
                        let _ = tx.send(r.into_result().map_err(McpError::Rpc));
                    }
                }
            }
            Ok(JsonRpcMessage::Request(req)) => reply(answer_server_request(&req)),
            Ok(JsonRpcMessage::Notification(n)) => {
                if let Some(cb) = &self.on_notification {
                    cb(&n);
                }
            }
            Err(bad) => {
                // A broken answer to a request we wait for fails it now
                // instead of leaving it waiting until its timeout.
                let waiter = answer.as_ref().and_then(|(id, _)| self.pending.lock().remove(id));
                match (waiter, answer) {
                    (Some(tx), Some((_, error))) => {
                        let mut message = format!("invalid answer from the server: {}", bad.message);
                        if let Some(e) = error {
                            message.push_str(": ");
                            message.push_str(&e);
                        }
                        let _ = tx.send(Err(McpError::Protocol(message)));
                    }
                    _ => tracing::debug!("ignoring malformed message from MCP server: {}", bad.message),
                }
            }
        }
    }
}

/// For a message shaped like an answer (`result` or `error`, no `method`)
/// to a numeric id: the id, and the `error` member as short text.
fn answer_parts(v: &Value) -> Option<(i64, Option<String>)> {
    let obj = v.as_object()?;
    if obj.contains_key("method") || !(obj.contains_key("result") || obj.contains_key("error")) {
        return None;
    }
    let id = obj.get("id")?.as_i64()?;
    let error = obj.get("error").map(|e| e.to_string().chars().take(300).collect());
    Some((id, error))
}

/// Our answer to a server-to-client request: `ping` works, sampling,
/// elicitation and roots are not offered.
fn answer_server_request(req: &JsonRpcRequest) -> Value {
    let resp = match req.method.as_str() {
        methods::PING => JsonRpcResponse::success(req.id.clone(), json!({})),
        other => JsonRpcResponse::failure(Some(req.id.clone()), JsonRpcError::method_not_found(other)),
    };
    resp.to_value()
}

// ---------------------------------------------------------------------------
// Wires
// ---------------------------------------------------------------------------

struct LinesWire {
    tx: mpsc::UnboundedSender<Value>,
    shutdown: CancellationToken,
}

#[derive(Clone)]
struct HttpWire {
    http: reqwest::Client,
    url: reqwest::Url,
    post_url: Arc<Mutex<reqwest::Url>>,
    headers: HeaderMap,
    session_id: Arc<Mutex<Option<String>>>,
    protocol: Arc<Mutex<Option<String>>>,
    shared: Arc<Shared>,
    /// `clientInfo` for starting a new session.
    client_info: Arc<Implementation>,
    /// One re-initialisation at a time (see [`HttpWire::reinitialize`]).
    reinit: Arc<tokio::sync::Mutex<()>>,
}

/// Aborts a background task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct SseWire {
    post: HttpWire,
    reader: AbortOnDrop,
}

enum Wire {
    Lines(LinesWire),
    Http(Box<HttpWire>),
    Sse(Box<SseWire>),
}

struct Conn {
    shared: Arc<Shared>,
    wire: Wire,
    default_timeout: Duration,
}

impl Drop for Conn {
    fn drop(&mut self) {
        match &self.wire {
            Wire::Lines(l) => l.shutdown.cancel(),
            Wire::Sse(s) => s.reader.0.abort(),
            Wire::Http(h) => {
                // Best effort: end the server-side session.
                if h.session_id.lock().is_some() && !self.shared.dead.is_cancelled() {
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        let h = h.clone();
                        rt.spawn(async move { h.delete_session().await });
                    }
                }
            }
        }
        self.shared.fail_all(McpError::Closed);
    }
}

fn network_error(url: &reqwest::Url, e: &reqwest::Error) -> McpError {
    let mut message = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        message.push_str(": ");
        message.push_str(&s.to_string());
        source = s.source();
    }
    McpError::Network { url: redact_url(url.as_str()), message }
}

impl HttpWire {
    fn new(
        url: &str,
        headers: &BTreeMap<String, String>,
        shared: Arc<Shared>,
        client_info: &Implementation,
    ) -> McpResult<HttpWire> {
        let url = parse_http_url(url)?;
        let headers = header_map(headers)?;
        let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(15));
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]" | "::1"));
        if loopback {
            builder = builder.no_proxy();
        }
        let http = builder.build().map_err(|e| McpError::Config(format!("HTTP client: {e}")))?;
        Ok(HttpWire {
            http,
            post_url: Arc::new(Mutex::new(url.clone())),
            url,
            headers,
            session_id: Arc::new(Mutex::new(None)),
            protocol: Arc::new(Mutex::new(None)),
            shared,
            client_info: Arc::new(client_info.clone()),
            reinit: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    fn request_builder(&self, method: reqwest::Method, url: &reqwest::Url, session: Option<&str>) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, url.clone()).headers(self.headers.clone());
        if let Some(sid) = session {
            rb = rb.header(SESSION_HEADER, sid);
        }
        if let Some(pv) = self.protocol.lock().clone() {
            rb = rb.header(PROTOCOL_VERSION_HEADER, pv);
        }
        rb
    }

    /// POSTs one message to `url` carrying session id `session`; every
    /// message in the answer (JSON or SSE) is dispatched. With `expect`,
    /// reading stops once that id is answered. A session id in the answer is
    /// kept, except with `fresh` (a new `initialize`): then it is returned,
    /// for the caller to adopt once that session is initialized. 404 to a
    /// request that carried a session id is [`McpError::SessionExpired`].
    async fn post_with(
        &self,
        url: &reqwest::Url,
        body: &Value,
        expect: Option<i64>,
        session: Option<&str>,
        fresh: bool,
    ) -> McpResult<Option<String>> {
        let bytes = serde_json::to_vec(body).map_err(|e| McpError::Protocol(e.to_string()))?;
        let resp = self
            .request_builder(reqwest::Method::POST, url, session)
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(bytes)
            .send()
            .await
            .map_err(|e| network_error(url, &e))?;
        let status = resp.status().as_u16();
        let answered_sid = resp.headers().get(SESSION_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
        let new_session = if fresh {
            answered_sid
        } else {
            if let Some(sid) = answered_sid {
                *self.session_id.lock() = Some(sid);
            }
            None
        };
        if !(200..300).contains(&status) {
            if status == 404 && session.is_some() {
                return Err(McpError::SessionExpired);
            }
            return Err(status_error(status, resp).await);
        }
        if status == 202 {
            return Ok(new_session);
        }
        let is_sse = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/event-stream"));
        if is_sse {
            self.read_sse(url, resp, expect).await?;
            return Ok(new_session);
        }
        let body = resp.bytes().await.map_err(|e| network_error(url, &e))?;
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(new_session);
        }
        let v: Value = serde_json::from_slice(&body)
            .map_err(|e| McpError::Protocol(format!("server sent invalid JSON: {e}")))?;
        let this = self.clone();
        self.shared.dispatch(v, &move |reply| this.spawn_reply(reply));
        Ok(new_session)
    }

    async fn read_sse(&self, url: &reqwest::Url, resp: reqwest::Response, expect: Option<i64>) -> McpResult<()> {
        let mut stream = resp.bytes_stream();
        let mut parser = SseParser::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| network_error(url, &e))?;
            for ev in parser.push(&chunk) {
                self.handle_event(ev);
            }
            if let Some(id) = expect {
                if !self.shared.is_pending(id) {
                    return Ok(());
                }
            }
        }
        if let Some(ev) = parser.finish() {
            self.handle_event(ev);
        }
        Ok(())
    }

    fn handle_event(&self, ev: SseEvent) {
        if ev.event != "message" || ev.data.trim().is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(&ev.data) {
            Ok(v) => {
                let this = self.clone();
                self.shared.dispatch(v, &move |reply| this.spawn_reply(reply));
            }
            Err(e) => tracing::debug!("ignoring non-JSON SSE message from MCP server: {e}"),
        }
    }

    /// POSTs `body` in the background (replies to server requests,
    /// cancellations); gives up after [`BACKGROUND_POST_TIMEOUT`].
    fn spawn_reply(&self, body: Value) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        let this = self.clone();
        rt.spawn(async move {
            let _ = tokio::time::timeout(BACKGROUND_POST_TIMEOUT, this.post(&body, None)).await;
        });
    }

    /// POSTs to the message endpoint (the URL itself, or the endpoint a
    /// legacy SSE stream announced) in the current session.
    async fn post(&self, body: &Value, expect: Option<i64>) -> McpResult<()> {
        let url = self.post_url.lock().clone();
        let session = self.session_id.lock().clone();
        self.post_with(&url, body, expect, session.as_deref(), false).await.map(|_| ())
    }

    /// [`HttpWire::post`] for request `id`. When the server answers 404 to
    /// our session (it restarted, or expired the session), a new session is
    /// started and the request sent once more: the server never ran it. A
    /// new session that is refused too ends the connection.
    async fn post_request(&self, body: &Value, id: i64) -> McpResult<()> {
        let url = self.post_url.lock().clone();
        let session = self.session_id.lock().clone();
        match self.post_with(&url, body, Some(id), session.as_deref(), false).await {
            Ok(_) => Ok(()),
            Err(McpError::SessionExpired) => {
                self.reinitialize(session.as_deref()).await?;
                let session = self.session_id.lock().clone();
                let again = self.post_with(&url, body, Some(id), session.as_deref(), false).await.map(|_| ());
                if matches!(again, Err(McpError::SessionExpired)) {
                    self.shared.fail_all(McpError::SessionExpired);
                }
                again
            }
            Err(e) => Err(e),
        }
    }

    /// Starts a new session after the server answered 404 to session
    /// `stale` (MCP: the client then initializes again). Concurrent callers
    /// share one re-initialisation. Listeners get
    /// `notifications/tools/list_changed`: the tools may have changed with
    /// the server. A failure ends the connection.
    async fn reinitialize(&self, stale: Option<&str>) -> McpResult<()> {
        let _one = self.reinit.lock().await;
        if self.session_id.lock().as_deref() != stale {
            return Ok(()); // another request already started a new session
        }
        let started = self.start_session().await;
        match &started {
            Ok(()) => {
                if let Some(cb) = &self.shared.on_notification {
                    cb(&JsonRpcNotification::new(methods::TOOLS_LIST_CHANGED, None));
                }
            }
            Err(e) => self.shared.fail_all(e.clone()),
        }
        started
    }

    /// `initialize` without a session id, then `notifications/initialized`
    /// in the session the server answered with. Only then do other messages
    /// use that session: a server may refuse requests that arrive before
    /// `notifications/initialized`, and a handshake cut short (its caller
    /// gave up) leaves the old session, so the next request starts over.
    async fn start_session(&self) -> McpResult<()> {
        let id = self.shared.next_id();
        let params = initialize_params(&self.client_info)?;
        let body = JsonRpcMessage::Request(JsonRpcRequest::new(RequestId::Number(id), methods::INITIALIZE, Some(params))).to_value();
        let rx = self.shared.register(id)?;
        let waiter = Withdraw::new(&self.shared, id, None);
        let url = self.post_url.lock().clone();
        let session = self.post_with(&url, &body, Some(id), None, true).await?;
        if self.shared.is_pending(id) {
            return Err(McpError::Protocol("server finished the HTTP response without answering initialize".into()));
        }
        waiter.settle();
        let v = rx.await.unwrap_or_else(|_| Err(self.shared.death()))?;
        let init: InitializeResult =
            serde_json::from_value(v).map_err(|e| McpError::Protocol(format!("invalid initialize result: {e}")))?;
        if self.protocol.lock().as_deref() != Some(init.protocol_version.as_str()) {
            return Err(McpError::Protocol(format!(
                "the server switched to protocol version {} for the new session",
                init.protocol_version
            )));
        }
        let note = JsonRpcMessage::Notification(JsonRpcNotification::new(methods::INITIALIZED, None)).to_value();
        self.post_with(&url, &note, None, session.as_deref(), false).await?;
        *self.session_id.lock() = session;
        Ok(())
    }

    async fn delete_session(&self) {
        let session = self.session_id.lock().clone();
        let Some(session) = session else { return };
        let req = self.request_builder(reqwest::Method::DELETE, &self.url, Some(&session)).send();
        // Best effort, and bounded: a stalled server must not hold up closing.
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, req).await;
        *self.session_id.lock() = None;
    }
}

/// The error for a non-2xx answer: status and the start of the body.
async fn status_error(status: u16, resp: reqwest::Response) -> McpError {
    let text = resp.text().await.unwrap_or_default();
    let message: String = text.trim().chars().take(300).collect();
    McpError::Http { status, message }
}

/// A registered request. Dropped unsettled (the caller stopped waiting, or
/// it timed out) it withdraws the request: the waiter is removed and, when
/// `conn` is given and the connection lives, the server is sent
/// `notifications/cancelled` so it stops working on it.
struct Withdraw<'a> {
    shared: &'a Shared,
    id: i64,
    conn: Option<&'a Conn>,
    reason: &'static str,
    settled: bool,
}

impl<'a> Withdraw<'a> {
    fn new(shared: &'a Shared, id: i64, conn: Option<&'a Conn>) -> Self {
        Withdraw { shared, id, conn, reason: "cancelled by the client", settled: false }
    }

    /// The request finished (answered or failed): just drop its waiter.
    fn settle(mut self) {
        self.settled = true;
        self.shared.pending.lock().remove(&self.id);
    }
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let was_waiting = self.shared.pending.lock().remove(&self.id).is_some();
        if let (true, Some(conn)) = (was_waiting, self.conn) {
            if !self.shared.dead.is_cancelled() {
                let params = json!({"requestId": self.id, "reason": self.reason});
                let _ = conn.notify_quick(methods::CANCELLED, Some(params));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// A connected MCP client. Cloning shares the connection; the server
/// process is killed (stdio) or the session deleted (HTTP) when the last
/// clone is dropped or [`McpClient::close`] is called.
#[derive(Clone)]
pub struct McpClient {
    conn: Arc<Conn>,
    init: Arc<InitializeResult>,
}

impl fmt::Debug for McpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpClient").field("server", &self.init.server_info).finish_non_exhaustive()
    }
}

impl McpClient {
    /// Connects and runs the handshake (`initialize` + `notifications/initialized`).
    pub async fn connect(spec: &TransportSpec, options: ClientOptions) -> McpResult<McpClient> {
        spec.validate()?;
        let limit = options.connect_timeout;
        let fut = async {
            let conn = match spec {
                TransportSpec::Stdio { command, args, env, cwd } => {
                    spawn_stdio(command, args, env, cwd.as_deref(), &options)?
                }
                TransportSpec::Http { url, headers } => {
                    let shared = Shared::new(options.on_notification.clone());
                    let wire = HttpWire::new(url, headers, shared.clone(), &options.client_info)?;
                    Conn { shared, wire: Wire::Http(Box::new(wire)), default_timeout: options.request_timeout }
                }
                TransportSpec::Sse { url, headers } => connect_legacy_sse(url, headers, &options).await?,
            };
            handshake(conn, &options).await
        };
        match tokio::time::timeout(limit, fut).await {
            Ok(r) => r,
            Err(_) => Err(McpError::Timeout { method: "connect".into(), after: limit }),
        }
    }

    /// Connects over an arbitrary byte stream pair speaking newline-delimited
    /// JSON (in-process servers, tests, custom pipes).
    pub async fn connect_io<R, W>(reader: R, writer: W, options: ClientOptions) -> McpResult<McpClient>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let shared = Shared::new(options.on_notification.clone());
        let shutdown = CancellationToken::new();
        let wire = spawn_lines(&shared, reader, writer, None, None, shutdown);
        let conn = Conn { shared, wire: Wire::Lines(wire), default_timeout: options.request_timeout };
        let limit = options.connect_timeout;
        match tokio::time::timeout(limit, handshake(conn, &options)).await {
            Ok(r) => r,
            Err(_) => Err(McpError::Timeout { method: "initialize".into(), after: limit }),
        }
    }

    /// The server's `initialize` result.
    pub fn initialize_result(&self) -> &InitializeResult {
        &self.init
    }

    /// Server name and version.
    pub fn server_info(&self) -> &Implementation {
        &self.init.server_info
    }

    /// Server instructions, if any.
    pub fn instructions(&self) -> Option<&str> {
        self.init.instructions.as_deref()
    }

    /// Server capabilities.
    pub fn capabilities(&self) -> &ServerCapabilities {
        &self.init.capabilities
    }

    /// Negotiated protocol version.
    pub fn protocol_version(&self) -> &str {
        &self.init.protocol_version
    }

    /// HTTP session id, when the server assigned one.
    pub fn session_id(&self) -> Option<String> {
        match &self.conn.wire {
            Wire::Http(h) => h.session_id.lock().clone(),
            Wire::Sse(s) => s.post.session_id.lock().clone(),
            Wire::Lines(_) => None,
        }
    }

    /// Last stderr lines of a stdio server (up to 200).
    pub fn stderr_tail(&self) -> Vec<String> {
        self.conn.shared.stderr.tail()
    }

    /// True once the connection ended (process exit, stream closed, an
    /// expired session that could not be renewed, or [`McpClient::close`]).
    pub fn is_closed(&self) -> bool {
        self.conn.shared.dead.is_cancelled()
    }

    /// Resolves when the connection ends.
    pub async fn closed(&self) {
        self.conn.shared.dead.cancelled().await
    }

    /// Why the connection ended, once it has.
    pub fn exit_error(&self) -> Option<McpError> {
        if self.is_closed() {
            Some(self.conn.shared.death())
        } else {
            None
        }
    }

    /// All tools, following `nextCursor` pages.
    pub async fn list_tools(&self) -> McpResult<Vec<Tool>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let v = self.request(methods::TOOLS_LIST, Some(params), None).await?;
            let page: ListToolsResult = serde_json::from_value(v)
                .map_err(|e| McpError::Protocol(format!("invalid tools/list result: {e}")))?;
            tools.extend(page.tools);
            match page.next_cursor {
                Some(next) if !next.is_empty() && cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
                _ => return Ok(tools),
            }
        }
        Err(McpError::Protocol("tools/list returned too many pages".into()))
    }

    /// Calls a tool. Tool failures come back as `Ok` with `isError: true`;
    /// `Err` means the call itself failed. `timeout` defaults to the client's.
    pub async fn call_tool(&self, name: &str, args: Value, timeout: Option<Duration>) -> McpResult<CallToolResult> {
        let args = if args.is_null() { json!({}) } else { args };
        let v = self.request(methods::TOOLS_CALL, Some(json!({"name": name, "arguments": args})), timeout).await?;
        serde_json::from_value(v).map_err(|e| McpError::Protocol(format!("invalid tools/call result: {e}")))
    }

    /// Liveness check.
    pub async fn ping(&self) -> McpResult<()> {
        self.request(methods::PING, None, None).await.map(|_| ())
    }

    /// Sends a raw request and waits for its result.
    pub async fn request(&self, method: &str, params: Option<Value>, timeout: Option<Duration>) -> McpResult<Value> {
        self.conn.request(method, params, timeout).await
    }

    /// Sends a raw notification.
    pub async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        self.conn.notify(method, params).await
    }

    /// Ends the connection: closes stdin and kills the process after a short
    /// grace period (stdio), deletes the session (HTTP), drops the stream (SSE).
    pub async fn close(&self) {
        match &self.conn.wire {
            Wire::Lines(l) => {
                l.shutdown.cancel();
                let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.conn.shared.dead.cancelled()).await;
            }
            Wire::Http(h) => h.delete_session().await,
            Wire::Sse(s) => s.reader.0.abort(),
        }
        self.conn.shared.fail_all(McpError::Closed);
    }
}

impl Conn {
    async fn request(&self, method: &str, params: Option<Value>, timeout: Option<Duration>) -> McpResult<Value> {
        if self.shared.dead.is_cancelled() {
            return Err(self.shared.death());
        }
        let id = self.shared.next_id();
        let body = JsonRpcMessage::Request(JsonRpcRequest::new(RequestId::Number(id), method, params)).to_value();
        let limit = timeout.unwrap_or(self.default_timeout);
        let rx = self.shared.register(id)?;
        // Until it settles, timing out or dropping this future (the caller
        // gave up) withdraws the request and tells the server — except for
        // `initialize`, which must not be cancelled.
        let mut waiter = Withdraw::new(&self.shared, id, (method != methods::INITIALIZE).then_some(self));
        let fut = async {
            match &self.wire {
                Wire::Lines(l) => {
                    if l.tx.send(body).is_err() {
                        return Err(self.shared.death());
                    }
                }
                Wire::Http(h) => {
                    if method == methods::INITIALIZE {
                        h.post(&body, Some(id)).await?;
                    } else {
                        h.post_request(&body, id).await?;
                    }
                    if self.shared.is_pending(id) {
                        return Err(McpError::Protocol(format!(
                            "server finished the HTTP response without answering {method}"
                        )));
                    }
                }
                Wire::Sse(s) => {
                    if let Err(e) = s.post.post(&body, None).await {
                        if e == McpError::SessionExpired {
                            self.shared.fail_all(e.clone());
                        }
                        return Err(e);
                    }
                }
            }
            rx.await.unwrap_or_else(|_| Err(self.shared.death()))
        };
        match tokio::time::timeout(limit, fut).await {
            Ok(out) => {
                waiter.settle();
                out
            }
            Err(_) => {
                waiter.reason = "timeout";
                drop(waiter);
                Err(McpError::Timeout { method: method.to_string(), after: limit })
            }
        }
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        if self.shared.dead.is_cancelled() {
            return Err(self.shared.death());
        }
        let body = JsonRpcMessage::Notification(JsonRpcNotification::new(method, params)).to_value();
        let wire = match &self.wire {
            Wire::Lines(l) => return l.tx.send(body).map_err(|_| self.shared.death()),
            Wire::Http(h) => h.as_ref(),
            Wire::Sse(s) => &s.post,
        };
        // A server that takes the POST and never answers must not hold the caller.
        match tokio::time::timeout(self.default_timeout, wire.post(&body, None)).await {
            Ok(r) => r,
            Err(_) => Err(McpError::Timeout { method: method.to_string(), after: self.default_timeout }),
        }
    }

    /// Fire-and-forget notification (cancellations).
    fn notify_quick(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        let body = JsonRpcMessage::Notification(JsonRpcNotification::new(method, params)).to_value();
        match &self.wire {
            Wire::Lines(l) => l.tx.send(body).map_err(|_| McpError::Closed),
            Wire::Http(h) => {
                h.spawn_reply(body);
                Ok(())
            }
            Wire::Sse(s) => {
                s.post.spawn_reply(body);
                Ok(())
            }
        }
    }
}

/// `initialize` params: our latest version, no client capabilities.
fn initialize_params(client_info: &Implementation) -> McpResult<Value> {
    let params = InitializeParams {
        protocol_version: LATEST_PROTOCOL_VERSION.to_string(),
        capabilities: ClientCapabilities::default(),
        client_info: client_info.clone(),
    };
    serde_json::to_value(params).map_err(|e| McpError::Protocol(e.to_string()))
}

async fn handshake(conn: Conn, options: &ClientOptions) -> McpResult<McpClient> {
    let params = initialize_params(&options.client_info)?;
    let v = conn.request(methods::INITIALIZE, Some(params), Some(options.connect_timeout)).await?;
    let init: InitializeResult =
        serde_json::from_value(v).map_err(|e| McpError::Protocol(format!("invalid initialize result: {e}")))?;
    if !is_supported_version(&init.protocol_version) {
        return Err(McpError::Protocol(format!(
            "server wants protocol version {}, we support {}",
            init.protocol_version,
            SUPPORTED_PROTOCOL_VERSIONS.join(", ")
        )));
    }
    match &conn.wire {
        Wire::Http(h) => *h.protocol.lock() = Some(init.protocol_version.clone()),
        Wire::Sse(s) => *s.post.protocol.lock() = Some(init.protocol_version.clone()),
        Wire::Lines(_) => {}
    }
    conn.notify(methods::INITIALIZED, None).await?;
    Ok(McpClient { conn: Arc::new(conn), init: Arc::new(init) })
}

// ---------------------------------------------------------------------------
// stdio
// ---------------------------------------------------------------------------

fn spawn_stdio(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: Option<&str>,
    options: &ClientOptions,
) -> McpResult<Conn> {
    if let Some(dir) = cwd {
        if !std::path::Path::new(dir).is_dir() {
            return Err(McpError::Config(format!("working directory not found: {dir}")));
        }
    }
    let mut cmd = Command::new(command);
    cmd.args(args)
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => McpError::CommandNotFound { command: command.to_string() },
        _ => McpError::Spawn { command: command.to_string(), message: e.to_string() },
    })?;
    let (stdin, stdout, stderr) = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
        (Some(i), Some(o), Some(e)) => (i, o, e),
        _ => {
            return Err(McpError::Spawn { command: command.to_string(), message: "stdio pipes unavailable".into() })
        }
    };
    let shared = Shared::new(options.on_notification.clone());
    let shutdown = CancellationToken::new();

    let stderr_done = CancellationToken::new();
    tokio::spawn(read_stderr(stderr, shared.clone(), options.on_stderr.clone(), stderr_done.clone()));

    let (exit_tx, exit_rx) = oneshot::channel::<Option<i32>>();
    let stop = shutdown.clone();
    tokio::spawn(async move {
        let status = tokio::select! {
            s = child.wait() => s.ok(),
            _ = stop.cancelled() => {
                match tokio::time::timeout(Duration::from_millis(1500), child.wait()).await {
                    Ok(s) => s.ok(),
                    Err(_) => {
                        let _ = child.start_kill();
                        child.wait().await.ok()
                    }
                }
            }
        };
        let _ = exit_tx.send(status.and_then(|s| s.code()));
    });

    let wire = spawn_lines(&shared, stdout, stdin, Some(exit_rx), Some(stderr_done), shutdown);
    Ok(Conn { shared, wire: Wire::Lines(wire), default_timeout: options.request_timeout })
}

/// Drains a stdio server's stderr until EOF; each line goes to `callback`
/// and the tail. A line keeps at most `MAX_STDERR_LINE` characters, and one
/// that reaches `MAX_STDERR_BYTES` before its newline (a progress bar
/// redrawn with `\r`, a dump) is reported then and the rest of it skipped,
/// so a chatty server never grows this buffer without bound.
async fn read_stderr<R: AsyncRead + Unpin>(
    stderr: R,
    shared: Arc<Shared>,
    callback: Option<StderrCallback>,
    done: CancellationToken,
) {
    let report = |raw: &[u8]| {
        let text = String::from_utf8_lossy(raw);
        let line: String = text.trim_end_matches(['\r', '\n']).chars().take(MAX_STDERR_LINE).collect();
        if let Some(cb) = &callback {
            cb(&line);
        }
        shared.stderr.push(line);
    };
    let mut reader = BufReader::new(stderr);
    let mut line: Vec<u8> = Vec::new();
    // The current line was already reported (too long): skip to its end.
    let mut skipping = false;
    loop {
        let (used, ended) = {
            let available = match reader.fill_buf().await {
                Ok(b) if !b.is_empty() => b,
                _ => break,
            };
            let (chunk, ended) = match available.iter().position(|b| *b == b'\n') {
                Some(i) => (&available[..i], true),
                None => (available, false),
            };
            if !skipping {
                let room = MAX_STDERR_BYTES.saturating_sub(line.len());
                line.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            (chunk.len() + usize::from(ended), ended)
        };
        reader.consume(used);
        if ended {
            if !skipping {
                report(&line);
            }
            line.clear();
            skipping = false;
        } else if !skipping && line.len() >= MAX_STDERR_BYTES {
            report(&line);
            line.clear();
            skipping = true;
        }
    }
    if !line.is_empty() && !skipping {
        report(&line);
    }
    done.cancel();
}

fn spawn_lines<R, W>(
    shared: &Arc<Shared>,
    reader: R,
    writer: W,
    exit: Option<oneshot::Receiver<Option<i32>>>,
    stderr_done: Option<CancellationToken>,
    shutdown: CancellationToken,
) -> LinesWire
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(write_loop(writer, rx, shutdown.clone()));
    let shared = shared.clone();
    let reply_tx = tx.clone();
    let stop = shutdown.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::with_capacity(64 * 1024, reader);
        let mut buf = Vec::with_capacity(4096);
        let reply = move |v: Value| {
            let _ = reply_tx.send(v);
        };
        loop {
            buf.clear();
            let n = tokio::select! {
                r = read_line_limited(&mut reader, &mut buf) => r.unwrap_or(0),
                _ = stop.cancelled() => 0,
            };
            if n == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(line) {
                Ok(v) => shared.dispatch(v, &reply),
                Err(_) => tracing::debug!("ignoring non-JSON line from MCP server stdout"),
            }
        }
        let code = match exit {
            Some(rx) => tokio::time::timeout(Duration::from_secs(2), rx).await.ok().and_then(Result::ok).flatten(),
            None => None,
        };
        if let Some(done) = stderr_done {
            let _ = tokio::time::timeout(Duration::from_millis(500), done.cancelled()).await;
        }
        let err = if stop.is_cancelled() {
            McpError::Closed
        } else {
            McpError::Exited { code, stderr_tail: shared.stderr.tail() }
        };
        shared.fail_all(err);
        stop.cancel();
    });
    LinesWire { tx, shutdown }
}

// ---------------------------------------------------------------------------
// Legacy HTTP+SSE
// ---------------------------------------------------------------------------

async fn connect_legacy_sse(url: &str, headers: &BTreeMap<String, String>, options: &ClientOptions) -> McpResult<Conn> {
    let shared = Shared::new(options.on_notification.clone());
    let post = HttpWire::new(url, headers, shared.clone(), &options.client_info)?;
    let base = post.url.clone();
    let resp = post
        .request_builder(reqwest::Method::GET, &base, None)
        .header(ACCEPT, "text/event-stream")
        .send()
        .await
        .map_err(|e| network_error(&base, &e))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(status_error(status, resp).await);
    }
    let (endpoint_tx, endpoint_rx) = oneshot::channel::<String>();
    let reader_wire = post.clone();
    let reader = AbortOnDrop(tokio::spawn(async move {
        let mut endpoint_tx = Some(endpoint_tx);
        let mut stream = resp.bytes_stream();
        let mut parser = SseParser::new();
        let mut failure: Option<McpError> = None;
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    failure = Some(network_error(&reader_wire.url, &e));
                    break;
                }
            };
            for ev in parser.push(&chunk) {
                if ev.event == "endpoint" {
                    if let Some(tx) = endpoint_tx.take() {
                        let _ = tx.send(ev.data);
                    }
                } else {
                    reader_wire.handle_event(ev);
                }
            }
        }
        let err = failure.unwrap_or_else(|| McpError::Network {
            url: redact_url(reader_wire.url.as_str()),
            message: "event stream closed by the server".into(),
        });
        reader_wire.shared.fail_all(err);
    }));
    let endpoint = match endpoint_rx.await {
        Ok(e) => e,
        Err(_) => return Err(McpError::Protocol("SSE stream ended before announcing its endpoint".into())),
    };
    let endpoint_url = base
        .join(endpoint.trim())
        .map_err(|e| McpError::Protocol(format!("invalid endpoint {endpoint:?}: {e}")))?;
    if endpoint_url.origin() != base.origin() {
        return Err(McpError::Protocol("SSE endpoint points to a different origin".into()));
    }
    // Messages (and replies from the reader task) go to the announced endpoint.
    *post.post_url.lock() = endpoint_url;
    Ok(Conn { shared, wire: Wire::Sse(Box::new(SseWire { post, reader })), default_timeout: options.request_timeout })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    /// A client over in-memory pipes to a scripted server that answers the
    /// handshake. Every later client message arrives on the returned
    /// receiver; lines sent on the returned sender reach the client verbatim.
    async fn scripted(options: ClientOptions) -> (McpClient, mpsc::UnboundedReceiver<Value>, mpsc::UnboundedSender<String>) {
        let (client_io, server_io) = tokio::io::duplex(1 << 16);
        let (sr, mut sw) = tokio::io::split(server_io);
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let (say, mut said) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut lines = BufReader::new(sr).lines();
            loop {
                tokio::select! {
                    line = lines.next_line() => {
                        let Ok(Some(line)) = line else { break };
                        let v: Value = serde_json::from_str(&line).unwrap();
                        if v["method"] == "initialize" {
                            let r = json!({"jsonrpc": "2.0", "id": v["id"], "result": {"protocolVersion": LATEST_PROTOCOL_VERSION,
                                "capabilities": {}, "serverInfo": {"name": "scripted", "version": "1"}}});
                            sw.write_all(format!("{r}\n").as_bytes()).await.unwrap();
                        } else if v["method"] != "notifications/initialized" {
                            let _ = seen_tx.send(v);
                        }
                    }
                    Some(raw) = said.recv() => sw.write_all(format!("{raw}\n").as_bytes()).await.unwrap(),
                }
            }
        });
        let (cr, cw) = tokio::io::split(client_io);
        let client = McpClient::connect_io(cr, cw, options).await.unwrap();
        (client, seen, say)
    }

    #[tokio::test]
    async fn abandoned_request_is_withdrawn_and_cancelled() {
        let (client, mut seen, _say) = scripted(ClientOptions::default()).await;
        let c = client.clone();
        let task = tokio::spawn(async move { c.request("tools/call", Some(json!({"name": "slow"})), None).await });
        let req = seen.recv().await.unwrap();
        assert_eq!(req["method"], "tools/call");
        task.abort();
        let _ = task.await;
        let note = tokio::time::timeout(Duration::from_secs(2), seen.recv()).await.expect("cancel sent").unwrap();
        assert_eq!(note["method"], methods::CANCELLED);
        assert_eq!(note["params"]["requestId"], req["id"]);
        assert!(client.conn.shared.pending.lock().is_empty(), "no waiter left behind");
    }

    #[tokio::test]
    async fn malformed_answers_fail_the_request_at_once() {
        let options = ClientOptions { request_timeout: Duration::from_secs(10), ..Default::default() };
        let (client, mut seen, say) = scripted(options).await;
        let answers = [
            json!({"error": "kaboom"}),
            json!({"error": {"code": -32000}}),
            json!({"result": {}, "jsonrpc": "1.0"}),
        ];
        for answer in answers {
            let c = client.clone();
            let task = tokio::spawn(async move { c.request("tools/call", None, None).await });
            let req = seen.recv().await.unwrap();
            let mut reply = answer.clone();
            reply["id"] = req["id"].clone();
            if reply.get("jsonrpc").is_none() {
                reply["jsonrpc"] = json!("2.0");
            }
            say.send(reply.to_string()).unwrap();
            let out = tokio::time::timeout(Duration::from_secs(2), task).await.expect("no wait until the timeout").unwrap();
            let err = out.unwrap_err();
            assert!(matches!(err, McpError::Protocol(_)), "{answer}: {err:?}");
        }
        let err = {
            let c = client.clone();
            let task = tokio::spawn(async move { c.request("tools/call", None, None).await });
            let req = seen.recv().await.unwrap();
            say.send(json!({"jsonrpc": "2.0", "id": req["id"], "error": "kaboom"}).to_string()).unwrap();
            task.await.unwrap().unwrap_err()
        };
        assert!(err.to_string().contains("kaboom"), "{err}");
        assert!(client.conn.shared.pending.lock().is_empty());
        assert!(!client.is_closed(), "the connection stays usable");
    }

    #[tokio::test]
    async fn stderr_lines_are_bounded() {
        let (mut w, r) = tokio::io::duplex(1 << 16);
        let shared = Shared::new(None);
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = got.clone();
        let cb: StderrCallback = Arc::new(move |l: &str| sink.lock().push(l.to_string()));
        let done = CancellationToken::new();
        tokio::spawn(read_stderr(r, shared.clone(), Some(cb), done.clone()));
        let wait = |n: usize| {
            let got = got.clone();
            async move {
                for _ in 0..200 {
                    if got.lock().len() >= n {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                panic!("only {} stderr lines", got.lock().len());
            }
        };
        // A line that never ends (a progress bar redrawn with \r, a dump):
        // reported, cut, once the cap is reached, instead of buffered.
        let chunk = vec![b'x'; 64 * 1024];
        for _ in 0..16 {
            w.write_all(&chunk).await.unwrap();
        }
        wait(1).await;
        assert_eq!(got.lock()[0], "x".repeat(MAX_STDERR_LINE));
        // The rest of that line is skipped; the next line is whole.
        w.write_all(b"xxxx\r\nnext line\npartial").await.unwrap();
        wait(2).await;
        assert_eq!(got.lock()[1], "next line");
        drop(w);
        tokio::time::timeout(Duration::from_secs(2), done.cancelled()).await.expect("EOF ends the reader");
        assert_eq!(*got.lock(), ["x".repeat(MAX_STDERR_LINE), "next line".into(), "partial".into()]);
        assert_eq!(shared.stderr.tail().len(), 3);
    }
}
