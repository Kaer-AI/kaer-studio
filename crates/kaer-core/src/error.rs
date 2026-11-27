//! Structured errors. Every error an agent sees carries a stable `code`, a
//! human sentence, and (when we can tell) a `hint` that says how to fix it.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// A project, scene, node, asset, job, skill or server does not exist.
    NotFound,
    /// An argument is missing, malformed or out of range.
    InvalidArgument,
    /// The document changed since the caller read it (`expect_rev` mismatch) or a name clashes.
    Conflict,
    /// The request is valid but this build cannot do it (e.g. no ffmpeg for mp4).
    Unsupported,
    /// The caller is not allowed to do this (locked node, read-only skill, denied approval).
    Denied,
    /// Waited too long (job wait, review wait, external tool call).
    Timeout,
    /// Filesystem / database / network failure.
    Io,
    /// Something we did not expect. A bug.
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::NotFound => "not_found",
            ErrorCode::InvalidArgument => "invalid_argument",
            ErrorCode::Conflict => "conflict",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::Denied => "denied",
            ErrorCode::Timeout => "timeout",
            ErrorCode::Io => "io",
            ErrorCode::Internal => "internal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KaerError {
    pub code: ErrorCode,
    pub message: String,
    /// How to fix it, written for an agent ("use one of: sky, city, moon").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Where in the request the problem is ("ops[3].set.colour").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

pub type Result<T, E = KaerError> = std::result::Result<T, E>;

impl KaerError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), hint: None, at: None }
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unsupported, message)
    }
    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Denied, message)
    }
    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Timeout, message)
    }
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Io, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    /// Prefix the location. `err.at("ops[2]")` on an error at `set.fill` gives `ops[2].set.fill`.
    pub fn at(mut self, at: impl Into<String>) -> Self {
        let at = at.into();
        self.at = Some(match self.at.take() {
            Some(inner) if !inner.is_empty() => {
                if inner.starts_with('[') {
                    format!("{at}{inner}")
                } else {
                    format!("{at}.{inner}")
                }
            }
            _ => at,
        });
        self
    }
    /// One line for agents: `not_found at ops[1].target: no node "skyy" — hint: did you mean "sky"?`
    pub fn to_line(&self) -> String {
        let mut s = String::from(self.code.as_str());
        if let Some(at) = &self.at {
            s.push_str(" at ");
            s.push_str(at);
        }
        s.push_str(": ");
        s.push_str(&self.message);
        if let Some(h) = &self.hint {
            s.push_str(" — hint: ");
            s.push_str(h);
        }
        s
    }
}

impl fmt::Display for KaerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_line())
    }
}

impl std::error::Error for KaerError {}

impl From<serde_json::Error> for KaerError {
    fn from(e: serde_json::Error) -> Self {
        KaerError::invalid(e.to_string())
    }
}

impl From<std::io::Error> for KaerError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::NotFound => KaerError::not_found(e.to_string()),
            std::io::ErrorKind::PermissionDenied => KaerError::denied(e.to_string()),
            _ => KaerError::io(e.to_string()),
        }
    }
}

/// Shorthand: `bail!(invalid, "bad {x}")`.
#[macro_export]
macro_rules! kerr {
    ($ctor:ident, $($arg:tt)*) => { $crate::error::KaerError::$ctor(format!($($arg)*)) };
}
