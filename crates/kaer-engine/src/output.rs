//! What a tool call returns, and its HTTP shape. The MCP shape lives in
//! [`crate::mcp`]. See docs/ENGINE.md (Tool output).

use base64::Engine as _;
use kaer_core::KaerError;
use serde_json::{json, Value};

/// An image in a tool result (a render, a contact sheet, an external tool's output).
#[derive(Clone, Debug, PartialEq)]
pub struct ImageOut {
    /// `image/png`, `image/jpeg` or `image/webp`.
    pub mime: String,
    /// Encoded bytes.
    pub bytes: Vec<u8>,
}

impl ImageOut {
    /// A PNG.
    pub fn png(bytes: Vec<u8>) -> ImageOut {
        ImageOut { mime: "image/png".into(), bytes }
    }
    /// A JPEG.
    pub fn jpeg(bytes: Vec<u8>) -> ImageOut {
        ImageOut { mime: "image/jpeg".into(), bytes }
    }
    /// Base64 of the bytes (standard alphabet, padded).
    pub fn base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.bytes)
    }
}

/// The result of one tool call.
///
/// Text conventions: the first line is the gist and leads with what happened and
/// the new revision (`rev 42 · created sky, sun · changed hana`), then warnings,
/// then hints. Errors render as `code at where: message — hint: …`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    /// Short text for the model.
    pub text: String,
    /// Structured result (MCP `structuredContent`; `null` when there is none).
    pub data: Value,
    /// Images to show the model.
    pub images: Vec<ImageOut>,
    /// Set when the call failed (MCP `isError`).
    pub error: Option<KaerError>,
}

impl ToolOutput {
    /// Text only.
    pub fn text(text: impl Into<String>) -> ToolOutput {
        ToolOutput { text: text.into(), ..Default::default() }
    }

    /// Text plus structured data.
    pub fn json(text: impl Into<String>, data: Value) -> ToolOutput {
        ToolOutput { text: text.into(), data, ..Default::default() }
    }

    /// A failed call: `text` is the error line.
    pub fn error(err: KaerError) -> ToolOutput {
        ToolOutput { text: err.to_line(), data: Value::Null, images: Vec::new(), error: Some(err) }
    }

    /// Add an image.
    pub fn with_image(mut self, image: ImageOut) -> ToolOutput {
        self.images.push(image);
        self
    }

    /// Append a line to the text (warnings, hints).
    pub fn with_line(mut self, line: impl AsRef<str>) -> ToolOutput {
        let line = line.as_ref();
        if !line.is_empty() {
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            self.text.push_str(line);
        }
        self
    }

    /// Append `warning: …` lines, folded and capped by [`condense_warnings`].
    pub fn with_warnings(mut self, warnings: &[String]) -> ToolOutput {
        for w in condense_warnings(warnings) {
            self = self.with_line(format!("warning: {w}"));
        }
        self
    }

    /// True when the call failed.
    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// The `POST /api/call/:tool` body:
    /// `{ok, text, data, images: [{mime, data}], error: {code, message, hint, at} | null}`.
    pub fn to_http_json(&self) -> Value {
        let images: Vec<Value> = self.images.iter().map(|i| json!({ "mime": i.mime, "data": i.base64() })).collect();
        json!({
            "ok": self.error.is_none(),
            "text": self.text,
            "data": self.data,
            "images": images,
            "error": self.error.as_ref().map(|e| json!({
                "code": e.code.as_str(),
                "message": e.message,
                "hint": e.hint,
                "at": e.at,
            })),
        })
    }
}

/// Most warning lines one result shows; the last line counts the rest.
pub const WARNING_LINES: usize = 10;

/// Warnings as a result shows them: exact repeats once (`… (×3)`), lines
/// `<id>: <same note>` for many ids folded into one
/// (`1,200 nodes (streak-1 … streak-1200): fill defaulted …`), and at most
/// [`WARNING_LINES`] lines, the last being `+N more warnings`.
pub fn condense_warnings(warnings: &[String]) -> Vec<String> {
    // exact repeats, first-seen order
    let mut unique: Vec<(&str, usize)> = Vec::new();
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for w in warnings {
        match seen.get(w.as_str()) {
            Some(&i) => unique[i].1 += 1,
            None => {
                seen.insert(w, unique.len());
                unique.push((w, 1));
            }
        }
    }
    // `<subject>: <note>` with the same note, in order of the first one
    struct Line<'a> {
        note: &'a str,
        subjects: Vec<&'a str>,
        repeats: usize,
    }
    let mut lines: Vec<Line> = Vec::new();
    for &(w, n) in &unique {
        let split = w.split_once(": ").filter(|(subject, note)| is_subject(subject) && !note.is_empty());
        let fold = split.and_then(|(subject, note)| lines.iter().position(|l| l.subjects.first().is_some_and(|s| *s != subject) && l.note == note).map(|i| (i, subject)));
        match (fold, split) {
            (Some((i, subject)), _) => {
                lines[i].subjects.push(subject);
                lines[i].repeats += n;
            }
            (None, Some((subject, note))) => lines.push(Line { note, subjects: vec![subject], repeats: n }),
            (None, None) => lines.push(Line { note: w, subjects: Vec::new(), repeats: n }),
        }
    }
    let mut out: Vec<(String, usize)> = lines
        .into_iter()
        .map(|l| {
            let text = match l.subjects.as_slice() {
                [] => l.note.to_string(),
                [one] => format!("{one}: {}", l.note),
                many => format!("{}: {}", subjects_text(many), plural_note(l.note)),
            };
            // `(×3)`: each subject's warning came 3 times; uneven repeats are
            // counted in all (never a misleading `(×1)`)
            let one = l.subjects.len().max(1);
            let text = match (l.repeats > one, l.repeats % one == 0) {
                (false, _) => text,
                (true, true) => format!("{text} (×{})", l.repeats / one),
                (true, false) => format!("{text} ({} in all)", kaer_core::outline::count_text(l.repeats)),
            };
            (text, l.repeats)
        })
        .collect();
    if out.len() > WARNING_LINES {
        let rest: usize = out[WARNING_LINES - 1..].iter().map(|l| l.1).sum();
        out.truncate(WARNING_LINES - 1);
        out.push((format!("+{} more warning{}", kaer_core::outline::count_text(rest), if rest == 1 { "" } else { "s" }), rest));
    }
    out.into_iter().map(|l| l.0).collect()
}

/// A warning's subject: one short token (`streak-12`, `items[3]`, `svg`).
fn is_subject(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && !s.contains(char::is_whitespace)
}

/// `1,200 nodes (streak-1 … streak-1200)`, `3 entries (items[0], items[2], items[5])`.
fn subjects_text(subjects: &[&str]) -> String {
    let indexed = subjects.iter().all(|s| s.ends_with(']') && s.contains('['));
    let noun = if indexed { "entries" } else { "nodes" };
    let list = match subjects {
        [a, b] => format!("{a}, {b}"),
        [a, b, c] => format!("{a}, {b}, {c}"),
        [first, .., last] => format!("{first} … {last}"),
        _ => subjects.join(", "),
    };
    format!("{} {noun} ({list})", kaer_core::outline::count_text(subjects.len()))
}

/// A note written for one subject, for many: a closing ` it)` / ` it` reads ` them`.
fn plural_note(note: &str) -> String {
    if let Some(head) = note.strip_suffix(" it)") {
        format!("{head} them)")
    } else if let Some(head) = note.strip_suffix(" it") {
        format!("{head} them")
    } else {
        note.to_string()
    }
}

/// Ids for a text line: runs of 3+ numbered ids (`a-1`, `a-2`, `a-3`) read
/// `a-1 … a-3`; after `max` entries the rest is `+N more`.
pub(crate) fn id_runs<S: AsRef<str>>(ids: &[S], max: usize) -> String {
    let ids: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ids.len() && parts.len() < max {
        let mut j = i + 1;
        if let Some((stem, n)) = numbered(ids[i]) {
            while j < ids.len() && numbered(ids[j]) == Some((stem, n + (j - i) as u64)) {
                j += 1;
            }
        }
        if j - i >= 3 {
            parts.push(format!("{} … {}", ids[i], ids[j - 1]));
        } else {
            j = i + 1;
            parts.push(ids[i].to_string());
        }
        i = j;
    }
    let mut out = parts.join(", ");
    if i < ids.len() {
        out.push_str(&format!(" +{} more", kaer_core::outline::count_text(ids.len() - i)));
    }
    out
}

/// `stem-12` → (`stem`, 12).
fn numbered(id: &str) -> Option<(&str, u64)> {
    let (stem, n) = id.rsplit_once('-')?;
    if stem.is_empty() || n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((stem, n.parse().ok()?))
}

/// `tool {"k":v,…}`: a follow-up call for a hint (values are JSON).
pub(crate) fn call_text(tool: &str, members: &[(&str, Value)]) -> String {
    let inner: Vec<String> = members.iter().map(|(k, v)| format!("{}:{v}", json!(k))).collect();
    format!("{tool} {{{}}}", inner.join(","))
}

/// A page of a long list: `offset` (default 0) and `limit` entries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Page {
    pub offset: usize,
    pub limit: usize,
}

impl Page {
    /// `offset` from the args, and `limit` (the `limit` arg when `read_limit`,
    /// else `default`).
    pub(crate) fn from_args(args: &crate::args::Args, default: usize, read_limit: bool) -> kaer_core::Result<Page> {
        let offset = args.u32("offset")?.unwrap_or(0) as usize;
        let limit = if read_limit { args.u32("limit")?.map(|l| l as usize).unwrap_or(default) } else { default };
        if limit == 0 {
            return Err(KaerError::invalid("limit must be at least 1").at("limit"));
        }
        Ok(Page { offset, limit })
    }

    /// The listed range of `total` entries.
    pub(crate) fn range(&self, total: usize) -> std::ops::Range<usize> {
        let start = self.offset.min(total);
        start..start.saturating_add(self.limit).min(total)
    }

    /// `… 37 more: <call with offset>` when entries follow this page, or a
    /// note when the offset is past the end. `call` gets the next offset.
    pub(crate) fn more(&self, total: usize, call: impl FnOnce(usize) -> String) -> Option<String> {
        let r = self.range(total);
        if r.end < total {
            let n = kaer_core::outline::count_text;
            Some(format!("… {} more (listed {}–{} of {}): {}", n(total - r.end), n(r.start + 1), n(r.end), n(total), call(r.end)))
        } else if self.offset > 0 && r.is_empty() {
            Some(format!("… offset {} is past the end ({} in all)", self.offset, kaer_core::outline::count_text(total)))
        } else {
            None
        }
    }
}

impl From<KaerError> for ToolOutput {
    fn from(err: KaerError) -> Self {
        ToolOutput::error(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_fold_by_note_and_cap() {
        let mut w: Vec<String> = (1..=1200).map(|i| format!("streak-{i}: fill defaulted to none because a stroke was given (set \"fill\" to fill it)")).collect();
        w.push("x, y and scale place svg only".to_string());
        w.push("x, y and scale place svg only".to_string());
        let out = condense_warnings(&w);
        assert_eq!(
            out,
            [
                "1,200 nodes (streak-1 … streak-1200): fill defaulted to none because a stroke was given (set \"fill\" to fill them)",
                "x, y and scale place svg only (×2)"
            ]
        );
        // one subject stays as written; different notes stay apart
        let w = vec!["a: one".to_string(), "b: two".to_string(), "items[0]: late".to_string(), "items[3]: late".to_string()];
        assert_eq!(condense_warnings(&w), ["a: one", "b: two", "2 entries (items[0], items[3]): late"]);
        // repeats: even ones per subject, uneven ones in all
        let w: Vec<String> = ["a: x", "a: x", "b: x", "b: x", "c: y", "c: y", "d: y"].iter().map(|s| s.to_string()).collect();
        assert_eq!(condense_warnings(&w), ["2 nodes (a, b): x (×2)", "2 nodes (c, d): y (3 in all)"]);
        // more distinct lines than fit: the last counts the rest
        let w: Vec<String> = (0..25).map(|i| format!("note number {i}")).collect();
        let out = condense_warnings(&w);
        assert_eq!(out.len(), WARNING_LINES);
        assert_eq!(out.last().unwrap(), "+16 more warnings");
        assert_eq!(condense_warnings(&out), out, "condensing is stable");
    }

    #[test]
    fn id_runs_and_pages() {
        let ids: Vec<String> = (1..=1200).map(|i| format!("streak-{i}")).chain(["splashes".to_string()]).collect();
        assert_eq!(id_runs(&ids, 12), "streak-1 … streak-1200, splashes");
        assert_eq!(id_runs(&["a", "b-1", "b-2"], 2), "a, b-1 +1 more");
        let p = Page { offset: 40, limit: 40 };
        assert_eq!(p.range(100), 40..80);
        assert_eq!(p.more(100, |o| format!("offset {o}")).unwrap(), "… 20 more (listed 41–80 of 100): offset 80");
        assert_eq!(p.more(80, |o| format!("{o}")), None);
        assert!(Page { offset: 200, limit: 40 }.more(80, |o| format!("{o}")).unwrap().contains("past the end"));
    }
}
