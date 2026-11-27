//! The UI: `ServeOptions.ui_dir`, else `KAER_STUDIO_UI=<dir>`, else the
//! embedded `apps/studio/dist` (feature `embed-ui`), else a small built-in
//! page. SPA fallback: unknown GET paths that are not API/media serve
//! `index.html`. Vite's hashed files live in `/_app/` (immutable); `index.html`
//! is `no-cache`. Also `/auth`, which turns a one-time launch code into the
//! person's session cookie, and `POST /auth/code`, which trades the launch key
//! for such a code.

use crate::auth::{self, session_cookie};
use crate::reply::{self, Query};
use crate::state::Shared;
use axum::body::Body;
use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use kaer_core::KaerError;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Env var naming a built UI folder (`apps/studio/dist`).
pub const UI_ENV: &str = "KAER_STUDIO_UI";

#[cfg(feature = "embed-ui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../apps/studio/dist"]
#[allow_missing = true]
struct EmbeddedUi;

/// Where the UI comes from.
#[derive(Clone, Debug)]
pub(crate) enum UiSource {
    /// A folder with `index.html`.
    Dir(PathBuf),
    /// Compiled into the binary.
    #[cfg(feature = "embed-ui")]
    Embedded,
    /// The built-in "how to open the app" page.
    Fallback,
}

impl UiSource {
    /// Pick the UI: explicit dir → `KAER_STUDIO_UI` → embedded → fallback.
    pub(crate) fn resolve(ui_dir: Option<&Path>) -> UiSource {
        let env_dir = std::env::var_os(UI_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
        for dir in ui_dir.map(Path::to_path_buf).into_iter().chain(env_dir) {
            if dir.join("index.html").is_file() {
                return UiSource::Dir(dir);
            }
            tracing::warn!(dir = %dir.display(), "UI folder has no index.html; ignoring it");
        }
        #[cfg(feature = "embed-ui")]
        if EmbeddedUi::get("index.html").is_some() {
            return UiSource::Embedded;
        }
        UiSource::Fallback
    }

    fn read(&self, rel: &str) -> Option<Cow<'static, [u8]>> {
        match self {
            UiSource::Dir(dir) => {
                let p = dir.join(rel);
                if p.is_file() {
                    std::fs::read(p).ok().map(Cow::Owned)
                } else {
                    None
                }
            }
            #[cfg(feature = "embed-ui")]
            UiSource::Embedded => EmbeddedUi::get(rel).map(|f| f.data),
            UiSource::Fallback => None,
        }
    }
}

/// The UI-relative file for a request path, or `None` when the path tries to
/// leave the UI folder.
fn ui_rel(path: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(path.trim_start_matches('/')).decode_utf8_lossy();
    if decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in decoded.split('/').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    Some(if parts.is_empty() { "index.html".to_string() } else { parts.join("/") })
}

/// Routing fallback: unknown API paths → 404 JSON; GET/HEAD → the UI.
pub(crate) async fn fallback(State(s): State<Arc<Shared>>, method: Method, uri: Uri) -> Response {
    let path = uri.path();
    if auth::is_protected(path) {
        return crate::api::unknown_api(path);
    }
    if method != Method::GET && method != Method::HEAD {
        return reply::method_not_allowed().await;
    }
    let Some(rel) = ui_rel(path) else {
        return reply::error(KaerError::not_found("no such file"));
    };
    if let Some(bytes) = s.ui.read(&rel) {
        return ui_file(s.port, &rel, bytes);
    }
    // Missing assets stay 404 (never HTML served as JS); app routes get index.html.
    let looks_like_file = rel.rsplit('/').next().is_some_and(|last| last.contains('.')) && rel != "index.html";
    if looks_like_file {
        if matches!(s.ui, UiSource::Fallback) && rel == "kaer.svg" {
            return ui_file(s.port, "kaer.svg", Cow::Borrowed(LOGO_SVG.as_bytes()));
        }
        return reply::error(KaerError::not_found(format!("no UI file /{rel}")));
    }
    match s.ui.read("index.html") {
        Some(bytes) => ui_file(s.port, "index.html", bytes),
        None => fallback_page(&s),
    }
}

fn ui_file(port: u16, rel: &str, bytes: Cow<'static, [u8]>) -> Response {
    let mime = mime_guess::from_path(rel).first_or_octet_stream().to_string();
    let cache = if rel.starts_with("_app/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let body = match bytes {
        Cow::Borrowed(b) => Body::from(b),
        Cow::Owned(v) => Body::from(v),
    };
    let mut resp = (StatusCode::OK, body).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    page_headers(h);
    if mime == "text/html" {
        html_headers(h, port);
    }
    resp
}

fn page_headers(h: &mut HeaderMap) {
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
}

/// The Content-Security-Policy of every HTML page: only this server's own
/// scripts (no inline script, eval or workers from elsewhere), inline styles
/// (the app sets style attributes), images and media from here or
/// `data:`/`blob:`, fonts from here or `data:`, and requests to this server
/// only: `/api`, the `/events` WebSocket (spelled out for WebKit versions where
/// `'self'` does not cover `ws:`) and the desktop shell's IPC (`ipc:` on macOS
/// and Linux, `http://ipc.localhost` on Windows) for window dragging. No
/// plugins, `<base>`, framing or form posts elsewhere.
fn content_security_policy(port: u16) -> String {
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; \
font-src 'self' data:; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port} ipc: http://ipc.localhost; object-src 'none'; \
base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
    )
}

/// Headers of an HTML page (on top of [`page_headers`]).
fn html_headers(h: &mut HeaderMap, port: u16) {
    if let Ok(v) = HeaderValue::from_str(&content_security_policy(port)) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
}

// ───────────────────────────── /auth ─────────────────────────────

/// A same-origin path to go to after `/auth` (anything else → `/`).
pub(crate) fn safe_next(next: Option<&str>) -> String {
    match next {
        Some(n)
            if n.starts_with('/')
                && !n.starts_with("//")
                && !n.contains('\\')
                && n.bytes().all(|b| (0x21..0x7f).contains(&b)) =>
        {
            n.to_string()
        }
        _ => "/".to_string(),
    }
}

/// `GET /auth?code=<launch code>&next=/path` — signs the person in: sets the
/// `kaer_session_<port>` cookie and redirects (302) to a same-origin path. A
/// launch code (from `RunningServer::auth_url` or `POST /auth/code`; `token=`
/// is accepted as its parameter name too) works once. Neither the bearer
/// token nor the launch key signs in here (the key never goes in a URL). A
/// browser that already has a valid cookie is just redirected.
pub(crate) async fn login(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery, headers: HeaderMap) -> Response {
    let q = Query::parse(q.as_deref());
    let next = safe_next(q.get("next"));
    let cookie_ok = auth::cookie_value(&headers, &auth::cookie_name(s.port)).is_some_and(|t| s.session_matches(&t));
    if !cookie_ok && !signs_in(&s, &q) {
        let wants_html = auth::header_str(&headers, header::ACCEPT.as_str()).is_some_and(|a| a.contains("text/html"));
        if wants_html {
            let html = page("Link out of date", "<p>This sign-in link is no longer valid.</p><p>Open Kaer Studio again, or run <code>kaer-studio open</code>.</p>");
            let mut resp = (StatusCode::UNAUTHORIZED, html).into_response();
            resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            page_headers(resp.headers_mut());
            html_headers(resp.headers_mut(), s.port);
            return resp;
        }
        return reply::unauthorized();
    }
    let mut resp = StatusCode::FOUND.into_response();
    let h = resp.headers_mut();
    h.insert(header::LOCATION, HeaderValue::from_str(&next).unwrap_or(HeaderValue::from_static("/")));
    h.insert(header::SET_COOKIE, session_cookie(s.port, &s.session_secret()));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    resp
}

/// True when the query redeems a one-time launch code (`code=`, or its older
/// name `token=`).
fn signs_in(s: &Shared, q: &Query) -> bool {
    q.get("code").or_else(|| q.get("token")).is_some_and(|c| s.redeem_launch_code(c))
}

/// `POST /auth/code` with the launch key in the `X-Kaer-Launch-Key` header →
/// `{code, url}`: a fresh one-time launch code and its sign-in link
/// `http://127.0.0.1:<port>/auth?code=…&next=/`. For the desktop app and
/// `kaer-studio open` attaching to this server, so the reusable key never
/// appears in a URL. 401 without the key (the bearer token is not it); web
/// pages cannot send the header (it is not on the CORS allow-list).
pub(crate) async fn launch_code(State(s): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    let key = auth::header_str(&headers, crate::live::LAUNCH_KEY_HEADER).unwrap_or("");
    if !s.launch_key_matches(key) {
        return reply::error_with(
            StatusCode::UNAUTHORIZED,
            KaerError::denied("missing or invalid launch key").with_hint("run `kaer-studio open`, or reopen the Kaer Studio app"),
        );
    }
    let Some(code) = s.mint_launch_code() else {
        return reply::error(KaerError::internal("could not mint a launch code"));
    };
    let url = format!("{}/auth?code={code}&next=/", s.url());
    reply::json_ok(&serde_json::json!({ "code": code, "url": url }))
}

// ───────────────────────────── built-in page ─────────────────────────────

const LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#141414"/><path d="M20 16v32M20 33l17-17M27 27l17 21" stroke="#fff" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="46" cy="18" r="4" fill="#2dd4bf"/></svg>"##;

fn fallback_page(s: &Shared) -> Response {
    let mcp = format!("{}/mcp", s.url());
    let body = format!(
        "<p class=\"lead\">The studio engine is running on this computer. This build does not include the app's interface.</p>\
<h2>Open the app</h2>\
<p>Open the Kaer Studio desktop app, or build the interface (<code>npm run build</code> in <code>apps/studio</code>) and start the server with <code>kaer-studio serve --ui apps/studio/dist</code>.</p>\
<h2>Connect an agent</h2>\
<p>MCP endpoint: <code>{mcp}</code> (needs the bearer token).</p>\
<p>Print the exact setup for your client with <code>kaer-studio connect claude-code</code> (or <code>cursor</code>, <code>codex</code>, <code>vscode</code>, <code>json</code>), or let it spawn <code>kaer-studio mcp</code>, which joins this studio automatically.</p>\
<p class=\"meta\">Kaer Studio {version}</p>",
        version = s.engine.version(),
    );
    let mut resp = (StatusCode::OK, page("Kaer Studio", &body)).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    page_headers(h);
    html_headers(h, s.port);
    resp
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>{title}</title><link rel=\"icon\" href=\"/kaer.svg\"><style>{STYLE}</style></head>\
<body><main><header>{LOGO_SVG}<h1>{title}</h1></header>{body}</main></body></html>"
    )
}

const STYLE: &str = ":root{--bg:#fff;--text:#141414;--text-2:#5e5e5e;--border:#ebebeb;--sunken:#f5f5f5;--accent:#0b9d89;color-scheme:light dark}\
@media (prefers-color-scheme:dark){:root{--bg:#181818;--text:#ededed;--text-2:#adadad;--border:#272727;--sunken:#262626;--accent:#2dd4bf}}\
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.55 Inter,-apple-system,BlinkMacSystemFont,\"Segoe UI\",sans-serif}\
main{max-width:560px;margin:12vh auto;padding:0 16px}header{display:flex;align-items:center;gap:12px;margin-bottom:12px}\
header svg{width:36px;height:36px}h1{font:400 30px/1.2 \"Instrument Serif\",ui-serif,Georgia,serif;margin:0}\
h2{font-size:13px;font-weight:600;margin:24px 0 4px}p{margin:6px 0;color:var(--text-2)}.lead{color:var(--text)}\
code{font:12px ui-monospace,\"SF Mono\",Menlo,Consolas,monospace;background:var(--sunken);border:1px solid var(--border);border-radius:4px;padding:1px 5px;color:var(--text);overflow-wrap:anywhere}\
.meta{margin-top:28px;font-size:12px}a{color:var(--accent)}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_paths() {
        assert_eq!(safe_next(Some("/studio/a")), "/studio/a");
        assert_eq!(safe_next(Some("//evil.example")), "/");
        assert_eq!(safe_next(Some("https://evil.example")), "/");
        assert_eq!(safe_next(Some("/\\evil")), "/");
        assert_eq!(safe_next(Some("/a b")), "/");
        assert_eq!(safe_next(None), "/");
    }

    #[test]
    fn rel_paths() {
        assert_eq!(ui_rel("/").as_deref(), Some("index.html"));
        assert_eq!(ui_rel("/_app/x.js").as_deref(), Some("_app/x.js"));
        assert_eq!(ui_rel("/a/../b"), None);
        assert_eq!(ui_rel("/a/%2e%2e/b"), None);
        assert_eq!(ui_rel("/a\\b"), None);
    }
}
