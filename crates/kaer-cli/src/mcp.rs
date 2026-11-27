//! `kaer-studio mcp`: an MCP server on stdio.
//!
//! - A live app/server for the workspace → proxy stdio ⇄ its `/mcp` (bearer,
//!   `X-Kaer-Agent`, `Mcp-Session-Id`; DELETE on EOF), so the agent shares the
//!   live documents and presence. When the server restarts or the token
//!   changes, the proxy finds it again and replays the handshake. When that
//!   process is gone and no other server is live, the proxy runs the engine
//!   itself (served with `server.json`, as below) and replays the handshake
//!   there; one process per workspace does so (`.kaer/takeover.lock`), the
//!   others join it.
//! - Otherwise the engine runs in this process (`kaer_mcp::serve_stdio`), and
//!   it is served on 127.0.0.1 too (with `server.json`) while the session
//!   lasts, so the app and other `kaer-studio` commands join this engine
//!   instead of opening a second one on the same workspace.
//!
//! stdout carries only protocol messages; logs go to stderr.

use crate::common::{http_client, stop_signal, Ctx};
use anyhow::{Context, Result};
use kaer_engine::Engine;
use kaer_mcp::{serve_stdio, McpServer, SESSION_HEADER};
use kaer_server::{RunningServer, ServeOptions};
use kaer_store::ServerInfo;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

/// Run the stdio MCP server.
pub async fn run(ctx: &Ctx, agent: Option<String>) -> Result<ExitCode> {
    let agent = agent.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
    let root = ctx.workspace_root()?;
    match kaer_server::find_live(&root).await {
        Some(live) => {
            tracing::info!(port = live.info.port, "joining the running Kaer Studio");
            proxy(ctx, root, live.info, agent).await
        }
        None => in_process(ctx, agent).await,
    }
}

// ───────────────────────────── in-process ─────────────────────────────

async fn in_process(ctx: &Ctx, agent: Option<String>) -> Result<ExitCode> {
    let engine = ctx.open_engine(true)?;
    engine.start().await;
    // EOF on stdin ends the session; Ctrl-C or SIGTERM too, as for `serve`.
    let stop = stop_signal();
    let http = serve_locally(&engine).await;
    let result = tokio::select! {
        r = stdio_session(engine.mcp_server(), agent) => r,
        _ = stop => Ok(()),
    };
    // Like `serve`: stop the server (removing server.json), then the engine.
    if let Some(server) = http {
        server.shutdown().await;
    }
    engine.shutdown().await;
    result.context("stdio MCP session failed")?;
    Ok(ExitCode::SUCCESS)
}

/// Serve `engine` on 127.0.0.1 with `server.json` (the settings port, else the
/// next free one). A server that cannot start only costs discoverability, so
/// the stdio session goes on without it (with a warning on stderr).
async fn serve_locally(engine: &Arc<Engine>) -> Option<RunningServer> {
    let opts = ServeOptions { port: None, ui_dir: None, write_server_file: true };
    match kaer_server::serve(engine.clone(), opts).await {
        Ok(server) => {
            tracing::info!(port = server.port(), "serving this engine for the app and other commands");
            Some(server)
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not start the local server; the app and other commands will not find this engine");
            None
        }
    }
}

/// One MCP session over stdin/stdout, named `agent` when given.
async fn stdio_session(server: Arc<McpServer>, agent: Option<String>) -> std::io::Result<()> {
    let stdout = tokio::io::stdout();
    match agent {
        None => serve_stdio(server, tokio::io::stdin(), stdout).await,
        Some(name) => {
            // serve_stdio names the agent after clientInfo.name: rewrite it on the way in.
            let (mut tx, rx) = tokio::io::duplex(1 << 20);
            let pump = tokio::spawn(async move {
                let mut reader = BufReader::new(tokio::io::stdin());
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let out = rename_client(&line, &name);
                            if tx.write_all(&out).await.is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = tx.shutdown().await;
            });
            let r = serve_stdio(server, rx, stdout).await;
            pump.abort();
            r
        }
    }
}

/// Set `params.clientInfo.name` on `initialize` requests (single or batch).
/// Other lines pass through byte for byte.
pub fn rename_client(line: &[u8], name: &str) -> Vec<u8> {
    if !line.windows(10).any(|w| w == b"initialize") {
        return line.to_vec();
    }
    let Ok(mut v) = serde_json::from_slice::<Value>(line) else { return line.to_vec() };
    let mut changed = false;
    let mut fix = |m: &mut Value| {
        if m.get("method").and_then(Value::as_str) != Some("initialize") {
            return;
        }
        let Some(obj) = m.as_object_mut() else { return };
        let params = obj.entry("params").or_insert_with(|| json!({}));
        if let Some(p) = params.as_object_mut() {
            let info = p.entry("clientInfo").or_insert_with(|| json!({ "version": "0" }));
            if let Some(i) = info.as_object_mut() {
                i.insert("name".into(), Value::from(name));
                changed = true;
            }
        }
    };
    match &mut v {
        Value::Array(items) => items.iter_mut().for_each(&mut fix),
        other => fix(other),
    }
    if !changed {
        return line.to_vec();
    }
    let mut out = serde_json::to_vec(&v).unwrap_or_else(|_| line.to_vec());
    out.push(b'\n');
    out
}

// ───────────────────────────── proxy ─────────────────────────────

/// How long a proxy waits for another process's takeover (see
/// [`kaer_server::TakeoverLock`]) before giving up.
const TAKEOVER_WAIT: Duration = Duration::from_secs(45);

struct Target {
    port: u16,
    token: String,
    /// The server's process (this one once it took over).
    pid: u32,
    session: Option<String>,
    protocol: Option<String>,
}

struct Proxy {
    root: PathBuf,
    ctx: Ctx,
    http: reqwest::Client,
    agent: Option<String>,
    target: Mutex<Target>,
    /// The client's `initialize`, replayed after a server restart.
    init: Mutex<Option<Value>>,
    out: mpsc::UnboundedSender<String>,
    /// Bumped whenever the proxy moves to a server again; requests that were
    /// lost on an older one just retry (no second move).
    moves: AtomicU64,
    /// Serialises moves.
    moving: tokio::sync::Mutex<()>,
    /// The engine this process runs after the server it joined went away.
    owned: tokio::sync::Mutex<Option<(Arc<Engine>, RunningServer)>>,
}

enum Outcome {
    Reply(Value, Option<String>),
    Accepted,
    /// Session expired / server restarted / token changed / unreachable.
    Lost(String),
}

async fn proxy(ctx: &Ctx, root: PathBuf, info: ServerInfo, agent: Option<String>) -> Result<ExitCode> {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = rx.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.write_all(b"\n").await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let p = Arc::new(Proxy {
        root,
        ctx: ctx.clone(),
        http: http_client()?,
        agent,
        target: Mutex::new(Target { port: info.port, token: info.token, pid: info.pid, session: None, protocol: None }),
        init: Mutex::new(None),
        out: tx,
        moves: AtomicU64::new(0),
        moving: tokio::sync::Mutex::new(()),
        owned: tokio::sync::Mutex::new(None),
    });
    let mut reader = BufReader::new(tokio::io::stdin());
    let mut tasks = JoinSet::new();
    let mut line = Vec::new();
    // EOF ends the session; Ctrl-C or SIGTERM too (an engine taken over must stop cleanly).
    let stop = stop_signal();
    tokio::pin!(stop);
    let mut stopped = false;
    loop {
        line.clear();
        let read = tokio::select! {
            r = reader.read_until(b'\n', &mut line) => r,
            _ = &mut stop => {
                stopped = true;
                break;
            }
        };
        match read {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        while tasks.try_join_next().is_some() {}
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                p.write(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}}));
                continue;
            }
        };
        if is_initialize(&msg) {
            // The handshake runs before anything else so later messages carry the session.
            p.initialize(msg).await;
        } else {
            let p = p.clone();
            tasks.spawn(async move { p.forward(msg).await });
        }
    }
    if stopped {
        tasks.abort_all();
    }
    while tasks.join_next().await.is_some() {}
    p.end_session().await;
    if let Some((engine, server)) = p.owned.lock().await.take() {
        // Like `serve`: stop the server (removing server.json), then the engine.
        server.shutdown().await;
        engine.shutdown().await;
    }
    drop(p);
    let _ = writer.await;
    Ok(ExitCode::SUCCESS)
}

fn is_initialize(msg: &Value) -> bool {
    let one = |m: &Value| m.get("method").and_then(Value::as_str) == Some("initialize") && m.get("id").is_some();
    match msg {
        Value::Array(items) => items.iter().any(one),
        m => one(m),
    }
}

/// Ids of the requests in a message (notifications have none).
fn request_ids(msg: &Value) -> Vec<Value> {
    let one = |m: &Value| if m.get("method").is_some() { m.get("id").cloned() } else { None };
    match msg {
        Value::Array(items) => items.iter().filter_map(one).collect(),
        m => one(m).into_iter().collect(),
    }
}

impl Proxy {
    fn write(&self, v: Value) {
        if let Ok(s) = serde_json::to_string(&v) {
            let _ = self.out.send(s);
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.target.lock().unwrap_or_else(|e| e.into_inner()).port)
    }

    async fn post(&self, msg: &Value) -> Outcome {
        let (url, token, session, protocol) = {
            let t = self.target.lock().unwrap_or_else(|e| e.into_inner());
            (format!("http://127.0.0.1:{}/mcp", t.port), t.token.clone(), t.session.clone(), t.protocol.clone())
        };
        let mut req = self
            .http
            .post(url)
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .json(msg);
        if let Some(a) = &self.agent {
            req = req.header(kaer_mcp::AGENT_HEADER, a);
        }
        if let Some(s) = &session {
            req = req.header(SESSION_HEADER, s);
        }
        if let Some(v) = &protocol {
            req = req.header(kaer_mcp::PROTOCOL_VERSION_HEADER, v);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => return Outcome::Lost(format!("Kaer Studio is not reachable ({e}); is the app still open?")),
        };
        let status = resp.status().as_u16();
        let new_session = resp.headers().get(SESSION_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        match status {
            202 => Outcome::Accepted,
            200 => Outcome::Reply(body, new_session),
            401 | 403 => Outcome::Lost(format!("Kaer Studio refused the request (HTTP {status}): {}", body["error"]["message"].as_str().unwrap_or("denied"))),
            404 if session.is_some() => Outcome::Lost("the MCP session expired".into()),
            _ if body.get("jsonrpc").is_some() => Outcome::Reply(body, new_session),
            _ => Outcome::Lost(format!("Kaer Studio answered HTTP {status}")),
        }
    }

    /// Forward the client's `initialize` and keep the session it opens.
    async fn initialize(&self, msg: Value) {
        *self.init.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
        let seen = self.moves.load(Ordering::SeqCst);
        let mut outcome = self.post(&msg).await;
        if matches!(outcome, Outcome::Lost(_)) && self.reconnect(seen, false).await {
            outcome = self.post(&msg).await;
        }
        self.finish(&msg, outcome, true);
    }

    /// Forward any other message; on a lost session, find a server again (or
    /// run the engine here), replay the handshake and retry once.
    async fn forward(&self, msg: Value) {
        let seen = self.moves.load(Ordering::SeqCst);
        let mut outcome = self.post(&msg).await;
        if matches!(outcome, Outcome::Lost(_)) && self.reconnect(seen, true).await {
            outcome = self.post(&msg).await;
        }
        self.finish(&msg, outcome, false);
    }

    fn finish(&self, msg: &Value, outcome: Outcome, handshake: bool) {
        match outcome {
            Outcome::Reply(body, session) => {
                if handshake {
                    self.adopt_session(&body, session);
                }
                self.write(body);
            }
            Outcome::Accepted => {}
            Outcome::Lost(reason) => {
                for id in request_ids(msg) {
                    self.write(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": reason}}));
                }
            }
        }
    }

    fn adopt_session(&self, body: &Value, session: Option<String>) {
        let reply = match body {
            Value::Array(items) => items.iter().find(|r| r["result"]["protocolVersion"].is_string()).cloned().unwrap_or(Value::Null),
            other => other.clone(),
        };
        let mut t = self.target.lock().unwrap_or_else(|e| e.into_inner());
        if session.is_some() {
            t.session = session;
        }
        if let Some(v) = reply["result"]["protocolVersion"].as_str() {
            t.protocol = Some(v.to_string());
        }
    }

    /// Re-read `server.json`; true when a live server was found.
    async fn rediscover(&self) -> bool {
        let Some(live) = kaer_server::find_live(&self.root).await else { return false };
        let mut t = self.target.lock().unwrap_or_else(|e| e.into_inner());
        t.port = live.info.port;
        t.token = live.info.token;
        t.pid = live.info.pid;
        t.session = None;
        true
    }

    /// After a request sent at move `seen` was lost: find a live server again,
    /// or run the engine in this process when none is; then (with `replay`)
    /// replay `initialize` + `notifications/initialized`. When another request
    /// already moved the proxy since `seen`, just retry.
    async fn reconnect(&self, seen: u64, replay: bool) -> bool {
        let _moving = self.moving.lock().await;
        if self.moves.load(Ordering::SeqCst) != seen {
            return true;
        }
        if !(self.rediscover().await || self.take_over().await) {
            return false;
        }
        self.moves.fetch_add(1, Ordering::SeqCst);
        if !replay {
            return true;
        }
        let Some(init) = self.init.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return true };
        match self.post(&init).await {
            Outcome::Reply(body, session) => {
                self.adopt_session(&body, session);
                let _ = self.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
                true
            }
            _ => false,
        }
    }

    /// No server is live for the workspace: run the engine here, served on
    /// 127.0.0.1 with `server.json` (as `kaer-studio mcp` does without a
    /// server), and point the proxy at it. Only once the old server's process
    /// has exited (never a second engine next to one that is busy, hung or
    /// still shutting down), and one process per workspace (the takeover
    /// lock); the others wait for its server and join it.
    async fn take_over(&self) -> bool {
        let deadline = Instant::now() + TAKEOVER_WAIT;
        let old = self.target.lock().unwrap_or_else(|e| e.into_inner()).pid;
        loop {
            if process_exited(old).await {
                if let Some(_lock) = kaer_server::TakeoverLock::acquire(&self.root) {
                    // Another process may have finished taking over while we waited.
                    if self.rediscover().await {
                        return true;
                    }
                    return match self.start_engine().await {
                        Ok(()) => true,
                        Err(e) => {
                            tracing::error!(error = %e, "could not run the engine after the Kaer Studio this session joined stopped");
                            false
                        }
                    };
                }
            }
            if self.rediscover().await {
                return true;
            }
            if Instant::now() >= deadline {
                tracing::warn!("timed out waiting for the Kaer Studio this session joined to exit, or for another process to take over the workspace");
                return false;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Open and start the engine, serve it (writing `server.json` before this
    /// returns, while the takeover lock is held) and target that server.
    async fn start_engine(&self) -> Result<()> {
        let engine = self.ctx.open_engine(true)?;
        engine.start().await;
        let opts = ServeOptions { port: None, ui_dir: None, write_server_file: true };
        let server = match kaer_server::serve(engine.clone(), opts).await {
            Ok(s) => s,
            Err(e) => {
                engine.shutdown().await;
                return Err(crate::common::kaer_err(e));
            }
        };
        tracing::warn!(port = server.port(), "the Kaer Studio this session joined has stopped; the engine now runs in this process");
        {
            let mut t = self.target.lock().unwrap_or_else(|e| e.into_inner());
            t.port = server.port();
            t.token = server.token();
            t.pid = std::process::id();
            t.session = None;
        }
        *self.owned.lock().await = Some((engine, server));
        Ok(())
    }

    /// DELETE the MCP session (EOF on stdin).
    async fn end_session(&self) {
        let (token, session) = {
            let t = self.target.lock().unwrap_or_else(|e| e.into_inner());
            (t.token.clone(), t.session.clone())
        };
        let Some(session) = session else { return };
        let req = self.http.delete(self.url()).bearer_auth(token).header(SESSION_HEADER, session).timeout(Duration::from_secs(3));
        let _ = req.send().await;
    }
}

/// True once process `pid` has exited (never for this process).
async fn process_exited(pid: u32) -> bool {
    pid != std::process::id() && !tokio::task::spawn_blocking(move || kaer_server::pid_alive(pid)).await.unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_takeover_waits_until_the_old_servers_process_has_exited() {
        assert!(!process_exited(std::process::id()).await, "never this process");
        let mut old = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = old.id();
        assert!(!process_exited(pid).await, "still running: busy, hung or shutting down");
        old.kill().unwrap();
        old.wait().unwrap();
        assert!(process_exited(pid).await);
    }

    #[test]
    fn renames_initialize_only() {
        let init = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"x","version":"1"}}}"#;
        let out: Value = serde_json::from_slice(&rename_client(init, "Painter")).unwrap();
        assert_eq!(out["params"]["clientInfo"]["name"], "Painter");
        assert_eq!(out["params"]["clientInfo"]["version"], "1");
        let bare = br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let out: Value = serde_json::from_slice(&rename_client(bare, "Painter")).unwrap();
        assert_eq!(out["params"]["clientInfo"]["name"], "Painter");
        let other = b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n";
        assert_eq!(rename_client(other, "Painter"), other.to_vec());
        let notif = b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        assert_eq!(rename_client(notif, "Painter"), notif.to_vec());
    }

    #[test]
    fn ids_and_handshake() {
        assert!(is_initialize(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"})));
        assert!(!is_initialize(&json!({"jsonrpc":"2.0","method":"initialize"})));
        assert_eq!(request_ids(&json!({"jsonrpc":"2.0","id":7,"method":"ping"})), vec![json!(7)]);
        assert!(request_ids(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_empty());
        let batch = json!([{"id":1,"method":"a"},{"method":"b"},{"id":"x","method":"c"}]);
        assert_eq!(request_ids(&batch), vec![json!(1), json!("x")]);
    }
}
