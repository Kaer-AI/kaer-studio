//! The engine as an MCP server: each MCP session is an agent session; tools
//! are the catalog; results map to `CallToolResult`.

use crate::caller::{Caller, CallerKind};
use crate::catalog;
use crate::engine::{CallOptions, Engine, ProgressFn, VERSION};
use crate::output::ToolOutput;
use async_trait::async_trait;
use kaer_mcp::{CallToolResult, CancellationToken, Content, Implementation, McpServer, ProgressSink, SessionInfo, Tool, ToolHandler};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// What agents read first (`initialize` → `instructions`).
pub const INSTRUCTIONS: &str = "Kaer Studio is a creative studio you drive with tools: paintings, illustrations, \
storyboards and animated anime shots. Work happens in projects (folders) made of scenes (stills and timed shots) \
holding a tree of nodes, keyframe tracks and a camera.\n\
- New here? Call guide {} once, and skills {\"action\":\"list\"} for craft guides (painting, line art, character design, \
animation timing, anime production).\n\
- Look before and after you change things: read gives a compact outline with ids and bounds; render returns an image \
(render small and often; frames:[…] gives a contact sheet; grid:true shows coordinates).\n\
- Batch: edit, draw, paint and animate take arrays; one call is one undo step. Pass expect_rev from your last read when \
others may be editing.\n\
- The person watches the app live and may edit too. Ask for their opinion with review {\"action\":\"request\"}.\n\
- Errors read `code at where: message — hint: …`; follow the hint.";

/// [`ToolHandler`] over the engine.
pub struct McpBridge {
    engine: Arc<Engine>,
    sessions: Mutex<HashMap<String, Caller>>,
}

impl McpBridge {
    /// A bridge for `engine`.
    pub fn new(engine: Arc<Engine>) -> McpBridge {
        McpBridge { engine, sessions: Mutex::new(HashMap::new()) }
    }

    /// The engine session for an MCP session (created on first use).
    fn caller_for(&self, s: &SessionInfo) -> Caller {
        if let Some(c) = self.sessions.lock().get(&s.id) {
            return c.clone();
        }
        let raw = s.agent_name.clone().or_else(|| s.client_name.clone()).unwrap_or_else(|| "Agent".to_string());
        let client = s.client_name.as_ref().map(|n| match &s.client_version {
            Some(v) if !v.is_empty() => format!("{n} {v}"),
            _ => n.clone(),
        });
        let caller = self.engine.open_session(&display_name(&raw), CallerKind::Agent, client);
        let mut g = self.sessions.lock();
        // A concurrent first call may have won the race: keep one session.
        if let Some(existing) = g.get(&s.id) {
            let existing = existing.clone();
            drop(g);
            self.engine.end_session(&caller.session);
            return existing;
        }
        g.insert(s.id.clone(), caller.clone());
        caller
    }
}

fn mcp_tools() -> &'static Vec<Tool> {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        catalog::catalog()
            .iter()
            .filter_map(|d| match serde_json::from_value::<Tool>(d.mcp()) {
                Ok(t) => Some(t),
                Err(e) => {
                    tracing::error!(tool = %d.name, error = %e, "catalog entry is not a valid MCP tool");
                    None
                }
            })
            .collect()
    })
}

#[async_trait]
impl ToolHandler for McpBridge {
    async fn list_tools(&self, _session: &SessionInfo) -> Vec<Tool> {
        mcp_tools().clone()
    }

    async fn call_tool(&self, session: &SessionInfo, name: &str, args: Value, progress: ProgressSink, cancel: CancellationToken) -> CallToolResult {
        let caller = self.caller_for(session);
        let progress: Option<ProgressFn> = if progress.is_active() {
            let p = Arc::new(progress);
            Some(Arc::new(move |f: f64, m: &str| p.report(f, Some(1.0), Some(m))))
        } else {
            None
        };
        let out = self.engine.call_with(&caller, name, args, CallOptions { cancel, progress }).await;
        to_mcp(&out)
    }

    fn instructions(&self) -> Option<String> {
        Some(INSTRUCTIONS.to_string())
    }

    async fn has_tool(&self, _session: &SessionInfo, name: &str) -> bool {
        catalog::tool(name).is_some()
    }

    async fn on_initialized(&self, session: &SessionInfo) {
        let _ = self.caller_for(session);
    }

    fn on_session_end(&self, session: &SessionInfo) {
        let caller = self.sessions.lock().remove(&session.id);
        if let Some(c) = caller {
            self.engine.end_session(&c.session);
        }
    }
}

/// Map a tool output to an MCP result: text first, then images; structured data
/// (always an object: non-object data is wrapped as `{"result": …}`).
pub fn to_mcp(out: &ToolOutput) -> CallToolResult {
    let mut r = if out.is_error() { CallToolResult::error(out.text.clone()) } else { CallToolResult::text(out.text.clone()) };
    for img in &out.images {
        r = r.with_content(Content::image(img.base64(), img.mime.clone()));
    }
    if !out.is_error() && !out.data.is_null() {
        let data = if out.data.is_object() { out.data.clone() } else { json!({ "result": out.data }) };
        r = r.with_structured(data);
    }
    r
}

/// `claude-code` → `Claude Code`; keeps names that already have capitals.
pub fn display_name(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return "Agent".to_string();
    }
    if raw.chars().any(|c| c.is_uppercase()) {
        return raw.chars().take(40).collect();
    }
    let words: Vec<String> = raw
        .split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect();
    let s = words.join(" ");
    s.chars().take(40).collect()
}

impl Engine {
    /// An MCP server over this engine (HTTP sessions via its `SessionStore`,
    /// stdio via `kaer_mcp::serve_stdio`).
    pub fn mcp_server(self: &Arc<Self>) -> Arc<McpServer> {
        let info: Implementation = serde_json::from_value(json!({ "name": "kaer-studio", "title": "Kaer Studio", "version": VERSION }))
            .unwrap_or_else(|_| default_impl());
        Arc::new(McpServer::new(info, Arc::new(McpBridge::new(self.clone()))))
    }
}

fn default_impl() -> Implementation {
    serde_json::from_value(json!({ "name": "kaer-studio", "version": VERSION })).expect("static implementation info")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(display_name("claude-code"), "Claude Code");
        assert_eq!(display_name("Cursor"), "Cursor");
        assert_eq!(display_name(""), "Agent");
    }

    #[test]
    fn catalog_maps_to_mcp_tools() {
        assert_eq!(mcp_tools().len(), catalog::TOOL_NAMES.len());
    }

    #[test]
    fn output_mapping() {
        let ok = ToolOutput::json("done", json!([1, 2])).with_image(crate::output::ImageOut::png(vec![1, 2, 3]));
        let r = to_mcp(&ok);
        assert!(!r.is_error());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["structuredContent"], json!({"result": [1, 2]}));
        assert_eq!(v["content"][1]["type"], "image");
        let err = to_mcp(&ToolOutput::error(kaer_core::KaerError::not_found("x")));
        assert!(err.is_error());
    }
}
