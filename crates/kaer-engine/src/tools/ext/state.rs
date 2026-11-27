//! [`ExtState`]: the person's external MCP servers. Owns the hub and
//! `connections.json` (`{"version":1,"connections":[…]}`, written atomically
//! with 0600 permissions because env and header values may hold keys).
//!
//! Hub events become `connections {id, state}` events where `state` is the
//! connection's row (see [`row`]), or `"removed"`.

use super::path;
use crate::engine::{Ctx, Engine};
use crate::events::{Event, EventBus};
use kaer_core::{KaerError, Result};
use kaer_mcp::{ConnectionSnapshot, ConnectionSpec, ConnectionState, ConnectionsFile, Hub, HubEvent, McpError, TransportSpec};
use kaer_store::ConfigDir;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

/// Connections file name inside the config dir.
const FILE: &str = "connections.json";

/// External-server state held by the engine.
pub(crate) struct ExtState {
    inner: Arc<Inner>,
}

struct Inner {
    hub: Hub,
    file: PathBuf,
    events: EventBus,
    /// The PATH given to stdio servers that do not set their own (None: inherit).
    injected_path: Option<String>,
    /// The runtime `start` ran on (handlers may run outside a runtime context).
    runtime: Mutex<Option<Handle>>,
    /// Serialises writes of `connections.json`.
    save_lock: Mutex<()>,
}

impl ExtState {
    /// Load `connections.json` and build the hub (not connected yet). A file
    /// that does not parse is moved aside (`connections.json.bad-<ms>`) so the
    /// next save cannot destroy it.
    pub(crate) fn new(config: &ConfigDir, events: &EventBus) -> ExtState {
        let file = config.path().join(FILE);
        let injected_path = path::augmented_from_env();
        let specs: Vec<ConnectionSpec> =
            load_specs(&file).into_iter().map(|s| with_path(s, injected_path.as_deref())).collect();
        let cell: Arc<OnceLock<Weak<Inner>>> = Arc::new(OnceLock::new());
        let hook = cell.clone();
        let hub = Hub::new(
            specs,
            Arc::new(move |ev: HubEvent| {
                if let Some(inner) = hook.get().and_then(Weak::upgrade) {
                    inner.forward(ev);
                }
            }),
        );
        let inner = Arc::new(Inner {
            hub,
            file,
            events: events.clone(),
            injected_path,
            runtime: Mutex::new(None),
            save_lock: Mutex::new(()),
        });
        let _ = cell.set(Arc::downgrade(&inner));
        ExtState { inner }
    }

    /// The hub.
    pub(crate) fn hub(&self) -> &Hub {
        &self.inner.hub
    }

    /// A tokio runtime to run hub work on: the current one, else the one
    /// [`start`] ran on.
    pub(crate) fn runtime(&self) -> Option<Handle> {
        Handle::try_current().ok().or_else(|| self.inner.runtime.lock().clone())
    }

    /// Run `f` inside a runtime context (hub `add`/`enable`/`restart` spawn
    /// their connection tasks on the current runtime).
    pub(crate) fn with_runtime<R>(&self, f: impl FnOnce() -> R) -> R {
        if Handle::try_current().is_ok() {
            return f();
        }
        let stored = self.inner.runtime.lock().clone();
        match stored {
            Some(h) => {
                let _g = h.enter();
                f()
            }
            None => f(),
        }
    }

    /// Run a future to completion from a synchronous handler: spawn it on the
    /// runtime and wait, honouring the call's cancellation and `limit`.
    pub(crate) fn block_on<F>(&self, ctx: &Ctx, limit: Duration, fut: F) -> Result<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self
            .runtime()
            .ok_or_else(|| KaerError::unsupported("external tools need the app's async runtime").with_hint("run Kaer Studio (or call through the server)"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        let task = handle.spawn(async move {
            let _ = tx.send(fut.await);
        });
        let deadline = Instant::now() + limit;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(v) => return Ok(v),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if ctx.cancel.is_cancelled() {
                        task.abort();
                        return Err(KaerError::timeout("cancelled by the client"));
                    }
                    if Instant::now() >= deadline {
                        task.abort();
                        return Err(KaerError::timeout(format!("no answer within {} s", limit.as_secs())).with_hint("ask for less, or try again later"));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(KaerError::internal("the external call stopped unexpectedly"));
                }
            }
        }
    }

    /// Give a spec the augmented PATH before it reaches the hub.
    pub(crate) fn prepare(&self, spec: ConnectionSpec) -> ConnectionSpec {
        with_path(spec, self.inner.injected_path.as_deref())
    }

    /// A spec as the person wrote it (without the PATH we added).
    pub(crate) fn person_spec(&self, spec: ConnectionSpec) -> ConnectionSpec {
        strip_path(spec, self.inner.injected_path.as_deref())
    }

    /// Connection ids in order.
    pub(crate) fn ids(&self) -> Vec<String> {
        self.inner.hub.specs().into_iter().map(|s| s.id).collect()
    }

    /// The spec of `id` as the person wrote it, or `not_found` with a hint.
    pub(crate) fn spec(&self, id: &str, at: &str) -> Result<ConnectionSpec> {
        match self.inner.hub.spec(id) {
            Ok(s) => Ok(self.person_spec(s)),
            Err(_) => Err(self.unknown(id, at)),
        }
    }

    /// The connection id `key` names: an id, else an exact name, else a
    /// case-insensitive name only one connection has (a renamed connection
    /// keeps its old id, and people tell agents names). Errors are located at
    /// `at` and list ids with their names.
    pub(crate) fn resolve(&self, key: &str, at: &str) -> Result<String> {
        resolve_in(&self.inner.hub.specs(), key).map_err(|hits| match hits.as_slice() {
            [] => self.unknown(key, at),
            many => KaerError::invalid(format!("{} servers are named \"{}\"", many.len(), key.trim()))
                .with_hint(format!("pass an id: {}", many.join(", ")))
                .at(at),
        })
    }

    /// What results call connection `id`: its name, unless another connection
    /// goes by that name or id (then the id).
    pub(crate) fn label(&self, id: &str) -> String {
        label_in(&self.inner.hub.specs(), id)
    }

    /// `not_found: no external server "x"` with did-you-mean (ids and names) and the list.
    pub(crate) fn unknown(&self, key: &str, at: &str) -> KaerError {
        let specs = self.inner.hub.specs();
        let err = KaerError::not_found(format!("no external server \"{}\"", key.trim())).at(at);
        if specs.is_empty() {
            return err.with_hint("no servers are connected; the person adds them in the app (Connections)");
        }
        let list: Vec<String> = specs.iter().map(|s| format!("{}{}", s.id, name_part(s))).collect();
        let refs: Vec<&str> = specs.iter().flat_map(|s| [s.id.as_str(), s.name.as_str()]).filter(|r| !r.is_empty()).collect();
        let guess = kaer_core::props::suggest(key.trim(), &refs).and_then(|r| specs.iter().find(|s| s.id == r || s.name == r).map(|s| (r, s)));
        match guess {
            Some((r, s)) if r == s.id => err.with_hint(format!("did you mean \"{r}\"? servers: {}", list.join(", "))),
            Some((r, s)) => err.with_hint(format!("did you mean \"{r}\" (id {})? servers: {}", s.id, list.join(", "))),
            None => err.with_hint(format!("servers: {}", list.join(", "))),
        }
    }

    /// Whether the assistant may call `key` (resolved like [`Self::resolve`],
    /// so the check and the call reach the same connection) without asking
    /// (`None`: unknown or ambiguous).
    pub(crate) fn is_trusted(&self, key: &str) -> Option<bool> {
        let id = resolve_in(&self.inner.hub.specs(), key).ok()?;
        self.inner.hub.spec(&id).ok().map(|s| s.trusted)
    }

    /// Mark a server (id or name, see [`Self::resolve`]) trusted or not, save, announce.
    pub(crate) fn set_trusted(&self, key: &str, trusted: bool) -> Result<()> {
        let id = self.resolve(key, "id")?;
        self.inner.hub.set_trusted(&id, trusted).map_err(|_| self.unknown(&id, "id"))?;
        self.save()?;
        self.emit_row(&id);
        Ok(())
    }

    /// Write `connections.json` from the hub's specs (atomic, 0600).
    pub(crate) fn save(&self) -> Result<()> {
        let _g = self.inner.save_lock.lock();
        let specs: Vec<ConnectionSpec> = self.inner.hub.specs().into_iter().map(|s| self.person_spec(s)).collect();
        let text = ConnectionsFile::to_json(&specs);
        write_private(&self.inner.file, text.as_bytes())
    }

    /// Every connection's row, in order (secrets redacted).
    pub(crate) fn rows(&self) -> Vec<Value> {
        self.inner.rows()
    }

    /// One connection's row.
    pub(crate) fn row(&self, id: &str) -> Option<Value> {
        self.inner.row(id)
    }

    /// Emit `connections {id, state: row}` for one connection.
    pub(crate) fn emit_row(&self, id: &str) {
        self.inner.emit_row(id);
    }

    /// Hub snapshots (for tools lists, stderr tails).
    pub(crate) fn snapshots(&self) -> Vec<ConnectionSnapshot> {
        self.inner.hub.snapshot()
    }
}

impl Inner {
    fn forward(&self, ev: HubEvent) {
        match ev {
            HubEvent::State { id, .. } | HubEvent::ToolsChanged { id } => self.emit_row(&id),
            HubEvent::Removed { id } => self.events.emit(Event::Connections { id: Some(id), state: json!("removed") }),
        }
    }

    fn rows(&self) -> Vec<Value> {
        let specs = self.hub.specs();
        self.hub
            .snapshot()
            .iter()
            .map(|snap| {
                let injected = specs.iter().find(|s| s.id == snap.id).map(|s| has_injected(s, self.injected_path.as_deref())).unwrap_or(false);
                row(snap, injected)
            })
            .collect()
    }

    fn row(&self, id: &str) -> Option<Value> {
        let spec = self.hub.spec(id).ok()?;
        let injected = has_injected(&spec, self.injected_path.as_deref());
        self.hub.snapshot().iter().find(|s| s.id == id).map(|s| row(s, injected))
    }

    fn emit_row(&self, id: &str) {
        if let Some(r) = self.row(id) {
            self.events.emit(Event::Connections { id: Some(id.to_string()), state: r });
        }
    }
}

/// [`ExtState::resolve`] over `specs`: the id, or the `id "name"` entries
/// that matched (empty: none did).
fn resolve_in(specs: &[ConnectionSpec], key: &str) -> std::result::Result<String, Vec<String>> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Vec::new());
    }
    if let Some(s) = specs.iter().find(|s| s.id == key) {
        return Ok(s.id.clone());
    }
    let mut hits: Vec<&ConnectionSpec> = specs.iter().filter(|s| s.name.trim() == key).collect();
    if hits.is_empty() {
        let lower = key.to_lowercase();
        hits = specs.iter().filter(|s| s.name.trim().to_lowercase() == lower).collect();
    }
    match hits.as_slice() {
        [one] => Ok(one.id.clone()),
        many => Err(many.iter().map(|s| format!("{}{}", s.id, name_part(s))).collect()),
    }
}

/// [`ExtState::label`] over `specs`.
fn label_in(specs: &[ConnectionSpec], id: &str) -> String {
    let Some(me) = specs.iter().find(|s| s.id == id) else { return id.to_string() };
    let name = me.name.trim();
    let lower = name.to_lowercase();
    let shared = specs.iter().any(|s| s.id != id && (s.name.trim().to_lowercase() == lower || s.id.to_lowercase() == lower));
    if name.is_empty() || shared {
        id.to_string()
    } else {
        name.to_string()
    }
}

/// ` "Image Gen"` when the name is more than the id spelled out, else "".
pub(crate) fn name_part(spec: &ConnectionSpec) -> String {
    crate::tools::scene::shared::name_part(&spec.id, spec.name.trim())
}

/// `disabled`, `connecting`, `ready` or `error` plus the error message.
pub(crate) fn state_parts(state: &ConnectionState) -> (&'static str, Option<&str>) {
    match state {
        ConnectionState::Disabled => ("disabled", None),
        ConnectionState::Connecting => ("connecting", None),
        ConnectionState::Ready => ("ready", None),
        ConnectionState::Error { message } => ("error", Some(message.as_str())),
    }
}

/// One connection for the app (`GET /api/state` `connections[]`, `connections`
/// events, `ext servers` data). Secrets are redacted (`***`).
///
/// `{id, name, transport: stdio|http|sse, command, args, env, cwd | url, headers,
///   summary, state: disabled|connecting|ready|error, error, tools (count),
///   trusted, enabled, timeout_s, server: {name, version} | null}`
fn row(snap: &ConnectionSnapshot, injected_path: bool) -> Value {
    let (state, error) = state_parts(&snap.state);
    let mut m = Map::new();
    m.insert("id".into(), json!(snap.id));
    m.insert("name".into(), json!(snap.name));
    m.insert("transport".into(), json!(snap.kind));
    match &snap.spec.transport {
        TransportSpec::Stdio { command, args, env, cwd } => {
            m.insert("command".into(), json!(command));
            m.insert("args".into(), json!(args));
            let env: Map<String, Value> =
                env.keys().filter(|k| !(injected_path && k.as_str() == "PATH")).map(|k| (k.clone(), json!("***"))).collect();
            m.insert("env".into(), Value::Object(env));
            m.insert("cwd".into(), json!(cwd));
        }
        TransportSpec::Http { url, headers } | TransportSpec::Sse { url, headers } => {
            m.insert("url".into(), json!(url));
            let headers: Map<String, Value> = headers.keys().map(|k| (k.clone(), json!("***"))).collect();
            m.insert("headers".into(), Value::Object(headers));
        }
    }
    m.insert("summary".into(), json!(snap.summary));
    m.insert("state".into(), json!(state));
    m.insert("error".into(), json!(error));
    m.insert("tools".into(), json!(snap.tools.len()));
    m.insert("trusted".into(), json!(snap.trusted));
    m.insert("enabled".into(), json!(snap.enabled));
    m.insert("timeout_s".into(), json!(snap.spec.timeout_s));
    m.insert("server".into(), snap.server.as_ref().map(|s| json!({ "name": s.name, "version": s.version })).unwrap_or(Value::Null));
    Value::Object(m)
}

fn has_injected(spec: &ConnectionSpec, injected: Option<&str>) -> bool {
    match (&spec.transport, injected) {
        (TransportSpec::Stdio { env, .. }, Some(p)) => env.get("PATH").map(String::as_str) == Some(p),
        _ => false,
    }
}

fn with_path(mut spec: ConnectionSpec, injected: Option<&str>) -> ConnectionSpec {
    if let (TransportSpec::Stdio { env, .. }, Some(p)) = (&mut spec.transport, injected) {
        env.entry("PATH".to_string()).or_insert_with(|| p.to_string());
    }
    spec
}

fn strip_path(mut spec: ConnectionSpec, injected: Option<&str>) -> ConnectionSpec {
    if let (TransportSpec::Stdio { env, .. }, Some(p)) = (&mut spec.transport, injected) {
        if env.get("PATH").map(String::as_str) == Some(p) {
            env.remove("PATH");
        }
    }
    spec
}

fn load_specs(file: &std::path::Path) -> Vec<ConnectionSpec> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, file = %file.display(), "connections.json unreadable");
            return Vec::new();
        }
    };
    if text.trim().is_empty() {
        return Vec::new();
    }
    match ConnectionsFile::parse(&text) {
        Ok(specs) => specs,
        Err(e) => {
            let aside = file.with_file_name(format!("{FILE}.bad-{}", kaer_core::model::now_ms()));
            tracing::warn!(error = %e, moved_to = %aside.display(), "connections.json does not parse; moved aside");
            let _ = std::fs::rename(file, aside);
            Vec::new()
        }
    }
}

/// Write `bytes` to `path` atomically (temp file in the same folder, fsync,
/// rename), readable only by the owner on Unix.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path.parent().ok_or_else(|| KaerError::io("connections.json has no parent folder"))?;
    std::fs::create_dir_all(dir).map_err(|e| io_err(e, dir))?;
    let tmp = dir.join(format!(".{FILE}.tmp-{}", fastrand::u64(..)));
    let result = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(e, path));
    }
    Ok(())
}

fn io_err(e: std::io::Error, path: &std::path::Path) -> KaerError {
    KaerError::io(format!("{}: {e}", path.display())).with_hint("check that the config folder is writable")
}

/// Map a hub/client error to a located engine error with the MCP hint.
pub(crate) fn mcp_error(e: McpError, at: &str) -> KaerError {
    let hint = e.hint();
    let err = match &e {
        McpError::UnknownConnection(id) => KaerError::not_found(format!("no external server \"{id}\"")),
        McpError::NotReady { id, state } => KaerError::conflict(format!("server \"{id}\" is not ready ({state})")),
        McpError::Config(m) => KaerError::invalid(m.clone()),
        McpError::Timeout { method, after } => KaerError::timeout(format!("{method} took longer than {} s", after.as_secs())),
        other => KaerError::io(error_message(other)),
    };
    let err = err.at(at);
    match hint {
        Some(h) => err.with_hint(h),
        None => err,
    }
}

/// The error text without the " — hint: …" suffix `Display` adds.
fn error_message(e: &McpError) -> String {
    let full = e.to_string();
    match full.find(" — hint:") {
        Some(i) => full[..i].to_string(),
        None => full,
    }
}

/// Connect enabled servers (called from `Engine::start`, inside the runtime).
pub(crate) async fn start(engine: &Arc<Engine>) {
    let ext = &engine.ext;
    *ext.inner.runtime.lock() = Handle::try_current().ok();
    ext.inner.hub.start_all();
}

/// Disconnect everything (called from `Engine::shutdown`).
pub(crate) async fn shutdown(engine: &Arc<Engine>) {
    engine.ext.inner.hub.shutdown().await;
}

/// Connections for `GET /api/state` (secrets redacted): the rows of [`row`].
pub(crate) fn snapshot(engine: &Engine) -> Value {
    Value::Array(engine.ext.rows())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn stdio(env: &[(&str, &str)]) -> ConnectionSpec {
        let env: BTreeMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        ConnectionSpec::new("a", "A", TransportSpec::Stdio { command: "x".into(), args: vec![], env, cwd: None })
    }

    #[test]
    fn path_is_added_and_stripped() {
        let s = with_path(stdio(&[("KEY", "1")]), Some("/p:/q"));
        assert!(has_injected(&s, Some("/p:/q")));
        let back = strip_path(s, Some("/p:/q"));
        assert_eq!(back, stdio(&[("KEY", "1")]));
        // a PATH the person set is kept
        let own = with_path(stdio(&[("PATH", "/mine")]), Some("/p:/q"));
        assert!(!has_injected(&own, Some("/p:/q")));
        assert_eq!(strip_path(own.clone(), Some("/p:/q")), own);
    }

    #[test]
    fn names_resolve_after_ids() {
        let spec = |id: &str, name: &str| ConnectionSpec::new(id, name, TransportSpec::Stdio { command: "x".into(), args: vec![], env: BTreeMap::new(), cwd: None });
        let specs = vec![spec("server-pytextures", "textures"), spec("img", "Image Gen"), spec("a", "Twin"), spec("b", "twin")];
        assert_eq!(resolve_in(&specs, "img").as_deref(), Ok("img"));
        assert_eq!(resolve_in(&specs, " textures ").as_deref(), Ok("server-pytextures"));
        assert_eq!(resolve_in(&specs, "image gen").as_deref(), Ok("img"));
        // exact beats case-insensitive; two case-insensitive hits are ambiguous
        assert_eq!(resolve_in(&specs, "Twin").as_deref(), Ok("a"));
        assert_eq!(resolve_in(&specs, "TWIN"), Err(vec!["a \"Twin\"".to_string(), "b \"twin\"".to_string()]));
        assert_eq!(resolve_in(&specs, "nope"), Err(vec![]));
        // a blank key names nothing, even a connection with a blank name
        let blank = vec![spec("x", "")];
        assert_eq!(resolve_in(&blank, " "), Err(vec![]));
        assert_eq!(label_in(&specs, "server-pytextures"), "textures");
        assert_eq!(label_in(&specs, "a"), "a", "a shared name falls back to the id");
        assert_eq!(label_in(&specs, "ghost"), "ghost");
    }

    #[test]
    fn errors_map_with_hints() {
        let e = mcp_error(McpError::CommandNotFound { command: "npx".into() }, "server");
        assert_eq!(e.code, kaer_core::ErrorCode::Io);
        assert!(e.message.contains("npx") && !e.message.contains("hint"));
        assert!(e.hint.unwrap().contains("PATH"));
        let e = mcp_error(McpError::NotReady { id: "a".into(), state: "connecting".into() }, "server");
        assert_eq!(e.code, kaer_core::ErrorCode::Conflict);
        assert_eq!(e.at.as_deref(), Some("server"));
    }

    #[test]
    fn private_write_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        write_private(&p, b"{}").unwrap();
        write_private(&p, b"{\"version\":1}").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"version\":1}\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
