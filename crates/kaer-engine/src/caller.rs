//! Who is calling a tool: the person in the app, an MCP agent, the built-in
//! assistant or a one-shot CLI call. See docs/ENGINE.md (Callers and sessions).

use serde::{Deserialize, Serialize};

/// Session id. The person's session is always [`PERSON_SESSION`].
pub type SessionId = String;

/// The person's fixed session id.
pub const PERSON_SESSION: &str = "person";

/// The person's author name in history and activity.
pub const PERSON_NAME: &str = "You";

/// What kind of caller a session belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerKind {
    /// The person, through the app UI (`POST /api/call/:tool`).
    Person,
    /// An MCP agent (one per MCP session).
    Agent,
    /// The built-in assistant (one session per thread).
    Assistant,
    /// `kaer-studio call` (one-shot).
    Cli,
}

impl CallerKind {
    /// Stable lowercase name (`person`, `agent`, `assistant`, `cli`), stored as
    /// the txn's `author_kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            CallerKind::Person => "person",
            CallerKind::Agent => "agent",
            CallerKind::Assistant => "assistant",
            CallerKind::Cli => "cli",
        }
    }
}

/// The identity a tool call runs as. Cheap to clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// Session id (presence, context, per-session undo).
    pub session: SessionId,
    /// Author name shown in history and activity ("You", "Claude Code").
    pub name: String,
    /// Kind of caller.
    pub kind: CallerKind,
}

impl Caller {
    /// The person using the app.
    pub fn person() -> Caller {
        Caller { session: PERSON_SESSION.to_string(), name: PERSON_NAME.to_string(), kind: CallerKind::Person }
    }

    /// True for the person (person-only actions are allowed).
    pub fn is_person(&self) -> bool {
        self.kind == CallerKind::Person
    }

    /// `Err(denied)` unless the caller is the person. `what` names the action
    /// ("deleting projects").
    pub fn require_person(&self, what: &str) -> kaer_core::Result<()> {
        if self.is_person() {
            Ok(())
        } else {
            Err(kaer_core::KaerError::denied(format!("only the person can do this: {what}"))
                .with_hint("ask the person to do it in the Kaer Studio app"))
        }
    }
}
