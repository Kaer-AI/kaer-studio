//! Binary routes: project assets, composed paint layers, thumbnails and
//! workspace files (with HTTP Range, ETag and Last-Modified — WebKit's video
//! element needs ranges).

use crate::httpdate::http_date;
use crate::reply::{self, blocking, Query};
use crate::state::Shared;
use axum::body::{Body, Bytes};
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kaer_core::{ErrorCode, KaerError};
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const IMMUTABLE: &str = "private, max-age=31536000, immutable";
const REVALIDATE: &str = "private, no-cache";
/// Media may be user-supplied SVG/HTML: never let it run as a page on our origin.
const MEDIA_CSP: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; media-src 'self'; sandbox";
const CHUNK: usize = 64 * 1024;

/// Shared `Arc<Vec<u8>>` as a response body without copying.
struct SharedBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

fn bytes_response(mime: &str, bytes: Arc<Vec<u8>>, cache: &'static str, etag: Option<String>) -> Response {
    let mut resp = (StatusCode::OK, Body::from(Bytes::from_owner(SharedBytes(bytes)))).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Some(tag) = etag.and_then(|t| HeaderValue::from_str(&t).ok()) {
        h.insert(header::ETAG, tag);
    }
    media_headers(h);
    resp
}

fn media_headers(h: &mut HeaderMap) {
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(MEDIA_CSP));
}

/// True when `If-None-Match` lists `etag` (or `*`).
fn not_modified(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').map(|t| t.trim().trim_start_matches("W/")).any(|t| t == etag || t == "*"))
}

fn not_modified_response(etag: &str, cache: &'static str) -> Response {
    let mut resp = StatusCode::NOT_MODIFIED.into_response();
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    resp
}

/// `GET /assets/:project/:hash` — immutable, content-addressed.
pub(crate) async fn asset(State(s): State<Arc<Shared>>, Path((project, hash)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let etag = format!("\"{hash}\"");
    if not_modified(&headers, &etag) {
        return not_modified_response(&etag, IMMUTABLE);
    }
    let engine = s.engine.clone();
    match blocking(move || engine.asset_bytes(&project, &hash)).await {
        Ok((mime, bytes)) => bytes_response(&mime, bytes, IMMUTABLE, Some(etag)),
        Err(e) => reply::error(e),
    }
}

/// `GET /layers/:project/:scene/:node/:cel?v=` — composed paint-layer PNG.
pub(crate) async fn layer(
    State(s): State<Arc<Shared>>,
    Path((project, scene, node, cel)): Path<(String, String, String, String)>,
    RawQuery(q): RawQuery,
) -> Response {
    let cel: u32 = match cel.parse() {
        Ok(c) => c,
        Err(_) => return reply::error(KaerError::invalid(format!("cel must be a number, got \"{cel}\"")).at("cel")),
    };
    let versioned = Query::parse(q.as_deref()).get("v").is_some();
    let engine = s.engine.clone();
    match blocking(move || engine.layer_png(&project, &scene, &node, cel)).await {
        Ok(bytes) => bytes_response("image/png", bytes, if versioned { IMMUTABLE } else { REVALIDATE }, None),
        Err(e) => reply::error(e),
    }
}

/// `GET /api/thumb?project&scene&size&frame&v` — PNG thumbnail (cached by rev).
pub(crate) async fn thumb(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery) -> Response {
    let q = Query::parse(q.as_deref());
    let parsed = (|| -> reply::HttpResult<(String, String, u32, Option<u32>)> {
        Ok((q.req("project")?.to_string(), q.req("scene")?.to_string(), q.num::<u32>("size")?.unwrap_or(256), q.num::<u32>("frame")?))
    })();
    let (project, scene, size, frame) = match parsed {
        Ok(v) => v,
        Err(resp) => return resp.into_response(),
    };
    let cache = if q.get("v").is_some() { IMMUTABLE } else { REVALIDATE };
    let engine = s.engine.clone();
    match blocking(move || engine.thumb(&project, &scene, size.clamp(16, 2048), frame)).await {
        Ok(bytes) => bytes_response("image/png", bytes, cache, None),
        Err(e) => reply::error(e),
    }
}

// ───────────────────────────── /files ─────────────────────────────

/// `GET /files?path=` — a regular file inside the workspace.
pub(crate) async fn file(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery, headers: HeaderMap) -> Response {
    let q = Query::parse(q.as_deref());
    let raw = match q.req("path") {
        Ok(p) => p.to_string(),
        Err(resp) => return resp.into_response(),
    };
    let engine = s.engine.clone();
    let path = match blocking(move || resolve_file(&engine, &raw)).await {
        Ok(p) => p,
        Err(e) => return reply::error(e),
    };
    match serve_file(&path, &headers).await {
        Ok(resp) => resp,
        Err(e) => reply::error(e),
    }
}

/// The server's own containment check (canonical path under the canonical
/// workspace root, regular file), then the engine's policy. While the engine
/// does not implement `workspace_file` yet, the server's check stands alone.
fn resolve_file(engine: &kaer_engine::Engine, raw: &str) -> kaer_core::Result<PathBuf> {
    let root = engine.workspace().root();
    let root = root.canonicalize().map_err(|e| KaerError::io(format!("workspace unreadable: {e}")))?;
    let candidate = PathBuf::from(raw);
    let candidate = if candidate.is_absolute() { candidate } else { root.join(candidate) };
    let canonical = match candidate.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            return Err(KaerError::not_found(format!("no file at {raw}")).at("path").with_hint("export or render first; paths come from their results"))
        }
    };
    if !canonical.starts_with(&root) {
        return Err(KaerError::denied("only files inside the workspace are served").at("path"));
    }
    if !canonical.is_file() {
        return Err(KaerError::denied("not a regular file").at("path"));
    }
    match engine.workspace_file(raw) {
        Ok(p) => {
            let p = p.canonicalize().unwrap_or(p);
            if p.starts_with(&root) {
                Ok(p)
            } else {
                Err(KaerError::denied("only files inside the workspace are served").at("path"))
            }
        }
        Err(e) if e.code == ErrorCode::Unsupported => Ok(canonical),
        Err(e) => Err(e),
    }
}

/// Which bytes of a `len`-byte file a `Range` header asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RangeReq {
    /// No usable range: send everything (200).
    Full,
    /// Inclusive byte range (206).
    Part(u64, u64),
    /// Outside the file (416).
    Unsatisfiable,
}

/// Parse a single `bytes=` range. Multiple ranges and malformed headers fall
/// back to the full body, as RFC 9110 allows.
pub(crate) fn parse_range(value: Option<&str>, len: u64) -> RangeReq {
    let Some(spec) = value.and_then(|v| v.trim().strip_prefix("bytes=")) else { return RangeReq::Full };
    if spec.contains(',') {
        return RangeReq::Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return RangeReq::Full };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else { return RangeReq::Full };
        if n == 0 || len == 0 {
            return RangeReq::Unsatisfiable;
        }
        return RangeReq::Part(len.saturating_sub(n), len - 1);
    }
    let Ok(start) = a.parse::<u64>() else { return RangeReq::Full };
    let end = if b.is_empty() {
        u64::MAX
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e,
            _ => return RangeReq::Full,
        }
    };
    if start >= len {
        return RangeReq::Unsatisfiable;
    }
    RangeReq::Part(start, end.min(len - 1))
}

async fn serve_file(path: &std::path::Path, headers: &HeaderMap) -> kaer_core::Result<Response> {
    let io = |e: std::io::Error| KaerError::io(format!("could not read {}: {e}", path.display()));
    let mut f = tokio::fs::File::open(path).await.map_err(io)?;
    let meta = f.metadata().await.map_err(io)?;
    let len = meta.len();
    let modified = meta.modified().ok();
    let mtime_ns = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let etag = format!("\"{len:x}-{mtime_ns:x}\"");
    let last_modified = modified.map(http_date);
    let fresh = not_modified(headers, &etag)
        || (!headers.contains_key(header::IF_NONE_MATCH)
            && last_modified.is_some()
            && headers.get(header::IF_MODIFIED_SINCE).and_then(|v| v.to_str().ok()) == last_modified.as_deref());
    if fresh {
        return Ok(not_modified_response(&etag, REVALIDATE));
    }
    // If-Range: only honour the range when the validator still matches.
    let if_range = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok());
    let range_ok = if_range.is_none_or(|v| v == etag || Some(v) == last_modified.as_deref());
    let range = if range_ok { parse_range(headers.get(header::RANGE).and_then(|v| v.to_str().ok()), len) } else { RangeReq::Full };
    let mime = mime_guess::from_path(path).first_or_octet_stream().to_string();
    let (status, start, count) = match range {
        RangeReq::Full => (StatusCode::OK, 0, len),
        RangeReq::Part(a, b) => (StatusCode::PARTIAL_CONTENT, a, b - a + 1),
        RangeReq::Unsatisfiable => {
            let mut resp = reply::error_with(
                StatusCode::RANGE_NOT_SATISFIABLE,
                KaerError::invalid(format!("range outside the file ({len} bytes)")).at("Range"),
            );
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                resp.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return Ok(resp);
        }
    };
    if start > 0 {
        f.seek(SeekFrom::Start(start)).await.map_err(io)?;
    }
    let body = Body::from_stream(file_stream(f, count));
    let mut resp = (status, body).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(count));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(REVALIDATE));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    if let Some(v) = last_modified.and_then(|lm| HeaderValue::from_str(&lm).ok()) {
        h.insert(header::LAST_MODIFIED, v);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{len}", start + count - 1)) {
            h.insert(header::CONTENT_RANGE, v);
        }
    }
    media_headers(h);
    Ok(resp)
}

/// Stream `count` bytes of `f` (already positioned) in 64 KiB chunks.
fn file_stream(f: tokio::fs::File, count: u64) -> impl futures::Stream<Item = std::io::Result<Bytes>> + Send {
    futures::stream::unfold((f, count), |(mut f, left)| async move {
        if left == 0 {
            return None;
        }
        let want = (left.min(CHUNK as u64)) as usize;
        let mut buf = vec![0u8; want];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(Bytes::from(buf)), (f, left - n as u64)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), RangeReq::Full);
        assert_eq!(parse_range(Some("bytes=0-9"), 100), RangeReq::Part(0, 9));
        assert_eq!(parse_range(Some("bytes=90-"), 100), RangeReq::Part(90, 99));
        assert_eq!(parse_range(Some("bytes=-10"), 100), RangeReq::Part(90, 99));
        assert_eq!(parse_range(Some("bytes=-500"), 100), RangeReq::Part(0, 99));
        assert_eq!(parse_range(Some("bytes=50-5000"), 100), RangeReq::Part(50, 99));
        assert_eq!(parse_range(Some("bytes=100-"), 100), RangeReq::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), 100), RangeReq::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-1,5-6"), 100), RangeReq::Full);
        assert_eq!(parse_range(Some("bytes=9-3"), 100), RangeReq::Full);
        assert_eq!(parse_range(Some("items=0-1"), 100), RangeReq::Full);
        assert_eq!(parse_range(Some("bytes=0-"), 0), RangeReq::Unsatisfiable);
    }

    #[test]
    fn etags() {
        let mut h = HeaderMap::new();
        h.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\", \"def\""));
        assert!(not_modified(&h, "\"abc\""));
        assert!(not_modified(&h, "\"def\""));
        assert!(!not_modified(&h, "\"x\""));
    }
}
