//! # kaer-engine
//!
//! The application layer of Kaer Studio. Every surface — MCP agents, the CLI,
//! the built-in assistant and the app UI — calls the same entry point,
//! [`Engine::call`], with the same tool catalog. See docs/ENGINE.md.
//!
//! - [`engine`]: the [`Engine`], call dispatch, project/scene resolution, settings.
//! - [`commit`]: the commit pipeline, undo and redo.
//! - [`caller`], [`sessions`]: who is calling; presence and per-session context.
//! - [`events`]: the event stream the UI listens to.
//! - [`views`]: stage SVG + geometry, frames, thumbnails and other UI reads.
//! - [`assistant`]: the built-in assistant.
//! - [`mcp`]: the engine as an MCP server.
//! - [`catalog`], [`guide`], [`presets`], [`shapes`], [`svg_import`]: pure
//!   building blocks (tool schemas, docs, animation presets, generated shapes,
//!   SVG import).

pub mod args;
pub mod assistant;
pub mod caller;
pub mod catalog;
pub mod commit;
pub mod engine;
pub mod events;
pub(crate) mod framing;
pub mod guide;
pub(crate) mod media;
pub mod mcp;
pub mod output;
mod pathdata;
pub mod presets;
pub mod projects;
pub mod sessions;
pub mod shapes;
pub mod svg_import;
pub(crate) mod tools;
pub mod views;

pub use args::Args;
pub use assistant::{AssistantImage, AssistantSend};
pub use caller::{Caller, CallerKind, SessionId, PERSON_NAME, PERSON_SESSION};
pub use commit::{Change, Committed};
pub use engine::{is_person_action, CallOptions, Ctx, Engine, EngineOptions, Focus, ProgressFn, PERSON_ACTIONS, VERSION};
pub use events::{Event, EventBus};
pub use output::{ImageOut, ToolOutput};
pub use projects::{ProjectAssets, ProjectState, SceneSlot};
pub use sessions::{Session, SessionState, Sessions};
