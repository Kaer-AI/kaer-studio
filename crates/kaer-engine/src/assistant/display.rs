//! The display form of a thread: what the app's assistant panel shows,
//! built incrementally from the run's events and persisted with the thread.
//!
//! ```json
//! {"role": "user", "text": "…", "images": [{"mime","data"}], "context": {project, scene, rev, frame, selection}, "ts": 0}
//! {"role": "assistant", "parts": [
//!    {"type": "text", "text": "…"},
//!    {"type": "thinking", "text": "…"},
//!    {"type": "tool", "call": "toolu_…", "name": "edit", "summary": "edit · 3 ops", "input": {…},
//!     "status": "running|approval|done|error|denied|cancelled", "text": "…", "images": [{"mime","data"}],
//!     "server": "…", "tool": "…"},
//!    {"type": "error", "text": "…"}], "stop_reason": "end_turn", "message": null, "ts": 0}
//! ```

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One message as the app shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub(crate) enum DisplayMessage {
    /// What the person sent.
    User {
        text: String,
        #[serde(default)]
        images: Vec<Value>,
        #[serde(default)]
        context: Value,
        #[serde(default)]
        ts: i64,
    },
    /// The assistant's reply for one run (all its turns).
    Assistant {
        #[serde(default)]
        parts: Vec<Part>,
        #[serde(default)]
        stop_reason: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        ts: i64,
    },
}

/// A piece of an assistant reply. (Few per message, so the larger `Tool`
/// variant is not boxed: that keeps the serde shape flat.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Part {
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool {
        call: String,
        name: String,
        summary: String,
        #[serde(default)]
        input: Value,
        status: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        images: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        server: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
    },
    Error {
        text: String,
    },
}

/// Builds the display while a run streams.
#[derive(Debug, Default)]
pub(crate) struct Display {
    /// Finished messages (the current reply is added by [`Display::done`]).
    pub messages: Vec<DisplayMessage>,
    /// This run's reply so far.
    reply: Option<Reply>,
    /// Where the current provider turn's parts start (superseded drops them).
    turn_start: usize,
}

#[derive(Debug)]
struct Reply {
    parts: Vec<Part>,
    ts: i64,
}

impl Display {
    /// Continue from stored messages.
    pub(crate) fn new(messages: Vec<DisplayMessage>) -> Display {
        Display { messages, reply: None, turn_start: 0 }
    }

    /// The person's message (starts a run).
    pub(crate) fn user(&mut self, text: &str, images: Vec<Value>, context: Value, ts: i64) {
        self.settle();
        self.messages.push(DisplayMessage::User { text: text.to_string(), images, context, ts });
        self.turn_start = 0;
    }

    fn parts(&mut self) -> &mut Vec<Part> {
        &mut self.reply.get_or_insert_with(|| Reply { parts: Vec::new(), ts: kaer_core::model::now_ms() }).parts
    }

    /// A text or thinking delta.
    pub(crate) fn delta(&mut self, thinking: bool, piece: &str) {
        let start = self.turn_start;
        let parts = self.parts();
        let last_in_turn = parts.len() > start;
        match parts.last_mut() {
            Some(Part::Text { text }) if !thinking && last_in_turn => text.push_str(piece),
            Some(Part::Thinking { text }) if thinking && last_in_turn => text.push_str(piece),
            _ if thinking => parts.push(Part::Thinking { text: piece.to_string() }),
            _ => parts.push(Part::Text { text: piece.to_string() }),
        }
    }

    /// Everything streamed in the current provider turn is replaced.
    pub(crate) fn superseded(&mut self) {
        let start = self.turn_start;
        self.parts().truncate(start);
    }

    /// A tool call is about to be handled.
    pub(crate) fn tool_call(&mut self, call: &str, name: &str, summary: String, input: Value, ext: Option<(String, String)>) {
        let (server, tool) = match ext {
            Some((s, t)) => (Some(s), Some(t)),
            None => (None, None),
        };
        self.parts().push(Part::Tool {
            call: call.to_string(),
            name: name.to_string(),
            summary,
            input,
            status: "running".into(),
            text: String::new(),
            images: Vec::new(),
            server,
            tool,
        });
    }

    fn tool_mut(&mut self, id: &str) -> Option<(&mut String, &mut String, &mut Vec<Value>)> {
        self.parts().iter_mut().rev().find_map(|p| match p {
            Part::Tool { call, status, text, images, .. } if call == id => Some((status, text, images)),
            _ => None,
        })
    }

    /// The call waits for the person.
    pub(crate) fn approval(&mut self, call: &str) {
        if let Some((status, _, _)) = self.tool_mut(call) {
            *status = "approval".into();
        }
    }

    /// The call finished. The next provider turn starts after it.
    pub(crate) fn tool_result(&mut self, call: &str, status: &str, text: &str, images: Vec<Value>) {
        if let Some((st, t, im)) = self.tool_mut(call) {
            *st = status.to_string();
            *t = text.to_string();
            *im = images;
        }
        self.turn_start = self.parts().len();
    }

    /// The run failed.
    pub(crate) fn error(&mut self, message: &str) {
        self.parts().push(Part::Error { text: message.to_string() });
    }

    /// The run ended: record why, settle calls still marked running.
    pub(crate) fn done(&mut self, stop: &str, message: Option<&str>) {
        let reply = self.reply.take().unwrap_or(Reply { parts: Vec::new(), ts: kaer_core::model::now_ms() });
        let mut parts = reply.parts;
        for p in parts.iter_mut() {
            if let Part::Tool { status, .. } = p {
                if status == "running" || status == "approval" {
                    *status = "cancelled".into();
                }
            }
        }
        self.messages.push(DisplayMessage::Assistant {
            parts,
            stop_reason: Some(stop.to_string()),
            message: message.map(str::to_string),
            ts: reply.ts,
        });
        self.turn_start = 0;
    }

    /// Close a reply that ended without a `done` (should not happen).
    pub(crate) fn settle(&mut self) {
        if self.reply.is_some() {
            self.done("error", Some("the run stopped unexpectedly"));
        }
    }
}

/// Short label of a tool call: `edit · 3 ops`, `edit · 1 op`, `render · shot-01`,
/// `ext call · image-gen/generate`, `skills read · painting`.
pub(crate) fn call_summary(name: &str, input: &Value) -> String {
    let mut s = name.to_string();
    if let Some(a) = input.get("action").and_then(Value::as_str) {
        s.push(' ');
        s.push_str(a);
    }
    if name == "ext" {
        if let (Some(server), Some(tool)) = (input.get("server").and_then(Value::as_str), input.get("tool").and_then(Value::as_str)) {
            return format!("{s} · {server}/{tool}");
        }
    }
    for (key, one) in [("ops", "op"), ("items", "item"), ("strokes", "stroke"), ("shapes", "shape"), ("fills", "fill"), ("frames", "frame")] {
        if let Some(n) = input.get(key).and_then(Value::as_array).map(Vec::len) {
            return format!("{s} · {n} {one}{}", if n == 1 { "" } else { "s" });
        }
    }
    for key in ["name", "target", "scene", "topic", "kind", "server", "project"] {
        if let Some(v) = input.get(key).and_then(Value::as_str) {
            return format!("{s} · {}", crate::args::truncate_chars(v, 40));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deltas_merge_and_superseded_drops_the_turn() {
        let mut d = Display::default();
        d.user("hi", vec![], Value::Null, 1);
        d.delta(true, "hmm");
        d.delta(false, "Hel");
        d.delta(false, "lo");
        d.tool_call("t1", "edit", "edit · 1 op".into(), json!({}), None);
        d.tool_result("t1", "done", "rev 2", vec![]);
        d.delta(false, "oops");
        d.superseded();
        d.delta(false, "Done.");
        d.done("end_turn", None);
        let DisplayMessage::Assistant { parts, stop_reason, .. } = &d.messages[1] else { panic!() };
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert_eq!(parts[1], Part::Text { text: "Hello".into() });
        assert!(matches!(&parts[2], Part::Tool { status, .. } if status == "done"));
        assert_eq!(parts[3], Part::Text { text: "Done.".into() });
        assert_eq!(stop_reason.as_deref(), Some("end_turn"));
        let v = serde_json::to_value(&d.messages).unwrap();
        assert_eq!(v[0]["role"], "user");
        assert_eq!(v[1]["parts"][2]["type"], "tool");
        let back: Vec<DisplayMessage> = serde_json::from_value(v).unwrap();
        assert_eq!(back, d.messages);
    }

    #[test]
    fn unfinished_calls_are_cancelled() {
        let mut d = Display::default();
        d.user("x", vec![], Value::Null, 1);
        d.tool_call("t1", "ext", "ext call · a/b".into(), json!({}), Some(("a".into(), "b".into())));
        d.approval("t1");
        d.done("cancelled", None);
        let DisplayMessage::Assistant { parts, .. } = &d.messages[1] else { panic!() };
        assert!(matches!(&parts[0], Part::Tool { status, server, .. } if status == "cancelled" && server.as_deref() == Some("a")));
    }

    #[test]
    fn summaries() {
        assert_eq!(call_summary("edit", &json!({"ops": [1, 2, 3]})), "edit · 3 ops");
        assert_eq!(call_summary("edit", &json!({"ops": [1]})), "edit · 1 op");
        assert_eq!(call_summary("paint", &json!({"layer": "ink", "strokes": [1]})), "paint · 1 stroke");
        assert_eq!(call_summary("render", &json!({"frames": []})), "render · 0 frames");
        assert_eq!(call_summary("animate", &json!({"items": [1, 2]})), "animate · 2 items");
        assert_eq!(call_summary("ext", &json!({"action": "call", "server": "img", "tool": "gen"})), "ext call · img/gen");
        assert_eq!(call_summary("skills", &json!({"action": "read", "name": "painting"})), "skills read · painting");
        assert_eq!(call_summary("guide", &json!({})), "guide");
    }
}
