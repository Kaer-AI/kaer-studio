//! Mock provider: scripted turns for tests and the offline demo, plus an
//! echo mode. No network.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{AgentError, Result};
use crate::http::sleep_or_cancel;
use crate::provider::{
    parse_tool_input, AssistantTurn, Effort, InvalidToolInput, Provider, StopReason, StreamEvent, TurnRequest,
};
use crate::transcript::{Block, Message, Role, Usage};

/// Provider id of [`MockProvider`].
pub const PROVIDER_ID: &str = "mock";

/// One scripted action within a mock turn.
#[derive(Debug, Clone, PartialEq)]
pub enum MockStep {
    /// Stream text (consecutive text steps join into one block).
    Text(String),
    /// Stream a thinking block (signature `mock-signature`).
    Thinking(String),
    /// A tool call with a parsed input.
    ToolCall {
        /// Tool name.
        name: String,
        /// Input object.
        input: Value,
    },
    /// A tool call whose input is raw text, parsed strictly like a real
    /// provider would (use it to exercise the invalid-JSON path).
    RawToolCall {
        /// Tool name.
        name: String,
        /// Raw input text.
        raw: String,
    },
    /// Wait (cancellable).
    Delay(Duration),
    /// Fail the turn with this error.
    Fail(AgentError),
}

/// A scripted assistant turn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MockTurn {
    /// Steps in order.
    pub steps: Vec<MockStep>,
    /// Stop reason; default `tool_use` when the turn has tool calls, else `end_turn`.
    pub stop_reason: Option<StopReason>,
    /// Stop details to report.
    pub stop_details: Option<Value>,
    /// Usage to report.
    pub usage: Usage,
}

impl MockTurn {
    /// A turn with the given steps.
    pub fn new(steps: Vec<MockStep>) -> Self {
        Self {
            steps,
            ..Self::default()
        }
    }

    /// A text-only turn.
    pub fn text(text: impl Into<String>) -> Self {
        Self::new(vec![MockStep::Text(text.into())])
    }

    /// A turn with one tool call.
    pub fn tool(name: impl Into<String>, input: Value) -> Self {
        Self::new(vec![MockStep::ToolCall {
            name: name.into(),
            input,
        }])
    }

    /// Appends a step.
    pub fn then(mut self, step: MockStep) -> Self {
        self.steps.push(step);
        self
    }

    /// Overrides the stop reason.
    pub fn with_stop(mut self, reason: StopReason) -> Self {
        self.stop_reason = Some(reason);
        self
    }

    /// Sets stop details.
    pub fn with_stop_details(mut self, details: Value) -> Self {
        self.stop_details = Some(details);
        self
    }

    /// Sets the reported usage.
    pub fn with_usage(mut self, usage: Usage) -> Self {
        self.usage = usage;
        self
    }
}

/// What the mock was asked, for assertions.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedRequest {
    /// Model id.
    pub model: String,
    /// System prompt.
    pub system: String,
    /// Declared tool names.
    pub tool_names: Vec<String>,
    /// Whether tool calls were allowed.
    pub allow_tools: bool,
    /// Output limit.
    pub max_tokens: u32,
    /// Effort.
    pub effort: Option<Effort>,
    /// All messages sent (including a trailing message).
    pub messages: Vec<Message>,
}

/// What the mock does once its script runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    /// A short notice.
    Notice,
    /// Echo the last user text.
    Echo,
    /// The offline demo: a real read → render tool loop, then a note on
    /// connecting a model.
    Demo,
}

/// Scripted / echo / demo provider.
#[derive(Debug)]
pub struct MockProvider {
    id: String,
    script: Mutex<VecDeque<MockTurn>>,
    fallback: Fallback,
    next_id: AtomicU64,
    recorded: Mutex<Vec<RecordedRequest>>,
    max_output: Option<u32>,
    window: Option<u64>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MockProvider {
    /// Plays `turns` in order; afterwards answers with a short notice.
    pub fn scripted(turns: impl IntoIterator<Item = MockTurn>) -> Self {
        Self {
            id: PROVIDER_ID.to_string(),
            script: Mutex::new(turns.into_iter().collect()),
            fallback: Fallback::Notice,
            next_id: AtomicU64::new(1),
            recorded: Mutex::new(Vec::new()),
            max_output: None,
            window: None,
        }
    }

    /// Echoes the last user text (after any scripted turns run out).
    pub fn echo() -> Self {
        let mut p = Self::scripted(Vec::new());
        p.fallback = Fallback::Echo;
        p
    }

    /// The offline demo shown when no model is connected: for each request it
    /// reads the scene, renders it (real tool calls, so the person sees how a
    /// turn works) and then explains how to connect a provider.
    pub fn demo() -> Self {
        let mut p = Self::scripted(Vec::new());
        p.fallback = Fallback::Demo;
        p
    }

    /// Changes the provider id.
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Reports `tokens` as every model's output limit
    /// ([`Provider::max_output_tokens`]).
    pub fn with_max_output_tokens(mut self, tokens: u32) -> Self {
        self.max_output = Some(tokens);
        self
    }

    /// Reports `tokens` as every model's context window
    /// ([`Provider::context_window`]).
    pub fn with_context_window(mut self, tokens: u64) -> Self {
        self.window = Some(tokens);
        self
    }

    /// Queues another turn.
    pub fn push(&self, turn: MockTurn) {
        lock(&self.script).push_back(turn);
    }

    /// Scripted turns not yet played.
    pub fn remaining(&self) -> usize {
        lock(&self.script).len()
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        lock(&self.recorded).clone()
    }

    fn record(&self, req: &TurnRequest<'_>) {
        lock(&self.recorded).push(RecordedRequest {
            model: req.model.to_string(),
            system: req.system.to_string(),
            tool_names: req.tools.iter().map(|t| t.name.clone()).collect(),
            allow_tools: req.allow_tools,
            max_tokens: req.max_tokens,
            effort: req.effort,
            messages: req.all_messages().cloned().collect(),
        });
    }

    fn next_turn(&self, req: &TurnRequest<'_>) -> MockTurn {
        if let Some(turn) = lock(&self.script).pop_front() {
            return turn;
        }
        match self.fallback {
            Fallback::Echo => MockTurn::text(echo_text(req)),
            Fallback::Demo => demo_turn(req),
            Fallback::Notice => MockTurn::text("(The mock script has no more turns.)"),
        }
    }

    fn new_id(&self, prefix: &str) -> String {
        format!("{prefix}{}", self.next_id.fetch_add(1, Ordering::Relaxed))
    }
}

/// The person's words in a user message, without the context block the
/// studio appends (`<context>…</context>`).
fn request_text(m: &Message) -> String {
    let text = m.text();
    let cut = text.find("<context>").unwrap_or(text.len());
    text[..cut].trim().to_string()
}

/// The next step of the offline demo, decided from the conversation so far:
/// a fresh request → `read`; after `read` → `render`; after `render` → the
/// closing note. Each request starts the loop again.
fn demo_turn(req: &TurnRequest<'_>) -> MockTurn {
    let messages: Vec<&Message> = req.all_messages().collect();
    let last_call = messages
        .iter()
        .rev()
        .take_while(|m| m.role != Role::User || request_text(m).is_empty())
        .filter(|m| m.role == Role::Assistant)
        .find_map(|m| {
            m.content.iter().rev().find_map(|b| match b {
                Block::ToolUse { name, .. } => Some(name.as_str()),
                _ => None,
            })
        });
    let asked = messages
        .iter()
        .rev()
        .find(|m| m.role == Role::User && !request_text(m).is_empty())
        .map(|m| request_text(m))
        .unwrap_or_default();
    let can = |tool: &str| req.allow_tools && req.tools.iter().any(|t| t.name == tool);
    match last_call {
        None if can("read") => MockTurn::text(
            "This is the offline demo: no model is connected, so I can't plan changes yet. \
             Here is what a turn looks like. First I look at the scene:",
        )
        .then(MockStep::ToolCall {
            name: "read".to_string(),
            input: json!({ "depth": 1 }),
        }),
        Some("read") if can("render") => MockTurn::text("Then I render it to see the result:").then(MockStep::ToolCall {
            name: "render".to_string(),
            input: json!({ "size": 512 }),
        }),
        _ => {
            let request = if asked.is_empty() {
                String::new()
            } else {
                format!(" With a model connected I would now work on \u{201c}{asked}\u{201d}: batched edits, paint passes or animation presets, then another render to check.")
            };
            MockTurn::text(format!(
                "That is the loop every agent here follows: read, change, render, repeat.{request} \
                 Add an Anthropic or OpenAI-compatible key in Settings → Assistant to make real changes."
            ))
        }
    }
}

fn echo_text(req: &TurnRequest<'_>) -> String {
    let last_user = req
        .trailing
        .filter(|m| m.role == Role::User)
        .or_else(|| req.messages.iter().rev().find(|m| m.role == Role::User));
    let Some(m) = last_user else {
        return "Echo: (nothing to echo)".to_string();
    };
    let results = m
        .content
        .iter()
        .filter(|b| matches!(b, Block::ToolResult { .. }))
        .count();
    let text = m.text();
    if !text.is_empty() {
        format!("Echo: {text}")
    } else if results > 0 {
        format!("Received {results} tool result(s).")
    } else {
        "Echo: (no text)".to_string()
    }
}

#[async_trait]
impl Provider for MockProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn max_output_tokens(&self, _model: &str) -> Option<u32> {
        self.max_output
    }

    fn context_window(&self, _model: &str) -> Option<u64> {
        self.window
    }

    async fn stream_turn(
        &self,
        req: TurnRequest<'_>,
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<AssistantTurn> {
        self.record(&req);
        let turn = self.next_turn(&req);
        let mut blocks: Vec<Block> = Vec::new();
        let mut invalid = Vec::new();
        for step in turn.steps {
            if cancel.is_cancelled() {
                return Err(AgentError::cancelled());
            }
            match step {
                MockStep::Text(t) => {
                    events(StreamEvent::TextDelta(t.clone()));
                    match blocks.last_mut() {
                        Some(Block::Text { text }) => text.push_str(&t),
                        _ => blocks.push(Block::Text { text: t }),
                    }
                }
                MockStep::Thinking(t) => {
                    events(StreamEvent::ThinkingDelta(t.clone()));
                    blocks.push(Block::Thinking {
                        thinking: t,
                        signature: "mock-signature".to_string(),
                    });
                }
                MockStep::ToolCall { name, input } => {
                    let id = self.new_id("toolu_mock_");
                    events(StreamEvent::ToolUseStart {
                        id: id.clone(),
                        name: name.clone(),
                    });
                    blocks.push(Block::ToolUse { id, name, input });
                }
                MockStep::RawToolCall { name, raw } => {
                    let id = self.new_id("toolu_mock_");
                    events(StreamEvent::ToolUseStart {
                        id: id.clone(),
                        name: name.clone(),
                    });
                    let input = parse_tool_input(&raw).unwrap_or_else(|error| {
                        invalid.push(InvalidToolInput {
                            id: id.clone(),
                            raw,
                            error,
                        });
                        json!({})
                    });
                    blocks.push(Block::ToolUse { id, name, input });
                }
                MockStep::Delay(d) => sleep_or_cancel(d, &cancel).await?,
                MockStep::Fail(e) => return Err(e),
            }
        }
        let has_tools = blocks.iter().any(|b| matches!(b, Block::ToolUse { .. }));
        let stop_reason = turn.stop_reason.unwrap_or(if has_tools {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        });
        Ok(AssistantTurn {
            id: Some(self.new_id("mock_msg_")),
            model: req.model.to_string(),
            blocks,
            stop_reason,
            stop_details: turn.stop_details,
            usage: turn.usage,
            invalid_tool_inputs: invalid,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scripted_then_exhausted() {
        let p = MockProvider::scripted([MockTurn::text("a").then(MockStep::Text("b".into())), MockTurn::tool("edit", json!({"x": 1}))]);
        let msgs = vec![Message::user_text("hi")];
        let req = TurnRequest::new("m", "", &[], &msgs, 10);
        let noop = |_e: StreamEvent| {};
        let t1 = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(t1.blocks, vec![Block::text("ab")]);
        assert_eq!(t1.stop_reason, StopReason::EndTurn);
        let t2 = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(t2.stop_reason, StopReason::ToolUse);
        let t3 = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
        assert!(t3.text().contains("no more turns"));
        assert_eq!(p.requests().len(), 3);
        assert_eq!(p.remaining(), 0);
    }

    #[tokio::test]
    async fn echo_mode_and_raw_tool_calls() {
        let p = MockProvider::echo();
        p.push(MockTurn::new(vec![MockStep::RawToolCall {
            name: "edit".into(),
            raw: "{bad".into(),
        }]));
        let msgs = vec![Message::user_text("hello")];
        let req = TurnRequest::new("m", "", &[], &msgs, 10);
        let noop = |_e: StreamEvent| {};
        let t = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(t.invalid_tool_inputs.len(), 1);
        let t = p.stream_turn(req, &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(t.text(), "Echo: hello");
    }

    #[tokio::test]
    async fn demo_reads_renders_then_explains() {
        let p = MockProvider::demo();
        let tools = [
            crate::transcript::ToolSpec::new("read", "", json!({"type": "object"})),
            crate::transcript::ToolSpec::new("render", "", json!({"type": "object"})),
        ];
        let noop = |_e: StreamEvent| {};
        let call_of = |t: &AssistantTurn| {
            t.blocks.iter().find_map(|b| match b {
                Block::ToolUse { name, .. } => Some(name.clone()),
                _ => None,
            })
        };
        let result = |id: &str| {
            Message::user(vec![Block::ToolResult {
                tool_use_id: id.into(),
                content: vec![crate::transcript::ToolContent::Text { text: "ok".into() }],
                is_error: false,
            }])
        };

        let mut msgs = vec![Message::user_text("Warm up the sky\n\n<context> scene shot-01 </context>")];
        let t1 = p.stream_turn(TurnRequest::new("m", "", &tools, &msgs, 10), &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(call_of(&t1).as_deref(), Some("read"));
        assert!(t1.text().contains("offline demo"));

        msgs.push(Message::assistant(t1.blocks.clone()));
        msgs.push(result("toolu_mock_1"));
        let t2 = p.stream_turn(TurnRequest::new("m", "", &tools, &msgs, 10), &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(call_of(&t2).as_deref(), Some("render"));

        msgs.push(Message::assistant(t2.blocks.clone()));
        msgs.push(result("toolu_mock_3"));
        let t3 = p.stream_turn(TurnRequest::new("m", "", &tools, &msgs, 10), &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(t3.stop_reason, StopReason::EndTurn);
        assert!(t3.text().contains("\u{201c}Warm up the sky\u{201d}"), "{}", t3.text());
        assert!(!t3.text().contains("<context>"));

        // A new request starts the loop again.
        msgs.push(Message::assistant(t3.blocks.clone()));
        msgs.push(Message::user_text("Now add petals"));
        let t4 = p.stream_turn(TurnRequest::new("m", "", &tools, &msgs, 10), &noop, CancellationToken::new()).await.unwrap();
        assert_eq!(call_of(&t4).as_deref(), Some("read"));

        // Without tools it only explains.
        let lone = vec![Message::user_text("hi")];
        let t5 = p.stream_turn(TurnRequest::new("m", "", &[], &lone, 10), &noop, CancellationToken::new()).await.unwrap();
        assert!(call_of(&t5).is_none());
        assert!(t5.text().contains("Settings"));
    }

    #[tokio::test]
    async fn delay_is_cancellable() {
        let p = MockProvider::scripted([MockTurn::new(vec![MockStep::Delay(Duration::from_secs(30))])]);
        let msgs = vec![Message::user_text("hello")];
        let req = TurnRequest::new("m", "", &[], &msgs, 10);
        let noop = |_e: StreamEvent| {};
        let cancel = CancellationToken::new();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            c2.cancel();
        });
        let err = p.stream_turn(req, &noop, cancel).await.unwrap_err();
        assert!(err.is_cancelled());
    }
}
