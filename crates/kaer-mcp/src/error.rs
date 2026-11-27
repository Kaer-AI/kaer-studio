//! The client / hub error type.

use crate::protocol::JsonRpcError;
use std::fmt;
use std::time::Duration;

/// Everything that can go wrong talking to an MCP server. `Display` gives a
/// one-line message followed by a hint when there is one.
#[derive(Clone, Debug, PartialEq)]
pub enum McpError {
    /// The stdio command could not be found.
    CommandNotFound {
        /// The command as configured.
        command: String,
    },
    /// The stdio command could not be started for another reason.
    Spawn {
        /// The command as configured.
        command: String,
        /// OS error text.
        message: String,
    },
    /// The server process exited (or closed stdout).
    Exited {
        /// Exit code, when the process exited normally.
        code: Option<i32>,
        /// The last lines it wrote to stderr.
        stderr_tail: Vec<String>,
    },
    /// The server answered with an HTTP error status.
    Http {
        /// Status code.
        status: u16,
        /// Start of the response body.
        message: String,
    },
    /// The HTTP session is unknown to the server (expired or restarted).
    SessionExpired,
    /// Network-level failure (connect refused, DNS, TLS, broken stream).
    Network {
        /// The URL.
        url: String,
        /// Error text.
        message: String,
    },
    /// No answer in time.
    Timeout {
        /// The request method.
        method: String,
        /// How long we waited.
        after: Duration,
    },
    /// The server answered with a JSON-RPC error.
    Rpc(JsonRpcError),
    /// The server broke the protocol (bad JSON, unsupported version, …).
    Protocol(String),
    /// Invalid configuration (connection spec, import text).
    Config(String),
    /// The client was closed.
    Closed,
    /// Hub: no connection with this id.
    UnknownConnection(String),
    /// Hub: the connection is not ready.
    NotReady {
        /// Connection id.
        id: String,
        /// Its current state, in words.
        state: String,
    },
}

impl McpError {
    /// A hint telling the person what to do, when there is one.
    pub fn hint(&self) -> Option<String> {
        Some(match self {
            McpError::CommandNotFound { .. } => "install it or use the absolute path of the program; apps started from \
                the desktop may not see your shell's PATH"
                .into(),
            McpError::Spawn { .. } => "check the command, its permissions and the working directory".into(),
            McpError::Exited { .. } => "see the server's error output; check its arguments and environment".into(),
            McpError::Http { status: 401 | 403, .. } => "check the connection's headers / token".into(),
            McpError::Http { status: 404 | 405, .. } => "check the URL (the MCP endpoint path, e.g. /mcp)".into(),
            McpError::Http { .. } => "the server rejected the request; see its logs".into(),
            McpError::SessionExpired => "reconnect to start a new session".into(),
            McpError::Network { .. } => "is the server running and the URL correct?".into(),
            McpError::Timeout { .. } => "the server is slow or stuck; try again or raise the timeout".into(),
            McpError::Closed => "reconnect".into(),
            McpError::UnknownConnection(_) => "list connections to see the valid ids".into(),
            McpError::NotReady { .. } => "enable the connection or wait until it is ready".into(),
            McpError::Rpc(_) | McpError::Protocol(_) | McpError::Config(_) => return None,
        })
    }

    /// True when retrying without a configuration change cannot help.
    pub fn is_permanent(&self) -> bool {
        matches!(
            self,
            McpError::CommandNotFound { .. } | McpError::Config(_) | McpError::Http { status: 401 | 403, .. }
        )
    }

    fn message(&self) -> String {
        match self {
            McpError::CommandNotFound { command } => format!("command not found: {command}"),
            McpError::Spawn { command, message } => format!("could not start {command}: {message}"),
            McpError::Exited { code, stderr_tail } => {
                let mut s = match code {
                    Some(c) => format!("server exited with code {c}"),
                    None => "server exited".to_string(),
                };
                if !stderr_tail.is_empty() {
                    let start = stderr_tail.len().saturating_sub(5);
                    s.push_str(": ");
                    s.push_str(&stderr_tail[start..].join(" | "));
                }
                s
            }
            McpError::Http { status, message } => {
                if message.is_empty() {
                    format!("HTTP {status}")
                } else {
                    format!("HTTP {status}: {message}")
                }
            }
            McpError::SessionExpired => "the server no longer knows this session".into(),
            McpError::Network { url, message } => format!("cannot reach {url}: {message}"),
            McpError::Timeout { method, after } => format!("{method} timed out after {}s", after.as_secs_f64()),
            McpError::Rpc(e) => format!("server error {}: {}", e.code, e.message),
            McpError::Protocol(m) => format!("protocol error: {m}"),
            McpError::Config(m) => format!("invalid configuration: {m}"),
            McpError::Closed => "connection closed".into(),
            McpError::UnknownConnection(id) => format!("unknown connection: {id}"),
            McpError::NotReady { id, state } => format!("connection {id} is not ready ({state})"),
        }
    }
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())?;
        if let Some(h) = self.hint() {
            write!(f, " — hint: {h}")?;
        }
        Ok(())
    }
}

impl std::error::Error for McpError {}

impl From<JsonRpcError> for McpError {
    fn from(e: JsonRpcError) -> Self {
        McpError::Rpc(e)
    }
}

/// Result alias for client and hub operations.
pub type McpResult<T> = Result<T, McpError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_and_hints() {
        let e = McpError::Exited { code: Some(3), stderr_tail: vec!["boom".into()] };
        assert_eq!(e.to_string(), "server exited with code 3: boom — hint: see the server's error output; check its arguments and environment");
        let e = McpError::Http { status: 401, message: "nope".into() };
        assert!(e.to_string().contains("check the connection's headers / token"));
        assert!(e.is_permanent());
        let e = McpError::Timeout { method: "tools/call".into(), after: Duration::from_secs(120) };
        assert!(e.to_string().starts_with("tools/call timed out after 120s"));
        assert!(McpError::CommandNotFound { command: "x".into() }.to_string().contains("command not found: x"));
    }
}
