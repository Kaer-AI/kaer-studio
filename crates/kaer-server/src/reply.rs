//! Response helpers: JSON bodies, the `{ok:false, error:{code, message, hint, at}}`
//! error shape, status codes for engine errors, request-body and query parsing.

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kaer_core::{ErrorCode, KaerError};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// An early-return HTTP error (boxed: a `Response` is large).
pub(crate) struct Reject(Box<Response>);

impl From<Response> for Reject {
    fn from(r: Response) -> Self {
        Reject(Box::new(r))
    }
}

impl IntoResponse for Reject {
    fn into_response(self) -> Response {
        *self.0
    }
}

/// A result whose error is a ready HTTP response.
pub(crate) type HttpResult<T> = std::result::Result<T, Reject>;

/// HTTP status for an engine error code.
pub(crate) fn status_for(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::InvalidArgument => StatusCode::BAD_REQUEST,
        ErrorCode::Conflict => StatusCode::CONFLICT,
        ErrorCode::Unsupported => StatusCode::NOT_IMPLEMENTED,
        ErrorCode::Denied => StatusCode::FORBIDDEN,
        ErrorCode::Timeout => StatusCode::REQUEST_TIMEOUT,
        ErrorCode::Io | ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The JSON error body.
pub(crate) fn error_body(err: &KaerError) -> Value {
    json!({
        "ok": false,
        "error": { "code": err.code.as_str(), "message": err.message, "hint": err.hint, "at": err.at },
    })
}

/// An error response with the status implied by its code.
pub(crate) fn error(err: KaerError) -> Response {
    let status = status_for(err.code);
    error_with(status, err)
}

/// An error response with an explicit status.
pub(crate) fn error_with(status: StatusCode, err: KaerError) -> Response {
    let mut resp = (status, json_bytes(&error_body(&err))).into_response();
    set_json_headers(resp.headers_mut());
    resp
}

/// `401` with a hint on how to authenticate.
pub(crate) fn unauthorized() -> Response {
    error_with(
        StatusCode::UNAUTHORIZED,
        KaerError::denied("missing or invalid token")
            .with_hint("send Authorization: Bearer <token> (`kaer-studio connect` prints it); people sign in by opening the Kaer Studio app or running `kaer-studio open`"),
    )
}

/// `403` for person-only endpoints reached without the app's session cookie.
pub(crate) fn person_only(what: &str) -> Response {
    error_with(
        StatusCode::FORBIDDEN,
        KaerError::denied(format!("only the person can do this: {what}"))
            .with_hint("this endpoint is for the Kaer Studio app; ask the person to do it there"),
    )
}

/// `200` with a JSON body (never cached).
pub(crate) fn json_ok<T: Serialize>(value: &T) -> Response {
    let bytes = match serde_json::to_vec(value) {
        Ok(b) => b,
        Err(e) => return error(KaerError::internal(format!("could not encode the response: {e}"))),
    };
    let mut resp = (StatusCode::OK, bytes).into_response();
    set_json_headers(resp.headers_mut());
    resp
}

/// `{"ok": true}`.
pub(crate) fn ok() -> Response {
    json_ok(&json!({ "ok": true }))
}

/// Fallback for a known path with the wrong method.
pub(crate) async fn method_not_allowed() -> Response {
    error_with(
        StatusCode::METHOD_NOT_ALLOWED,
        KaerError::invalid("method not allowed on this path").with_hint("see docs/ARCHITECTURE.md (HTTP API) for each route's method"),
    )
}

fn json_bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_else(|_| b"{\"ok\":false}".to_vec())
}

fn set_json_headers(h: &mut HeaderMap) {
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

/// Read a request body up to `limit` bytes. `413` when larger.
pub(crate) async fn read_body(headers: &HeaderMap, body: Body, limit: usize) -> HttpResult<Vec<u8>> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return Err(too_large(limit).into());
    }
    match to_bytes(body, limit).await {
        Ok(b) => Ok(b.to_vec()),
        Err(e) => {
            // `to_bytes` reports the limit through the error's source chain.
            let msg = format!("{e:?}");
            if msg.contains("LengthLimit") || msg.to_ascii_lowercase().contains("length limit") {
                Err(too_large(limit).into())
            } else {
                Err(error_with(StatusCode::BAD_REQUEST, KaerError::io(format!("could not read the request body: {e}"))).into())
            }
        }
    }
}

fn too_large(limit: usize) -> Response {
    error_with(
        StatusCode::PAYLOAD_TOO_LARGE,
        KaerError::invalid(format!("request body is larger than {} MB", limit / (1024 * 1024)))
            .with_hint("send less per call (split the batch), or import big files with library {\"action\":\"import\",\"path\":…}"),
    )
}

/// Parse a JSON body; an empty body is `{}`. `400` on bad JSON.
pub(crate) fn parse_json(bytes: &[u8]) -> HttpResult<Value> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_slice(bytes).map_err(|e| {
        error_with(
            StatusCode::BAD_REQUEST,
            KaerError::invalid(format!("body is not valid JSON: {e}")).with_hint("send a JSON object, e.g. {\"action\":\"list\"}"),
        )
        .into()
    })
}

/// Deserialize a JSON body into `T`. `400` with the serde message on mismatch.
pub(crate) fn parse_as<T: serde::de::DeserializeOwned>(bytes: &[u8], example: &str) -> HttpResult<T> {
    let v = parse_json(bytes)?;
    serde_json::from_value(v).map_err(|e| {
        error_with(StatusCode::BAD_REQUEST, KaerError::invalid(format!("unexpected body: {e}")).with_hint(format!("send {example}"))).into()
    })
}

/// Decoded query parameters (`+` is a space; last value wins).
#[derive(Debug, Default)]
pub(crate) struct Query(HashMap<String, String>);

impl Query {
    /// Parse a raw query string.
    pub(crate) fn parse(raw: Option<&str>) -> Query {
        let mut map = HashMap::new();
        for pair in raw.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            map.insert(decode(k), decode(v));
        }
        Query(map)
    }

    /// A non-empty value.
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str).filter(|s| !s.is_empty())
    }

    /// A required value (`400` with `at` = key when missing).
    pub(crate) fn req(&self, key: &str) -> HttpResult<&str> {
        self.get(key).ok_or_else(|| {
            error_with(
                StatusCode::BAD_REQUEST,
                KaerError::invalid(format!("missing query parameter \"{key}\"")).at(key).with_hint(format!("add ?{key}=…")),
            )
            .into()
        })
    }

    /// An optional number.
    pub(crate) fn num<T: std::str::FromStr>(&self, key: &str) -> HttpResult<Option<T>> {
        match self.get(key) {
            None => Ok(None),
            Some(s) => s.trim().parse::<T>().map(Some).map_err(|_| {
                error_with(
                    StatusCode::BAD_REQUEST,
                    KaerError::invalid(format!("query parameter \"{key}\" is not a valid number: \"{s}\"")).at(key),
                )
                .into()
            }),
        }
    }

    /// A required number.
    pub(crate) fn req_num<T: std::str::FromStr>(&self, key: &str) -> HttpResult<T> {
        self.req(key)?;
        self.num(key)?.ok_or_else(|| error_with(StatusCode::BAD_REQUEST, KaerError::invalid(format!("missing \"{key}\"")).at(key)).into())
    }
}

/// Percent-decode one query component (`+` = space).
pub(crate) fn decode(s: &str) -> String {
    let spaced = s.replace('+', " ");
    percent_encoding::percent_decode_str(&spaced).decode_utf8_lossy().into_owned()
}

/// Run blocking engine work off the async executor.
pub(crate) async fn blocking<T, F>(f: F) -> kaer_core::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> kaer_core::Result<T> + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => r,
        Err(e) => Err(KaerError::internal(format!("request stopped unexpectedly: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_decoding() {
        let q = Query::parse(Some("project=my+art&scene=shot%2D01&frame=12&empty="));
        assert_eq!(q.get("project"), Some("my art"));
        assert_eq!(q.get("scene"), Some("shot-01"));
        assert_eq!(q.num::<u32>("frame").ok().flatten(), Some(12));
        assert_eq!(q.get("empty"), None);
        assert!(q.num::<u32>("project").is_err());
        assert!(q.req("missing").is_err());
    }

    #[test]
    fn statuses() {
        assert_eq!(status_for(ErrorCode::NotFound), StatusCode::NOT_FOUND);
        assert_eq!(status_for(ErrorCode::Denied), StatusCode::FORBIDDEN);
        assert_eq!(status_for(ErrorCode::InvalidArgument), StatusCode::BAD_REQUEST);
    }
}
