//! Conversation model: messages, blocks, tool specs, usage and threads.
//!
//! Everything here is serde-serializable for persistence. Provider-specific
//! blocks the crate does not model (Anthropic `redacted_thinking`, `fallback`,
//! server tool blocks, …) are kept verbatim as [`Block::Opaque`] and replayed
//! unchanged to the provider that produced them.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who authored a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// The person, or tool results sent back on their behalf.
    User,
    /// The model.
    Assistant,
}

/// A base64-encoded image (PNG, JPEG, WebP or GIF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageData {
    /// MIME type, e.g. `image/png`.
    pub media_type: String,
    /// Standard base64 (no `data:` prefix).
    pub data_b64: String,
}

impl ImageData {
    /// Creates an image from a MIME type and base64 payload.
    pub fn new(media_type: impl Into<String>, data_b64: impl Into<String>) -> Self {
        Self {
            media_type: media_type.into(),
            data_b64: data_b64.into(),
        }
    }
}

/// One piece of a tool result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Text output.
    Text {
        /// The text.
        text: String,
    },
    /// Image output.
    Image {
        /// MIME type, e.g. `image/png`.
        media_type: String,
        /// Base64 payload.
        data_b64: String,
    },
}

/// One content block of a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// An image the person attached (user messages only).
    Image {
        /// MIME type, e.g. `image/png`.
        media_type: String,
        /// Base64 payload.
        data_b64: String,
    },
    /// A tool call made by the model.
    ToolUse {
        /// Provider-assigned call id.
        id: String,
        /// Tool name.
        name: String,
        /// Parsed input object (`{}` when the model's JSON could not be parsed).
        input: Value,
    },
    /// The result of a tool call (user messages only).
    ToolResult {
        /// The `id` of the matching [`Block::ToolUse`].
        tool_use_id: String,
        /// Text and image parts.
        content: Vec<ToolContent>,
        /// True when the call failed, was denied, cancelled or had invalid input.
        is_error: bool,
    },
    /// Model reasoning with its provider signature, replayed verbatim.
    Thinking {
        /// Reasoning text (may be a summary or empty).
        thinking: String,
        /// Opaque signature binding the block to its conversation.
        signature: String,
    },
    /// A provider-specific block kept byte-for-byte for replay.
    Opaque {
        /// Provider id that produced it (e.g. `anthropic`).
        provider: String,
        /// The block exactly as the provider sent it.
        json: Value,
    },
}

impl Block {
    /// A text block.
    pub fn text(text: impl Into<String>) -> Self {
        Block::Text { text: text.into() }
    }

    /// An image block.
    pub fn image(image: ImageData) -> Self {
        Block::Image {
            media_type: image.media_type,
            data_b64: image.data_b64,
        }
    }

    /// True for an Anthropic `fallback` block (a refusal fallback switch point).
    pub fn is_fallback_marker(&self) -> bool {
        match self {
            Block::Opaque { json, .. } => json.get("type").and_then(Value::as_str) == Some("fallback"),
            _ => false,
        }
    }
}

/// Tool-use blocks the run loop should answer: those after the last
/// refusal-fallback boundary (tool calls before it belong to a declined
/// partial and are never run or replayed).
pub fn runnable_tool_uses(blocks: &[Block]) -> impl Iterator<Item = &Block> {
    let start = blocks
        .iter()
        .rposition(Block::is_fallback_marker)
        .map_or(0, |i| i + 1);
    blocks[start..]
        .iter()
        .filter(|b| matches!(b, Block::ToolUse { .. }))
}

/// A message in a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Author.
    pub role: Role,
    /// Ordered content blocks.
    pub content: Vec<Block>,
}

impl Message {
    /// A user message with the given blocks.
    pub fn user(content: Vec<Block>) -> Self {
        Self {
            role: Role::User,
            content,
        }
    }

    /// A user message with one text block.
    pub fn user_text(text: impl Into<String>) -> Self {
        Self::user(vec![Block::text(text)])
    }

    /// A user message: the person's text, optional per-turn context (current
    /// scene, selection, …) as a separate text block, then attached images.
    ///
    /// Per-turn context belongs in the user message, never in the system
    /// prompt, so earlier turns stay byte-stable.
    pub fn user_with_context(text: impl Into<String>, context: Option<&str>, images: Vec<ImageData>) -> Self {
        let mut content = Vec::with_capacity(2 + images.len());
        content.push(Block::text(text));
        if let Some(ctx) = context {
            if !ctx.is_empty() {
                content.push(Block::text(format!("<context>\n{ctx}\n</context>")));
            }
        }
        content.extend(images.into_iter().map(Block::image));
        Self::user(content)
    }

    /// An assistant message with the given blocks.
    pub fn assistant(content: Vec<Block>) -> Self {
        Self {
            role: Role::Assistant,
            content,
        }
    }

    /// Concatenated text of the message's [`Block::Text`] blocks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for block in &self.content {
            if let Block::Text { text } = block {
                out.push_str(text);
            }
        }
        out
    }
}

/// A tool the model may call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Tool name (`^[a-zA-Z0-9_-]{1,64}$` for most providers).
    pub name: String,
    /// What it does and when to call it.
    pub description: String,
    /// JSON Schema of the input object.
    pub input_schema: Value,
}

impl ToolSpec {
    /// Creates a tool spec.
    pub fn new(name: impl Into<String>, description: impl Into<String>, input_schema: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
        }
    }
}

/// Token usage. Per turn from the provider, or summed per run / thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Uncached input tokens.
    #[serde(default)]
    pub input_tokens: u64,
    /// Output tokens (including thinking).
    #[serde(default)]
    pub output_tokens: u64,
    /// Input tokens read from the prompt cache.
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// Input tokens written to the prompt cache.
    #[serde(default)]
    pub cache_write_tokens: u64,
}

impl Usage {
    /// Adds `other` into `self` (saturating).
    pub fn add(&mut self, other: &Usage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(other.cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.saturating_add(other.cache_write_tokens);
    }
}

/// A persisted assistant conversation.
///
/// `system` and `tools` are frozen when the thread is created: changing them
/// later would invalidate preserved thinking and the prompt cache. `messages`
/// is append-only. After a compaction, the provider only sees messages from
/// [`Thread::context_start`] on; earlier messages stay for display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    /// Stable thread id (chosen by the engine).
    pub id: String,
    /// Display title.
    #[serde(default)]
    pub title: String,
    /// Provider id the thread runs on (`anthropic`, `openai`, `mock`, …).
    pub provider: String,
    /// Model id.
    pub model: String,
    /// System prompt, frozen at creation.
    pub system: String,
    /// Tool specs, frozen at creation.
    pub tools: Vec<ToolSpec>,
    /// Fingerprint of `tools` (see [`tools_fingerprint`]).
    #[serde(default)]
    pub tools_fingerprint: String,
    /// Full append-only history.
    pub messages: Vec<Message>,
    /// Indices of compaction summary messages; the last one starts the
    /// provider-visible context.
    #[serde(default)]
    pub segments: Vec<usize>,
    /// Approval scopes the person allowed for the rest of this thread
    /// (sorted, unique).
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Usage totals over the thread's lifetime.
    #[serde(default)]
    pub usage: Usage,
    /// Creation time, ms since the Unix epoch.
    pub created_ms: u64,
    /// Last update time, ms since the Unix epoch.
    pub updated_ms: u64,
}

impl Thread {
    /// Creates an empty thread, freezing `system` and `tools`.
    pub fn new(
        id: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        system: impl Into<String>,
        tools: Vec<ToolSpec>,
    ) -> Self {
        let now = now_ms();
        let tools_fingerprint = tools_fingerprint(&tools);
        Self {
            id: id.into(),
            title: String::new(),
            provider: provider.into(),
            model: model.into(),
            system: system.into(),
            tools,
            tools_fingerprint,
            messages: Vec::new(),
            segments: Vec::new(),
            allowed_tools: Vec::new(),
            usage: Usage::default(),
            created_ms: now,
            updated_ms: now,
        }
    }

    /// Index of the first message the provider sees.
    pub fn context_start(&self) -> usize {
        self.segments
            .last()
            .copied()
            .unwrap_or(0)
            .min(self.messages.len())
    }

    /// The provider-visible messages (current segment).
    pub fn context(&self) -> &[Message] {
        &self.messages[self.context_start()..]
    }

    /// True when `scope` was allowed for the rest of the thread.
    pub fn is_allowed(&self, scope: &str) -> bool {
        self.allowed_tools
            .binary_search_by(|s| s.as_str().cmp(scope))
            .is_ok()
    }

    /// Records an "allow always" decision for `scope`.
    pub fn allow(&mut self, scope: &str) {
        if let Err(pos) = self.allowed_tools.binary_search_by(|s| s.as_str().cmp(scope)) {
            self.allowed_tools.insert(pos, scope.to_string());
        }
    }

    /// Sets `updated_ms` to now.
    pub fn touch(&mut self) {
        self.updated_ms = now_ms();
    }
}

/// Stable fingerprint of a tool list: FNV-1a 64 over its JSON, as 16 hex chars.
pub fn tools_fingerprint(tools: &[ToolSpec]) -> String {
    let bytes = serde_json::to_vec(tools).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn block_serde_round_trip() {
        let blocks = vec![
            Block::text("hi"),
            Block::Image {
                media_type: "image/png".into(),
                data_b64: "AAAA".into(),
            },
            Block::ToolUse {
                id: "t1".into(),
                name: "edit".into(),
                input: json!({"b": 1, "a": 2}),
            },
            Block::ToolResult {
                tool_use_id: "t1".into(),
                content: vec![ToolContent::Text { text: "ok".into() }],
                is_error: false,
            },
            Block::Thinking {
                thinking: "hmm".into(),
                signature: "sig".into(),
            },
            Block::Opaque {
                provider: "anthropic".into(),
                json: json!({"type": "redacted_thinking", "data": "xyz"}),
            },
        ];
        let s = serde_json::to_string(&blocks).unwrap();
        // key order inside tool input is preserved
        assert!(s.contains(r#"{"b":1,"a":2}"#));
        let back: Vec<Block> = serde_json::from_str(&s).unwrap();
        assert_eq!(back, blocks);
    }

    #[test]
    fn runnable_tool_uses_skip_before_fallback() {
        let blocks = vec![
            Block::ToolUse {
                id: "a".into(),
                name: "x".into(),
                input: json!({}),
            },
            Block::Opaque {
                provider: "anthropic".into(),
                json: json!({"type": "fallback"}),
            },
            Block::ToolUse {
                id: "b".into(),
                name: "x".into(),
                input: json!({}),
            },
        ];
        let ids: Vec<_> = runnable_tool_uses(&blocks)
            .map(|b| match b {
                Block::ToolUse { id, .. } => id.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(ids, vec!["b"]);
    }

    #[test]
    fn thread_context_and_allow() {
        let mut t = Thread::new("t", "mock", "m", "sys", vec![]);
        t.messages.push(Message::user_text("a"));
        t.messages.push(Message::user_text("b"));
        assert_eq!(t.context().len(), 2);
        t.segments.push(1);
        assert_eq!(t.context().len(), 1);
        t.segments.push(99);
        assert_eq!(t.context().len(), 0);
        t.allow("b");
        t.allow("a");
        t.allow("b");
        assert_eq!(t.allowed_tools, vec!["a", "b"]);
        assert!(t.is_allowed("a"));
        assert!(!t.is_allowed("c"));
    }

    #[test]
    fn fingerprint_is_stable() {
        let tools = vec![ToolSpec::new("a", "d", json!({"type": "object"}))];
        assert_eq!(tools_fingerprint(&tools), tools_fingerprint(&tools.clone()));
        assert_ne!(tools_fingerprint(&tools), tools_fingerprint(&[]));
        assert_eq!(tools_fingerprint(&tools).len(), 16);
    }

    #[test]
    fn user_with_context_orders_blocks() {
        let m = Message::user_with_context("draw", Some("scene: a"), vec![ImageData::new("image/png", "AA")]);
        assert_eq!(m.content.len(), 3);
        assert_eq!(m.text(), "draw<context>\nscene: a\n</context>");
    }
}
