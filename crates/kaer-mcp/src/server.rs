//! MCP server core: the [`ToolHandler`] trait the engine implements, per-client
//! [`Session`] state and [`McpServer`], which turns JSON-RPC messages into
//! handler calls. Transports (stdio, Streamable HTTP) live in their own modules.

use crate::http::SessionStore;
use crate::protocol::*;
use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

/// Who is on the other end of a session. Passed to every handler call.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct SessionInfo {
    /// Session id (32 hex chars; the `Mcp-Session-Id` for HTTP sessions).
    pub id: String,
    /// `clientInfo.name` from `initialize`.
    pub client_name: Option<String>,
    /// `clientInfo.version` from `initialize`.
    pub client_version: Option<String>,
    /// Negotiated protocol version (empty before `initialize`).
    pub protocol_version: String,
    /// Display name of the agent: the `X-Kaer-Agent` header when given,
    /// otherwise `clientInfo.name`.
    pub agent_name: Option<String>,
}

/// Live state of one client connection. Created by a transport
/// ([`crate::serve_stdio`], [`SessionStore`]) or directly with [`Session::new`].
pub struct Session {
    info: RwLock<SessionInfo>,
    initialized: AtomicBool,
    log_level: Mutex<Option<LoggingLevel>>,
    inflight: Mutex<HashMap<RequestId, CancellationToken>>,
    notifier: Option<UnboundedSender<Value>>,
    last_seen: Mutex<Instant>,
    closed: CancellationToken,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("info", &*self.info.read()).finish_non_exhaustive()
    }
}

impl Session {
    /// A new session. `agent` is the `X-Kaer-Agent` value, if any.
    /// `notifier` receives server-to-client notifications (progress, logs,
    /// list changes); pass `None` when the transport cannot deliver them
    /// (plain JSON HTTP responses).
    pub fn new(id: impl Into<String>, agent: Option<String>, notifier: Option<UnboundedSender<Value>>) -> Arc<Session> {
        let agent = agent.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
        Arc::new(Session {
            info: RwLock::new(SessionInfo { id: id.into(), agent_name: agent, ..Default::default() }),
            initialized: AtomicBool::new(false),
            log_level: Mutex::new(None),
            inflight: Mutex::new(HashMap::new()),
            notifier,
            last_seen: Mutex::new(Instant::now()),
            closed: CancellationToken::new(),
        })
    }

    /// Snapshot of who is connected.
    pub fn info(&self) -> SessionInfo {
        self.info.read().clone()
    }

    /// The session id.
    pub fn id(&self) -> String {
        self.info.read().id.clone()
    }

    /// True once `notifications/initialized` arrived.
    pub fn is_initialized(&self) -> bool {
        self.initialized.load(Ordering::Acquire)
    }

    /// True when server-to-client notifications can be delivered.
    pub fn can_notify(&self) -> bool {
        self.notifier.as_ref().is_some_and(|n| !n.is_closed())
    }

    /// Sends a notification to the client (dropped when the transport
    /// cannot deliver notifications). Returns whether it was queued.
    pub fn notify(&self, method: &str, params: Option<Value>) -> bool {
        match &self.notifier {
            Some(tx) => tx.send(JsonRpcMessage::Notification(JsonRpcNotification::new(method, params)).to_value()).is_ok(),
            None => false,
        }
    }

    /// Sends `notifications/tools/list_changed`.
    pub fn notify_tools_changed(&self) -> bool {
        self.notify(methods::TOOLS_LIST_CHANGED, None)
    }

    /// Sends a `notifications/message` log entry if the client asked for
    /// this level (via `logging/setLevel`).
    pub fn log(&self, level: LoggingLevel, logger: Option<&str>, data: Value) -> bool {
        let min = match *self.log_level.lock() {
            Some(l) => l,
            None => return false,
        };
        if level < min {
            return false;
        }
        let mut params = json!({"level": level, "data": data});
        if let Some(l) = logger {
            params["logger"] = Value::String(l.to_string());
        }
        self.notify(methods::LOG_MESSAGE, Some(params))
    }

    /// Cancels every in-flight request and marks the session closed.
    pub fn close(&self) {
        self.closed.cancel();
        let tokens: Vec<CancellationToken> = self.inflight.lock().drain().map(|(_, t)| t).collect();
        for t in tokens {
            t.cancel();
        }
    }

    /// True after [`Session::close`].
    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    /// Records activity (for idle expiry).
    pub fn touch(&self) {
        *self.last_seen.lock() = Instant::now();
    }

    /// Time since the last activity.
    pub fn idle_for(&self) -> Duration {
        self.last_seen.lock().elapsed()
    }

    /// Number of requests currently being handled.
    pub fn inflight_count(&self) -> usize {
        self.inflight.lock().len()
    }

    fn register(&self, id: &RequestId) -> CancellationToken {
        let token = self.closed.child_token();
        self.inflight.lock().insert(id.clone(), token.clone());
        token
    }

    fn unregister(&self, id: &RequestId) {
        self.inflight.lock().remove(id);
    }

    fn cancel_request(&self, id: &RequestId) -> bool {
        match self.inflight.lock().get(id) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }
}

/// Reports progress of one tool call as `notifications/progress`. A no-op
/// when the client sent no `progressToken` or the transport cannot deliver
/// notifications.
#[derive(Clone, Default)]
pub struct ProgressSink {
    token: Option<Value>,
    tx: Option<UnboundedSender<Value>>,
}

impl std::fmt::Debug for ProgressSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressSink").field("token", &self.token).finish()
    }
}

impl ProgressSink {
    /// A sink that discards everything.
    pub fn noop() -> Self {
        ProgressSink::default()
    }

    /// A sink that sends to `tx` with `token` (for tests and custom transports).
    pub fn new(token: Value, tx: UnboundedSender<Value>) -> Self {
        ProgressSink { token: Some(token), tx: Some(tx) }
    }

    /// True when reports reach the client.
    pub fn is_active(&self) -> bool {
        self.token.is_some() && self.tx.as_ref().is_some_and(|t| !t.is_closed())
    }

    /// Reports `progress` (should increase every call) out of `total`.
    pub fn report(&self, progress: f64, total: Option<f64>, message: Option<&str>) {
        let (token, tx) = match (&self.token, &self.tx) {
            (Some(t), Some(tx)) => (t, tx),
            _ => return,
        };
        let params = ProgressParams {
            progress_token: token.clone(),
            progress,
            total,
            message: message.map(str::to_string),
        };
        let note = JsonRpcNotification::new(methods::PROGRESS, serde_json::to_value(params).ok());
        let _ = tx.send(JsonRpcMessage::Notification(note).to_value());
    }
}

/// What the engine implements to serve MCP. Resource and prompt methods
/// default to "none".
#[async_trait]
pub trait ToolHandler: Send + Sync + 'static {
    /// Tools visible to this session (may vary per session).
    async fn list_tools(&self, session: &SessionInfo) -> Vec<Tool>;

    /// Runs a tool. Failures are results with `isError: true`, never panics.
    /// `cancel` fires when the client cancels, the session ends or the
    /// transport drops the request (an HTTP client that disconnected).
    async fn call_tool(
        &self,
        session: &SessionInfo,
        name: &str,
        args: Value,
        progress: ProgressSink,
        cancel: CancellationToken,
    ) -> CallToolResult;

    /// Server instructions returned by `initialize`.
    fn instructions(&self) -> Option<String> {
        None
    }

    /// True when `name` is a tool of this session. The default scans
    /// [`ToolHandler::list_tools`]; override when that is expensive.
    async fn has_tool(&self, session: &SessionInfo, name: &str) -> bool {
        self.list_tools(session).await.iter().any(|t| t.name == name)
    }

    /// Called once the client sent `notifications/initialized`.
    async fn on_initialized(&self, _session: &SessionInfo) {}

    /// Called when a session ends (DELETE, idle expiry, stdio EOF).
    fn on_session_end(&self, _session: &SessionInfo) {}

    /// Advertise the `resources` capability.
    fn has_resources(&self) -> bool {
        false
    }

    /// `resources/list`.
    async fn list_resources(&self, _session: &SessionInfo) -> Vec<Resource> {
        Vec::new()
    }

    /// `resources/templates/list`.
    async fn list_resource_templates(&self, _session: &SessionInfo) -> Vec<ResourceTemplate> {
        Vec::new()
    }

    /// `resources/read`.
    async fn read_resource(&self, _session: &SessionInfo, uri: &str) -> Result<ReadResourceResult, JsonRpcError> {
        Err(JsonRpcError::new(RESOURCE_NOT_FOUND, format!("resource not found: {uri}"))
            .with_data(json!({"uri": uri})))
    }

    /// Advertise the `prompts` capability.
    fn has_prompts(&self) -> bool {
        false
    }

    /// `prompts/list`.
    async fn list_prompts(&self, _session: &SessionInfo) -> Vec<Prompt> {
        Vec::new()
    }

    /// `prompts/get`.
    async fn get_prompt(
        &self,
        _session: &SessionInfo,
        name: &str,
        _arguments: Map<String, Value>,
    ) -> Result<GetPromptResult, JsonRpcError> {
        Err(JsonRpcError::invalid_params(format!("unknown prompt: {name}")))
    }
}

/// An MCP server: protocol logic over a [`ToolHandler`]. Cheap to share
/// behind an `Arc`; one instance serves every session and transport.
pub struct McpServer {
    info: Implementation,
    handler: Arc<dyn ToolHandler>,
    sessions: SessionStore,
    page_size: Option<usize>,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer").field("info", &self.info).field("page_size", &self.page_size).finish()
    }
}

/// Default idle expiry of HTTP sessions.
pub const DEFAULT_SESSION_IDLE: Duration = Duration::from_secs(30 * 60);

impl McpServer {
    /// A server named `info` backed by `handler`. HTTP sessions expire after
    /// 30 idle minutes; lists are not paginated.
    pub fn new(info: Implementation, handler: Arc<dyn ToolHandler>) -> Self {
        McpServer { info, handler, sessions: SessionStore::new(DEFAULT_SESSION_IDLE), page_size: None }
    }

    /// Paginates `tools/list`, `resources/list` and `prompts/list` with
    /// `size` items per page (`0` disables pagination).
    pub fn with_page_size(mut self, size: usize) -> Self {
        self.page_size = if size == 0 { None } else { Some(size) };
        self
    }

    /// Sets the idle expiry of HTTP sessions.
    pub fn with_session_idle(mut self, idle: Duration) -> Self {
        self.sessions = SessionStore::new(idle);
        self
    }

    /// Server identity.
    pub fn info(&self) -> &Implementation {
        &self.info
    }

    /// The handler.
    pub fn handler(&self) -> &Arc<dyn ToolHandler> {
        &self.handler
    }

    /// HTTP sessions (used by [`McpServer::handle_http`]).
    pub fn sessions(&self) -> &SessionStore {
        &self.sessions
    }

    /// Capabilities advertised in `initialize`.
    pub fn capabilities(&self) -> ServerCapabilities {
        ServerCapabilities {
            tools: Some(ToolsCapability { list_changed: Some(true) }),
            resources: self.handler.has_resources().then(ResourcesCapability::default),
            prompts: self.handler.has_prompts().then(PromptsCapability::default),
            logging: Some(json!({})),
            ..Default::default()
        }
    }

    /// Ends a session: cancels its in-flight calls and tells the handler.
    pub fn end_session(&self, session: &Session) {
        if session.is_closed() {
            return;
        }
        session.close();
        self.handler.on_session_end(&session.info());
    }

    /// Handles one incoming JSON value: a single message or a batch.
    /// Returns the response (an array for batches) or `None` when nothing is
    /// to be sent back (notifications, responses, cancelled requests).
    pub async fn handle(&self, session: &Arc<Session>, msg: Value) -> Option<Value> {
        session.touch();
        match msg {
            Value::Array(items) => {
                if items.is_empty() {
                    return Some(
                        JsonRpcResponse::failure(None, JsonRpcError::invalid_request("empty batch")).to_value(),
                    );
                }
                let futs = items.into_iter().map(|m| self.handle_single(session, m));
                let out: Vec<Value> = futures::future::join_all(futs).await.into_iter().flatten().collect();
                if out.is_empty() {
                    None
                } else {
                    Some(Value::Array(out))
                }
            }
            other => self.handle_single(session, other).await,
        }
    }

    /// Handles one message (not a batch).
    pub async fn handle_single(&self, session: &Arc<Session>, msg: Value) -> Option<Value> {
        match JsonRpcMessage::from_value(msg) {
            Err(bad) => Some(bad.into_response().to_value()),
            Ok(JsonRpcMessage::Notification(n)) => {
                self.handle_notification(session, &n.method, n.params).await;
                None
            }
            Ok(JsonRpcMessage::Response(_)) => None, // we never send server→client requests
            Ok(JsonRpcMessage::Request(req)) => self.handle_request(session, req).await,
        }
    }

    async fn handle_notification(&self, session: &Arc<Session>, method: &str, params: Option<Value>) {
        match method {
            methods::INITIALIZED => {
                if !session.initialized.swap(true, Ordering::AcqRel) {
                    self.handler.on_initialized(&session.info()).await;
                }
            }
            methods::CANCELLED => {
                let parsed = params.and_then(|p| serde_json::from_value::<CancelledParams>(p).ok());
                if let Some(c) = parsed {
                    session.cancel_request(&c.request_id);
                }
            }
            _ => {} // unknown notifications are ignored per JSON-RPC
        }
    }

    async fn handle_request(&self, session: &Arc<Session>, req: JsonRpcRequest) -> Option<Value> {
        let id = req.id.clone();
        if req.method == methods::TOOLS_CALL {
            return self.handle_call(session, req).await;
        }
        let result = self.dispatch(session, &req.method, req.params).await;
        Some(match result {
            Ok(v) => JsonRpcResponse::success(id, v).into_value(),
            Err(e) => JsonRpcResponse::failure(Some(id), e).into_value(),
        })
    }

    async fn dispatch(&self, session: &Arc<Session>, method: &str, params: Option<Value>) -> Result<Value, JsonRpcError> {
        let info = session.info();
        match method {
            methods::INITIALIZE => self.initialize(session, params),
            methods::PING => Ok(json!({})),
            methods::TOOLS_LIST => {
                let cursor = cursor_of(&params)?;
                let tools = self.handler.list_tools(&info).await;
                let (tools, next_cursor) = self.paginate(tools, cursor.as_deref())?;
                to_value(ListToolsResult { tools, next_cursor })
            }
            methods::LOGGING_SET_LEVEL => {
                let p: SetLevelParams = parse_params(params)?;
                *session.log_level.lock() = Some(p.level);
                Ok(json!({}))
            }
            methods::RESOURCES_LIST if self.handler.has_resources() => {
                let cursor = cursor_of(&params)?;
                let items = self.handler.list_resources(&info).await;
                let (resources, next_cursor) = self.paginate(items, cursor.as_deref())?;
                to_value(ListResourcesResult { resources, next_cursor })
            }
            methods::RESOURCES_TEMPLATES_LIST if self.handler.has_resources() => {
                let cursor = cursor_of(&params)?;
                let items = self.handler.list_resource_templates(&info).await;
                let (resource_templates, next_cursor) = self.paginate(items, cursor.as_deref())?;
                to_value(ListResourceTemplatesResult { resource_templates, next_cursor })
            }
            methods::RESOURCES_READ if self.handler.has_resources() => {
                let uri = params
                    .as_ref()
                    .and_then(|p| p.get("uri"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| JsonRpcError::invalid_params("resources/read needs a string \"uri\""))?;
                to_value(self.handler.read_resource(&info, uri).await?)
            }
            methods::PROMPTS_LIST if self.handler.has_prompts() => {
                let cursor = cursor_of(&params)?;
                let items = self.handler.list_prompts(&info).await;
                let (prompts, next_cursor) = self.paginate(items, cursor.as_deref())?;
                to_value(ListPromptsResult { prompts, next_cursor })
            }
            methods::PROMPTS_GET if self.handler.has_prompts() => {
                let p = params.unwrap_or(Value::Null);
                let name = p
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| JsonRpcError::invalid_params("prompts/get needs a string \"name\""))?;
                let args = match p.get("arguments") {
                    None | Some(Value::Null) => Map::new(),
                    Some(Value::Object(m)) => m.clone(),
                    Some(_) => return Err(JsonRpcError::invalid_params("\"arguments\" must be an object")),
                };
                to_value(self.handler.get_prompt(&info, name, args).await?)
            }
            other => Err(JsonRpcError::method_not_found(other)),
        }
    }

    fn initialize(&self, session: &Arc<Session>, params: Option<Value>) -> Result<Value, JsonRpcError> {
        let p: InitializeParams = parse_params(params)?;
        let version = negotiate_version(Some(&p.protocol_version)).to_string();
        {
            let mut info = session.info.write();
            info.protocol_version = version.clone();
            if info.agent_name.is_none() && !p.client_info.name.trim().is_empty() {
                info.agent_name = Some(p.client_info.name.clone());
            }
            info.client_name = Some(p.client_info.name);
            info.client_version = Some(p.client_info.version).filter(|v| !v.is_empty());
        }
        to_value(InitializeResult {
            protocol_version: version,
            capabilities: self.capabilities(),
            server_info: self.info.clone(),
            instructions: self.handler.instructions(),
        })
    }

    async fn handle_call(&self, session: &Arc<Session>, req: JsonRpcRequest) -> Option<Value> {
        let id = req.id;
        let params: CallToolParams = match parse_params(req.params) {
            Ok(p) => p,
            Err(e) => return Some(JsonRpcResponse::failure(Some(id), e).to_value()),
        };
        let args = match params.arguments {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(v @ Value::Object(_)) => v,
            Some(_) => {
                let e = JsonRpcError::invalid_params("\"arguments\" must be an object");
                return Some(JsonRpcResponse::failure(Some(id), e).to_value());
            }
        };
        let info = session.info();
        if !self.handler.has_tool(&info, &params.name).await {
            let tools = self.handler.list_tools(&info).await;
            let result = CallToolResult::error(unknown_tool_text(&params.name, &tools));
            return Some(JsonRpcResponse::success(id, to_value(result).unwrap_or(Value::Null)).into_value());
        }
        let progress = match params.meta.as_ref().and_then(|m| m.get("progressToken")) {
            Some(token) if !token.is_null() => ProgressSink { token: Some(token.clone()), tx: session.notifier.clone() },
            _ => ProgressSink::noop(),
        };
        let cancel = session.register(&id);
        let mut call = InflightCall { session, id: &id, cancel: cancel.clone(), finished: false };
        let result = self.handler.call_tool(&info, &params.name, args, progress, cancel.clone()).await;
        call.finished = true;
        drop(call);
        if cancel.is_cancelled() {
            // The client cancelled: per spec, no response is sent.
            return None;
        }
        let value = match to_value(result) {
            Ok(v) => JsonRpcResponse::success(id, v),
            Err(e) => JsonRpcResponse::failure(Some(id), e),
        };
        Some(value.into_value())
    }

    fn paginate<T>(&self, mut items: Vec<T>, cursor: Option<&str>) -> Result<(Vec<T>, Option<String>), JsonRpcError> {
        let start = match cursor {
            None => 0,
            Some(c) => decode_cursor(c).ok_or_else(|| JsonRpcError::invalid_params(format!("invalid cursor: {c}")))?,
        };
        if start > items.len() {
            return Err(JsonRpcError::invalid_params("cursor is past the end of the list"));
        }
        let size = self.page_size.unwrap_or(usize::MAX);
        let end = start.saturating_add(size).min(items.len());
        let next = (end < items.len()).then(|| encode_cursor(end));
        items.truncate(end);
        if start > 0 {
            items.drain(..start);
        }
        Ok((items, next))
    }
}

/// A `tools/call` registered as in flight. Unregistered when dropped, so the
/// session can expire. Dropped before the handler returned — the transport
/// dropped the request (an HTTP client disconnected), so nobody can receive
/// the answer — it also cancels the call, so work running elsewhere (a
/// blocking thread) stops.
struct InflightCall<'a> {
    session: &'a Session,
    id: &'a RequestId,
    cancel: CancellationToken,
    finished: bool,
}

impl Drop for InflightCall<'_> {
    fn drop(&mut self) {
        self.session.unregister(self.id);
        if !self.finished {
            self.cancel.cancel();
        }
    }
}

fn encode_cursor(offset: usize) -> String {
    format!("o{offset}")
}

fn decode_cursor(c: &str) -> Option<usize> {
    c.strip_prefix('o')?.parse().ok()
}

fn cursor_of(params: &Option<Value>) -> Result<Option<String>, JsonRpcError> {
    match params.as_ref().and_then(|p| p.get("cursor")) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(JsonRpcError::invalid_params("\"cursor\" must be a string")),
    }
}

fn parse_params<T: serde::de::DeserializeOwned>(params: Option<Value>) -> Result<T, JsonRpcError> {
    let v = params.unwrap_or_else(|| Value::Object(Map::new()));
    serde_json::from_value(v).map_err(|e| JsonRpcError::invalid_params(format!("invalid params: {e}")))
}

fn to_value<T: serde::Serialize>(v: T) -> Result<Value, JsonRpcError> {
    serde_json::to_value(v).map_err(|e| JsonRpcError::internal(format!("could not encode result: {e}")))
}

/// Text for an unknown tool: names the closest tool (edit distance) and
/// lists the available ones.
pub fn unknown_tool_text(name: &str, tools: &[Tool]) -> String {
    let mut text = format!("unknown tool \"{name}\".");
    if let Some(best) = did_you_mean(name, tools.iter().map(|t| t.name.as_str())) {
        text.push_str(&format!(" Did you mean \"{best}\"?"));
    }
    if !tools.is_empty() {
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        text.push_str(&format!(" Available tools: {}.", names.join(", ")));
    }
    text
}

/// The candidate closest to `input` when it is plausibly a typo.
pub fn did_you_mean<'a>(input: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let needle = input.to_lowercase();
    let mut best: Option<(usize, &'a str)> = None;
    for c in candidates {
        let lc = c.to_lowercase();
        let d = if lc.starts_with(&needle) || needle.starts_with(&lc) {
            needle.len().abs_diff(lc.len()).min(1)
        } else {
            levenshtein(&needle, &lc)
        };
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    let (d, c) = best?;
    let limit = (needle.chars().count() / 3).max(2);
    (d <= limit).then_some(c)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}
