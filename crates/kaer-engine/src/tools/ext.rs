//! `ext` tool and the person's external MCP servers (kaer_mcp::Hub).
//! docs/TOOLS.md (ext), docs/ENGINE.md (External tools and the assistant).
//! Phase 2 owner: engine-ext.
//!
//! - `state`: [`ExtState`] (the hub, `connections.json`, events, PATH for
//!   stdio servers launched from a desktop app).
//! - `agent`: the agent actions `servers`, `tools`, `describe`, `call`.
//! - `person`: the person-only actions (add, update, remove, enable, disable,
//!   restart, import, trust, untrust, log).
//! - `result`: mapping an MCP tool result to a tool output (assets, place).

mod agent;
mod path;
mod person;
mod result;
mod state;

pub(crate) use agent::run;
pub(crate) use state::{shutdown, snapshot, start, ExtState};
