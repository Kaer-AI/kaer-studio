//! Engine events, broadcast to every WebSocket client (`/events`) and to
//! in-process listeners. JSON shape: one object per event with a `type` field,
//! exactly as listed in docs/ARCHITECTURE.md (Events).

use serde::Serialize;
use serde_json::{Map, Value};
use tokio::sync::broadcast;

/// Broadcast capacity; slow listeners that fall further behind get `resync`.
pub const EVENT_CAPACITY: usize = 1024;

/// One engine event.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type")]
pub enum Event {
    /// First message on a new WebSocket.
    #[serde(rename = "hello")]
    Hello { version: String, session: String },

    /// A scene committed a new revision.
    #[serde(rename = "scene.changed")]
    SceneChanged {
        project: String,
        scene: String,
        rev: u64,
        /// Author name ("You", "Claude Code").
        author: String,
        /// Author kind (`person`, `agent`, `assistant`, `cli`).
        kind: String,
        /// Session id of the author.
        session: String,
        /// The author's colour (agents; `null` for the person).
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        /// One-line summary of the change.
        summary: String,
        /// Frame-space point where the change happened (agent cursors glide there).
        #[serde(skip_serializing_if = "Option::is_none")]
        focus: Option<[f64; 2]>,
        /// Node ids created or changed (the UI flashes them).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        nodes: Vec<String>,
        /// History id of the change.
        #[serde(skip_serializing_if = "Option::is_none")]
        txn: Option<i64>,
    },

    /// Scenes added, removed, reordered or renamed.
    #[serde(rename = "scene.list")]
    SceneList { project: String },

    /// Project meta, palettes, film or library changed.
    #[serde(rename = "project.changed")]
    ProjectChanged { project: String },

    /// Projects created, renamed or deleted.
    #[serde(rename = "projects.changed")]
    ProjectsChanged {},

    /// An export job changed state or progress.
    #[serde(rename = "job")]
    Job(kaer_export::JobInfo),

    /// A review was requested or decided.
    #[serde(rename = "review")]
    Review { project: String, id: String, status: String },

    /// A comment was added, resolved or deleted.
    #[serde(rename = "comment")]
    Comment { project: String, scene: String, id: String },

    /// Presence: a session joined, became active or idle, or left.
    #[serde(rename = "session")]
    Session {
        id: String,
        name: String,
        kind: String,
        state: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        activity: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scene: Option<String>,
        /// The assistant thread (assistant sessions only).
        #[serde(skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
    },

    /// Built-in assistant stream: `{thread, event: text|thinking|tool_call|tool_result|approval|usage|superseded|done|error, …}`.
    #[serde(rename = "assistant")]
    Assistant {
        thread: String,
        event: String,
        #[serde(flatten)]
        data: Map<String, Value>,
    },

    /// Skills were added, changed, enabled or removed.
    #[serde(rename = "skills.changed")]
    SkillsChanged {},

    /// An external MCP connection changed state or tools.
    #[serde(rename = "connections")]
    Connections {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        state: Value,
    },

    /// An agent asks the UI to look somewhere (or the person's focus moved).
    #[serde(rename = "focus")]
    Focus {
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scene: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        frame: Option<u32>,
        by: String,
    },

    /// Settings changed (theme, assistant, server).
    #[serde(rename = "settings.changed")]
    SettingsChanged {},

    /// The listener lagged and missed events: refetch state.
    #[serde(rename = "resync")]
    Resync {},
}

impl Event {
    /// The JSON text sent over the WebSocket.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"type\":\"resync\"}".to_string())
    }
}

/// Fan-out of engine events. Sending never blocks and never fails (no listeners is fine).
#[derive(Clone, Debug)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    /// A bus with [`EVENT_CAPACITY`].
    pub fn new() -> EventBus {
        let (tx, _rx) = broadcast::channel(EVENT_CAPACITY);
        EventBus { tx }
    }

    /// Broadcast an event.
    pub fn emit(&self, event: Event) {
        let _ = self.tx.send(event);
    }

    /// A new listener (receives events emitted from now on). On
    /// `RecvError::Lagged` send the client [`Event::Resync`].
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}
