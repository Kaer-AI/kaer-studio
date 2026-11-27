//! The tool-use loop: stream a turn, run the requested tools (with approval),
//! send the results back, repeat.
//!
//! Invariants the loop keeps:
//! - **Append-only**: earlier messages are never edited, reordered or removed.
//! - **Valid transcript**: every runnable `tool_use` gets exactly one
//!   `tool_result` in the next user message, also on cancel, denial, invalid
//!   input or output cut off at `max_tokens`.
//! - **Frozen prefix**: `system` and `tools` come from the thread; per-turn
//!   context travels inside user messages.
//! - **Compaction only between rounds**: never while a `tool_use` waits for
//!   its result.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use crate::budget::{estimate_tokens, DEFAULT_IMAGE_TOKENS};
use crate::error::{AgentError, Result};
use crate::http::clip;
use crate::provider::{AssistantTurn, Effort, InvalidToolInput, Provider, StopReason, StreamEvent, TurnRequest};
use crate::schema;
use crate::transcript::{runnable_tool_uses, Block, ImageData, Message, Role, Thread, ToolContent, Usage};

/// Text of the synthetic result for a tool call that never ran because the
/// run was cancelled.
pub const CANCELLED_TEXT: &str = "Cancelled by the person before this tool call finished.";

/// Instruction sent (as a trailing user message, tools disabled) to produce a
/// compaction summary.
pub const COMPACTION_PROMPT: &str = "The conversation is about to be compacted: everything above will be \
replaced by your summary, and the work continues from it alone. Write a dense, complete summary of the \
work so far: the person's goals and preferences, decisions made, what was created or changed (projects, \
scenes, node ids, names, files, settings), the current state, problems still open, and the exact next \
steps. Plain text, no preamble. Do not call tools.";

/// Opening line of the user message that starts a compacted segment.
pub const SUMMARY_PREFIX: &str = "This conversation was summarized to free up context. Summary of the work so far:";

/// Result of a tool call.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolOutput {
    /// Text output (shown to the model and previewed in the UI).
    pub text: String,
    /// Images returned by the tool.
    #[serde(default)]
    pub images: Vec<ImageData>,
    /// True when the call failed.
    #[serde(default)]
    pub is_error: bool,
}

impl ToolOutput {
    /// A successful text result.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// A failed result.
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
            is_error: true,
        }
    }

    /// Adds an image.
    pub fn with_image(mut self, image: ImageData) -> Self {
        self.images.push(image);
        self
    }
}

/// Runs tools for the loop. Implemented by the engine.
#[async_trait]
pub trait ToolExecutor: Send + Sync {
    /// Runs tool `name` with an input already validated against its schema.
    /// Should stop early when `cancel` fires; the loop waits
    /// [`RunOptions::cancel_grace`] before abandoning the call.
    async fn call(&self, name: &str, input: Value, cancel: CancellationToken) -> ToolOutput;

    /// `Some(reason)` when this call needs the person's approval first
    /// (e.g. an untrusted external tool).
    fn needs_approval(&self, name: &str, input: &Value) -> Option<String>;

    /// Key under which an "allow always" decision is remembered on the thread.
    /// Defaults to the tool name; override to scope it finer (e.g. per
    /// external server).
    fn approval_scope(&self, name: &str, _input: &Value) -> String {
        name.to_string()
    }
}

/// A tool call waiting for approval.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingCall {
    /// Thread id.
    pub thread: String,
    /// Tool-use id.
    pub id: String,
    /// Tool name.
    pub name: String,
    /// Validated input.
    pub input: Value,
    /// Why approval is needed (from [`ToolExecutor::needs_approval`]).
    pub reason: String,
    /// Scope an "allow always" decision applies to.
    pub scope: String,
}

/// The person's decision on a [`PendingCall`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", content = "reason", rename_all = "snake_case")]
pub enum Approval {
    /// Run this call.
    Allow,
    /// Run this call and every later call with the same scope in this thread.
    AllowAlways,
    /// Do not run it; the reason is passed to the model.
    Deny(String),
}

/// Asks the person to approve tool calls. Implemented by the engine / UI.
#[async_trait]
pub trait Approver: Send + Sync {
    /// Waits for a decision. The loop stops waiting when the run is cancelled.
    async fn approve(&self, call: &PendingCall) -> Approval;
}

/// Progress of a run, for the UI. Serializes as
/// `{"event": "text" | "thinking" | "tool_call" | …, "thread": …, …}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AgentEvent {
    /// Reply text delta.
    #[serde(rename = "text")]
    TextDelta {
        /// Thread id.
        thread: String,
        /// Text piece.
        text: String,
    },
    /// Reasoning text delta.
    #[serde(rename = "thinking")]
    ThinkingDelta {
        /// Thread id.
        thread: String,
        /// Text piece.
        text: String,
    },
    /// A tool call is about to be handled.
    ToolCall {
        /// Thread id.
        thread: String,
        /// Tool-use id.
        id: String,
        /// Tool name.
        name: String,
        /// Input as the model sent it.
        input: Value,
    },
    /// A tool call finished (or was denied, cancelled or rejected).
    ToolResult {
        /// Thread id.
        thread: String,
        /// Tool-use id.
        id: String,
        /// Tool name.
        name: String,
        /// Whether it failed.
        is_error: bool,
        /// Start of the text output.
        text_preview: String,
        /// Images returned.
        images: Vec<ImageData>,
    },
    /// Waiting for the person to approve a call.
    Approval {
        /// Thread id.
        thread: String,
        /// Tool-use id.
        id: String,
        /// Tool name.
        name: String,
        /// Input.
        input: Value,
        /// Why approval is needed.
        reason: String,
    },
    /// Token usage after a provider call.
    Usage {
        /// Thread id.
        thread: String,
        /// This call.
        turn: Usage,
        /// Thread total.
        total: Usage,
    },
    /// Text streamed so far in the current turn is superseded (a refusal,
    /// or a retried turn).
    Superseded {
        /// Thread id.
        thread: String,
    },
    /// Informational status (retries, compaction).
    Notice {
        /// Thread id.
        thread: String,
        /// Message for the person.
        message: String,
    },
    /// The run ended.
    Done {
        /// Thread id.
        thread: String,
        /// Why.
        stop_reason: StopReason,
        /// Explanation for the person (refusal, limits), when useful.
        message: Option<String>,
    },
    /// The run failed; a `Done` with stop reason `error` follows.
    Error {
        /// Thread id.
        thread: String,
        /// Message for the person.
        message: String,
    },
}

impl AgentEvent {
    /// The thread the event belongs to.
    pub fn thread(&self) -> &str {
        match self {
            AgentEvent::TextDelta { thread, .. }
            | AgentEvent::ThinkingDelta { thread, .. }
            | AgentEvent::ToolCall { thread, .. }
            | AgentEvent::ToolResult { thread, .. }
            | AgentEvent::Approval { thread, .. }
            | AgentEvent::Usage { thread, .. }
            | AgentEvent::Superseded { thread }
            | AgentEvent::Notice { thread, .. }
            | AgentEvent::Done { thread, .. }
            | AgentEvent::Error { thread, .. } => thread,
        }
    }
}

/// Knobs for [`run`].
#[derive(Debug, Clone, PartialEq)]
pub struct RunOptions {
    /// Maximum provider turns per run (default 40).
    pub max_steps: u32,
    /// Output limit per turn (default 64000). A turn cut off at it while
    /// writing a tool call is retried once with up to twice this, as far as
    /// the model allows ([`Provider::max_output_tokens`]).
    pub max_tokens: u32,
    /// Reasoning effort (default high).
    pub effort: Option<Effort>,
    /// Compact when the estimated context passes this many tokens (default
    /// 600k), or 60 % of the model's context window when that is lower
    /// ([`Provider::context_window`]).
    pub context_budget_tokens: u64,
    /// Tokens assumed per image in the estimate (default 1600).
    pub image_token_estimate: u64,
    /// Characters of tool output in [`AgentEvent::ToolResult`] previews (default 600).
    pub tool_preview_chars: usize,
    /// How long a cancelled tool call may take to wind down (default 2 s).
    pub cancel_grace: Duration,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            max_steps: 40,
            max_tokens: crate::anthropic::DEFAULT_MAX_TOKENS,
            effort: Some(Effort::High),
            context_budget_tokens: 600_000,
            image_token_estimate: DEFAULT_IMAGE_TOKENS,
            tool_preview_chars: 600,
            cancel_grace: Duration::from_secs(2),
        }
    }
}

/// Outcome of a run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunSummary {
    /// Why the run ended.
    pub stop_reason: StopReason,
    /// Provider turns taken (compaction calls excluded).
    pub steps: u32,
    /// Usage of this run (compaction included).
    pub usage: Usage,
    /// Explanation for the person, when useful.
    pub message: Option<String>,
    /// Compactions performed during the run.
    pub compactions: u32,
}

/// Runs the assistant on `thread` for one user message.
///
/// Appends `user_message`, then loops: stream a turn, append it verbatim; if
/// it asks for tools, run them in order (validating input and honouring
/// approval) and append one user message with every result; continue until
/// the model ends its turn, refuses, `max_steps` is reached or `cancel`
/// fires. Every step is reported to `sink`, ending with
/// [`AgentEvent::Done`].
///
/// Returns `Err` only when a provider call fails (after its retries) or the
/// arguments are invalid; the thread stays valid either way. Cancellation
/// returns `Ok` with stop reason `cancelled`.
#[allow(clippy::too_many_arguments)] // the engine-facing contract names each collaborator
pub async fn run(
    provider: &dyn Provider,
    thread: &mut Thread,
    user_message: Message,
    executor: &dyn ToolExecutor,
    approver: &dyn Approver,
    sink: &(dyn Fn(AgentEvent) + Send + Sync),
    opts: RunOptions,
    cancel: CancellationToken,
) -> Result<RunSummary> {
    let mut runner = Runner {
        provider,
        executor,
        approver,
        sink,
        thread_id: thread.id.clone(),
        opts,
        cancel,
        usage: Usage::default(),
        steps: 0,
        compactions: 0,
    };
    runner.drive(thread, user_message).await
}

/// A tool call taken from an assistant turn.
struct Call {
    id: String,
    name: String,
    input: Value,
}

enum Gate {
    Allowed,
    Denied(ToolOutput),
    Cancelled,
}

struct Runner<'r> {
    provider: &'r dyn Provider,
    executor: &'r dyn ToolExecutor,
    approver: &'r dyn Approver,
    sink: &'r (dyn Fn(AgentEvent) + Send + Sync),
    thread_id: String,
    opts: RunOptions,
    cancel: CancellationToken,
    usage: Usage,
    steps: u32,
    compactions: u32,
}

impl Runner<'_> {
    fn emit(&self, ev: AgentEvent) {
        (self.sink)(ev);
    }

    fn notice(&self, message: impl Into<String>) {
        self.emit(AgentEvent::Notice {
            thread: self.thread_id.clone(),
            message: message.into(),
        });
    }

    async fn drive(&mut self, thread: &mut Thread, user: Message) -> Result<RunSummary> {
        if user.role != Role::User {
            return Err(AgentError::config("run() takes a user message."));
        }
        if user.content.is_empty() {
            return Err(AgentError::config("The message is empty."));
        }
        repair_dangling_tool_uses(thread);
        if self.cancel.is_cancelled() {
            return Ok(self.finish(thread, StopReason::Cancelled, None));
        }
        if self.maybe_compact(thread).await.is_err() {
            return Ok(self.finish(thread, StopReason::Cancelled, None));
        }
        thread.messages.push(user);
        thread.touch();
        let mut retried = false;
        loop {
            if self.cancel.is_cancelled() {
                return Ok(self.finish(thread, StopReason::Cancelled, None));
            }
            if self.steps >= self.opts.max_steps {
                let msg = format!(
                    "Stopped after {} steps. Send a message to let the assistant continue.",
                    self.steps
                );
                return Ok(self.finish(thread, StopReason::MaxSteps, Some(msg)));
            }
            let max_tokens = if retried {
                self.retry_max_tokens(&thread.model)
            } else {
                self.opts.max_tokens
            };
            let turn = match self.stream(thread, max_tokens).await {
                Ok(t) => t,
                Err(e) => return self.fail(thread, e),
            };
            self.steps += 1;
            self.add_usage(thread, &turn.usage);
            if turn.stop_reason == StopReason::Refusal {
                if !turn.blocks.is_empty() {
                    self.emit(AgentEvent::Superseded {
                        thread: self.thread_id.clone(),
                    });
                }
                let msg = refusal_message(&turn);
                return Ok(self.finish(thread, StopReason::Refusal, Some(msg)));
            }
            let calls = runnable_calls(&turn.blocks);
            if turn.stop_reason == StopReason::MaxTokens && !calls.is_empty() {
                if !retried {
                    retried = true;
                    self.emit(AgentEvent::Superseded {
                        thread: self.thread_id.clone(),
                    });
                    self.notice("The reply was cut off while writing a tool call; retrying the turn once.");
                    continue;
                }
                return Ok(self.give_up_cut_off(thread, turn, &calls));
            }
            retried = false;
            let AssistantTurn {
                blocks,
                stop_reason,
                invalid_tool_inputs,
                ..
            } = turn;
            if !blocks.is_empty() {
                thread.messages.push(Message::assistant(blocks));
                thread.touch();
            }
            if calls.is_empty() {
                match stop_reason {
                    StopReason::PauseTurn => continue,
                    StopReason::ToolUse => return Ok(self.finish(thread, StopReason::EndTurn, None)),
                    other => return Ok(self.finish(thread, other, None)),
                }
            }
            let (results, cancelled) = self.run_tools(thread, &calls, &invalid_tool_inputs).await;
            thread.messages.push(Message::user(results));
            thread.touch();
            if cancelled || self.maybe_compact(thread).await.is_err() {
                return Ok(self.finish(thread, StopReason::Cancelled, None));
            }
        }
    }

    /// Output limit for retrying a turn cut off at `max_tokens`: twice the
    /// configured limit, capped by what the model accepts (the configured
    /// limit itself when that is unknown).
    fn retry_max_tokens(&self, model: &str) -> u32 {
        let base = self.opts.max_tokens;
        match self.provider.max_output_tokens(model) {
            Some(cap) => base.saturating_mul(2).min(cap).max(base),
            None => base,
        }
    }

    /// Compaction threshold: the configured budget, lowered to 60 % of the
    /// model's context window when the provider knows it.
    fn compaction_budget(&self, model: &str) -> u64 {
        let budget = self.opts.context_budget_tokens;
        match self.provider.context_window(model) {
            Some(window) => budget.min(window / 5 * 3),
            None => budget,
        }
    }

    /// Streams one turn over the current context.
    async fn stream(&self, thread: &Thread, max_tokens: u32) -> Result<AssistantTurn> {
        let req = TurnRequest {
            model: &thread.model,
            system: &thread.system,
            tools: &thread.tools,
            messages: thread.context(),
            trailing: None,
            max_tokens,
            effort: self.opts.effort,
            allow_tools: true,
        };
        let thread_id = self.thread_id.as_str();
        let sink = self.sink;
        let on_event = move |ev: StreamEvent| match ev {
            StreamEvent::TextDelta(text) => sink(AgentEvent::TextDelta {
                thread: thread_id.to_string(),
                text,
            }),
            StreamEvent::ThinkingDelta(text) => sink(AgentEvent::ThinkingDelta {
                thread: thread_id.to_string(),
                text,
            }),
            StreamEvent::Superseded => sink(AgentEvent::Superseded {
                thread: thread_id.to_string(),
            }),
            StreamEvent::Retrying {
                attempt,
                delay_ms,
                message,
            } => sink(AgentEvent::Notice {
                thread: thread_id.to_string(),
                message: format!(
                    "{message} Retrying in {:.1} s (attempt {} failed).",
                    delay_ms as f64 / 1000.0,
                    attempt
                ),
            }),
            StreamEvent::ToolUseStart { .. } => {}
        };
        self.provider.stream_turn(req, &on_event, self.cancel.clone()).await
    }

    fn add_usage(&mut self, thread: &mut Thread, usage: &Usage) {
        self.usage.add(usage);
        thread.usage.add(usage);
        self.emit(AgentEvent::Usage {
            thread: self.thread_id.clone(),
            turn: *usage,
            total: thread.usage,
        });
    }

    fn finish(&self, thread: &mut Thread, stop_reason: StopReason, message: Option<String>) -> RunSummary {
        thread.touch();
        self.emit(AgentEvent::Done {
            thread: self.thread_id.clone(),
            stop_reason: stop_reason.clone(),
            message: message.clone(),
        });
        RunSummary {
            stop_reason,
            steps: self.steps,
            usage: self.usage,
            message,
            compactions: self.compactions,
        }
    }

    fn fail(&self, thread: &mut Thread, err: AgentError) -> Result<RunSummary> {
        if err.is_cancelled() {
            return Ok(self.finish(thread, StopReason::Cancelled, None));
        }
        self.emit(AgentEvent::Error {
            thread: self.thread_id.clone(),
            message: err.message().to_string(),
        });
        self.finish(thread, StopReason::Error, Some(err.message().to_string()));
        Err(err)
    }

    /// Second cut-off at `max_tokens` with a tool call pending: keep the turn,
    /// answer its calls with errors, stop.
    fn give_up_cut_off(&self, thread: &mut Thread, turn: AssistantTurn, calls: &[Call]) -> RunSummary {
        thread.messages.push(Message::assistant(turn.blocks));
        let text = "Not run: the reply reached the output limit (max_tokens) before this tool call was complete.";
        let results = calls
            .iter()
            .map(|c| {
                let out = ToolOutput::error(text);
                self.emit_call(c);
                self.emit_result(c, &out);
                result_block(&c.id, out)
            })
            .collect();
        thread.messages.push(Message::user(results));
        let msg = "The reply was cut off at the output limit twice while writing a tool call. \
                   Ask for a smaller step, or raise the limit."
            .to_string();
        self.finish(thread, StopReason::MaxTokens, Some(msg))
    }

    /// Runs `calls` in order. Returns the result blocks and whether the run
    /// was cancelled (remaining calls then get "cancelled" results).
    async fn run_tools(&self, thread: &mut Thread, calls: &[Call], invalid: &[InvalidToolInput]) -> (Vec<Block>, bool) {
        let mut results = Vec::with_capacity(calls.len());
        let mut cancelled = false;
        for call in calls {
            self.emit_call(call);
            let output = if cancelled || self.cancel.is_cancelled() {
                cancelled = true;
                ToolOutput::error(CANCELLED_TEXT)
            } else {
                let (out, was_cancelled) = self.run_one(thread, call, invalid).await;
                cancelled = was_cancelled;
                out
            };
            self.emit_result(call, &output);
            results.push(result_block(&call.id, output));
        }
        (results, cancelled)
    }

    async fn run_one(&self, thread: &mut Thread, call: &Call, invalid: &[InvalidToolInput]) -> (ToolOutput, bool) {
        if let Some(bad) = invalid.iter().find(|i| i.id == call.id) {
            return (invalid_input_output(&bad.raw, &bad.error), false);
        }
        let Some(spec) = thread.tools.iter().find(|t| t.name == call.name) else {
            let msg = format!("Unknown tool '{}'. Use one of the declared tools.", call.name);
            return (ToolOutput::error(msg), false);
        };
        if let Err(e) = schema::validate(&spec.input_schema, &call.input) {
            let raw = serde_json::to_string(&call.input).unwrap_or_default();
            return (invalid_input_output(&raw, &e), false);
        }
        match self.gate(thread, call).await {
            Gate::Allowed => self.execute(call).await,
            Gate::Denied(out) => (out, false),
            Gate::Cancelled => (ToolOutput::error(CANCELLED_TEXT), true),
        }
    }

    /// Approval check: trusted scopes pass, others ask the approver.
    async fn gate(&self, thread: &mut Thread, call: &Call) -> Gate {
        let Some(reason) = self.executor.needs_approval(&call.name, &call.input) else {
            return Gate::Allowed;
        };
        let scope = self.executor.approval_scope(&call.name, &call.input);
        if thread.is_allowed(&scope) {
            return Gate::Allowed;
        }
        let pending = PendingCall {
            thread: self.thread_id.clone(),
            id: call.id.clone(),
            name: call.name.clone(),
            input: call.input.clone(),
            reason: reason.clone(),
            scope,
        };
        self.emit(AgentEvent::Approval {
            thread: self.thread_id.clone(),
            id: call.id.clone(),
            name: call.name.clone(),
            input: call.input.clone(),
            reason,
        });
        let decision = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Gate::Cancelled,
            d = self.approver.approve(&pending) => d,
        };
        match decision {
            Approval::Allow => Gate::Allowed,
            Approval::AllowAlways => {
                thread.allow(&pending.scope);
                Gate::Allowed
            }
            Approval::Deny(reason) => {
                let reason = reason.trim();
                let text = if reason.is_empty() {
                    "The person declined this tool call.".to_string()
                } else {
                    format!("The person declined this tool call: {reason}")
                };
                Gate::Denied(ToolOutput::error(text))
            }
        }
    }

    /// Runs the tool; on cancel, waits up to `cancel_grace` for it to finish.
    async fn execute(&self, call: &Call) -> (ToolOutput, bool) {
        let mut fut = self
            .executor
            .call(&call.name, call.input.clone(), self.cancel.child_token());
        tokio::select! {
            biased;
            out = &mut fut => (out, false),
            _ = self.cancel.cancelled() => {
                match tokio::time::timeout(self.opts.cancel_grace, &mut fut).await {
                    Ok(out) => (out, true),
                    Err(_) => (ToolOutput::error(CANCELLED_TEXT), true),
                }
            }
        }
    }

    fn emit_call(&self, call: &Call) {
        self.emit(AgentEvent::ToolCall {
            thread: self.thread_id.clone(),
            id: call.id.clone(),
            name: call.name.clone(),
            input: call.input.clone(),
        });
    }

    fn emit_result(&self, call: &Call, out: &ToolOutput) {
        self.emit(AgentEvent::ToolResult {
            thread: self.thread_id.clone(),
            id: call.id.clone(),
            name: call.name.clone(),
            is_error: out.is_error,
            text_preview: clip(&out.text, self.opts.tool_preview_chars),
            images: out.images.clone(),
        });
    }

    /// Simple compaction: when the context is over budget and no tool round is
    /// open, ask the provider (tools disabled) for a summary and start a new
    /// segment with it. Errors other than cancellation only produce a notice.
    async fn maybe_compact(&mut self, thread: &mut Thread) -> Result<()> {
        let ctx = thread.context();
        if ctx.is_empty() || awaits_tool_results(ctx) {
            return Ok(());
        }
        let estimate = estimate_tokens(&thread.system, &thread.tools, ctx, self.opts.image_token_estimate);
        if estimate <= self.compaction_budget(&thread.model) {
            return Ok(());
        }
        self.notice("The conversation is long; summarizing earlier work to free up context.");
        let prompt = Message::user_text(COMPACTION_PROMPT);
        let req = TurnRequest {
            model: &thread.model,
            system: &thread.system,
            tools: &thread.tools,
            messages: ctx,
            trailing: Some(&prompt),
            max_tokens: self.opts.max_tokens,
            effort: self.opts.effort,
            allow_tools: false,
        };
        let quiet = |_: StreamEvent| {};
        let turn = match self.provider.stream_turn(req, &quiet, self.cancel.clone()).await {
            Ok(t) => t,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => {
                self.notice(format!("Could not summarize the conversation: {e}"));
                return Ok(());
            }
        };
        self.add_usage(thread, &turn.usage);
        let summary = turn.text();
        if turn.stop_reason == StopReason::Refusal || summary.trim().is_empty() {
            self.notice("Could not summarize the conversation; continuing without compaction.");
            return Ok(());
        }
        let at = thread.messages.len();
        thread.messages.push(Message::user_text(format!(
            "{SUMMARY_PREFIX}\n\n{}\n\nContinue from here.",
            summary.trim()
        )));
        thread.segments.push(at);
        thread.touch();
        self.compactions += 1;
        self.notice("Summarized earlier work; continuing with a fresh context.");
        Ok(())
    }
}

fn runnable_calls(blocks: &[Block]) -> Vec<Call> {
    runnable_tool_uses(blocks)
        .filter_map(|b| match b {
            Block::ToolUse { id, name, input } => Some(Call {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// True when the last message is an assistant turn whose tool calls have no
/// results yet.
fn awaits_tool_results(messages: &[Message]) -> bool {
    matches!(messages.last(), Some(m) if m.role == Role::Assistant && runnable_tool_uses(&m.content).next().is_some())
}

/// If an earlier run was dropped mid-round, answer its open tool calls so the
/// transcript is valid again (append-only repair).
fn repair_dangling_tool_uses(thread: &mut Thread) {
    let Some(last) = thread.context().last() else {
        return;
    };
    if last.role != Role::Assistant {
        return;
    }
    let results: Vec<Block> = runnable_calls(&last.content)
        .into_iter()
        .map(|c| result_block(&c.id, ToolOutput::error("Not run: the previous run was interrupted.")))
        .collect();
    if !results.is_empty() {
        thread.messages.push(Message::user(results));
    }
}

/// `{"INVALID_JSON": raw, "error": why}` built with serde_json (never by
/// string concatenation, so quotes in `raw` are escaped).
fn invalid_input_output(raw: &str, error: &str) -> ToolOutput {
    let body = json!({"INVALID_JSON": raw, "error": error});
    ToolOutput::error(serde_json::to_string(&body).unwrap_or_default())
}

fn result_block(tool_use_id: &str, out: ToolOutput) -> Block {
    let mut content = Vec::with_capacity(1 + out.images.len());
    if !out.text.is_empty() || out.images.is_empty() {
        let text = if out.text.is_empty() {
            "(no output)".to_string()
        } else {
            out.text
        };
        content.push(ToolContent::Text { text });
    }
    content.extend(out.images.into_iter().map(|i| ToolContent::Image {
        media_type: i.media_type,
        data_b64: i.data_b64,
    }));
    Block::ToolResult {
        tool_use_id: tool_use_id.to_string(),
        content,
        is_error: out.is_error,
    }
}

fn refusal_message(turn: &AssistantTurn) -> String {
    let category = turn
        .stop_details
        .as_ref()
        .and_then(|d| d.get("category"))
        .and_then(Value::as_str);
    match category {
        Some(c) => format!(
            "The model declined this request (category: {c}). Try rephrasing it, or pick another model in Settings > Assistant."
        ),
        None => "The model declined this request. Try rephrasing it, or pick another model in Settings > Assistant."
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_input_is_escaped_json() {
        let out = invalid_input_output("{\"a\": \"x\"y", "bad");
        assert!(out.is_error);
        let v: Value = serde_json::from_str(&out.text).unwrap();
        assert_eq!(v["INVALID_JSON"], "{\"a\": \"x\"y");
        assert!(out.text.starts_with("{\"INVALID_JSON\""));
    }

    #[test]
    fn result_blocks() {
        let b = result_block("t", ToolOutput::text(""));
        assert_eq!(
            b,
            Block::ToolResult {
                tool_use_id: "t".into(),
                content: vec![ToolContent::Text {
                    text: "(no output)".into()
                }],
                is_error: false
            }
        );
        let b = result_block("t", ToolOutput::default().with_image(ImageData::new("image/png", "A")));
        match b {
            Block::ToolResult { content, .. } => assert_eq!(content.len(), 1),
            _ => unreachable!(),
        }
    }

    #[test]
    fn event_serialization_shape() {
        let ev = AgentEvent::TextDelta {
            thread: "t1".into(),
            text: "hi".into(),
        };
        assert_eq!(serde_json::to_value(ev).unwrap(), json!({"event": "text", "thread": "t1", "text": "hi"}));
        let ev = AgentEvent::Done {
            thread: "t1".into(),
            stop_reason: StopReason::EndTurn,
            message: None,
        };
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            json!({"event": "done", "thread": "t1", "stop_reason": "end_turn", "message": null})
        );
        assert_eq!(ev.thread(), "t1");
        let a = serde_json::to_value(Approval::Deny("no".into())).unwrap();
        assert_eq!(a, json!({"decision": "deny", "reason": "no"}));
        let back: Approval = serde_json::from_value(json!({"decision": "allow_always"})).unwrap();
        assert_eq!(back, Approval::AllowAlways);
    }

    #[test]
    fn dangling_tool_uses_are_answered() {
        let mut t = Thread::new("t", "mock", "m", "", vec![]);
        t.messages.push(Message::user_text("go"));
        t.messages.push(Message::assistant(vec![Block::ToolUse {
            id: "x".into(),
            name: "n".into(),
            input: json!({}),
        }]));
        repair_dangling_tool_uses(&mut t);
        assert_eq!(t.messages.len(), 3);
        assert!(!awaits_tool_results(&t.messages));
        repair_dangling_tool_uses(&mut t);
        assert_eq!(t.messages.len(), 3);
    }
}
