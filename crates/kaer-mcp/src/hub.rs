//! The connection hub: the person's external MCP servers, kept connected in
//! the background with tool caches, state, stderr tails and auto-reconnect.

use crate::client::{ClientOptions, McpClient, TransportSpec, DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT};
use crate::error::{McpError, McpResult};
use crate::protocol::{methods, CallToolResult, Implementation, Tool};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

fn yes() -> bool {
    true
}

/// One external server as stored in `connections.json`. `Debug` hides env
/// and header values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionSpec {
    /// Stable id (slug of the name).
    pub id: String,
    /// Display name.
    pub name: String,
    /// How to reach it.
    pub transport: TransportSpec,
    /// Connect at startup and keep connected.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The assistant may call its tools without asking.
    #[serde(default)]
    pub trusted: bool,
    /// Per-call timeout in seconds (default 120).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

impl ConnectionSpec {
    /// A spec with defaults (enabled, untrusted, default timeout).
    pub fn new(id: impl Into<String>, name: impl Into<String>, transport: TransportSpec) -> Self {
        ConnectionSpec { id: id.into(), name: name.into(), transport, enabled: true, trusted: false, timeout_s: None }
    }

    /// The per-call timeout.
    pub fn timeout(&self) -> Duration {
        match self.timeout_s {
            Some(s) if s > 0 => Duration::from_secs(s),
            _ => DEFAULT_REQUEST_TIMEOUT,
        }
    }

    /// A copy with env / header values and URL secrets hidden (for the UI and logs).
    pub fn redacted(&self) -> ConnectionSpec {
        ConnectionSpec { transport: self.transport.redacted(), ..self.clone() }
    }

    /// Checks id, name and transport.
    pub fn validate(&self) -> McpResult<()> {
        if self.id.trim().is_empty() {
            return Err(McpError::Config("connection id is empty".into()));
        }
        self.transport.validate()
    }
}

/// The `connections.json` document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionsFile {
    /// Format version (1).
    #[serde(default = "one")]
    pub version: u32,
    /// The connections, in display order.
    #[serde(default)]
    pub connections: Vec<ConnectionSpec>,
}

fn one() -> u32 {
    1
}

impl ConnectionsFile {
    /// Pretty JSON for writing to disk.
    pub fn to_json(specs: &[ConnectionSpec]) -> String {
        let file = ConnectionsFile { version: 1, connections: specs.to_vec() };
        serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{\"version\":1,\"connections\":[]}".into())
    }

    /// Parses `connections.json` (or anything [`parse_import`] accepts).
    pub fn parse(text: &str) -> McpResult<Vec<ConnectionSpec>> {
        parse_import(text)
    }
}

/// Connection state shown in the UI. JSON: `{"state":"ready"}`,
/// `{"state":"error","message":"…"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum ConnectionState {
    /// Turned off by the person.
    Disabled,
    /// Starting / handshaking / reconnecting.
    Connecting,
    /// Connected; tools are cached.
    Ready,
    /// Failed; retried with backoff unless the error is permanent.
    Error {
        /// What went wrong (with a hint).
        message: String,
    },
}

impl ConnectionState {
    /// `disabled`, `connecting`, `ready` or `error: …`.
    pub fn label(&self) -> String {
        match self {
            ConnectionState::Disabled => "disabled".into(),
            ConnectionState::Connecting => "connecting".into(),
            ConnectionState::Ready => "ready".into(),
            ConnectionState::Error { message } => format!("error: {message}"),
        }
    }
}

/// Hub notifications for the UI / engine event bus.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HubEvent {
    /// A connection changed state.
    State {
        /// Connection id.
        id: String,
        /// New state.
        state: ConnectionState,
    },
    /// A connection's tool list changed (connected or server notified).
    ToolsChanged {
        /// Connection id.
        id: String,
    },
    /// A connection was removed.
    Removed {
        /// Connection id.
        id: String,
    },
}

/// Receives hub events. Called from background tasks; keep it quick.
pub type HubEventCallback = Arc<dyn Fn(HubEvent) + Send + Sync>;

/// Everything the UI shows about one connection (secrets redacted).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ConnectionSnapshot {
    /// Connection id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// `stdio`, `http` or `sse`.
    pub kind: String,
    /// Command line or redacted URL.
    pub summary: String,
    /// The spec with secrets hidden.
    pub spec: ConnectionSpec,
    /// Enabled.
    pub enabled: bool,
    /// Trusted.
    pub trusted: bool,
    /// Current state.
    pub state: ConnectionState,
    /// Server identity once connected.
    pub server: Option<Implementation>,
    /// Server instructions once connected.
    pub instructions: Option<String>,
    /// Cached tools (from the last successful connection).
    pub tools: Vec<Tool>,
    /// Last stderr lines (stdio).
    pub stderr_tail: Vec<String>,
}

/// Hub tuning.
#[derive(Clone, Debug)]
pub struct HubOptions {
    /// Sent as `clientInfo`.
    pub client_info: Implementation,
    /// First reconnect delay (doubles per failure).
    pub initial_backoff: Duration,
    /// Longest reconnect delay. A connection that stayed up this long
    /// counts as healthy: losing it starts again from `initial_backoff`.
    pub max_backoff: Duration,
    /// Limit for connect + handshake + first tools/list.
    pub connect_timeout: Duration,
}

impl Default for HubOptions {
    fn default() -> Self {
        HubOptions {
            client_info: ClientOptions::default().client_info,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(60),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
        }
    }
}

struct Status {
    state: ConnectionState,
    tools: Arc<Vec<Tool>>,
    client: Option<McpClient>,
    stderr_tail: Vec<String>,
    server: Option<Implementation>,
    instructions: Option<String>,
}

struct Entry {
    id: String,
    spec: Mutex<ConnectionSpec>,
    status: Mutex<Status>,
    task: Mutex<Option<JoinHandle<()>>>,
    generation: AtomicU64,
}

#[derive(Clone)]
struct Ctx {
    on_event: HubEventCallback,
    options: HubOptions,
}

impl Ctx {
    fn emit(&self, e: HubEvent) {
        (self.on_event)(e);
    }
}

impl Entry {
    fn new(spec: ConnectionSpec) -> Arc<Entry> {
        let state = if spec.enabled { ConnectionState::Connecting } else { ConnectionState::Disabled };
        Arc::new(Entry {
            id: spec.id.clone(),
            spec: Mutex::new(spec),
            status: Mutex::new(Status {
                state,
                tools: Arc::new(Vec::new()),
                client: None,
                stderr_tail: Vec::new(),
                server: None,
                instructions: None,
            }),
            task: Mutex::new(None),
            generation: AtomicU64::new(0),
        })
    }

    fn current(&self, gen: u64) -> bool {
        self.generation.load(Ordering::Acquire) == gen
    }

    /// Sets the state if `gen` is still current; emits an event.
    fn set_state(&self, gen: u64, state: ConnectionState, ctx: &Ctx) -> bool {
        {
            let mut st = self.status.lock();
            if !self.current(gen) {
                return false;
            }
            st.state = state.clone();
        }
        ctx.emit(HubEvent::State { id: self.id.clone(), state });
        true
    }

    fn set_ready(&self, gen: u64, client: &McpClient, tools: Vec<Tool>, ctx: &Ctx) -> bool {
        {
            let mut st = self.status.lock();
            if !self.current(gen) {
                return false;
            }
            st.state = ConnectionState::Ready;
            st.tools = Arc::new(tools);
            st.client = Some(client.clone());
            st.server = Some(client.server_info().clone());
            st.instructions = client.instructions().map(str::to_string);
            st.stderr_tail.clear();
        }
        ctx.emit(HubEvent::State { id: self.id.clone(), state: ConnectionState::Ready });
        ctx.emit(HubEvent::ToolsChanged { id: self.id.clone() });
        true
    }

    fn set_tools(&self, gen: u64, tools: Vec<Tool>, ctx: &Ctx) {
        {
            let mut st = self.status.lock();
            if !self.current(gen) {
                return;
            }
            st.tools = Arc::new(tools);
        }
        ctx.emit(HubEvent::ToolsChanged { id: self.id.clone() });
    }

    fn lost_client(&self, gen: u64, tail: Vec<String>) {
        let mut st = self.status.lock();
        if self.current(gen) {
            st.client = None;
            st.stderr_tail = tail;
        }
    }

    fn client(&self) -> Option<McpClient> {
        self.status.lock().client.clone()
    }

    /// Stops the supervisor and closes the client; returns the new generation.
    fn stop(&self) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(task) = self.task.lock().take() {
            task.abort();
        }
        let client = {
            let mut st = self.status.lock();
            if let Some(c) = &st.client {
                st.stderr_tail = c.stderr_tail();
            }
            st.client.take()
        };
        if let Some(c) = client {
            match tokio::runtime::Handle::try_current() {
                Ok(rt) => {
                    rt.spawn(async move { c.close().await });
                }
                Err(_) => drop(c),
            }
        }
        gen
    }

    fn snapshot(&self) -> ConnectionSnapshot {
        let spec = self.spec.lock().clone();
        let st = self.status.lock();
        let stderr_tail = match &st.client {
            Some(c) => c.stderr_tail(),
            None => st.stderr_tail.clone(),
        };
        ConnectionSnapshot {
            id: spec.id.clone(),
            name: spec.name.clone(),
            kind: spec.transport.kind().to_string(),
            summary: spec.transport.summary(),
            enabled: spec.enabled,
            trusted: spec.trusted,
            spec: spec.redacted(),
            state: st.state.clone(),
            server: st.server.clone(),
            instructions: st.instructions.clone(),
            tools: st.tools.as_ref().clone(),
            stderr_tail,
        }
    }
}

struct HubInner {
    entries: Mutex<Vec<Arc<Entry>>>,
    ctx: Ctx,
}

impl Drop for HubInner {
    fn drop(&mut self) {
        for e in self.entries.lock().iter() {
            e.stop();
        }
    }
}

/// The person's external MCP servers. Cheap to clone (shared state).
/// Background work needs a tokio runtime; dropping the last clone stops
/// every connection.
#[derive(Clone)]
pub struct Hub {
    inner: Arc<HubInner>,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<String> = self.inner.entries.lock().iter().map(|e| e.id.clone()).collect();
        f.debug_struct("Hub").field("connections", &ids).finish()
    }
}

impl Hub {
    /// A hub over `specs` (duplicate ids get a numeric suffix). Nothing
    /// connects until [`Hub::start_all`].
    pub fn new(specs: Vec<ConnectionSpec>, on_event: HubEventCallback) -> Hub {
        Self::with_options(specs, on_event, HubOptions::default())
    }

    /// Like [`Hub::new`] with explicit options.
    pub fn with_options(specs: Vec<ConnectionSpec>, on_event: HubEventCallback, options: HubOptions) -> Hub {
        let mut taken = HashSet::new();
        let entries = specs
            .into_iter()
            .map(|mut s| {
                s.id = unique_id(&slug_or(&s.id, &s.name), &taken);
                taken.insert(s.id.clone());
                Entry::new(s)
            })
            .collect();
        Hub { inner: Arc::new(HubInner { entries: Mutex::new(entries), ctx: Ctx { on_event, options } }) }
    }

    fn entry(&self, id: &str) -> McpResult<Arc<Entry>> {
        self.inner
            .entries
            .lock()
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| McpError::UnknownConnection(id.to_string()))
    }

    /// Connects every enabled connection that is not running yet.
    pub fn start_all(&self) {
        let entries: Vec<Arc<Entry>> = self.inner.entries.lock().clone();
        for e in entries {
            let enabled = e.spec.lock().enabled;
            if enabled && e.task.lock().is_none() {
                self.start(&e);
            }
        }
    }

    fn start(&self, e: &Arc<Entry>) {
        let gen = e.stop();
        let ctx = self.inner.ctx.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                let handle = rt.spawn(supervise(e.clone(), gen, ctx));
                *e.task.lock() = Some(handle);
            }
            Err(_) => {
                let state = ConnectionState::Error { message: "no async runtime to connect from".into() };
                e.set_state(gen, state, &ctx);
            }
        }
    }

    fn stop_disabled(&self, e: &Arc<Entry>) {
        let gen = e.stop();
        e.set_state(gen, ConnectionState::Disabled, &self.inner.ctx);
    }

    /// Adds a connection (and connects it when enabled). Fails on an
    /// invalid spec or an id already in use.
    pub fn add(&self, spec: ConnectionSpec) -> McpResult<()> {
        spec.validate()?;
        let e = {
            let mut entries = self.inner.entries.lock();
            if entries.iter().any(|e| e.id == spec.id) {
                return Err(McpError::Config(format!("a connection with id {} already exists", spec.id)));
            }
            let e = Entry::new(spec);
            entries.push(e.clone());
            e
        };
        self.apply(&e);
        Ok(())
    }

    /// Replaces a connection's spec (same id) and reconnects it.
    pub fn update(&self, spec: ConnectionSpec) -> McpResult<()> {
        spec.validate()?;
        let e = self.entry(&spec.id)?;
        *e.spec.lock() = spec;
        self.apply(&e);
        Ok(())
    }

    fn apply(&self, e: &Arc<Entry>) {
        let enabled = e.spec.lock().enabled;
        if enabled {
            self.start(e);
        } else {
            self.stop_disabled(e);
        }
    }

    /// Removes a connection (stopping it).
    pub fn remove(&self, id: &str) -> McpResult<()> {
        let e = {
            let mut entries = self.inner.entries.lock();
            let idx = entries
                .iter()
                .position(|e| e.id == id)
                .ok_or_else(|| McpError::UnknownConnection(id.to_string()))?;
            entries.remove(idx)
        };
        e.stop();
        self.inner.ctx.emit(HubEvent::Removed { id: id.to_string() });
        Ok(())
    }

    /// Enables and connects.
    pub fn enable(&self, id: &str) -> McpResult<()> {
        let e = self.entry(id)?;
        e.spec.lock().enabled = true;
        self.start(&e);
        Ok(())
    }

    /// Disconnects and disables.
    pub fn disable(&self, id: &str) -> McpResult<()> {
        let e = self.entry(id)?;
        e.spec.lock().enabled = false;
        self.stop_disabled(&e);
        Ok(())
    }

    /// Marks a connection trusted or not.
    pub fn set_trusted(&self, id: &str, trusted: bool) -> McpResult<()> {
        self.entry(id)?.spec.lock().trusted = trusted;
        Ok(())
    }

    /// Reconnects now (resets the backoff). A disabled connection stays disabled.
    pub fn restart(&self, id: &str) -> McpResult<()> {
        let e = self.entry(id)?;
        self.apply(&e);
        Ok(())
    }

    /// Current state.
    pub fn state(&self, id: &str) -> McpResult<ConnectionState> {
        Ok(self.entry(id)?.status.lock().state.clone())
    }

    /// The spec, with secrets (for editing / saving).
    pub fn spec(&self, id: &str) -> McpResult<ConnectionSpec> {
        Ok(self.entry(id)?.spec.lock().clone())
    }

    /// All specs in order (what to write to `connections.json`).
    pub fn specs(&self) -> Vec<ConnectionSpec> {
        self.inner.entries.lock().iter().map(|e| e.spec.lock().clone()).collect()
    }

    /// Cached tools of a ready connection.
    pub fn tools(&self, id: &str) -> McpResult<Vec<Tool>> {
        let e = self.entry(id)?;
        let st = e.status.lock();
        match st.state {
            ConnectionState::Ready => Ok(st.tools.as_ref().clone()),
            ref other => Err(McpError::NotReady { id: id.to_string(), state: other.label() }),
        }
    }

    /// The live client of a ready connection.
    pub fn client(&self, id: &str) -> McpResult<McpClient> {
        let e = self.entry(id)?;
        let state = e.status.lock().state.clone();
        e.client().ok_or_else(|| McpError::NotReady { id: id.to_string(), state: state.label() })
    }

    /// Calls a tool on a connection. `timeout` defaults to the spec's.
    pub async fn call(&self, id: &str, tool: &str, args: Value, timeout: Option<Duration>) -> McpResult<CallToolResult> {
        let e = self.entry(id)?;
        let client = self.client(id)?;
        let limit = timeout.unwrap_or_else(|| e.spec.lock().timeout());
        client.call_tool(tool, args, Some(limit)).await
    }

    /// Everything the UI needs, in order, secrets redacted.
    pub fn snapshot(&self) -> Vec<ConnectionSnapshot> {
        let entries: Vec<Arc<Entry>> = self.inner.entries.lock().clone();
        entries.iter().map(|e| e.snapshot()).collect()
    }

    /// Parses `text` (see [`parse_import`]) and adds every server, renaming
    /// ids that are already taken. All or nothing. Returns the new ids.
    pub fn import_json(&self, text: &str) -> McpResult<Vec<String>> {
        let specs = parse_import(text)?;
        for s in &specs {
            s.validate()?;
        }
        let mut taken: HashSet<String> = self.inner.entries.lock().iter().map(|e| e.id.clone()).collect();
        let mut ids = Vec::with_capacity(specs.len());
        for mut s in specs {
            s.id = unique_id(&s.id, &taken);
            taken.insert(s.id.clone());
            ids.push(s.id.clone());
            self.add(s)?;
        }
        Ok(ids)
    }

    /// Stops every connection and waits for clients to close.
    pub async fn shutdown(&self) {
        let entries: Vec<Arc<Entry>> = self.inner.entries.lock().clone();
        let mut clients = Vec::new();
        for e in &entries {
            if let Some(c) = e.client() {
                clients.push(c);
            }
            e.stop();
        }
        futures::future::join_all(clients.iter().map(|c| c.close())).await;
    }
}

async fn connect_and_list(spec: &ConnectionSpec, options: ClientOptions) -> McpResult<(McpClient, Vec<Tool>)> {
    let limit = options.connect_timeout;
    let fut = async {
        let client = McpClient::connect(&spec.transport, options).await?;
        match client.list_tools().await {
            Ok(tools) => Ok((client, tools)),
            Err(e) => {
                client.close().await;
                Err(e)
            }
        }
    };
    match tokio::time::timeout(limit, fut).await {
        Ok(r) => r,
        Err(_) => Err(McpError::Timeout { method: "connect".into(), after: limit }),
    }
}

fn backoff(options: &HubOptions, attempt: u32) -> Duration {
    let factor = 1u32.checked_shl(attempt.min(16)).unwrap_or(u32::MAX);
    options.initial_backoff.saturating_mul(factor).min(options.max_backoff)
}

/// Keeps one connection alive until its generation is superseded.
async fn supervise(entry: Arc<Entry>, gen: u64, ctx: Ctx) {
    let mut attempt: u32 = 0;
    loop {
        let spec = entry.spec.lock().clone();
        if !entry.set_state(gen, ConnectionState::Connecting, &ctx) {
            return;
        }
        let changed = Arc::new(Notify::new());
        let signal = changed.clone();
        let options = ClientOptions {
            client_info: ctx.options.client_info.clone(),
            request_timeout: spec.timeout(),
            connect_timeout: ctx.options.connect_timeout,
            on_notification: Some(Arc::new(move |n: &crate::protocol::JsonRpcNotification| {
                if n.method == methods::TOOLS_LIST_CHANGED {
                    signal.notify_one();
                }
            })),
            on_stderr: None,
        };
        tracing::debug!(connection = %entry.id, kind = spec.transport.kind(), "connecting MCP server");
        match connect_and_list(&spec, options).await {
            Ok((client, tools)) => {
                let up_since = Instant::now();
                if !entry.set_ready(gen, &client, tools, &ctx) {
                    client.close().await;
                    return;
                }
                loop {
                    tokio::select! {
                        _ = client.closed() => break,
                        _ = changed.notified() => {
                            if let Ok(tools) = client.list_tools().await {
                                entry.set_tools(gen, tools, &ctx);
                            }
                        }
                    }
                }
                // Only a connection that stayed up resets the backoff: a server
                // that dies right after its handshake is not restarted in a
                // tight loop.
                if up_since.elapsed() >= ctx.options.max_backoff {
                    attempt = 0;
                }
                let err = client.exit_error().unwrap_or(McpError::Closed);
                entry.lost_client(gen, client.stderr_tail());
                tracing::debug!(connection = %entry.id, "MCP server disconnected: {err}");
                if !entry.set_state(gen, ConnectionState::Error { message: err.to_string() }, &ctx) {
                    return;
                }
            }
            Err(err) => {
                if let McpError::Exited { stderr_tail, .. } = &err {
                    entry.lost_client(gen, stderr_tail.clone());
                }
                tracing::debug!(connection = %entry.id, "MCP connect failed: {err}");
                if !entry.set_state(gen, ConnectionState::Error { message: err.to_string() }, &ctx) {
                    return;
                }
                if err.is_permanent() {
                    return;
                }
            }
        }
        let delay = backoff(&ctx.options, attempt);
        attempt = attempt.saturating_add(1);
        tokio::time::sleep(delay).await;
    }
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

/// Lowercase ASCII slug of `name` (`[a-z0-9-]`, max 48 chars), or `server`.
pub fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "server".into()
    } else {
        trimmed.to_string()
    }
}

fn slug_or(id: &str, name: &str) -> String {
    if id.trim().is_empty() {
        slugify(name)
    } else {
        id.trim().to_string()
    }
}

fn unique_id(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|c| !taken.contains(c))
        .unwrap_or_else(|| format!("{base}-x"))
}

/// Parses server definitions people paste or keep in config files:
///
/// - `{"mcpServers": {"name": {...}}}` (Claude Desktop / Cursor style) or
///   `{"servers": {...}}`,
/// - a bare map `{"name": {...}}`, or one entry `{"command": …}`,
/// - an array of specs (`{"name", "transport": {...}}` or loose entries with
///   a `name`), or `{"connections": [...]}` (our `connections.json`).
///
/// Entries are `{command, args, env, cwd}` (stdio) or
/// `{url | serverUrl, headers, type: "http" | "streamable-http" | "sse"}`;
/// `disabled: true`, `enabled`, `trusted` and `timeout_s` are honoured. Ids
/// come from names (slugs) and are made unique.
pub fn parse_import(text: &str) -> McpResult<Vec<ConnectionSpec>> {
    let v: Value = serde_json::from_str(text.trim()).map_err(|e| McpError::Config(format!("not valid JSON: {e}")))?;
    let mut specs = match &v {
        Value::Array(items) => items.iter().enumerate().map(|(i, item)| array_item(i, item)).collect::<McpResult<Vec<_>>>()?,
        Value::Object(obj) => {
            if let Some(Value::Object(map)) = obj.get("mcpServers").or_else(|| obj.get("servers")) {
                map_entries(map)?
            } else if let Some(Value::Array(items)) = obj.get("connections") {
                items.iter().enumerate().map(|(i, item)| array_item(i, item)).collect::<McpResult<Vec<_>>>()?
            } else if is_server_entry(obj) {
                let name = obj.get("name").and_then(Value::as_str).unwrap_or("server").to_string();
                vec![entry_to_spec(&name, obj)?]
            } else {
                map_entries(obj)?
            }
        }
        _ => return Err(McpError::Config("expected a JSON object or array of servers".into())),
    };
    if specs.is_empty() {
        return Err(McpError::Config("no servers found".into()));
    }
    let mut taken = HashSet::new();
    for s in &mut specs {
        s.id = unique_id(&s.id, &taken);
        taken.insert(s.id.clone());
    }
    Ok(specs)
}

fn is_server_entry(obj: &Map<String, Value>) -> bool {
    ["command", "url", "serverUrl", "transport"].iter().any(|k| obj.contains_key(*k))
}

fn map_entries(map: &Map<String, Value>) -> McpResult<Vec<ConnectionSpec>> {
    map.iter()
        .map(|(name, v)| match v {
            Value::Object(obj) => entry_to_spec(name, obj),
            _ => Err(McpError::Config(format!("server {name}: expected an object"))),
        })
        .collect()
}

fn array_item(index: usize, item: &Value) -> McpResult<ConnectionSpec> {
    let obj = item
        .as_object()
        .ok_or_else(|| McpError::Config(format!("item {index}: expected an object")))?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| obj.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| format!("server-{}", index + 1));
    entry_to_spec(&name, obj)
}

fn str_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn string_map(obj: &Map<String, Value>, key: &str, who: &str) -> McpResult<BTreeMap<String, String>> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(m)) => Ok(m.iter().map(|(k, v)| (k.clone(), str_of(v))).collect()),
        Some(_) => Err(McpError::Config(format!("server {who}: \"{key}\" must be an object"))),
    }
}

fn entry_to_spec(name: &str, obj: &Map<String, Value>) -> McpResult<ConnectionSpec> {
    let transport = match obj.get("transport") {
        Some(t) => serde_json::from_value::<TransportSpec>(t.clone())
            .map_err(|e| McpError::Config(format!("server {name}: invalid transport: {e}")))?,
        None => loose_transport(name, obj)?,
    };
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true)
        && !obj.get("disabled").and_then(Value::as_bool).unwrap_or(false);
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| slugify(name));
    Ok(ConnectionSpec {
        id,
        name: name.to_string(),
        transport,
        enabled,
        trusted: obj.get("trusted").and_then(Value::as_bool).unwrap_or(false),
        timeout_s: obj.get("timeout_s").and_then(Value::as_u64),
    })
}

fn loose_transport(name: &str, obj: &Map<String, Value>) -> McpResult<TransportSpec> {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    if let Some(command) = obj.get("command").and_then(Value::as_str) {
        let args = match obj.get("args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.iter().map(str_of).collect(),
            Some(_) => return Err(McpError::Config(format!("server {name}: \"args\" must be an array"))),
        };
        let cwd = obj.get("cwd").and_then(Value::as_str).map(str::to_string);
        return Ok(TransportSpec::Stdio {
            command: command.to_string(),
            args,
            env: string_map(obj, "env", name)?,
            cwd,
        });
    }
    let url = obj.get("url").or_else(|| obj.get("serverUrl")).and_then(Value::as_str);
    let url = match url {
        Some(u) => u.to_string(),
        None => return Err(McpError::Config(format!("server {name}: needs \"command\" or \"url\""))),
    };
    let headers = string_map(obj, "headers", name)?;
    match kind.as_str() {
        "sse" => Ok(TransportSpec::Sse { url, headers }),
        "" | "http" | "streamable-http" | "streamable_http" | "streamablehttp" => Ok(TransportSpec::Http { url, headers }),
        other => Err(McpError::Config(format!("server {name}: unknown transport type {other:?}"))),
    }
}
