//! Error type for the assistant crate.
//!
//! `kaer-agent` is generic (no `kaer-core` dependency), so it carries its own
//! small error type. The engine maps it onto its own error codes.

use std::fmt;
use std::time::Duration;

use serde::Serialize;

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, AgentError>;

/// Broad category of an [`AgentError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Bad settings: missing key, malformed base URL, invalid header value,
    /// or a caller passing an invalid argument (e.g. an assistant-role user message).
    Config,
    /// HTTP 401: the API key was rejected.
    Auth,
    /// HTTP 403: the key lacks permission for this model or feature.
    Permission,
    /// HTTP 404: unknown model or wrong base URL.
    NotFound,
    /// HTTP 400 / 422: the provider rejected the request body.
    InvalidRequest,
    /// HTTP 413: the request (conversation or an image) is too large.
    TooLarge,
    /// HTTP 429: rate limited.
    RateLimited,
    /// HTTP 529 or an `overloaded_error` stream event.
    Overloaded,
    /// HTTP 5xx or an `api_error` stream event.
    Server,
    /// Connection failures, resets, timeouts and truncated streams.
    Network,
    /// The provider sent something this client could not understand.
    Protocol,
    /// The caller cancelled the operation.
    Cancelled,
}

/// An error from a provider call or the run loop.
///
/// The message is safe to show to the person: it never contains API keys or
/// auth headers.
#[derive(Clone, PartialEq)]
pub struct AgentError {
    kind: ErrorKind,
    message: String,
    status: Option<u16>,
    retry_after: Option<Duration>,
    retryable: bool,
}

impl AgentError {
    /// Creates an error of `kind`; retryability follows the kind
    /// (rate limits, overloads, server errors and network failures retry).
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let retryable = matches!(
            kind,
            ErrorKind::RateLimited | ErrorKind::Overloaded | ErrorKind::Server | ErrorKind::Network
        );
        Self {
            kind,
            message: message.into(),
            status: None,
            retry_after: None,
            retryable,
        }
    }

    /// A configuration / argument error.
    pub fn config(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Config, message)
    }

    /// A protocol error (malformed response).
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Protocol, message)
    }

    /// A network error (retryable).
    pub fn network(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Network, message)
    }

    /// The operation was cancelled.
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Cancelled.")
    }

    /// Attaches the HTTP status that produced this error.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    /// Attaches a server-provided `retry-after` delay.
    pub fn with_retry_after(mut self, delay: Option<Duration>) -> Self {
        self.retry_after = delay;
        self
    }

    /// Overrides whether a retry may help.
    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    /// The error category.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Human-readable message (no secrets).
    pub fn message(&self) -> &str {
        &self.message
    }

    /// HTTP status, when the error came from an HTTP response.
    pub fn status(&self) -> Option<u16> {
        self.status
    }

    /// Delay the server asked for before retrying.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    /// Whether retrying the same request may succeed.
    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    /// True when this is a cancellation.
    pub fn is_cancelled(&self) -> bool {
        self.kind == ErrorKind::Cancelled
    }
}

impl fmt::Debug for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentError")
            .field("kind", &self.kind)
            .field("status", &self.status)
            .field("message", &self.message)
            .finish()
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AgentError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryability_follows_kind() {
        assert!(AgentError::new(ErrorKind::Overloaded, "x").is_retryable());
        assert!(AgentError::network("x").is_retryable());
        assert!(!AgentError::new(ErrorKind::Auth, "x").is_retryable());
        assert!(!AgentError::cancelled().is_retryable());
        assert!(!AgentError::new(ErrorKind::Server, "x").with_retryable(false).is_retryable());
    }

    #[test]
    fn display_is_message() {
        let e = AgentError::config("bad base url").with_status(400);
        assert_eq!(e.to_string(), "bad base url");
        assert_eq!(e.status(), Some(400));
    }
}
