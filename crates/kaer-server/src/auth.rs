//! The request guard: Host and Origin checks (DNS rebinding, drive-by pages),
//! CORS for the app's own origins, authentication (bearer, cookie, media
//! `?token=`) and the CSRF check for cookie-authenticated writes.
//!
//! Who is calling: a request carrying the app's session cookie is the person;
//! a bearer (or `?token=`) request is a script or agent and never the person.
//! The cookie value is a separate in-memory session secret (state.rs), so the
//! bearer token presented as a cookie authenticates nothing. The cookie is
//! named after the server's port ([`cookie_name`]): browsers keep cookies per
//! host, not per port, so the servers of two workspaces must not share a name.

use crate::reply;
use crate::state::Shared;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kaer_core::KaerError;
use std::sync::Arc;

/// The app's session cookie for the server on `port`: `kaer_session_<port>`.
pub fn cookie_name(port: u16) -> String {
    format!("kaer_session_{port}")
}

/// The Vite dev server port (it proxies to us, keeping its own Host/Origin).
pub(crate) const VITE_PORT: u16 = 1420;

/// Origins of the app besides this server itself.
const APP_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "http://localhost:1420",
    "http://127.0.0.1:1420",
    "http://[::1]:1420",
];

/// Request headers a cross-origin app page may send.
const ALLOWED_HEADERS: &[&str] = &[
    "accept",
    "authorization",
    "content-type",
    "if-none-match",
    "last-event-id",
    "mcp-protocol-version",
    "mcp-session-id",
    "range",
    "x-kaer-agent",
];

/// How a request authenticated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Auth {
    /// The app's session cookie: the person.
    Person,
    /// Bearer token (or `?token=` on media): a script or agent.
    Token,
    /// No authentication needed (the UI, `/auth`).
    Public,
}

impl Auth {
    /// True for the person.
    pub(crate) fn is_person(self) -> bool {
        self == Auth::Person
    }
}

/// The guard middleware (runs for every route, the UI included).
pub(crate) async fn guard(State(shared): State<Arc<Shared>>, mut req: Request, next: Next) -> Response {
    let port = shared.port;
    let headers = req.headers();
    if !host_ok(headers, port) {
        return reply::error_with(
            StatusCode::FORBIDDEN,
            KaerError::denied("unexpected Host header").with_hint(format!("connect to http://127.0.0.1:{port}")),
        );
    }
    let origin = header_str(headers, header::ORIGIN.as_str()).map(str::to_string);
    let mut cors: Option<String> = None;
    if let Some(o) = &origin {
        if !origin_allowed(o, port) {
            return reply::error_with(
                StatusCode::FORBIDDEN,
                KaerError::denied(format!("requests from {o} are not allowed")).with_hint("use the Kaer Studio app or a local script"),
            );
        }
        if !is_self_origin(o, port) {
            cors = Some(o.clone());
        }
    }
    if req.method() == Method::OPTIONS && headers.contains_key(header::ACCESS_CONTROL_REQUEST_METHOD) {
        return preflight(origin.as_deref(), headers);
    }
    let path = req.uri().path().to_string();
    let auth = if is_protected(&path) {
        match authenticate(&shared, req.method(), &path, req.uri().query(), req.headers()) {
            Ok(a) => a,
            Err(resp) => return with_cors(resp.into_response(), cors.as_deref()),
        }
    } else {
        Auth::Public
    };
    req.extensions_mut().insert(auth);
    let resp = next.run(req).await;
    with_cors(resp, cors.as_deref())
}

/// Paths that need a token (everything except the UI and `/auth`).
pub(crate) fn is_protected(path: &str) -> bool {
    path == "/mcp"
        || path.starts_with("/mcp/")
        || path == "/api"
        || path.starts_with("/api/")
        || path == "/events"
        || path.starts_with("/assets/")
        || path.starts_with("/layers/")
        || path == "/files"
}

/// GET routes that accept `?token=` (`<img>`, `<video>` and WebSocket URLs cannot send headers).
fn accepts_query_token(path: &str) -> bool {
    path.starts_with("/assets/") || path.starts_with("/layers/") || path == "/files" || path == "/api/thumb" || path == "/events"
}

fn authenticate(shared: &Shared, method: &Method, path: &str, query: Option<&str>, headers: &HeaderMap) -> reply::HttpResult<Auth> {
    let cookie_ok = cookie_value(headers, &cookie_name(shared.port)).is_some_and(|t| shared.session_matches(&t));
    let bearer_ok = bearer(headers).is_some_and(|t| shared.token_matches(&t));
    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if cookie_ok {
        if safe || csrf_ok(headers) {
            return Ok(Auth::Person);
        }
        if bearer_ok {
            return Ok(Auth::Token);
        }
        return Err(reply::error_with(
            StatusCode::FORBIDDEN,
            KaerError::denied("cross-site request blocked").with_hint("send writes from the Kaer Studio app (same origin)"),
        )
        .into());
    }
    if bearer_ok {
        return Ok(Auth::Token);
    }
    if matches!(*method, Method::GET | Method::HEAD) && accepts_query_token(path) {
        let q = reply::Query::parse(query);
        if q.get("token").is_some_and(|t| shared.token_matches(t)) {
            return Ok(Auth::Token);
        }
    }
    Err(reply::unauthorized().into())
}

/// A cookie-authenticated write must come from a page of ours: an allowed
/// `Origin` (already checked) or `Sec-Fetch-Site: same-origin`.
fn csrf_ok(headers: &HeaderMap) -> bool {
    headers.contains_key(header::ORIGIN) || header_str(headers, "sec-fetch-site").is_some_and(|v| v.eq_ignore_ascii_case("same-origin"))
}

/// Host must be a loopback name on the bound port (or the Vite dev port).
pub(crate) fn host_ok(headers: &HeaderMap, port: u16) -> bool {
    let Some(host) = header_str(headers, header::HOST.as_str()) else { return false };
    let (name, host_port) = split_host_port(host.trim());
    let name_ok = ["127.0.0.1", "localhost", "[::1]"].iter().any(|n| n.eq_ignore_ascii_case(name));
    let port_ok = match host_port {
        Some(p) => p == port || p == VITE_PORT,
        None => port == 80,
    };
    name_ok && port_ok
}

/// `"[::1]:4777"` → `("[::1]", Some(4777))`; `"localhost"` → `("localhost", None)`.
/// A port that does not parse yields `Some(0)` (never allowed).
fn split_host_port(host: &str) -> (&str, Option<u16>) {
    if host.starts_with('[') {
        return match host.find(']') {
            Some(end) => {
                let (name, rest) = host.split_at(end + 1);
                match rest.strip_prefix(':') {
                    Some(p) => (name, Some(p.parse().unwrap_or(0))),
                    None if rest.is_empty() => (name, None),
                    None => (name, Some(0)),
                }
            }
            None => (host, Some(0)),
        };
    }
    match host.rsplit_once(':') {
        Some((name, p)) => (name, Some(p.parse().unwrap_or(0))),
        None => (host, None),
    }
}

/// This server's own origins.
fn is_self_origin(origin: &str, port: u16) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}") || o == format!("http://[::1]:{port}")
}

/// The server itself, a Tauri origin or the Vite dev origin.
pub(crate) fn origin_allowed(origin: &str, port: u16) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    is_self_origin(&o, port) || APP_ORIGINS.contains(&o.as_str())
}

fn preflight(origin: Option<&str>, headers: &HeaderMap) -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    let requested = header_str(headers, header::ACCESS_CONTROL_REQUEST_HEADERS.as_str()).unwrap_or("");
    let allowed: Vec<String> = requested
        .split(',')
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| ALLOWED_HEADERS.contains(&h.as_str()))
        .collect();
    let h = resp.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, DELETE, OPTIONS"));
    if let Ok(v) = HeaderValue::from_str(&allowed.join(", ")) {
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, v);
    }
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    with_cors(resp, origin)
}

fn with_cors(mut resp: Response, origin: Option<&str>) -> Response {
    let Some(origin) = origin else { return resp };
    let Ok(v) = HeaderValue::from_str(origin) else { return resp };
    let h = resp.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
    h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Mcp-Session-Id, Content-Range, Accept-Ranges, Content-Length, ETag"),
    );
    h.append(header::VARY, HeaderValue::from_static("Origin"));
    resp
}

/// A header as text.
pub(crate) fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `Authorization: Bearer <token>`.
pub(crate) fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = header_str(headers, header::AUTHORIZATION.as_str())?.trim();
    let (scheme, rest) = v.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim().to_string()).filter(|t| !t.is_empty())
}

/// A cookie's value from every `Cookie` header.
pub(crate) fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
}

/// `Set-Cookie` for the app session of the server on `port` (HttpOnly,
/// SameSite=Strict, Path=/, 30 days; the secret itself lasts until the server
/// stops or the token is regenerated).
pub(crate) fn session_cookie(port: u16, secret: &str) -> HeaderValue {
    let v = format!("{}={secret}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000", cookie_name(port));
    HeaderValue::from_str(&v).unwrap_or_else(|_| HeaderValue::from_static("kaer_session=; Path=/; Max-Age=0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hm(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn hosts() {
        assert!(host_ok(&hm(&[("host", "127.0.0.1:4777")]), 4777));
        assert!(host_ok(&hm(&[("host", "localhost:4777")]), 4777));
        assert!(host_ok(&hm(&[("host", "[::1]:4777")]), 4777));
        assert!(host_ok(&hm(&[("host", "localhost:1420")]), 4777));
        assert!(!host_ok(&hm(&[("host", "evil.example:4777")]), 4777));
        assert!(!host_ok(&hm(&[("host", "127.0.0.1:9999")]), 4777));
        assert!(!host_ok(&hm(&[("host", "127.0.0.1")]), 4777));
        assert!(!host_ok(&hm(&[]), 4777));
    }

    #[test]
    fn origins() {
        assert!(origin_allowed("http://127.0.0.1:4777", 4777));
        assert!(origin_allowed("tauri://localhost", 4777));
        assert!(origin_allowed("http://localhost:1420", 4777));
        assert!(origin_allowed("http://[::1]:1420", 4777));
        assert!(!origin_allowed("http://localhost:3000", 4777));
        assert!(!origin_allowed("http://[::1]:3000", 4777));
        assert!(!origin_allowed("null", 4777));
        assert!(!origin_allowed("https://evil.example", 4777));
    }

    #[test]
    fn cookies_and_bearer() {
        let h = hm(&[("cookie", "a=1; kaer_session_4778=other; kaer_session_4777=abc"), ("authorization", "Bearer  xyz ")]);
        assert_eq!(cookie_name(4777), "kaer_session_4777");
        assert_eq!(cookie_value(&h, &cookie_name(4777)).as_deref(), Some("abc"), "each port reads its own cookie");
        assert_eq!(cookie_value(&h, &cookie_name(4778)).as_deref(), Some("other"));
        assert_eq!(cookie_value(&h, "kaer_session"), None);
        assert!(session_cookie(4777, "s3").to_str().unwrap().starts_with("kaer_session_4777=s3; HttpOnly"));
        assert_eq!(bearer(&h).as_deref(), Some("xyz"));
        assert_eq!(bearer(&hm(&[("authorization", "Basic xyz")])), None);
    }

    #[test]
    fn protected_paths() {
        assert!(is_protected("/api/state"));
        assert!(is_protected("/mcp"));
        assert!(is_protected("/files"));
        assert!(!is_protected("/"));
        assert!(!is_protected("/_app/index-abc.js"));
        assert!(!is_protected("/auth"));
        assert!(!is_protected("/auth/code"));
        assert!(!ALLOWED_HEADERS.contains(&crate::live::LAUNCH_KEY_HEADER), "no web page may send the launch key");
        assert!(!is_protected("/apis"));
    }
}
