//! kaer-mcp: the Model Context Protocol for Kaer Studio.
//!
//! - [`protocol`]: JSON-RPC 2.0 + MCP wire types (spec field names).
//! - [`server`]: [`McpServer`] over a [`ToolHandler`] the engine implements;
//!   [`serve_stdio`] and [`McpServer::handle_http`] (Streamable HTTP, plain
//!   JSON responses) are its transports.
//! - [`client`]: [`McpClient`] over stdio, Streamable HTTP and legacy HTTP+SSE.
//! - [`hub`]: [`Hub`], the person's external servers kept connected.
//!
//! This crate is generic: it knows nothing about scenes or the engine.

pub mod client;
pub mod error;
pub mod http;
pub mod hub;
pub mod protocol;
pub mod server;
pub mod sse;
pub mod stdio;

pub use client::{ClientOptions, McpClient, NotificationCallback, StderrCallback, TransportSpec};
pub use error::{McpError, McpResult};
pub use http::{HeaderLookup, HttpReply, SessionStore, AGENT_HEADER, PROTOCOL_VERSION_HEADER, SESSION_HEADER};
pub use hub::{
    parse_import, ConnectionSnapshot, ConnectionSpec, ConnectionState, ConnectionsFile, Hub, HubEvent, HubEventCallback,
    HubOptions,
};
pub use protocol::*;
pub use server::{McpServer, ProgressSink, Session, SessionInfo, ToolHandler};
pub use stdio::serve_stdio;
pub use tokio_util::sync::CancellationToken;
