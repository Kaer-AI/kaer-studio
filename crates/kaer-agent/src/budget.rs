//! Rough context-size estimates (chars / 4, plus a fixed cost per image).
//!
//! Used only to decide when to compact; it never needs to be exact. Linear in
//! the transcript size, and base64 image payloads are not scanned.

use serde_json::Value;

use crate::transcript::{Block, Message, ToolContent, ToolSpec};

/// Default token cost assumed per image.
pub const DEFAULT_IMAGE_TOKENS: u64 = 1_600;

/// Estimated tokens for a whole request: system, tools and messages.
pub fn estimate_tokens(system: &str, tools: &[ToolSpec], messages: &[Message], image_tokens: u64) -> u64 {
    let mut chars = system.len() as u64;
    for t in tools {
        chars += (t.name.len() + t.description.len()) as u64 + value_chars(&t.input_schema);
    }
    let mut tokens = 0u64;
    for m in messages {
        tokens = tokens.saturating_add(estimate_message_tokens(m, image_tokens));
    }
    tokens.saturating_add(chars.div_ceil(4))
}

/// Estimated tokens for one message.
pub fn estimate_message_tokens(m: &Message, image_tokens: u64) -> u64 {
    let mut chars: u64 = 8;
    let mut images: u64 = 0;
    for b in &m.content {
        match b {
            Block::Text { text } => chars += text.len() as u64,
            Block::Image { .. } => images += 1,
            Block::ToolUse { id, name, input } => {
                chars += (id.len() + name.len() + 16) as u64 + value_chars(input);
            }
            Block::ToolResult {
                tool_use_id, content, ..
            } => {
                chars += tool_use_id.len() as u64 + 16;
                for c in content {
                    match c {
                        ToolContent::Text { text } => chars += text.len() as u64,
                        ToolContent::Image { .. } => images += 1,
                    }
                }
            }
            Block::Thinking { thinking, signature } => chars += (thinking.len() + signature.len()) as u64,
            Block::Opaque { json, .. } => chars += value_chars(json),
        }
    }
    chars.div_ceil(4).saturating_add(images.saturating_mul(image_tokens))
}

/// Approximate serialized length of a JSON value.
fn value_chars(v: &Value) -> u64 {
    match v {
        Value::Null | Value::Bool(_) => 5,
        Value::Number(_) => 8,
        Value::String(s) => s.len() as u64 + 2,
        Value::Array(a) => 2 + a.iter().map(|x| value_chars(x) + 1).sum::<u64>(),
        Value::Object(o) => 2 + o.iter().map(|(k, x)| k.len() as u64 + 4 + value_chars(x)).sum::<u64>(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_and_images() {
        let m = Message::user(vec![
            Block::text("a".repeat(400)),
            Block::Image {
                media_type: "image/png".into(),
                data_b64: "x".repeat(1_000_000),
            },
        ]);
        let t = estimate_message_tokens(&m, 1000);
        assert_eq!(t, 102 + 1000);
    }

    #[test]
    fn request_total_grows_with_content() {
        let tools = vec![ToolSpec::new("edit", "d", json!({"type": "object"}))];
        let small = estimate_tokens("sys", &tools, &[Message::user_text("hi")], DEFAULT_IMAGE_TOKENS);
        let big = estimate_tokens("sys", &tools, &[Message::user_text("hi".repeat(10_000))], DEFAULT_IMAGE_TOKENS);
        assert!(big > small + 4_000);
        let tool_msg = Message::assistant(vec![Block::ToolUse {
            id: "t".into(),
            name: "edit".into(),
            input: json!({"text": "z".repeat(4000)}),
        }]);
        assert!(estimate_message_tokens(&tool_msg, 0) >= 1000);
    }
}
