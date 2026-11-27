//! Streamable HTTP server side: [`SessionStore`] and
//! [`McpServer::handle_http`], a framework-free request handler the axum
//! server calls for `/mcp`. Responses are plain JSON (no SSE streams).

use crate::protocol::*;
use crate::server::{McpServer, Session, SessionInfo};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Header carrying the session id.
pub const SESSION_HEADER: &str = "Mcp-Session-Id";
/// Header carrying the negotiated protocol version.
pub const PROTOCOL_VERSION_HEADER: &str = "MCP-Protocol-Version";
/// Header naming the calling agent (Kaer extension).
pub const AGENT_HEADER: &str = "X-Kaer-Agent";

/// 32 lowercase hex characters from 128 random bits.
pub fn random_hex_id() -> String {
    format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..))
}

/// Read-only, case-insensitive header lookup, so [`McpServer::handle_http`]
/// works with `http::HeaderMap` (axum / reqwest) and plain pairs alike.
pub trait HeaderLookup {
    /// The first value of header `name` (case-insensitive), if any.
    fn header(&self, name: &str) -> Option<String>;
}

impl HeaderLookup for reqwest::header::HeaderMap {
    fn header(&self, name: &str) -> Option<String> {
        self.get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
    }
}

impl<K: AsRef<str>, V: AsRef<str>> HeaderLookup for [(K, V)] {
    fn header(&self, name: &str) -> Option<String> {
        self.iter().find(|(k, _)| k.as_ref().eq_ignore_ascii_case(name)).map(|(_, v)| v.as_ref().to_string())
    }
}

impl<K: AsRef<str>, V: AsRef<str>> HeaderLookup for Vec<(K, V)> {
    fn header(&self, name: &str) -> Option<String> {
        self.as_slice().header(name)
    }
}

impl HeaderLookup for HashMap<String, String> {
    fn header(&self, name: &str) -> Option<String> {
        self.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }
}

/// An HTTP response for the transport layer to send verbatim.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpReply {
    /// Status code.
    pub status: u16,
    /// Response headers (name, value).
    pub headers: Vec<(String, String)>,
    /// Body bytes (JSON or empty).
    pub body: Vec<u8>,
}

impl HttpReply {
    fn empty(status: u16) -> Self {
        HttpReply { status, headers: Vec::new(), body: Vec::new() }
    }

    fn json(status: u16, body: &Value) -> Self {
        HttpReply {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(body).unwrap_or_default(),
        }
    }

    fn rpc_error(status: u16, code: i64, message: &str) -> Self {
        let err = JsonRpcResponse::failure(None, JsonRpcError::new(code, message));
        Self::json(status, &err.to_value())
    }

    fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    /// The body parsed as JSON (`None` when empty or not JSON).
    pub fn json_body(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }

    /// The first value of a response header (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

enum Lookup {
    Live(Arc<Session>),
    Expired(Arc<Session>),
    Missing,
}

/// HTTP sessions keyed by `Mcp-Session-Id`, with idle expiry.
#[derive(Debug)]
pub struct SessionStore {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    idle: Duration,
}

impl SessionStore {
    /// A store whose sessions expire after `idle` without requests.
    pub fn new(idle: Duration) -> Self {
        SessionStore { sessions: Mutex::new(HashMap::new()), idle }
    }

    /// Creates and stores a new session with a random 32-hex id.
    pub fn create(&self, agent: Option<String>) -> Arc<Session> {
        let mut map = self.sessions.lock();
        let mut id = random_hex_id();
        while map.contains_key(&id) {
            id = random_hex_id();
        }
        let session = Session::new(id.clone(), agent, None);
        map.insert(id, session.clone());
        session
    }

    /// A live session by id (touches it). Expired sessions are removed and
    /// closed, and `None` is returned.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        match self.lookup(id) {
            Lookup::Live(s) => Some(s),
            Lookup::Expired(_) | Lookup::Missing => None,
        }
    }

    fn lookup(&self, id: &str) -> Lookup {
        let mut map = self.sessions.lock();
        let session = match map.get(id) {
            Some(s) => s.clone(),
            None => return Lookup::Missing,
        };
        if session.idle_for() > self.idle && session.inflight_count() == 0 {
            map.remove(id);
            drop(map);
            session.close();
            return Lookup::Expired(session);
        }
        session.touch();
        Lookup::Live(session)
    }

    /// Removes a session (and closes it). Returns it when it existed.
    pub fn remove(&self, id: &str) -> Option<Arc<Session>> {
        let s = self.sessions.lock().remove(id)?;
        s.close();
        Some(s)
    }

    /// Removes and closes idle sessions; returns who they were.
    pub fn sweep(&self) -> Vec<SessionInfo> {
        let expired: Vec<Arc<Session>> = {
            let mut map = self.sessions.lock();
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, s)| s.idle_for() > self.idle && s.inflight_count() == 0)
                .map(|(k, _)| k.clone())
                .collect();
            ids.iter().filter_map(|k| map.remove(k)).collect()
        };
        let mut out: Vec<SessionInfo> = expired
            .iter()
            .map(|s| {
                s.close();
                s.info()
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Who is connected, sorted by id.
    pub fn list(&self) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = self.sessions.lock().values().map(|s| s.info()).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Number of stored sessions.
    pub fn len(&self) -> usize {
        self.sessions.lock().len()
    }

    /// True when no session is stored.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn contains_initialize(v: &Value) -> bool {
    let is_init = |m: &Value| m.get("method").and_then(Value::as_str) == Some(methods::INITIALIZE) && m.get("id").is_some();
    match v {
        Value::Array(items) => items.iter().any(is_init),
        other => is_init(other),
    }
}

fn response_failed(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(|m| m.get("error").is_some()),
        other => other.get("error").is_some(),
    }
}

impl McpServer {
    /// Removes idle HTTP sessions and tells the handler
    /// ([`crate::ToolHandler::on_session_end`]). Call periodically (e.g. every minute).
    pub fn sweep_sessions(&self) -> Vec<SessionInfo> {
        let ended = self.sessions().sweep();
        for info in &ended {
            self.handler().on_session_end(info);
        }
        ended
    }

    /// Streamable HTTP for `/mcp` (plain JSON responses):
    ///
    /// - `POST` with an `initialize` request creates a session and returns
    ///   its id in `Mcp-Session-Id`; other POSTs need that header
    ///   (400 when missing, 404 when unknown or expired).
    /// - Bodies with only notifications/responses get `202 Accepted`.
    /// - `MCP-Protocol-Version`, when present, must be a supported version (400).
    /// - `DELETE` ends the session; `GET` and other methods get 405.
    /// - Malformed JSON gets 400 with a JSON-RPC parse error.
    ///
    /// `X-Kaer-Agent` on the initialize request names the agent.
    pub async fn handle_http<H: HeaderLookup + ?Sized>(&self, method: &str, headers: &H, body: &[u8]) -> HttpReply {
        let method = method.to_ascii_uppercase();
        match method.as_str() {
            "POST" => self.http_post(headers, body).await,
            "DELETE" => self.http_delete(headers),
            _ => HttpReply::rpc_error(405, INVALID_REQUEST, "Method Not Allowed: use POST (or DELETE to end a session)")
                .with_header("Allow", "POST, DELETE"),
        }
    }

    fn http_delete<H: HeaderLookup + ?Sized>(&self, headers: &H) -> HttpReply {
        let id = match headers.header(SESSION_HEADER) {
            Some(id) => id,
            None => return HttpReply::rpc_error(400, INVALID_REQUEST, "Bad Request: missing Mcp-Session-Id header"),
        };
        match self.sessions().remove(&id) {
            Some(session) => {
                self.handler().on_session_end(&session.info());
                HttpReply::empty(200)
            }
            None => HttpReply::rpc_error(404, INVALID_REQUEST, "Not Found: unknown or expired session"),
        }
    }

    async fn http_post<H: HeaderLookup + ?Sized>(&self, headers: &H, body: &[u8]) -> HttpReply {
        if let Some(v) = headers.header(PROTOCOL_VERSION_HEADER) {
            if !is_supported_version(v.trim()) {
                let msg = format!(
                    "Bad Request: unsupported MCP-Protocol-Version {v:?}; supported: {}",
                    SUPPORTED_PROTOCOL_VERSIONS.join(", ")
                );
                return HttpReply::rpc_error(400, INVALID_REQUEST, &msg);
            }
        }
        let msg: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return HttpReply::rpc_error(400, PARSE_ERROR, &format!("Parse error: {e}")),
        };
        if contains_initialize(&msg) {
            return self.http_initialize(headers, msg).await;
        }
        let session = match headers.header(SESSION_HEADER) {
            None => return HttpReply::rpc_error(400, INVALID_REQUEST, "Bad Request: missing Mcp-Session-Id header"),
            Some(id) => match self.sessions().lookup(&id) {
                Lookup::Live(s) => s,
                Lookup::Expired(s) => {
                    self.handler().on_session_end(&s.info());
                    return HttpReply::rpc_error(404, INVALID_REQUEST, "Not Found: session expired; initialize again");
                }
                Lookup::Missing => {
                    return HttpReply::rpc_error(404, INVALID_REQUEST, "Not Found: unknown session; initialize again")
                }
            },
        };
        let session_id = session.id();
        match self.handle(&session, msg).await {
            Some(reply) => HttpReply::json(200, &reply).with_header(SESSION_HEADER, session_id),
            // Notifications / responses only, or every request was cancelled.
            None => HttpReply::empty(202).with_header(SESSION_HEADER, session_id),
        }
    }

    async fn http_initialize<H: HeaderLookup + ?Sized>(&self, headers: &H, msg: Value) -> HttpReply {
        self.sweep_sessions();
        let session = self.sessions().create(headers.header(AGENT_HEADER));
        let id = session.id();
        match self.handle(&session, msg).await {
            Some(reply) if !response_failed(&reply) => HttpReply::json(200, &reply).with_header(SESSION_HEADER, id),
            Some(reply) => {
                self.sessions().remove(&id);
                HttpReply::json(200, &reply)
            }
            None => {
                self.sessions().remove(&id);
                HttpReply::empty(202)
            }
        }
    }
}
