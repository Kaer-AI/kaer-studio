//! OpenAI-compatible Chat Completions provider (OpenAI, OpenRouter, Ollama,
//! LM Studio, vLLM, …).
//!
//! `POST {base_url}/chat/completions`, streamed with usage. Tool calls go out
//! as assistant `tool_calls` and come back as `tool` messages. Tool messages
//! cannot hold images, so images from tool results follow in one user message
//! right after the tool messages. `reasoning_content` / `reasoning` deltas are
//! surfaced as thinking events but not stored or replayed.

use std::borrow::Cow;
use std::fmt;
use std::ops::ControlFlow;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{AgentError, Result};
use crate::http::{
    default_client, header_value, join_url, parse_base_url, post, read_sse, stream_error, with_retries, AttemptError,
    RetryPolicy, Secret,
};
use crate::provider::{parse_tool_input, AssistantTurn, InvalidToolInput, Provider, StopReason, StreamEvent, TurnRequest};
use crate::sse::SseEvent;
use crate::transcript::{Block, Message, Role, ToolContent, Usage};

/// Default provider id.
pub const DEFAULT_ID: &str = "openai";
/// Default base URL (OpenAI).
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

const OFFICIAL_HOST: &str = "api.openai.com";

/// Which request field carries the output limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaxTokensParam {
    /// `max_completion_tokens` on api.openai.com, omitted elsewhere (local
    /// servers reject limits above their context size).
    #[default]
    Auto,
    /// Send `max_tokens`.
    MaxTokens,
    /// Send `max_completion_tokens`.
    MaxCompletionTokens,
    /// Send no limit.
    Omit,
}

/// Settings for [`OpenAiProvider`].
#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    /// Provider id stored on threads (default `openai`).
    pub id: String,
    /// Base URL including the version path, e.g. `http://localhost:11434/v1`.
    pub base_url: String,
    /// Bearer key; `None` or empty sends no `Authorization` header.
    pub api_key: Option<Secret>,
    /// Output-limit field.
    pub max_tokens_param: MaxTokensParam,
    /// Retry policy for transient failures.
    pub retry: RetryPolicy,
    /// Fail a request that sends nothing for this long, while waiting for
    /// the response headers or between stream chunks (default 300 s).
    pub idle_timeout: Duration,
}

impl OpenAiConfig {
    /// Defaults for `base_url`, no key.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            id: DEFAULT_ID.to_string(),
            base_url: base_url.into(),
            api_key: None,
            max_tokens_param: MaxTokensParam::Auto,
            retry: RetryPolicy::default(),
            idle_timeout: Duration::from_secs(300),
        }
    }
}

/// OpenAI-compatible Chat Completions client.
pub struct OpenAiProvider {
    cfg: OpenAiConfig,
    http: Client,
    url: String,
    official: bool,
}

impl fmt::Debug for OpenAiProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiProvider")
            .field("cfg", &self.cfg)
            .field("url", &self.url)
            .finish()
    }
}

impl OpenAiProvider {
    /// Creates a provider with its own HTTP client.
    pub fn new(cfg: OpenAiConfig) -> Result<Self> {
        let http = default_client()?;
        Self::with_http_client(cfg, http)
    }

    /// Creates a provider using `http`.
    pub fn with_http_client(cfg: OpenAiConfig, http: Client) -> Result<Self> {
        let base = parse_base_url(&cfg.base_url)?;
        let official = base.host_str() == Some(OFFICIAL_HOST);
        let url = join_url(&cfg.base_url, "/chat/completions");
        Ok(Self {
            cfg,
            http,
            url,
            official,
        })
    }

    pub(crate) fn headers(&self) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        if let Some(key) = self.cfg.api_key.as_ref().filter(|k| !k.is_empty()) {
            h.insert(
                AUTHORIZATION,
                header_value(&format!("Bearer {}", key.expose().trim()), true)?,
            );
        }
        Ok(h)
    }

    pub(crate) fn body<'a>(&self, req: &TurnRequest<'a>) -> ChatBody<'a> {
        let field = match self.cfg.max_tokens_param {
            MaxTokensParam::Auto if self.official => MaxTokensParam::MaxCompletionTokens,
            MaxTokensParam::Auto => MaxTokensParam::Omit,
            other => other,
        };
        let mut messages = Vec::with_capacity(req.message_count() + 1);
        if !req.system.is_empty() {
            messages.push(ChatMsg::System {
                role: "system",
                content: req.system,
            });
        }
        for m in req.all_messages() {
            push_message(&mut messages, m);
        }
        ChatBody {
            model: req.model,
            stream: true,
            stream_options: StreamOptions { include_usage: true },
            max_tokens: (field == MaxTokensParam::MaxTokens).then_some(req.max_tokens),
            max_completion_tokens: (field == MaxTokensParam::MaxCompletionTokens).then_some(req.max_tokens),
            messages,
            tools: req
                .tools
                .iter()
                .map(|t| ChatTool {
                    kind: "function",
                    function: ChatFunction {
                        name: &t.name,
                        description: &t.description,
                        parameters: &t.input_schema,
                    },
                })
                .collect(),
            tool_choice: (!req.tools.is_empty() && !req.allow_tools).then_some("none"),
        }
    }

    async fn attempt(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        id_base: usize,
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: &CancellationToken,
    ) -> std::result::Result<AssistantTurn, AttemptError> {
        let resp = post(&self.http, &self.url, headers, body, self.cfg.idle_timeout, cancel).await?;
        let mut acc = ChatStream::new(events, id_base);
        let read = read_sse(resp, cancel, self.cfg.idle_timeout, |ev| acc.on_sse(&ev)).await;
        let streamed = acc.emitted;
        read.and_then(|()| acc.finish())
            .map_err(|err| AttemptError { err, streamed })
    }
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn id(&self) -> &str {
        &self.cfg.id
    }

    async fn stream_turn(
        &self,
        req: TurnRequest<'_>,
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<AssistantTurn> {
        let headers = self.headers()?;
        let body = serde_json::to_vec(&self.body(&req))
            .map_err(|e| AgentError::protocol(format!("Could not encode the request: {e}")))?;
        let id_base = req.message_count();
        with_retries(&self.cfg.retry, &cancel, events, || {
            self.attempt(&headers, &body, id_base, events, &cancel)
        })
        .await
    }
}

// ---------------------------------------------------------------------------
// Request body

#[derive(Serialize)]
pub(crate) struct ChatBody<'a> {
    model: &'a str,
    stream: bool,
    stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    messages: Vec<ChatMsg<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ChatTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<&'static str>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct ChatTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: ChatFunction<'a>,
}

#[derive(Serialize)]
struct ChatFunction<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ChatMsg<'a> {
    System {
        role: &'static str,
        content: &'a str,
    },
    User {
        role: &'static str,
        content: UserContent<'a>,
    },
    Assistant {
        role: &'static str,
        content: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ChatToolCall<'a>>,
    },
    Tool {
        role: &'static str,
        tool_call_id: &'a str,
        content: String,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum UserContent<'a> {
    Text(&'a str),
    Parts(Vec<Part<'a>>),
}

#[derive(Serialize)]
#[serde(untagged)]
enum Part<'a> {
    Text {
        #[serde(rename = "type")]
        kind: &'static str,
        text: Cow<'a, str>,
    },
    Image {
        #[serde(rename = "type")]
        kind: &'static str,
        image_url: ImageUrl<'a>,
    },
}

#[derive(Serialize)]
struct ImageUrl<'a> {
    url: DataUrl<'a>,
}

/// `data:<mime>;base64,<data>` written straight into the JSON output.
struct DataUrl<'a> {
    media_type: &'a str,
    data: &'a str,
}

impl fmt::Display for DataUrl<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "data:{};base64,{}", self.media_type, self.data)
    }
}

impl Serialize for DataUrl<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[derive(Serialize)]
struct ChatToolCall<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: ChatFunctionCall<'a>,
}

#[derive(Serialize)]
struct ChatFunctionCall<'a> {
    name: &'a str,
    arguments: String,
}

fn text_part(text: Cow<'_, str>) -> Part<'_> {
    Part::Text { kind: "text", text }
}

fn image_part<'a>(media_type: &'a str, data: &'a str) -> Part<'a> {
    Part::Image {
        kind: "image_url",
        image_url: ImageUrl {
            url: DataUrl { media_type, data },
        },
    }
}

fn push_message<'a>(out: &mut Vec<ChatMsg<'a>>, m: &'a Message) {
    match m.role {
        Role::Assistant => push_assistant(out, m),
        Role::User => push_user(out, m),
    }
}

fn push_assistant<'a>(out: &mut Vec<ChatMsg<'a>>, m: &'a Message) {
    let mut text = String::new();
    let mut calls = Vec::new();
    for b in &m.content {
        match b {
            Block::Text { text: t } => text.push_str(t),
            Block::ToolUse { id, name, input } => calls.push(ChatToolCall {
                id,
                kind: "function",
                function: ChatFunctionCall {
                    name,
                    arguments: serde_json::to_string(input).unwrap_or_else(|_| "{}".to_string()),
                },
            }),
            _ => {} // thinking and provider-specific blocks are not replayed here
        }
    }
    if text.is_empty() && calls.is_empty() {
        return;
    }
    out.push(ChatMsg::Assistant {
        role: "assistant",
        content: (!text.is_empty()).then_some(text),
        tool_calls: calls,
    });
}

fn push_user<'a>(out: &mut Vec<ChatMsg<'a>>, m: &'a Message) {
    let mut tool_images: Vec<Part<'a>> = Vec::new();
    let mut parts: Vec<Part<'a>> = Vec::new();
    for b in &m.content {
        match b {
            Block::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                out.push(ChatMsg::Tool {
                    role: "tool",
                    tool_call_id: tool_use_id,
                    content: tool_text(content, *is_error),
                });
                let mut images = content.iter().filter_map(|c| match c {
                    ToolContent::Image { media_type, data_b64 } => Some(image_part(media_type, data_b64)),
                    ToolContent::Text { .. } => None,
                });
                if let Some(first) = images.next() {
                    tool_images.push(text_part(Cow::Owned(format!(
                        "Images returned by tool call {tool_use_id}:"
                    ))));
                    tool_images.push(first);
                    tool_images.extend(images);
                }
            }
            Block::Text { text } if !text.is_empty() => parts.push(text_part(Cow::Borrowed(text))),
            Block::Image { media_type, data_b64 } => parts.push(image_part(media_type, data_b64)),
            _ => {}
        }
    }
    tool_images.append(&mut parts);
    if tool_images.is_empty() {
        return;
    }
    let single_text = match tool_images.as_slice() {
        [Part::Text {
            text: Cow::Borrowed(t),
            ..
        }] => Some(*t),
        _ => None,
    };
    let content = match single_text {
        Some(t) => UserContent::Text(t),
        None => UserContent::Parts(tool_images),
    };
    out.push(ChatMsg::User { role: "user", content });
}

/// Text of a tool result for a `tool` message.
fn tool_text(content: &[ToolContent], is_error: bool) -> String {
    let mut text = String::new();
    let mut has_image = false;
    for c in content {
        match c {
            ToolContent::Text { text: t } if !t.is_empty() => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(t);
            }
            ToolContent::Image { .. } => has_image = true,
            ToolContent::Text { .. } => {}
        }
    }
    if text.is_empty() {
        text.push_str(if has_image {
            "(image output follows)"
        } else {
            "(no output)"
        });
    }
    if is_error {
        text.insert_str(0, "Error: ");
    }
    text
}

// ---------------------------------------------------------------------------
// Stream accumulation

struct CallAcc {
    index: u64,
    id: String,
    name: String,
    args: String,
}

/// Folds Chat Completions chunks into an [`AssistantTurn`].
pub(crate) struct ChatStream<'e> {
    events: &'e (dyn Fn(StreamEvent) + Send + Sync),
    /// True once anything was passed to `events`.
    pub(crate) emitted: bool,
    id_base: usize,
    id: Option<String>,
    model: String,
    text: String,
    calls: Vec<CallAcc>,
    finish: Option<String>,
    usage: Usage,
    done: bool,
}

impl<'e> ChatStream<'e> {
    pub(crate) fn new(events: &'e (dyn Fn(StreamEvent) + Send + Sync), id_base: usize) -> Self {
        Self {
            events,
            emitted: false,
            id_base,
            id: None,
            model: String::new(),
            text: String::new(),
            calls: Vec::new(),
            finish: None,
            usage: Usage::default(),
            done: false,
        }
    }

    fn emit(&mut self, ev: StreamEvent) {
        self.emitted = true;
        (self.events)(ev);
    }

    /// Handles one SSE event; breaks on `[DONE]`.
    pub(crate) fn on_sse(&mut self, ev: &SseEvent) -> Result<ControlFlow<()>> {
        let data = ev.data.trim();
        if data.is_empty() {
            return Ok(ControlFlow::Continue(()));
        }
        if data == "[DONE]" {
            self.done = true;
            return Ok(ControlFlow::Break(()));
        }
        let v: Value = serde_json::from_str(data)
            .map_err(|e| AgentError::protocol(format!("Could not parse a stream chunk: {e}")))?;
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let kind = err
                .get("type")
                .and_then(Value::as_str)
                .or_else(|| err.get("code").and_then(Value::as_str))
                .unwrap_or("server_error");
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| err.as_str())
                .unwrap_or_default();
            return Err(stream_error(kind, msg));
        }
        if self.id.is_none() {
            self.id = v.get("id").and_then(Value::as_str).map(str::to_string);
        }
        if let Some(model) = v.get("model").and_then(Value::as_str) {
            if self.model.is_empty() {
                self.model = model.to_string();
            }
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.apply_usage(u);
        }
        if let Some(choice) = v.get("choices").and_then(Value::as_array).and_then(|c| c.first()) {
            if let Some(delta) = choice.get("delta") {
                self.on_delta(delta);
            }
            if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish = Some(fr.to_string());
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn apply_usage(&mut self, u: &Value) {
        let read = |p: &str| u.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        let prompt = read("/prompt_tokens");
        let cached = read("/prompt_tokens_details/cached_tokens");
        self.usage = Usage {
            input_tokens: prompt.saturating_sub(cached),
            output_tokens: read("/completion_tokens"),
            cache_read_tokens: cached,
            cache_write_tokens: 0,
        };
    }

    fn on_delta(&mut self, d: &Value) {
        if let Some(t) = d.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            self.emit(StreamEvent::TextDelta(t.to_string()));
        }
        let reasoning = ["reasoning_content", "reasoning"]
            .iter()
            .find_map(|k| d.get(*k).and_then(Value::as_str).filter(|t| !t.is_empty()));
        if let Some(t) = reasoning {
            self.emit(StreamEvent::ThinkingDelta(t.to_string()));
        }
        if let Some(calls) = d.get("tool_calls").and_then(Value::as_array) {
            for c in calls {
                self.on_call_delta(c);
            }
        }
    }

    fn on_call_delta(&mut self, c: &Value) {
        let id = c.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let index = c.get("index").and_then(Value::as_u64);
        let found = match (index, id) {
            (Some(i), _) => self.calls.iter().position(|a| a.index == i),
            (None, Some(id)) => self.calls.iter().position(|a| a.id == id),
            (None, None) => self.calls.len().checked_sub(1),
        };
        let pos = found.unwrap_or_else(|| {
            let next = self.calls.len() as u64;
            self.calls.push(CallAcc {
                index: index.unwrap_or(next),
                id: String::new(),
                name: String::new(),
                args: String::new(),
            });
            self.calls.len() - 1
        });
        let acc = &mut self.calls[pos];
        if let Some(id) = id {
            if acc.id.is_empty() {
                acc.id = id.to_string();
            }
        }
        let mut started = None;
        if let Some(f) = c.get("function") {
            if let Some(n) = f.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
                if acc.name.is_empty() {
                    acc.name = n.to_string();
                    started = Some((acc.id.clone(), acc.name.clone()));
                }
            }
            match f.get("arguments") {
                Some(Value::String(s)) => acc.args.push_str(s),
                Some(v @ Value::Object(_)) => acc.args = v.to_string(),
                _ => {}
            }
        }
        if let Some((id, name)) = started {
            self.emit(StreamEvent::ToolUseStart { id, name });
        }
    }

    /// The completed turn, or an error when the stream was cut short.
    pub(crate) fn finish(mut self) -> Result<AssistantTurn> {
        if !self.done && self.finish.is_none() {
            return Err(AgentError::network(
                "The response stream ended before the reply was complete.",
            ));
        }
        self.calls.sort_by_key(|c| c.index);
        let has_calls = !self.calls.is_empty();
        let mut blocks = Vec::with_capacity(1 + self.calls.len());
        if !self.text.is_empty() {
            blocks.push(Block::Text {
                text: std::mem::take(&mut self.text),
            });
        }
        let mut invalid = Vec::new();
        for (k, call) in self.calls.into_iter().enumerate() {
            let id = if call.id.is_empty() {
                format!("call_{}_{}", self.id_base, k)
            } else {
                call.id
            };
            let input = match parse_tool_input(&call.args) {
                Ok(v) => v,
                Err(error) => {
                    invalid.push(InvalidToolInput {
                        id: id.clone(),
                        raw: call.args,
                        error,
                    });
                    json!({})
                }
            };
            blocks.push(Block::ToolUse {
                id,
                name: call.name,
                input,
            });
        }
        let stop_reason = match self.finish.as_deref() {
            Some("tool_calls") | Some("function_call") => StopReason::ToolUse,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            _ if has_calls => StopReason::ToolUse,
            Some("stop") | None => StopReason::EndTurn,
            Some(other) => StopReason::Other(other.to_string()),
        };
        Ok(AssistantTurn {
            id: self.id,
            model: self.model,
            blocks,
            stop_reason,
            stop_details: None,
            usage: self.usage,
            invalid_tool_inputs: invalid,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::SseParser;
    use crate::transcript::ToolSpec;
    use std::sync::Mutex;

    fn provider(base: &str, key: Option<&str>) -> OpenAiProvider {
        let mut cfg = OpenAiConfig::new(base);
        cfg.api_key = key.map(Secret::from);
        OpenAiProvider::with_http_client(cfg, Client::new()).unwrap()
    }

    fn run_stream(raw: &str, id_base: usize) -> (Result<AssistantTurn>, Vec<StreamEvent>) {
        let log = Mutex::new(Vec::new());
        let sink = |e: StreamEvent| log.lock().unwrap().push(e);
        let mut acc = ChatStream::new(&sink, id_base);
        let mut parser = SseParser::new();
        let mut evs = Vec::new();
        for chunk in raw.as_bytes().chunks(5) {
            parser.push(chunk, &mut evs);
        }
        parser.finish(&mut evs);
        let mut result = Ok(());
        for ev in &evs {
            match acc.on_sse(ev) {
                Ok(ControlFlow::Break(())) => break,
                Ok(ControlFlow::Continue(())) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let turn = result.and_then(|()| acc.finish());
        (turn, log.into_inner().unwrap())
    }

    fn sse(chunks: &[Value]) -> String {
        let mut out = String::new();
        for c in chunks {
            out.push_str(&format!("data: {c}\n\n"));
        }
        out.push_str("data: [DONE]\n\n");
        out
    }

    #[test]
    fn fragmented_tool_calls_and_usage() {
        let raw = sse(&[
            json!({"id": "c1", "model": "gpt-x", "choices": [{"index": 0, "delta": {"role": "assistant", "content": "On it"}}]}),
            json!({"choices": [{"index": 0, "delta": {"reasoning_content": "thinking..."}}]}),
            json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "call_a", "type": "function", "function": {"name": "edit", "arguments": ""}}]}}]}),
            json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "function": {"arguments": "{\"sce"}}]}}]}),
            json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 1, "id": "call_b", "type": "function", "function": {"name": "render", "arguments": "{}"}}]}}]}),
            json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "function": {"arguments": "ne\":\"a\"}"}}]}}]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 60}}}),
        ]);
        let (turn, events) = run_stream(&raw, 3);
        let turn = turn.unwrap();
        assert_eq!(turn.model, "gpt-x");
        assert_eq!(turn.stop_reason, StopReason::ToolUse);
        assert_eq!(
            turn.blocks,
            vec![
                Block::text("On it"),
                Block::ToolUse {
                    id: "call_a".into(),
                    name: "edit".into(),
                    input: json!({"scene": "a"})
                },
                Block::ToolUse {
                    id: "call_b".into(),
                    name: "render".into(),
                    input: json!({})
                },
            ]
        );
        assert_eq!(
            turn.usage,
            Usage {
                input_tokens: 40,
                output_tokens: 20,
                cache_read_tokens: 60,
                cache_write_tokens: 0
            }
        );
        assert_eq!(
            events,
            vec![
                StreamEvent::TextDelta("On it".into()),
                StreamEvent::ThinkingDelta("thinking...".into()),
                StreamEvent::ToolUseStart {
                    id: "call_a".into(),
                    name: "edit".into()
                },
                StreamEvent::ToolUseStart {
                    id: "call_b".into(),
                    name: "render".into()
                },
            ]
        );
    }

    #[test]
    fn missing_ids_indices_and_bad_arguments() {
        let raw = sse(&[
            json!({"choices": [{"delta": {"tool_calls": [{"function": {"name": "edit", "arguments": "{\"a\":"}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"function": {"arguments": "1}"}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"id": "x2", "function": {"name": "render", "arguments": {"k": 1}}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"index": 5, "function": {"name": "bad", "arguments": "{oops"}}]}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]);
        let turn = run_stream(&raw, 7).0.unwrap();
        assert_eq!(turn.stop_reason, StopReason::ToolUse);
        assert_eq!(
            turn.blocks,
            vec![
                Block::ToolUse {
                    id: "call_7_0".into(),
                    name: "edit".into(),
                    input: json!({"a": 1})
                },
                Block::ToolUse {
                    id: "x2".into(),
                    name: "render".into(),
                    input: json!({"k": 1})
                },
                Block::ToolUse {
                    id: "call_7_2".into(),
                    name: "bad".into(),
                    input: json!({})
                },
            ]
        );
        assert_eq!(turn.invalid_tool_inputs.len(), 1);
        assert_eq!(turn.invalid_tool_inputs[0].raw, "{oops");
    }

    #[test]
    fn finish_reasons_and_errors() {
        let raw = sse(&[json!({"choices": [{"delta": {"content": "x"}, "finish_reason": "length"}]})]);
        assert_eq!(run_stream(&raw, 0).0.unwrap().stop_reason, StopReason::MaxTokens);
        let raw = sse(&[json!({"choices": [{"delta": {}, "finish_reason": "content_filter"}]})]);
        assert_eq!(run_stream(&raw, 0).0.unwrap().stop_reason, StopReason::Refusal);
        let raw = "data: {\"error\": {\"message\": \"model overloaded\", \"type\": \"server_error\"}}\n\n";
        let err = run_stream(raw, 0).0.unwrap_err();
        assert!(err.is_retryable());
        assert!(err.message().contains("model overloaded"));
        let raw = "data: {\"choices\": [{\"delta\": {\"content\": \"x\"}}]}\n\n";
        assert_eq!(run_stream(raw, 0).0.unwrap_err().kind(), crate::ErrorKind::Network);
    }

    #[test]
    fn request_body_with_tool_images_follow_up() {
        let p = provider("http://localhost:11434/v1", None);
        let tools = vec![ToolSpec::new("render", "Render a scene", json!({"type": "object"}))];
        let msgs = vec![
            Message::user_text("draw a cat"),
            Message::assistant(vec![
                Block::Thinking {
                    thinking: "t".into(),
                    signature: "s".into(),
                },
                Block::text("Rendering."),
                Block::ToolUse {
                    id: "c1".into(),
                    name: "render".into(),
                    input: json!({"scene": "a"}),
                },
                Block::ToolUse {
                    id: "c2".into(),
                    name: "render".into(),
                    input: json!({}),
                },
            ]),
            Message::user(vec![
                Block::ToolResult {
                    tool_use_id: "c1".into(),
                    content: vec![
                        ToolContent::Text { text: "ok".into() },
                        ToolContent::Image {
                            media_type: "image/png".into(),
                            data_b64: "AAA".into(),
                        },
                    ],
                    is_error: false,
                },
                Block::ToolResult {
                    tool_use_id: "c2".into(),
                    content: vec![ToolContent::Text { text: "boom".into() }],
                    is_error: true,
                },
            ]),
            Message::assistant(vec![Block::ToolUse {
                id: "c3".into(),
                name: "render".into(),
                input: json!({}),
            }]),
            Message::user(vec![Block::ToolResult {
                tool_use_id: "c3".into(),
                content: vec![],
                is_error: false,
            }]),
            Message::user(vec![
                Block::text("and this"),
                Block::Image {
                    media_type: "image/jpeg".into(),
                    data_b64: "BBB".into(),
                },
            ]),
        ];
        let req = TurnRequest::new("llama3", "Be brief.", &tools, &msgs, 64_000);
        let body = serde_json::to_value(p.body(&req)).unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"], json!({"include_usage": true}));
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("max_completion_tokens").is_none());
        assert!(body.get("tool_choice").is_none());
        assert_eq!(
            body["tools"],
            json!([{"type": "function", "function": {"name": "render", "description": "Render a scene", "parameters": {"type": "object"}}}])
        );
        let expected = json!([
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "draw a cat"},
            {"role": "assistant", "content": "Rendering.", "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "render", "arguments": "{\"scene\":\"a\"}"}},
                {"id": "c2", "type": "function", "function": {"name": "render", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "c1", "content": "ok"},
            {"role": "tool", "tool_call_id": "c2", "content": "Error: boom"},
            {"role": "user", "content": [
                {"type": "text", "text": "Images returned by tool call c1:"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAA"}}
            ]},
            {"role": "assistant", "content": null, "tool_calls": [
                {"id": "c3", "type": "function", "function": {"name": "render", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "c3", "content": "(no output)"},
            {"role": "user", "content": [
                {"type": "text", "text": "and this"},
                {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,BBB"}}
            ]}
        ]);
        assert_eq!(body["messages"], expected);
        assert!(p.headers().unwrap().get(AUTHORIZATION).is_none());
    }

    #[test]
    fn official_host_and_auth_header() {
        let p = provider(DEFAULT_BASE_URL, Some("sk-abc"));
        let msgs = vec![Message::user_text("hi")];
        let tools = vec![ToolSpec::new("t", "d", json!({}))];
        let mut req = TurnRequest::new("gpt-5", "", &tools, &msgs, 500);
        req.allow_tools = false;
        let body = serde_json::to_value(p.body(&req)).unwrap();
        assert_eq!(body["max_completion_tokens"], 500);
        assert_eq!(body["tool_choice"], "none");
        let h = p.headers().unwrap();
        assert_eq!(h[AUTHORIZATION], "Bearer sk-abc");
        assert!(h[AUTHORIZATION].is_sensitive());
        assert_eq!(p.url, "https://api.openai.com/v1/chat/completions");
        assert!(!format!("{p:?}").contains("sk-abc"));

        let mut cfg = OpenAiConfig::new("http://h/v1");
        cfg.max_tokens_param = MaxTokensParam::MaxTokens;
        let p = OpenAiProvider::with_http_client(cfg, Client::new()).unwrap();
        let req = TurnRequest::new("m", "", &[], &msgs, 77);
        assert_eq!(serde_json::to_value(p.body(&req)).unwrap()["max_tokens"], 77);
    }
}
