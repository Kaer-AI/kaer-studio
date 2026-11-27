//! Incremental Server-Sent Events parser (used by the HTTP client).

/// One dispatched SSE event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    /// Event type (`message` when the stream gave none).
    pub event: String,
    /// Data lines joined with `\n`.
    pub data: String,
    /// Last event id, when given.
    pub id: Option<String>,
}

/// Feeds byte chunks in, gets complete events out. Handles events and
/// UTF-8 sequences split across chunks, `\n` and `\r\n` line endings and
/// comment lines.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event: String,
    data: String,
    has_data: bool,
    id: Option<String>,
}

/// Upper bound for one buffered line (64 MiB).
const MAX_LINE: usize = 64 * 1024 * 1024;

impl SseParser {
    /// A fresh parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a chunk; returns the events it completed. Over-long lines are
    /// dropped instead of growing without bound.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        let mut rest = chunk;
        while let Some(pos) = rest.iter().position(|b| *b == b'\n') {
            if self.buf.is_empty() {
                self.line(&rest[..pos], &mut out);
            } else {
                self.buf.extend_from_slice(&rest[..pos]);
                let line = std::mem::take(&mut self.buf);
                self.line(&line, &mut out);
            }
            rest = &rest[pos + 1..];
        }
        if self.buf.len() + rest.len() > MAX_LINE {
            self.buf.clear();
        } else {
            self.buf.extend_from_slice(rest);
        }
        out
    }

    /// Flushes a final event when the stream ended without a blank line.
    pub fn finish(&mut self) -> Option<SseEvent> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.line(&line, &mut out);
        }
        self.line(b"", &mut out);
        out.pop()
    }

    fn line(&mut self, raw: &[u8], out: &mut Vec<SseEvent>) {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        if raw.is_empty() {
            if self.has_data {
                let mut data = std::mem::take(&mut self.data);
                if data.ends_with('\n') {
                    data.pop();
                }
                let event = std::mem::take(&mut self.event);
                out.push(SseEvent {
                    event: if event.is_empty() { "message".into() } else { event },
                    data,
                    id: self.id.clone(),
                });
            }
            self.event.clear();
            self.data.clear();
            self.has_data = false;
            return;
        }
        if raw[0] == b':' {
            return; // comment / keep-alive
        }
        let text = String::from_utf8_lossy(raw);
        let (field, value) = match text.find(':') {
            Some(i) => {
                let v = &text[i + 1..];
                (&text[..i], v.strip_prefix(' ').unwrap_or(v))
            }
            None => (text.as_ref(), ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
                self.has_data = true;
            }
            "id" if !value.contains('\0') => self.id = Some(value.to_string()),
            _ => {} // retry and unknown fields
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_events() {
        let mut p = SseParser::new();
        let mut evs = p.push(b": keepalive\r\nevent: endpoint\r\ndata: /messages?s=1\r\n\r\nda");
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event, "endpoint");
        assert_eq!(evs[0].data, "/messages?s=1");
        evs = p.push(b"ta: {\"a\":\n");
        assert!(evs.is_empty());
        evs = p.push(b"data: 1}\nid: 7\n\n");
        assert_eq!(evs, vec![SseEvent { event: "message".into(), data: "{\"a\":\n1}".into(), id: Some("7".into()) }]);
        // A multi-byte character split across chunks.
        let bytes = "data: é\n\n".as_bytes();
        assert!(p.push(&bytes[..7]).is_empty());
        let evs = p.push(&bytes[7..]);
        assert_eq!(evs[0].data, "é");
        assert!(p.push(b"data: tail").is_empty());
        assert_eq!(p.finish().map(|e| e.data), Some("tail".into()));
    }
}
