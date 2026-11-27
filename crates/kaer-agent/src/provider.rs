//! The provider abstraction: one streamed model turn.

use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::error::Result;
use crate::transcript::{runnable_tool_uses, Block, Message, ToolSpec, Usage};

/// Reasoning effort (`output_config.effort` on Anthropic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// Fastest, least deliberate.
    Low,
    /// Balanced.
    Medium,
    /// Default.
    High,
    /// Extra high.
    #[serde(rename = "xhigh")]
    XHigh,
    /// Maximum.
    Max,
}

impl Effort {
    /// Wire name (`low` … `max`).
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::XHigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// Why a model turn or a run stopped. Serializes as a snake_case string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StopReason {
    /// The model finished its reply.
    EndTurn,
    /// The model wants tools run.
    ToolUse,
    /// The output hit `max_tokens`.
    MaxTokens,
    /// A stop sequence matched.
    StopSequence,
    /// A server-side tool loop paused; the turn is resumed as-is.
    PauseTurn,
    /// The model or a safety classifier declined the request.
    Refusal,
    /// Run level: the step limit was reached.
    MaxSteps,
    /// Run level: cancelled by the person.
    Cancelled,
    /// Run level: an error ended the run.
    Error,
    /// Any other provider value, kept verbatim.
    Other(String),
}

impl StopReason {
    /// Wire name.
    pub fn as_str(&self) -> &str {
        match self {
            StopReason::EndTurn => "end_turn",
            StopReason::ToolUse => "tool_use",
            StopReason::MaxTokens => "max_tokens",
            StopReason::StopSequence => "stop_sequence",
            StopReason::PauseTurn => "pause_turn",
            StopReason::Refusal => "refusal",
            StopReason::MaxSteps => "max_steps",
            StopReason::Cancelled => "cancelled",
            StopReason::Error => "error",
            StopReason::Other(s) => s,
        }
    }

    /// Parses a wire name; unknown values become [`StopReason::Other`].
    pub fn parse(s: &str) -> Self {
        match s {
            "end_turn" => StopReason::EndTurn,
            "tool_use" => StopReason::ToolUse,
            "max_tokens" => StopReason::MaxTokens,
            "stop_sequence" => StopReason::StopSequence,
            "pause_turn" => StopReason::PauseTurn,
            "refusal" => StopReason::Refusal,
            "max_steps" => StopReason::MaxSteps,
            "cancelled" => StopReason::Cancelled,
            "error" => StopReason::Error,
            other => StopReason::Other(other.to_string()),
        }
    }
}

impl fmt::Display for StopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for StopReason {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for StopReason {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(StopReason::parse(&s))
    }
}

/// Everything a provider needs for one turn. Borrowed from the thread so a
/// turn never copies the transcript.
#[derive(Debug, Clone, Copy)]
pub struct TurnRequest<'a> {
    /// Model id.
    pub model: &'a str,
    /// System prompt (frozen per thread). Empty means none.
    pub system: &'a str,
    /// Tool specs (frozen per thread).
    pub tools: &'a [ToolSpec],
    /// Conversation so far.
    pub messages: &'a [Message],
    /// One extra message sent after `messages` without being part of the
    /// thread (used for the compaction prompt).
    pub trailing: Option<&'a Message>,
    /// Output token limit.
    pub max_tokens: u32,
    /// Reasoning effort, when the model supports it.
    pub effort: Option<Effort>,
    /// False forbids tool calls this turn (`tool_choice: none`); tools are
    /// still declared so the cached prefix stays identical.
    pub allow_tools: bool,
}

impl<'a> TurnRequest<'a> {
    /// A request with tools allowed and no trailing message.
    pub fn new(model: &'a str, system: &'a str, tools: &'a [ToolSpec], messages: &'a [Message], max_tokens: u32) -> Self {
        Self {
            model,
            system,
            tools,
            messages,
            trailing: None,
            max_tokens,
            effort: None,
            allow_tools: true,
        }
    }

    /// All messages to send: `messages` then `trailing`.
    pub fn all_messages(&self) -> impl Iterator<Item = &'a Message> + 'a {
        self.messages.iter().chain(self.trailing)
    }

    /// Number of messages [`TurnRequest::all_messages`] yields.
    pub fn message_count(&self) -> usize {
        self.messages.len() + usize::from(self.trailing.is_some())
    }
}

/// A tool call whose input could not be parsed as a JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidToolInput {
    /// The tool-use id.
    pub id: String,
    /// The raw input text the model produced.
    pub raw: String,
    /// Parse error.
    pub error: String,
}

/// One completed assistant turn.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantTurn {
    /// Provider message id, when known.
    pub id: Option<String>,
    /// Model that produced the turn (a fallback model after a fallback).
    pub model: String,
    /// Content blocks, verbatim and in order.
    pub blocks: Vec<Block>,
    /// Why the turn stopped.
    pub stop_reason: StopReason,
    /// Provider stop details (e.g. refusal category); may be absent.
    pub stop_details: Option<Value>,
    /// Token usage of this turn.
    pub usage: Usage,
    /// Tool calls whose input was not valid JSON; their blocks carry `{}`.
    pub invalid_tool_inputs: Vec<InvalidToolInput>,
}

impl AssistantTurn {
    /// Concatenated text blocks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for b in &self.blocks {
            if let Block::Text { text } = b {
                out.push_str(text);
            }
        }
        out
    }

    /// True when the turn has tool calls the loop would run.
    pub fn has_runnable_tool_uses(&self) -> bool {
        runnable_tool_uses(&self.blocks).next().is_some()
    }
}

/// Live progress of a turn, for the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    /// Visible reply text.
    TextDelta(String),
    /// Reasoning text.
    ThinkingDelta(String),
    /// A tool call started streaming.
    ToolUseStart {
        /// Call id.
        id: String,
        /// Tool name.
        name: String,
    },
    /// Everything streamed so far in this turn is superseded (the turn is
    /// being retried). A refusal fallback never sends it: the fallback model
    /// continues from what was streamed.
    Superseded,
    /// A failed attempt is being retried.
    Retrying {
        /// The attempt that failed (1-based).
        attempt: u32,
        /// Wait before the next attempt.
        delay_ms: u64,
        /// Why.
        message: String,
    },
}

/// A model provider.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Provider id (`anthropic`, `openai`, `mock`, …); stored on threads and
    /// on [`Block::Opaque`] blocks it produces.
    fn id(&self) -> &str;

    /// Streams one assistant turn. Emits [`StreamEvent`]s as content arrives
    /// and returns the completed turn. Retries transient failures internally
    /// as long as nothing has been streamed yet. Returns a
    /// [`crate::ErrorKind::Cancelled`] error when `cancel` fires.
    async fn stream_turn(
        &self,
        req: TurnRequest<'_>,
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<AssistantTurn>;

    /// The largest `max_tokens` `model` accepts, when known. The loop retries
    /// a turn cut off at the output limit while writing a tool call with up
    /// to twice the limit, capped by this; `None` retries with the same limit.
    fn max_output_tokens(&self, _model: &str) -> Option<u32> {
        None
    }

    /// The context window of `model` in tokens, when known. The loop then
    /// compacts at 60 % of it at the latest (the share the default
    /// [`crate::RunOptions::context_budget_tokens`] leaves of a 1M window).
    fn context_window(&self, _model: &str) -> Option<u64> {
        None
    }
}

/// Parses a tool input strictly: empty or whitespace means `{}`, otherwise
/// the text must be a JSON object.
pub fn parse_tool_input(raw: &str) -> std::result::Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err("tool input must be a JSON object".to_string()),
        Err(e) => Err(format!("invalid JSON: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stop_reason_round_trip() {
        for s in ["end_turn", "tool_use", "max_tokens", "refusal", "pause_turn", "max_steps", "weird"] {
            let r = StopReason::parse(s);
            assert_eq!(r.as_str(), s);
            let j = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<StopReason>(&j).unwrap(), r);
        }
    }

    #[test]
    fn effort_names() {
        assert_eq!(serde_json::to_value(Effort::XHigh).unwrap(), json!("xhigh"));
        assert_eq!(Effort::Max.as_str(), "max");
    }

    #[test]
    fn tool_input_parsing() {
        assert_eq!(parse_tool_input("").unwrap(), json!({}));
        assert_eq!(parse_tool_input(" {\"a\":1} ").unwrap(), json!({"a": 1}));
        assert!(parse_tool_input("[1]").is_err());
        assert!(parse_tool_input("{\"a\":").is_err());
        assert!(parse_tool_input("{\"a\":1} trailing").is_err());
    }
}
