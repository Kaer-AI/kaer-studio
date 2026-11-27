//! HTTP plumbing shared by the providers: secrets, retry policy, error
//! mapping, and reading an SSE response body.

use std::fmt;
use std::future::Future;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, Response, Url};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::error::{AgentError, ErrorKind, Result};
use crate::provider::StreamEvent;
use crate::sse::{SseEvent, SseParser};

/// A secret string (API key). `Debug` never prints it and it has no
/// `Display` or `Serialize`, so it cannot leak into logs or events by accident.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps a secret value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value. Only for building auth headers.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// True when no secret is set.
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            f.write_str("Secret(<empty>)")
        } else {
            f.write_str("Secret(<redacted>)")
        }
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// When and how long to wait before retrying a failed request.
///
/// Only failures before anything was streamed are retried: 429 (honouring
/// `retry-after`), 500, 502, 503, 504, 529, overloaded / api errors at the
/// start of a stream, and connection failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total tries including the first (default 3).
    pub max_attempts: u32,
    /// Backoff for the first retry; doubles each time (default 1 s).
    pub base_delay: Duration,
    /// Cap on the computed backoff (default 20 s).
    pub max_delay: Duration,
    /// A `retry-after` longer than this fails immediately (default 60 s).
    pub max_retry_after: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(20),
            max_retry_after: Duration::from_secs(60),
        }
    }
}

impl RetryPolicy {
    /// Exponential backoff with equal jitter after failed attempt `attempt`
    /// (1-based): a random value in `[d/2, d]` where `d = base * 2^(attempt-1)`
    /// capped at `max_delay`.
    pub fn backoff(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(20);
        let full = self
            .base_delay
            .saturating_mul(1u32 << shift)
            .min(self.max_delay);
        full.mul_f64(0.5 + 0.5 * jitter_unit())
    }

    /// Delay before retrying after `err`, or `None` when the server asked
    /// for a wait longer than `max_retry_after`.
    pub fn delay_for(&self, attempt: u32, err: &AgentError) -> Option<Duration> {
        match err.retry_after() {
            Some(wait) if wait > self.max_retry_after => None,
            Some(wait) => Some(wait),
            None => Some(self.backoff(attempt)),
        }
    }
}

/// A random number in `[0, 1)` (splitmix64 over time and a counter).
fn jitter_unit() -> f64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ d.as_secs())
        .unwrap_or(0);
    let mut z = nanos
        .wrapping_add(COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// A failed attempt plus whether anything had already been streamed.
#[derive(Debug)]
pub(crate) struct AttemptError {
    pub err: AgentError,
    pub streamed: bool,
}

impl AttemptError {
    pub(crate) fn before_stream(err: AgentError) -> Self {
        Self { err, streamed: false }
    }
}

/// Runs `attempt` until it succeeds, fails permanently, streamed something
/// before failing, or the policy runs out of tries.
pub(crate) async fn with_retries<T, F, Fut>(
    policy: &RetryPolicy,
    cancel: &CancellationToken,
    events: &(dyn Fn(StreamEvent) + Send + Sync),
    mut attempt: F,
) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<T, AttemptError>>,
{
    let max = policy.max_attempts.max(1);
    let mut n = 1;
    loop {
        if cancel.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        let failure = match attempt().await {
            Ok(v) => return Ok(v),
            Err(f) => f,
        };
        let err = failure.err;
        if failure.streamed || !err.is_retryable() || n >= max {
            return Err(err);
        }
        let Some(delay) = policy.delay_for(n, &err) else {
            return Err(err);
        };
        tracing::debug!(attempt = n, delay_ms = delay.as_millis() as u64, kind = ?err.kind(), "retrying provider request");
        events(StreamEvent::Retrying {
            attempt: n,
            delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
            message: err.message().to_string(),
        });
        sleep_or_cancel(delay, cancel).await?;
        n += 1;
    }
}

/// Sleeps unless cancelled first.
pub(crate) async fn sleep_or_cancel(delay: Duration, cancel: &CancellationToken) -> Result<()> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(AgentError::cancelled()),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

/// Builds the default HTTP client.
pub(crate) fn default_client() -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AgentError::config(format!("Could not create the HTTP client: {e}")))
}

/// Validates a base URL (http or https).
pub(crate) fn parse_base_url(base: &str) -> Result<Url> {
    let url = Url::parse(base.trim())
        .map_err(|e| AgentError::config(format!("Invalid base URL '{base}': {e}. Fix it in Settings > Assistant.")))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(AgentError::config(format!(
            "Unsupported URL scheme '{other}' in base URL; use http or https."
        ))),
    }
}

/// `base` + `path`, without doubling the slash.
pub(crate) fn join_url(base: &str, path: &str) -> String {
    format!("{}{}", base.trim().trim_end_matches('/'), path)
}

/// A header value; `sensitive` hides it from reqwest's debug output.
pub(crate) fn header_value(value: &str, sensitive: bool) -> Result<HeaderValue> {
    let mut v = HeaderValue::from_str(value).map_err(|_| {
        if sensitive {
            AgentError::config("The API key contains characters that are not allowed. Re-enter it in Settings > Assistant.")
        } else {
            AgentError::config("A request header contains characters that are not allowed.")
        }
    })?;
    v.set_sensitive(sensitive);
    Ok(v)
}

/// Sends a POST. Non-2xx statuses become an error with the provider's message.
/// Fails (retryably) when the response headers do not arrive within `idle`.
pub(crate) async fn post(
    http: &Client,
    url: &str,
    headers: &HeaderMap,
    body: &[u8],
    idle: Duration,
    cancel: &CancellationToken,
) -> std::result::Result<Response, AttemptError> {
    let send = tokio::time::timeout(idle, http.post(url).headers(headers.clone()).body(body.to_vec()).send());
    let resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(AttemptError::before_stream(AgentError::cancelled())),
        r = send => match r {
            Ok(r) => r.map_err(|e| AttemptError::before_stream(transport_error(e)))?,
            Err(_) => {
                return Err(AttemptError::before_stream(AgentError::network(format!(
                    "The provider did not respond for {} s.",
                    idle.as_secs()
                ))))
            }
        },
    };
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let retry_after = parse_retry_after(resp.headers());
    let text = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(AttemptError::before_stream(AgentError::cancelled())),
        t = tokio::time::timeout(Duration::from_secs(30), resp.text()) => match t {
            Ok(Ok(t)) => t,
            _ => String::new(),
        },
    };
    Err(AttemptError::before_stream(status_error(status, &text, retry_after)))
}

/// Maps an HTTP error status and body to a clear error.
pub(crate) fn status_error(status: u16, body: &str, retry_after: Option<Duration>) -> AgentError {
    let detail = error_detail(body);
    let (kind, message, retryable) = match status {
        400 | 422 => (
            ErrorKind::InvalidRequest,
            format!("The provider rejected the request ({status}): {detail}."),
            false,
        ),
        401 => (
            ErrorKind::Auth,
            format!("The API key was rejected (401): {detail}. Check the API key in Settings > Assistant."),
            false,
        ),
        403 => (
            ErrorKind::Permission,
            format!("Permission denied (403): {detail}. Check that this key may use the model in Settings > Assistant."),
            false,
        ),
        404 => (
            ErrorKind::NotFound,
            format!("Not found (404): {detail}. Check the model name and base URL in Settings > Assistant."),
            false,
        ),
        413 => (
            ErrorKind::TooLarge,
            format!("The request is too large (413): {detail}. Try a smaller image or start a new thread."),
            false,
        ),
        429 => (ErrorKind::RateLimited, format!("Rate limited (429): {detail}."), true),
        529 => (ErrorKind::Overloaded, format!("The provider is overloaded (529): {detail}."), true),
        500 | 502 | 503 | 504 => (ErrorKind::Server, format!("Provider server error ({status}): {detail}."), true),
        s if s >= 500 => (ErrorKind::Server, format!("Provider server error ({status}): {detail}."), false),
        _ => (
            ErrorKind::InvalidRequest,
            format!("Unexpected response ({status}): {detail}."),
            false,
        ),
    };
    AgentError::new(kind, message)
        .with_status(status)
        .with_retry_after(retry_after)
        .with_retryable(retryable)
}

/// Maps an in-stream error object (`{type, message}`) to an error.
pub(crate) fn stream_error(kind_name: &str, message: &str) -> AgentError {
    let message = if message.is_empty() { "no details" } else { message };
    let (kind, retryable) = match kind_name {
        "overloaded_error" => (ErrorKind::Overloaded, true),
        "rate_limit_error" => (ErrorKind::RateLimited, true),
        "api_error" | "server_error" => (ErrorKind::Server, true),
        "invalid_request_error" => (ErrorKind::InvalidRequest, false),
        "authentication_error" => (ErrorKind::Auth, false),
        "permission_error" => (ErrorKind::Permission, false),
        "not_found_error" => (ErrorKind::NotFound, false),
        "request_too_large" => (ErrorKind::TooLarge, false),
        _ => (ErrorKind::Server, true),
    };
    let text = match kind {
        ErrorKind::Auth => format!("The API key was rejected: {message}. Check the API key in Settings > Assistant."),
        ErrorKind::Overloaded => format!("The provider is overloaded: {message}"),
        _ => format!("Provider error ({kind_name}): {message}"),
    };
    AgentError::new(kind, text).with_retryable(retryable)
}

/// The provider's error message from a JSON error body, or the trimmed text.
fn error_detail(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let found = v
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| v.get("error").and_then(Value::as_str))
            .or_else(|| v.get("message").and_then(Value::as_str))
            .or_else(|| v.get("detail").and_then(Value::as_str));
        if let Some(m) = found {
            return clip(m.trim().trim_end_matches('.'), 500);
        }
    }
    let t = body.trim();
    if t.is_empty() {
        "no details".to_string()
    } else {
        clip(t, 300)
    }
}

/// At most `max` chars of `s` (char-boundary safe), with an ellipsis.
pub(crate) fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Maps a transport failure (never includes the URL or headers).
pub(crate) fn transport_error(e: reqwest::Error) -> AgentError {
    let e = e.without_url();
    if e.is_builder() {
        AgentError::config(format!("Could not build the request: {e}"))
    } else if e.is_timeout() {
        AgentError::network("The connection to the provider timed out.")
    } else if e.is_connect() {
        AgentError::network(format!("Could not connect to the provider: {e}"))
    } else {
        AgentError::network(format!("Connection error: {e}"))
    }
}

/// `retry-after-ms` (milliseconds) or `retry-after` (seconds).
pub(crate) fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let read = |name: &str| -> Option<f64> {
        headers
            .get(name)?
            .to_str()
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0 && *v < 1.0e9)
    };
    if let Some(ms) = read("retry-after-ms") {
        return Some(Duration::from_secs_f64(ms / 1000.0));
    }
    read("retry-after").map(Duration::from_secs_f64)
}

/// Reads an SSE body, calling `on_event` per event until it breaks, the
/// stream ends, `idle` passes without data, or `cancel` fires.
pub(crate) async fn read_sse<F>(resp: Response, cancel: &CancellationToken, idle: Duration, mut on_event: F) -> Result<()>
where
    F: FnMut(SseEvent) -> Result<ControlFlow<()>>,
{
    let mut stream = std::pin::pin!(resp.bytes_stream());
    let mut parser = SseParser::new();
    let mut batch = Vec::new();
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(AgentError::cancelled()),
            n = tokio::time::timeout(idle, stream.next()) => n,
        };
        match next {
            Err(_) => {
                return Err(AgentError::network(format!(
                    "The response stream stalled for {} s.",
                    idle.as_secs()
                )))
            }
            Ok(None) => {
                parser.finish(&mut batch);
                let _ = deliver(&mut batch, &mut on_event)?;
                return Ok(());
            }
            Ok(Some(Err(e))) => return Err(transport_error(e)),
            Ok(Some(Ok(chunk))) => {
                parser.push(&chunk, &mut batch);
                if deliver(&mut batch, &mut on_event)?.is_break() {
                    return Ok(());
                }
            }
        }
    }
}

fn deliver<F>(batch: &mut Vec<SseEvent>, on_event: &mut F) -> Result<ControlFlow<()>>
where
    F: FnMut(SseEvent) -> Result<ControlFlow<()>>,
{
    for ev in batch.drain(..) {
        if on_event(ev)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_redacts() {
        let s = Secret::new("sk-ant-very-secret");
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
        assert_eq!(format!("{:?}", Secret::default()), "Secret(<empty>)");
        assert_eq!(s.expose(), "sk-ant-very-secret");
    }

    #[test]
    fn backoff_grows_with_jitter_and_caps() {
        let p = RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(300),
            max_retry_after: Duration::from_secs(5),
        };
        for _ in 0..50 {
            let d1 = p.backoff(1);
            assert!(d1 >= Duration::from_millis(50) && d1 <= Duration::from_millis(100));
            let d2 = p.backoff(2);
            assert!(d2 >= Duration::from_millis(100) && d2 <= Duration::from_millis(200));
            let d9 = p.backoff(9);
            assert!(d9 <= Duration::from_millis(300));
        }
    }

    #[test]
    fn delay_honours_retry_after() {
        let p = RetryPolicy::default();
        let e = AgentError::new(ErrorKind::RateLimited, "x").with_retry_after(Some(Duration::from_secs(2)));
        assert_eq!(p.delay_for(1, &e), Some(Duration::from_secs(2)));
        let e = e.with_retry_after(Some(Duration::from_secs(3600)));
        assert_eq!(p.delay_for(1, &e), None);
    }

    #[test]
    fn status_errors_are_clear() {
        let body = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
        let e = status_error(401, body, None);
        assert_eq!(e.kind(), ErrorKind::Auth);
        assert!(!e.is_retryable());
        assert!(e.message().contains("invalid x-api-key"));
        assert!(e.message().contains("Settings > Assistant"));
        for s in [429, 500, 502, 503, 504, 529] {
            assert!(status_error(s, "", None).is_retryable(), "{s}");
        }
        for s in [400, 401, 403, 404, 413, 501] {
            assert!(!status_error(s, "", None).is_retryable(), "{s}");
        }
        let e = status_error(400, r#"{"error":{"message":"bad tool."}}"#, None);
        assert_eq!(e.message(), "The provider rejected the request (400): bad tool.");
    }

    #[test]
    fn retry_after_headers() {
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("2"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(2)));
        h.insert("retry-after-ms", HeaderValue::from_static("150"));
        assert_eq!(parse_retry_after(&h), Some(Duration::from_millis(150)));
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"));
        assert_eq!(parse_retry_after(&h), None);
    }

    #[test]
    fn clip_is_char_safe() {
        assert_eq!(clip("héllo", 2), "hé…");
        assert_eq!(clip("hi", 5), "hi");
    }

    #[test]
    fn base_url_validation() {
        assert!(parse_base_url("https://api.anthropic.com").is_ok());
        assert!(parse_base_url("ftp://x").is_err());
        assert!(parse_base_url("not a url").is_err());
        assert_eq!(join_url("http://h/v1/", "/chat/completions"), "http://h/v1/chat/completions");
    }
}
