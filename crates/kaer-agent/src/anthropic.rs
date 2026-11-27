//! Anthropic Messages API provider (raw HTTP + SSE streaming).
//!
//! Request shape: streamed, `max_tokens` from the caller, top-level
//! `cache_control` (automatic prompt caching of the growing conversation)
//! plus an explicit breakpoint at the end of the static prefix (the system
//! prompt, or the last tool when there is none), adaptive thinking with
//! summarized display on adaptive-capable models, `output_config.effort`,
//! `tool_choice: auto` (or `none` for tool-less turns such as compaction).
//! Never sends `temperature`, `top_p` or `top_k`, and never prefills.
//!
//! Official-host extras (`api.anthropic.com` only, since proxies may reject
//! them): `eager_input_streaming` on every tool, refusal fallbacks
//! (`fallbacks: "default"`) for the models that support them, and
//! `thinking.block_binding.prefix_mismatch_behavior: "drop_block"`.
//!
//! Replay: thinking blocks (with signatures), `redacted_thinking`, fallback
//! markers and unknown blocks are stored verbatim and replayed unchanged.
//! After a refusal fallback, thinking / tool-use / unknown blocks that precede
//! the last `fallback` block of a turn are omitted from the request (the
//! declined partial), deterministically on every request.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::ControlFlow;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{AgentError, Result};
use crate::http::{
    default_client, header_value, join_url, parse_base_url, post, read_sse, stream_error, with_retries, AttemptError,
    RetryPolicy, Secret,
};
use crate::provider::{
    parse_tool_input, AssistantTurn, Effort, InvalidToolInput, Provider, StopReason, StreamEvent, TurnRequest,
};
use crate::sse::SseEvent;
use crate::transcript::{Block, Message, Role, ToolContent, Usage};

/// Provider id stored on threads and opaque blocks.
pub const PROVIDER_ID: &str = "anthropic";
/// Default API base URL.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// `anthropic-version` header value.
pub const API_VERSION: &str = "2026-10-21";
/// Default model.
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
/// Default output limit per turn.
pub const DEFAULT_MAX_TOKENS: u32 = 64_000;
/// Beta enabling server-side refusal fallbacks (`fallbacks: "default"`).
pub const BETA_SERVER_SIDE_FALLBACK: &str = "server-side-fallback-2026-07-01";
/// Beta enabling `thinking.block_binding`.
pub const BETA_THINKING_BINDING: &str = "thinking-binding-controls-2026-08-01";

const OFFICIAL_HOST: &str = "api.anthropic.com";
const FALLBACK_MODELS: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];

/// Settings for [`AnthropicProvider`].
#[derive(Debug, Clone)]
pub struct AnthropicConfig {
    /// API key (sent as `x-api-key`; never logged).
    pub api_key: Secret,
    /// Base URL (default [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// Opt into server-side refusal fallbacks where supported (default true).
    pub refusal_fallback: bool,
    /// Additional `anthropic-beta` values.
    pub extra_betas: Vec<String>,
    /// Retry policy for transient failures.
    pub retry: RetryPolicy,
    /// Fail a request that sends nothing for this long, while waiting for
    /// the response headers or between stream chunks (default 300 s).
    pub idle_timeout: Duration,
}

impl AnthropicConfig {
    /// Defaults with the given key.
    pub fn new(api_key: impl Into<Secret>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
            refusal_fallback: true,
            extra_betas: Vec::new(),
            retry: RetryPolicy::default(),
            idle_timeout: Duration::from_secs(300),
        }
    }
}

/// Anthropic Messages API client.
pub struct AnthropicProvider {
    cfg: AnthropicConfig,
    http: Client,
    url: String,
    official: bool,
}

impl fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("cfg", &self.cfg)
            .field("url", &self.url)
            .finish()
    }
}

impl AnthropicProvider {
    /// Creates a provider with its own HTTP client.
    pub fn new(cfg: AnthropicConfig) -> Result<Self> {
        let http = default_client()?;
        Self::with_http_client(cfg, http)
    }

    /// Creates a provider using `http` (share one client per process).
    pub fn with_http_client(cfg: AnthropicConfig, http: Client) -> Result<Self> {
        if cfg.api_key.is_empty() {
            return Err(AgentError::config(
                "No Anthropic API key is set. Add one in Settings > Assistant.",
            ));
        }
        let base = parse_base_url(&cfg.base_url)?;
        let official = base.scheme() == "https" && base.host_str() == Some(OFFICIAL_HOST);
        let url = join_url(&cfg.base_url, "/v1/messages");
        Ok(Self {
            cfg,
            http,
            url,
            official,
        })
    }

    /// True when the base URL is the official API host.
    pub fn is_official_host(&self) -> bool {
        self.official
    }

    /// `anthropic-beta` values sent for `model`.
    pub fn betas(&self, model: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if self.fallback_enabled(model) {
            out.push(BETA_SERVER_SIDE_FALLBACK.to_string());
        }
        if self.official && is_adaptive_model(model) {
            out.push(BETA_THINKING_BINDING.to_string());
        }
        for b in &self.cfg.extra_betas {
            let b = b.trim();
            if !b.is_empty() && !out.iter().any(|x| x == b) {
                out.push(b.to_string());
            }
        }
        out
    }

    fn fallback_enabled(&self, model: &str) -> bool {
        self.official && self.cfg.refusal_fallback && supports_refusal_fallback(model)
    }

    pub(crate) fn headers(&self, model: &str) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        h.insert("x-api-key", header_value(self.cfg.api_key.expose().trim(), true)?);
        h.insert("anthropic-version", HeaderValue::from_static(API_VERSION));
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        let betas = self.betas(model);
        if !betas.is_empty() {
            h.insert("anthropic-beta", header_value(&betas.join(","), false)?);
        }
        Ok(h)
    }

    pub(crate) fn body<'a>(&self, req: &TurnRequest<'a>) -> RequestBody<'a> {
        let adaptive = is_adaptive_model(req.model);
        let eager = self.official.then_some(true);
        RequestBody {
            model: req.model,
            max_tokens: req.max_tokens,
            stream: true,
            cache_control: TypeOnly { kind: "ephemeral" },
            system: (!req.system.is_empty()).then(|| {
                vec![SystemBlock {
                    kind: "text",
                    text: req.system,
                    cache_control: TypeOnly { kind: "ephemeral" },
                }]
            }),
            tools: req
                .tools
                .iter()
                .enumerate()
                .map(|(i, t)| ToolOut {
                    name: &t.name,
                    description: &t.description,
                    input_schema: &t.input_schema,
                    eager_input_streaming: eager,
                    cache_control: (req.system.is_empty() && i + 1 == req.tools.len())
                        .then_some(TypeOnly { kind: "ephemeral" }),
                })
                .collect(),
            tool_choice: (!req.tools.is_empty()).then_some(TypeOnly {
                kind: if req.allow_tools { "auto" } else { "none" },
            }),
            thinking: adaptive.then(|| ThinkingOut {
                kind: "adaptive",
                display: "summarized",
                block_binding: self.official.then_some(BlockBinding {
                    prefix_mismatch_behavior: "drop_block",
                }),
            }),
            output_config: if adaptive {
                req.effort.map(|effort| OutputConfig { effort })
            } else {
                None
            },
            fallbacks: self.fallback_enabled(req.model).then_some("default"),
            messages: req.all_messages().filter_map(message_out).collect(),
        }
    }

    async fn attempt(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: &CancellationToken,
    ) -> std::result::Result<AssistantTurn, AttemptError> {
        let resp = post(&self.http, &self.url, headers, body, self.cfg.idle_timeout, cancel).await?;
        let mut acc = AnthropicStream::new(events);
        let read = read_sse(resp, cancel, self.cfg.idle_timeout, |ev| acc.on_sse(&ev)).await;
        let streamed = acc.emitted;
        read.and_then(|()| acc.finish())
            .map_err(|err| AttemptError { err, streamed })
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn max_output_tokens(&self, model: &str) -> Option<u32> {
        max_output_tokens(model)
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        context_window(model)
    }

    async fn stream_turn(
        &self,
        req: TurnRequest<'_>,
        events: &(dyn Fn(StreamEvent) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<AssistantTurn> {
        let headers = self.headers(req.model)?;
        let body = serde_json::to_vec(&self.body(&req))
            .map_err(|e| AgentError::protocol(format!("Could not encode the request: {e}")))?;
        with_retries(&self.cfg.retry, &cancel, events, || {
            self.attempt(&headers, &body, events, &cancel)
        })
        .await
    }
}

// ---------------------------------------------------------------------------
// Model capabilities

/// Family and (major, minor) version of a Claude model id, e.g.
/// `claude-opus-5-5` → `("opus", (5, 5))`. Date suffixes are ignored.
fn model_family(model: &str) -> Option<(&str, (u32, u32))> {
    let start = model.find("claude-")?;
    let mut parts = model[start + "claude-".len()..].split('-');
    let family = parts.next()?;
    if family.is_empty() || !family.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let short_num = |p: &str| -> Option<u32> {
        if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit()) {
            None
        } else {
            p.parse().ok()
        }
    };
    let major = short_num(parts.next()?)?;
    let minor = parts.next().and_then(short_num).unwrap_or(0);
    Some((family, (major, minor)))
}

/// True for models that take `thinking: {type: "adaptive"}`: Opus ≥ 4.6,
/// Sonnet ≥ 4.6, Haiku ≥ 5, and every Fable / Mythos model.
pub fn is_adaptive_model(model: &str) -> bool {
    match model_family(model) {
        Some(("opus", v)) | Some(("sonnet", v)) => v >= (4, 6),
        Some(("haiku", v)) => v.0 >= 5,
        Some(("fable", _)) | Some(("mythos", _)) => true,
        _ => false,
    }
}

/// Largest `max_tokens` of `model`: 128K on adaptive models, unknown
/// (`None`) otherwise.
pub fn max_output_tokens(model: &str) -> Option<u32> {
    is_adaptive_model(model).then_some(128_000)
}

/// Context window of `model`: 1M tokens on adaptive models, 200K on earlier
/// Claude models, unknown (`None`) for other ids.
pub fn context_window(model: &str) -> Option<u64> {
    if is_adaptive_model(model) {
        Some(1_000_000)
    } else {
        model_family(model).map(|_| 200_000)
    }
}

/// True for models that accept `fallbacks: "default"`.
pub fn supports_refusal_fallback(model: &str) -> bool {
    FALLBACK_MODELS.contains(&strip_date_suffix(model.trim()))
}

fn strip_date_suffix(model: &str) -> &str {
    match model.rsplit_once('-') {
        Some((head, tail)) if tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => model,
    }
}

// ---------------------------------------------------------------------------
// Request body (borrows the transcript; nothing large is copied)

#[derive(Serialize)]
pub(crate) struct RequestBody<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    cache_control: TypeOnly,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<Vec<SystemBlock<'a>>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ToolOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<TypeOnly>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<ThinkingOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<OutputConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallbacks: Option<&'static str>,
    messages: Vec<MessageOut<'a>>,
}

#[derive(Serialize)]
struct TypeOnly {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct SystemBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    cache_control: TypeOnly,
}

#[derive(Serialize)]
struct ToolOut<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    eager_input_streaming: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<TypeOnly>,
}

#[derive(Serialize)]
struct ThinkingOut {
    #[serde(rename = "type")]
    kind: &'static str,
    display: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    block_binding: Option<BlockBinding>,
}

#[derive(Serialize)]
struct BlockBinding {
    prefix_mismatch_behavior: &'static str,
}

#[derive(Serialize)]
struct OutputConfig {
    effort: Effort,
}

#[derive(Serialize)]
struct MessageOut<'a> {
    role: Role,
    content: Vec<BlockOut<'a>>,
}

#[derive(Serialize)]
struct ImageSource<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'a str,
    data: &'a str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum BlockOut<'a> {
    Text {
        #[serde(rename = "type")]
        kind: &'static str,
        text: &'a str,
    },
    Image {
        #[serde(rename = "type")]
        kind: &'static str,
        source: ImageSource<'a>,
    },
    ToolUse {
        #[serde(rename = "type")]
        kind: &'static str,
        id: &'a str,
        name: &'a str,
        input: &'a Value,
    },
    ToolResult {
        #[serde(rename = "type")]
        kind: &'static str,
        tool_use_id: &'a str,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        content: Vec<PartOut<'a>>,
        #[serde(skip_serializing_if = "is_false")]
        is_error: bool,
    },
    Thinking {
        #[serde(rename = "type")]
        kind: &'static str,
        thinking: &'a str,
        signature: &'a str,
    },
    Raw(&'a Value),
}

#[derive(Serialize)]
#[serde(untagged)]
enum PartOut<'a> {
    Text {
        #[serde(rename = "type")]
        kind: &'static str,
        text: &'a str,
    },
    Image {
        #[serde(rename = "type")]
        kind: &'static str,
        source: ImageSource<'a>,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn image_source<'a>(media_type: &'a str, data: &'a str) -> ImageSource<'a> {
    ImageSource {
        kind: "base64",
        media_type,
        data,
    }
}

/// One message on the wire, or `None` when nothing in it is sendable.
fn message_out(m: &Message) -> Option<MessageOut<'_>> {
    let boundary = match m.role {
        Role::Assistant => m.content.iter().rposition(Block::is_fallback_marker),
        Role::User => None,
    };
    let content: Vec<BlockOut<'_>> = m
        .content
        .iter()
        .enumerate()
        .filter_map(|(i, b)| block_out(b, boundary.is_some_and(|f| i < f)))
        .collect();
    (!content.is_empty()).then_some(MessageOut { role: m.role, content })
}

fn block_out(b: &Block, before_fallback: bool) -> Option<BlockOut<'_>> {
    match b {
        Block::Text { text } => (!text.is_empty()).then_some(BlockOut::Text { kind: "text", text }),
        Block::Image { media_type, data_b64 } => Some(BlockOut::Image {
            kind: "image",
            source: image_source(media_type, data_b64),
        }),
        Block::ToolUse { id, name, input } => (!before_fallback).then_some(BlockOut::ToolUse {
            kind: "tool_use",
            id,
            name,
            input,
        }),
        Block::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => Some(BlockOut::ToolResult {
            kind: "tool_result",
            tool_use_id,
            content: content.iter().filter_map(part_out).collect(),
            is_error: *is_error,
        }),
        Block::Thinking { thinking, signature } => {
            (!before_fallback && !signature.is_empty()).then_some(BlockOut::Thinking {
                kind: "thinking",
                thinking,
                signature,
            })
        }
        Block::Opaque { provider, json } => {
            if provider != PROVIDER_ID {
                return None;
            }
            let kind = json.get("type").and_then(Value::as_str);
            let keep = !before_fallback || matches!(kind, Some("text") | Some("fallback"));
            keep.then_some(BlockOut::Raw(json))
        }
    }
}

fn part_out(c: &ToolContent) -> Option<PartOut<'_>> {
    match c {
        ToolContent::Text { text } => (!text.is_empty()).then_some(PartOut::Text { kind: "text", text }),
        ToolContent::Image { media_type, data_b64 } => Some(PartOut::Image {
            kind: "image",
            source: image_source(media_type, data_b64),
        }),
    }
}

// ---------------------------------------------------------------------------
// Stream accumulation

enum Acc {
    Text {
        text: String,
        citations: Vec<Value>,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    ToolUse {
        id: String,
        name: String,
        start_input: Value,
        partial: String,
        got_delta: bool,
    },
    Opaque {
        json: Value,
        partial: String,
        got_delta: bool,
    },
}

/// Folds Anthropic SSE events into an [`AssistantTurn`].
pub(crate) struct AnthropicStream<'e> {
    events: &'e (dyn Fn(StreamEvent) + Send + Sync),
    /// True once anything was passed to `events`.
    pub(crate) emitted: bool,
    id: Option<String>,
    model: String,
    open: BTreeMap<usize, Acc>,
    done: BTreeMap<usize, Block>,
    invalid: Vec<InvalidToolInput>,
    stop_reason: Option<StopReason>,
    stop_details: Option<Value>,
    usage: Usage,
    stopped: bool,
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn index_of(v: &Value) -> Result<usize> {
    v.get("index")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .ok_or_else(|| AgentError::protocol("A stream event is missing its block index."))
}

fn apply_usage(usage: &mut Usage, u: &Value) {
    let read = |k: &str| u.get(k).and_then(Value::as_u64);
    if let Some(v) = read("input_tokens") {
        usage.input_tokens = v;
    }
    if let Some(v) = read("output_tokens") {
        usage.output_tokens = v;
    }
    if let Some(v) = read("cache_read_input_tokens") {
        usage.cache_read_tokens = v;
    }
    if let Some(v) = read("cache_creation_input_tokens") {
        usage.cache_write_tokens = v;
    }
}

impl<'e> AnthropicStream<'e> {
    pub(crate) fn new(events: &'e (dyn Fn(StreamEvent) + Send + Sync)) -> Self {
        Self {
            events,
            emitted: false,
            id: None,
            model: String::new(),
            open: BTreeMap::new(),
            done: BTreeMap::new(),
            invalid: Vec::new(),
            stop_reason: None,
            stop_details: None,
            usage: Usage::default(),
            stopped: false,
        }
    }

    fn emit(&mut self, ev: StreamEvent) {
        self.emitted = true;
        (self.events)(ev);
    }

    /// Handles one SSE event; breaks after `message_stop`.
    pub(crate) fn on_sse(&mut self, ev: &SseEvent) -> Result<ControlFlow<()>> {
        if ev.data.trim().is_empty() {
            return Ok(ControlFlow::Continue(()));
        }
        let mut v: Value = serde_json::from_str(&ev.data)
            .map_err(|e| AgentError::protocol(format!("Could not parse a stream event: {e}")))?;
        let kind = v
            .get("type")
            .and_then(Value::as_str)
            .or(ev.event.as_deref())
            .unwrap_or_default()
            .to_string();
        match kind.as_str() {
            "message_start" => self.on_message_start(&v),
            "content_block_start" => self.on_block_start(&mut v)?,
            "content_block_delta" => self.on_delta(&v)?,
            "content_block_stop" => self.on_block_stop(&v)?,
            "message_delta" => self.on_message_delta(&v),
            "message_stop" => {
                self.stopped = true;
                return Ok(ControlFlow::Break(()));
            }
            "error" => {
                let kind = v.pointer("/error/type").and_then(Value::as_str).unwrap_or("api_error");
                let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or_default();
                return Err(stream_error(kind, msg));
            }
            _ => {} // ping and future event types
        }
        Ok(ControlFlow::Continue(()))
    }

    fn on_message_start(&mut self, v: &Value) {
        let Some(m) = v.get("message") else { return };
        self.id = m.get("id").and_then(Value::as_str).map(str::to_string);
        if let Some(model) = m.get("model").and_then(Value::as_str) {
            self.model = model.to_string();
        }
        if let Some(u) = m.get("usage") {
            apply_usage(&mut self.usage, u);
        }
    }

    fn on_block_start(&mut self, v: &mut Value) -> Result<()> {
        let index = index_of(v)?;
        let block = v.get_mut("content_block").map(Value::take).unwrap_or(Value::Null);
        let kind = block.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let acc = match kind.as_str() {
            "text" => Acc::Text {
                text: str_field(&block, "text"),
                citations: block
                    .get("citations")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            },
            "thinking" => Acc::Thinking {
                thinking: str_field(&block, "thinking"),
                signature: str_field(&block, "signature"),
            },
            "tool_use" => {
                let id = str_field(&block, "id");
                let name = str_field(&block, "name");
                self.emit(StreamEvent::ToolUseStart {
                    id: id.clone(),
                    name: name.clone(),
                });
                Acc::ToolUse {
                    id,
                    name,
                    start_input: block.get("input").cloned().unwrap_or_else(|| json!({})),
                    partial: String::new(),
                    got_delta: false,
                }
            }
            "fallback" => {
                // Streamed content is never invalidated by a fallback: the
                // fallback model continues from the partial text, so nothing
                // shown so far is superseded.
                if let Some(m) = block.pointer("/to/model").and_then(Value::as_str) {
                    self.model = m.to_string();
                }
                Acc::Opaque {
                    json: block,
                    partial: String::new(),
                    got_delta: false,
                }
            }
            _ => Acc::Opaque {
                json: block,
                partial: String::new(),
                got_delta: false,
            },
        };
        self.open.insert(index, acc);
        Ok(())
    }

    fn on_delta(&mut self, v: &Value) -> Result<()> {
        let index = index_of(v)?;
        let Some(delta) = v.get("delta") else { return Ok(()) };
        let dtype = delta.get("type").and_then(Value::as_str).unwrap_or_default();
        let Some(acc) = self.open.get_mut(&index) else {
            return Ok(()); // delta for a block that never started: ignore
        };
        let piece = |k: &str| delta.get(k).and_then(Value::as_str).unwrap_or_default();
        match (dtype, acc) {
            ("text_delta", Acc::Text { text, .. }) => {
                let t = piece("text");
                text.push_str(t);
                self.emitted = true;
                (self.events)(StreamEvent::TextDelta(t.to_string()));
            }
            ("thinking_delta", Acc::Thinking { thinking, .. }) => {
                let t = piece("thinking");
                thinking.push_str(t);
                self.emitted = true;
                (self.events)(StreamEvent::ThinkingDelta(t.to_string()));
            }
            ("signature_delta", Acc::Thinking { signature, .. }) => signature.push_str(piece("signature")),
            ("input_json_delta", Acc::ToolUse { partial, got_delta, .. })
            | ("input_json_delta", Acc::Opaque { partial, got_delta, .. }) => {
                partial.push_str(piece("partial_json"));
                *got_delta = true;
            }
            ("citations_delta", Acc::Text { citations, .. }) => {
                if let Some(c) = delta.get("citation") {
                    citations.push(c.clone());
                }
            }
            ("text_delta", Acc::Opaque { json, .. }) => append_str_field(json, "text", piece("text")),
            ("thinking_delta", Acc::Opaque { json, .. }) => append_str_field(json, "thinking", piece("thinking")),
            ("signature_delta", Acc::Opaque { json, .. }) => append_str_field(json, "signature", piece("signature")),
            _ => {}
        }
        Ok(())
    }

    fn on_block_stop(&mut self, v: &Value) -> Result<()> {
        let index = index_of(v)?;
        if let Some(acc) = self.open.remove(&index) {
            if let Some(block) = self.finalize(acc) {
                self.done.insert(index, block);
            }
        }
        Ok(())
    }

    fn on_message_delta(&mut self, v: &Value) {
        if let Some(d) = v.get("delta") {
            if let Some(sr) = d.get("stop_reason").and_then(Value::as_str) {
                self.stop_reason = Some(StopReason::parse(sr));
            }
            if let Some(sd) = d.get("stop_details").filter(|sd| !sd.is_null()) {
                self.stop_details = Some(sd.clone());
            }
        }
        if let Some(u) = v.get("usage") {
            apply_usage(&mut self.usage, u);
        }
    }

    fn finalize(&mut self, acc: Acc) -> Option<Block> {
        match acc {
            Acc::Text { text, citations } => {
                if !citations.is_empty() {
                    Some(Block::Opaque {
                        provider: PROVIDER_ID.to_string(),
                        json: json!({"type": "text", "text": text, "citations": citations}),
                    })
                } else {
                    (!text.is_empty()).then_some(Block::Text { text })
                }
            }
            Acc::Thinking { thinking, signature } => Some(Block::Thinking { thinking, signature }),
            Acc::ToolUse {
                id,
                name,
                start_input,
                partial,
                got_delta,
            } => {
                let input = if got_delta {
                    match parse_tool_input(&partial) {
                        Ok(v) => v,
                        Err(error) => {
                            self.invalid.push(InvalidToolInput {
                                id: id.clone(),
                                raw: partial,
                                error,
                            });
                            json!({})
                        }
                    }
                } else if start_input.is_object() {
                    start_input
                } else {
                    json!({})
                };
                Some(Block::ToolUse { id, name, input })
            }
            Acc::Opaque {
                mut json,
                partial,
                got_delta,
            } => {
                if got_delta {
                    if let (Ok(input), Some(obj)) = (parse_tool_input(&partial), json.as_object_mut()) {
                        obj.insert("input".to_string(), input);
                    }
                }
                Some(Block::Opaque {
                    provider: PROVIDER_ID.to_string(),
                    json,
                })
            }
        }
    }

    /// The completed turn, or an error when the stream was cut short.
    pub(crate) fn finish(mut self) -> Result<AssistantTurn> {
        if !self.stopped && self.stop_reason.is_none() {
            return Err(AgentError::network(
                "The response stream ended before the reply was complete.",
            ));
        }
        let open = std::mem::take(&mut self.open);
        for (index, acc) in open {
            if let Some(block) = self.finalize(acc) {
                self.done.insert(index, block);
            }
        }
        Ok(AssistantTurn {
            id: self.id,
            model: self.model,
            blocks: self.done.into_values().collect(),
            stop_reason: self.stop_reason.unwrap_or(StopReason::EndTurn),
            stop_details: self.stop_details,
            usage: self.usage,
            invalid_tool_inputs: self.invalid,
        })
    }
}

fn append_str_field(json: &mut Value, key: &str, piece: &str) {
    if let Some(obj) = json.as_object_mut() {
        let entry = obj.entry(key.to_string()).or_insert_with(|| Value::String(String::new()));
        if let Value::String(s) = entry {
            s.push_str(piece);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::SseParser;
    use crate::transcript::ToolSpec;
    use std::sync::Mutex;

    fn provider(base: &str, fallback: bool) -> AnthropicProvider {
        let mut cfg = AnthropicConfig::new("sk-test-key");
        cfg.base_url = base.to_string();
        cfg.refusal_fallback = fallback;
        AnthropicProvider::with_http_client(cfg, Client::new()).unwrap()
    }

    fn tools() -> Vec<ToolSpec> {
        vec![
            ToolSpec::new("edit", "Edit a scene", json!({"type": "object", "properties": {"scene": {"type": "string"}}, "required": ["scene"]})),
            ToolSpec::new("render", "Render", json!({"type": "object"})),
        ]
    }

    fn run_stream(raw: &str) -> (Result<AssistantTurn>, Vec<StreamEvent>, bool) {
        let log = Mutex::new(Vec::new());
        let sink = |e: StreamEvent| log.lock().unwrap().push(e);
        let mut acc = AnthropicStream::new(&sink);
        let mut parser = SseParser::new();
        let mut evs = Vec::new();
        // feed in small uneven chunks to exercise the parser too
        for chunk in raw.as_bytes().chunks(7) {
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
        let emitted = acc.emitted;
        let turn = result.and_then(|()| acc.finish());
        (turn, log.into_inner().unwrap(), emitted)
    }

    fn sse(events: &[Value]) -> String {
        let mut out = String::new();
        for e in events {
            let t = e["type"].as_str().unwrap();
            out.push_str(&format!("event: {t}\r\ndata: {e}\r\n\r\n"));
        }
        out
    }

    #[test]
    fn recorded_stream_to_turn() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "msg_1", "model": "claude-opus-5-5", "usage": {"input_tokens": 10, "cache_read_input_tokens": 5, "cache_creation_input_tokens": 3, "output_tokens": 1}}}),
            json!({"type": "ping"}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Plan the "}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "edit."}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig=="}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "redacted_thinking", "data": "opaque=="}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "text_delta", "text": "Drawing "}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "text_delta", "text": "now."}}),
            json!({"type": "content_block_stop", "index": 2}),
            json!({"type": "content_block_start", "index": 3, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "edit", "input": {}}}),
            json!({"type": "content_block_delta", "index": 3, "delta": {"type": "input_json_delta", "partial_json": "{\"sce"}}),
            json!({"type": "content_block_delta", "index": 3, "delta": {"type": "input_json_delta", "partial_json": "ne\": \"a\", \"n\""}}),
            json!({"type": "content_block_delta", "index": 3, "delta": {"type": "input_json_delta", "partial_json": ": [1, 2]}"}}),
            json!({"type": "content_block_stop", "index": 3}),
            json!({"type": "content_block_start", "index": 4, "content_block": {"type": "tool_use", "id": "toolu_2", "name": "render", "input": {}}}),
            json!({"type": "content_block_stop", "index": 4}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": null}, "usage": {"output_tokens": 42}}),
            json!({"type": "message_stop"}),
        ]);
        let (turn, events, emitted) = run_stream(&raw);
        let turn = turn.unwrap();
        assert!(emitted);
        assert_eq!(turn.id.as_deref(), Some("msg_1"));
        assert_eq!(turn.model, "claude-opus-5-5");
        assert_eq!(turn.stop_reason, StopReason::ToolUse);
        assert_eq!(
            turn.usage,
            Usage {
                input_tokens: 10,
                output_tokens: 42,
                cache_read_tokens: 5,
                cache_write_tokens: 3
            }
        );
        assert_eq!(
            turn.blocks,
            vec![
                Block::Thinking {
                    thinking: "Plan the edit.".into(),
                    signature: "sig==".into()
                },
                Block::Opaque {
                    provider: "anthropic".into(),
                    json: json!({"type": "redacted_thinking", "data": "opaque=="})
                },
                Block::text("Drawing now."),
                Block::ToolUse {
                    id: "toolu_1".into(),
                    name: "edit".into(),
                    input: json!({"scene": "a", "n": [1, 2]})
                },
                Block::ToolUse {
                    id: "toolu_2".into(),
                    name: "render".into(),
                    input: json!({})
                },
            ]
        );
        assert!(turn.invalid_tool_inputs.is_empty());
        assert_eq!(
            events,
            vec![
                StreamEvent::ThinkingDelta("Plan the ".into()),
                StreamEvent::ThinkingDelta("edit.".into()),
                StreamEvent::TextDelta("Drawing ".into()),
                StreamEvent::TextDelta("now.".into()),
                StreamEvent::ToolUseStart {
                    id: "toolu_1".into(),
                    name: "edit".into()
                },
                StreamEvent::ToolUseStart {
                    id: "toolu_2".into(),
                    name: "render".into()
                },
            ]
        );
    }

    #[test]
    fn fallback_block_is_kept_and_earlier_text_is_not_superseded() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "claude-opus-5-5", "usage": {}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Partial"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "fallback", "from": {"model": "claude-opus-5-5"}, "to": {"model": "claude-opus-4-8"}}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "text_delta", "text": "Full answer"}}),
            json!({"type": "content_block_stop", "index": 2}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 3}}),
            json!({"type": "message_stop"}),
        ]);
        let (turn, events, _) = run_stream(&raw);
        let turn = turn.unwrap();
        assert_eq!(turn.model, "claude-opus-4-8");
        assert_eq!(turn.blocks.len(), 3);
        assert!(turn.blocks[1].is_fallback_marker());
        assert_eq!(
            turn.blocks[1],
            Block::Opaque {
                provider: "anthropic".into(),
                json: json!({"type": "fallback", "from": {"model": "claude-opus-5-5"}, "to": {"model": "claude-opus-4-8"}})
            }
        );
        // streamed content is never invalidated: the fallback model continues
        // from the partial text, so nothing before the marker is superseded
        assert_eq!(
            events,
            vec![
                StreamEvent::TextDelta("Partial".into()),
                StreamEvent::TextDelta("Full answer".into()),
            ]
        );
    }

    #[test]
    fn invalid_tool_json_is_reported_not_parsed_leniently() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "t1", "name": "edit", "input": {}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"scene\": \"a\"b\"}"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ]);
        let turn = run_stream(&raw).0.unwrap();
        assert_eq!(
            turn.blocks,
            vec![Block::ToolUse {
                id: "t1".into(),
                name: "edit".into(),
                input: json!({})
            }]
        );
        assert_eq!(turn.invalid_tool_inputs.len(), 1);
        assert_eq!(turn.invalid_tool_inputs[0].id, "t1");
        assert_eq!(turn.invalid_tool_inputs[0].raw, "{\"scene\": \"a\"b\"}");
    }

    #[test]
    fn refusal_with_null_details() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": null}}),
            json!({"type": "message_stop"}),
        ]);
        let turn = run_stream(&raw).0.unwrap();
        assert_eq!(turn.stop_reason, StopReason::Refusal);
        assert_eq!(turn.stop_details, None);
        assert!(turn.blocks.is_empty());

        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"category": "cyber"}}}),
            json!({"type": "message_stop"}),
        ]);
        let turn = run_stream(&raw).0.unwrap();
        assert_eq!(turn.stop_details, Some(json!({"category": "cyber"})));
    }

    #[test]
    fn error_event_and_truncated_stream() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
        ]);
        let (turn, _, emitted) = run_stream(&raw);
        let err = turn.unwrap_err();
        assert_eq!(err.kind(), crate::ErrorKind::Overloaded);
        assert!(err.is_retryable());
        assert!(!emitted);

        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hi"}}),
        ]);
        let (turn, _, emitted) = run_stream(&raw);
        assert_eq!(turn.unwrap_err().kind(), crate::ErrorKind::Network);
        assert!(emitted);
    }

    #[test]
    fn citations_and_unknown_blocks_are_verbatim() {
        let raw = sse(&[
            json!({"type": "message_start", "message": {"id": "m", "model": "x", "usage": {}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "server_tool_use", "id": "s1", "name": "web_search", "input": {}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"q\":\"x\"}"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Cited"}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "citations_delta", "citation": {"type": "char_location", "cited_text": "c"}}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
            json!({"type": "message_stop"}),
        ]);
        let turn = run_stream(&raw).0.unwrap();
        assert_eq!(
            turn.blocks[0],
            Block::Opaque {
                provider: "anthropic".into(),
                json: json!({"type": "server_tool_use", "id": "s1", "name": "web_search", "input": {"q": "x"}})
            }
        );
        assert_eq!(
            turn.blocks[1],
            Block::Opaque {
                provider: "anthropic".into(),
                json: json!({"type": "text", "text": "Cited", "citations": [{"type": "char_location", "cited_text": "c"}]})
            }
        );
    }

    fn body_json(p: &AnthropicProvider, req: &TurnRequest<'_>) -> Value {
        serde_json::to_value(p.body(req)).unwrap()
    }

    #[test]
    fn official_host_request_for_opus_5_5() {
        let p = provider(DEFAULT_BASE_URL, true);
        assert!(p.is_official_host());
        let tools = tools();
        let msgs = vec![Message::user_text("hi")];
        let mut req = TurnRequest::new("claude-opus-5-5", "You draw.", &tools, &msgs, 64_000);
        req.effort = Some(Effort::High);
        let body = body_json(&p, &req);
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["max_tokens"], 64_000);
        assert_eq!(body["stream"], true);
        assert_eq!(body["cache_control"], json!({"type": "ephemeral"}));
        assert_eq!(
            body["system"],
            json!([{"type": "text", "text": "You draw.", "cache_control": {"type": "ephemeral"}}])
        );
        assert_eq!(body["tool_choice"], json!({"type": "auto"}));
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(
            body["thinking"],
            json!({"type": "adaptive", "display": "summarized", "block_binding": {"prefix_mismatch_behavior": "drop_block"}})
        );
        assert_eq!(body["output_config"], json!({"effort": "high"}));
        for t in body["tools"].as_array().unwrap() {
            assert_eq!(t["eager_input_streaming"], true);
            assert!(t.get("input_schema").is_some());
        }
        for banned in ["temperature", "top_p", "top_k"] {
            assert!(body.get(banned).is_none());
        }
        assert_eq!(body["messages"], json!([{"role": "user", "content": [{"type": "text", "text": "hi"}]}]));

        let h = p.headers("claude-opus-5-5").unwrap();
        assert_eq!(h["anthropic-version"], API_VERSION);
        assert_eq!(h["x-api-key"], "sk-test-key");
        assert!(h["x-api-key"].is_sensitive());
        assert_eq!(
            h["anthropic-beta"],
            "server-side-fallback-2026-07-01,thinking-binding-controls-2026-08-01"
        );
        assert_eq!(h["content-type"], "application/json");
    }

    #[test]
    fn explicit_cache_breakpoint_ends_the_static_prefix() {
        let p = provider(DEFAULT_BASE_URL, true);
        let tools = tools();
        let msgs = vec![Message::user_text("hi")];
        // with a system prompt: the breakpoint is on its (only) block, and
        // the tools before it carry none
        let req = TurnRequest::new("claude-opus-5-5", "You draw.", &tools, &msgs, 1000);
        let body = body_json(&p, &req);
        assert_eq!(body["system"][0]["cache_control"], json!({"type": "ephemeral"}));
        for t in body["tools"].as_array().unwrap() {
            assert!(t.get("cache_control").is_none());
        }
        // automatic caching still covers the growing conversation
        assert_eq!(body["cache_control"], json!({"type": "ephemeral"}));
        // without one: the last tool ends the static prefix
        let req = TurnRequest::new("claude-opus-5-5", "", &tools, &msgs, 1000);
        let body = body_json(&p, &req);
        assert!(body.get("system").is_none());
        assert!(body["tools"][0].get("cache_control").is_none());
        assert_eq!(body["tools"][1]["cache_control"], json!({"type": "ephemeral"}));
        // nothing static: automatic caching only
        let req = TurnRequest::new("claude-opus-5-5", "", &[], &msgs, 1000);
        let body = body_json(&p, &req);
        assert!(body.get("system").is_none() && body.get("tools").is_none());
        assert!(!body["messages"].to_string().contains("cache_control"));
    }

    #[test]
    fn custom_host_omits_official_only_features() {
        let p = provider("http://127.0.0.1:9999/", true);
        assert!(!p.is_official_host());
        let tools = tools();
        let msgs = vec![Message::user_text("hi")];
        let req = TurnRequest::new("claude-opus-5-5", "", &tools, &msgs, 1000);
        let body = body_json(&p, &req);
        assert!(body.get("fallbacks").is_none());
        assert!(body.get("system").is_none());
        assert_eq!(body["thinking"], json!({"type": "adaptive", "display": "summarized"}));
        for t in body["tools"].as_array().unwrap() {
            assert!(t.get("eager_input_streaming").is_none());
        }
        assert!(p.headers("claude-opus-5-5").unwrap().get("anthropic-beta").is_none());
        assert_eq!(p.url, "http://127.0.0.1:9999/v1/messages");
    }

    #[test]
    fn model_rules_for_thinking_and_fallbacks() {
        let p = provider(DEFAULT_BASE_URL, true);
        let msgs = vec![Message::user_text("hi")];
        // non-adaptive model: no thinking, no effort, no binding beta
        let mut req = TurnRequest::new("claude-opus-4-5", "", &[], &msgs, 1000);
        req.effort = Some(Effort::Max);
        let body = body_json(&p, &req);
        assert!(body.get("thinking").is_none());
        assert!(body.get("output_config").is_none());
        assert!(body.get("tool_choice").is_none());
        assert!(body.get("fallbacks").is_none());
        assert!(p.betas("claude-opus-4-5").is_empty());
        // adaptive but no fallback support
        assert_eq!(p.betas("claude-sonnet-4-6"), vec![BETA_THINKING_BINDING.to_string()]);
        // fallback disabled by setting
        let p = provider(DEFAULT_BASE_URL, false);
        assert_eq!(p.betas("claude-opus-5-5"), vec![BETA_THINKING_BINDING.to_string()]);
        let req = TurnRequest::new("claude-opus-5-5", "", &[], &msgs, 1000);
        assert!(body_json(&p, &req).get("fallbacks").is_none());
    }

    #[test]
    fn extra_betas_are_deduplicated() {
        let mut cfg = AnthropicConfig::new("k");
        cfg.extra_betas = vec!["x-beta".into(), " ".into(), "x-beta".into(), BETA_THINKING_BINDING.into()];
        let p = AnthropicProvider::with_http_client(cfg, Client::new()).unwrap();
        assert_eq!(
            p.betas("claude-fable-5-2"),
            vec![BETA_SERVER_SIDE_FALLBACK, BETA_THINKING_BINDING, "x-beta"]
        );
    }

    #[test]
    fn capability_tables() {
        for m in [
            "claude-opus-4-6",
            "claude-opus-4-8",
            "claude-opus-5",
            "claude-opus-5-5",
            "claude-sonnet-4-6",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-mythos-5-1",
            "claude-opus-4-6-20260101",
        ] {
            assert!(is_adaptive_model(m), "{m}");
        }
        for m in ["claude-opus-4-5", "claude-sonnet-4-5", "claude-haiku-4-5", "claude-3-5-sonnet-20241022", "claude-opus-4-20250514", "gpt-5", ""] {
            assert!(!is_adaptive_model(m), "{m}");
        }
        for m in ["claude-fable-5-2", "claude-fable-5-1", "claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5", "claude-opus-5-20261101"] {
            assert!(supports_refusal_fallback(m), "{m}");
        }
        for m in ["claude-opus-4-8", "claude-fable-5", "claude-haiku-5-5", "claude-opus-5-1"] {
            assert!(!supports_refusal_fallback(m), "{m}");
        }
        // limits from the models table: adaptive models 1M / 128K
        assert_eq!(max_output_tokens("claude-opus-5-5"), Some(128_000));
        assert_eq!(context_window("claude-opus-5-5"), Some(1_000_000));
        assert_eq!(context_window("claude-haiku-4-5-20251001"), Some(200_000));
        assert_eq!(max_output_tokens("claude-haiku-4-5"), None);
        assert_eq!((max_output_tokens("gpt-5"), context_window("gpt-5")), (None, None));
        let p = provider(DEFAULT_BASE_URL, true);
        assert_eq!(p.max_output_tokens("claude-sonnet-5-5"), Some(128_000));
        assert_eq!(p.context_window("claude-sonnet-5-5"), Some(1_000_000));
    }

    #[test]
    fn replay_serialization_rules() {
        let p = provider(DEFAULT_BASE_URL, true);
        let msgs = vec![
            Message::user(vec![
                Block::text("look"),
                Block::Image {
                    media_type: "image/png".into(),
                    data_b64: "iVBOR".into(),
                },
            ]),
            Message::assistant(vec![
                Block::Thinking {
                    thinking: "t0".into(),
                    signature: "s0".into(),
                },
                Block::text("partial"),
                Block::ToolUse {
                    id: "old".into(),
                    name: "edit".into(),
                    input: json!({}),
                },
                Block::Opaque {
                    provider: "anthropic".into(),
                    json: json!({"type": "redacted_thinking", "data": "r"}),
                },
                Block::Opaque {
                    provider: "anthropic".into(),
                    json: json!({"type": "fallback", "from": {"model": "a"}, "to": {"model": "b"}}),
                },
                Block::Thinking {
                    thinking: "t1".into(),
                    signature: "s1".into(),
                },
                Block::text(""),
                Block::ToolUse {
                    id: "new".into(),
                    name: "edit".into(),
                    input: json!({"scene": "x"}),
                },
                Block::Opaque {
                    provider: "openai".into(),
                    json: json!({"type": "whatever"}),
                },
                Block::Thinking {
                    thinking: "unsigned".into(),
                    signature: String::new(),
                },
            ]),
            Message::user(vec![Block::ToolResult {
                tool_use_id: "new".into(),
                content: vec![
                    ToolContent::Text { text: "done".into() },
                    ToolContent::Text { text: String::new() },
                    ToolContent::Image {
                        media_type: "image/png".into(),
                        data_b64: "AAA".into(),
                    },
                ],
                is_error: false,
            }]),
            Message::user(vec![Block::Opaque {
                provider: "openai".into(),
                json: json!({}),
            }]),
            Message::user(vec![Block::ToolResult {
                tool_use_id: "z".into(),
                content: vec![],
                is_error: true,
            }]),
        ];
        let req = TurnRequest::new("claude-opus-5-5", "", &[], &msgs, 1000);
        let body = body_json(&p, &req);
        let expected = json!([
            {"role": "user", "content": [
                {"type": "text", "text": "look"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBOR"}}
            ]},
            {"role": "assistant", "content": [
                {"type": "text", "text": "partial"},
                {"type": "fallback", "from": {"model": "a"}, "to": {"model": "b"}},
                {"type": "thinking", "thinking": "t1", "signature": "s1"},
                {"type": "tool_use", "id": "new", "name": "edit", "input": {"scene": "x"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "new", "content": [
                    {"type": "text", "text": "done"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAA"}}
                ]}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "z", "is_error": true}
            ]}
        ]);
        assert_eq!(body["messages"], expected);
        // deterministic bytes
        let a = serde_json::to_vec(&p.body(&req)).unwrap();
        let b = serde_json::to_vec(&p.body(&req)).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn trailing_message_and_tool_choice_none() {
        let p = provider(DEFAULT_BASE_URL, true);
        let tools = tools();
        let msgs = vec![Message::user_text("a")];
        let extra = Message::user_text("summarize");
        let mut req = TurnRequest::new("claude-opus-5-5", "", &tools, &msgs, 1000);
        req.trailing = Some(&extra);
        req.allow_tools = false;
        let body = body_json(&p, &req);
        assert_eq!(body["tool_choice"], json!({"type": "none"}));
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
        assert_eq!(body["messages"][1]["content"][0]["text"], "summarize");
    }

    #[test]
    fn missing_key_is_a_clear_error() {
        let err = AnthropicProvider::with_http_client(AnthropicConfig::new(""), Client::new()).unwrap_err();
        assert!(err.message().contains("Settings > Assistant"));
        let dbg = format!("{:?}", provider(DEFAULT_BASE_URL, true));
        assert!(!dbg.contains("sk-test-key"));
    }
}
