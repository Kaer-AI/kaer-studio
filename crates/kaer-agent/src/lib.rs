//! Kaer Studio's built-in assistant: model providers and the tool-use loop.
//!
//! The crate is generic: it knows nothing about scenes or the engine. The
//! engine supplies tool specs ([`ToolSpec`]), executes tools
//! ([`ToolExecutor`]), asks the person for approval ([`Approver`]) and
//! forwards [`AgentEvent`]s to the UI.
//!
//! - [`Thread`] / [`Message`] / [`Block`]: the persisted, append-only
//!   transcript. Provider-specific blocks are kept verbatim.
//! - [`Provider`]: one streamed turn. Implementations:
//!   [`AnthropicProvider`] (Messages API), [`OpenAiProvider`]
//!   (OpenAI-compatible Chat Completions) and [`MockProvider`] (scripted /
//!   echo, no network).
//! - [`run`]: the loop. Streams turns, runs tools sequentially with
//!   approval, sends results (with images) back, compacts long threads.
//!
//! API keys are held in [`Secret`] and never appear in `Debug` output, logs
//! or events.

pub mod agent;
pub mod anthropic;
pub mod budget;
pub mod error;
pub mod http;
pub mod mock;
pub mod openai;
pub mod provider;
pub mod schema;
pub mod sse;
pub mod transcript;

pub use agent::{
    run, AgentEvent, Approval, Approver, PendingCall, RunOptions, RunSummary, ToolExecutor, ToolOutput,
};
pub use anthropic::{AnthropicConfig, AnthropicProvider};
pub use error::{AgentError, ErrorKind, Result};
pub use http::{RetryPolicy, Secret};
pub use mock::{MockProvider, MockStep, MockTurn};
pub use openai::{MaxTokensParam, OpenAiConfig, OpenAiProvider};
pub use provider::{AssistantTurn, Effort, InvalidToolInput, Provider, StopReason, StreamEvent, TurnRequest};
pub use transcript::{Block, ImageData, Message, Role, Thread, ToolContent, ToolSpec, Usage};

/// Re-export so callers can build cancellation tokens without a direct
/// `tokio-util` dependency.
pub use tokio_util::sync::CancellationToken;
