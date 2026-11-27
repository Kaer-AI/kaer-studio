//! The built-in assistant: `kaer_agent::run` per thread with the engine's tool
//! catalog, streaming `assistant` events, approvals for untrusted external
//! tools, threads persisted in the project database.
//! docs/ARCHITECTURE.md (assistant endpoints, events), docs/ENGINE.md.
//! Phase 2 owner: engine-ext.
//!
//! - `state`: [`AssistantState`] (live threads, approvals, provider override).
//! - `provider`: the model provider from settings + secrets.
//! - `context`: system prompt and the per-turn `<context>` block.
//! - `display`: the display form of a thread (what the app shows).
//! - `store`: threads in the project database.
//! - `run`: send / cancel / approve and the run task (executor, approver, events).
//! - `images`: thumbnails and model-sized images.

use serde::Deserialize;

mod context;
mod display;
pub(crate) mod images;
mod provider;
mod run;
mod state;
mod store;

pub(crate) use state::{shutdown, AssistantState};

/// `POST /api/assistant/send` body.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AssistantSend {
    /// Continue this thread (None = new thread).
    #[serde(default)]
    pub thread: Option<String>,
    /// Project slug (default: the person's focus).
    #[serde(default)]
    pub project: Option<String>,
    /// Scene id the person has open (per-turn context).
    #[serde(default)]
    pub scene: Option<String>,
    /// The person's message.
    pub text: String,
    /// Attached images.
    #[serde(default)]
    pub images: Vec<AssistantImage>,
    /// Ids of nodes the person has selected (per-turn context).
    #[serde(default)]
    pub selection: Vec<String>,
}

/// An image the person attached.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AssistantImage {
    /// `image/png`, `image/jpeg`, `image/webp`, `image/gif`.
    pub mime: String,
    /// Base64 data.
    pub data: String,
}
