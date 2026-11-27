//! Incremental Server-Sent Events parser.
//!
//! Feed raw bytes as they arrive ([`SseParser::push`]); complete events come
//! out. Handles CRLF / LF / CR line endings, multi-line `data`, comments,
//! a leading BOM, and chunks split anywhere (inside a line, a CRLF pair or a
//! UTF-8 character). Work per byte is constant: a partial line is never
//! rescanned.

/// One dispatched SSE event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SseEvent {
    /// The `event:` field, when present.
    pub event: Option<String>,
    /// The `data:` lines joined with `\n`.
    pub data: String,
    /// The last `id:` seen on the stream.
    pub id: Option<String>,
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Incremental SSE parser. See the module docs.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    scan_from: usize,
    bom_checked: bool,
    event: Option<String>,
    data: String,
    has_data: bool,
    id: Option<String>,
}

impl SseParser {
    /// Creates an empty parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk; appends every event it completes to `out`.
    pub fn push(&mut self, chunk: &[u8], out: &mut Vec<SseEvent>) {
        self.buf.extend_from_slice(chunk);
        if !self.check_bom() {
            return;
        }
        let buf = std::mem::take(&mut self.buf);
        let mut start = 0;
        let mut i = self.scan_from;
        while i < buf.len() {
            let next = match buf[i] {
                b'\n' => i + 1,
                b'\r' => {
                    if i + 1 >= buf.len() {
                        // Might be the first half of a CRLF split across chunks.
                        break;
                    }
                    if buf[i + 1] == b'\n' {
                        i + 2
                    } else {
                        i + 1
                    }
                }
                _ => {
                    i += 1;
                    continue;
                }
            };
            self.line(&buf[start..i], out);
            start = next;
            i = next;
        }
        self.buf = buf;
        self.buf.drain(..start);
        self.scan_from = i - start;
    }

    /// Ends the stream: processes a final unterminated line and dispatches a
    /// pending event (lenient: servers sometimes omit the last blank line).
    pub fn finish(&mut self, out: &mut Vec<SseEvent>) {
        let mut rest = std::mem::take(&mut self.buf);
        if rest.last() == Some(&b'\r') {
            rest.pop();
        }
        if !rest.is_empty() {
            self.line(&rest, out);
        }
        self.dispatch(out);
        self.scan_from = 0;
    }

    /// Strips a leading UTF-8 BOM. Returns false while undecided.
    fn check_bom(&mut self) -> bool {
        if self.bom_checked {
            return true;
        }
        if self.buf.len() < BOM.len() && BOM.starts_with(&self.buf) {
            return false;
        }
        if self.buf.starts_with(BOM) {
            self.buf.drain(..BOM.len());
        }
        self.bom_checked = true;
        true
    }

    fn line(&mut self, line: &[u8], out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        if line[0] == b':' {
            return; // comment
        }
        let (field, value) = match line.iter().position(|&b| b == b':') {
            Some(p) => {
                let v = &line[p + 1..];
                (&line[..p], v.strip_prefix(b" ").unwrap_or(v))
            }
            None => (line, &line[line.len()..]),
        };
        match field {
            b"event" => self.event = Some(String::from_utf8_lossy(value).into_owned()),
            b"data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(&String::from_utf8_lossy(value));
                self.has_data = true;
            }
            b"id" => {
                if !value.contains(&0) {
                    self.id = Some(String::from_utf8_lossy(value).into_owned());
                }
            }
            _ => {} // `retry` and unknown fields are ignored
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        if !self.has_data {
            self.event = None;
            return;
        }
        out.push(SseEvent {
            event: self.event.take(),
            data: std::mem::take(&mut self.data),
            id: self.id.clone(),
        });
        self.has_data = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(input: &[u8]) -> Vec<SseEvent> {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        p.push(input, &mut out);
        p.finish(&mut out);
        out
    }

    fn parse_split_everywhere(input: &[u8]) -> Vec<Vec<SseEvent>> {
        let mut results = Vec::new();
        for cut in 0..=input.len() {
            let mut p = SseParser::new();
            let mut out = Vec::new();
            p.push(&input[..cut], &mut out);
            p.push(&input[cut..], &mut out);
            p.finish(&mut out);
            results.push(out);
        }
        // byte-at-a-time too
        let mut p = SseParser::new();
        let mut out = Vec::new();
        for b in input {
            p.push(std::slice::from_ref(b), &mut out);
        }
        p.finish(&mut out);
        results.push(out);
        results
    }

    fn ev(event: Option<&str>, data: &str) -> SseEvent {
        SseEvent {
            event: event.map(str::to_string),
            data: data.to_string(),
            id: None,
        }
    }

    #[test]
    fn basic_events() {
        let out = parse_all(b"event: a\ndata: {\"x\":1}\n\nevent: b\ndata: two\n\n");
        assert_eq!(out, vec![ev(Some("a"), "{\"x\":1}"), ev(Some("b"), "two")]);
    }

    #[test]
    fn crlf_cr_and_lf_endings() {
        let expected = vec![ev(Some("a"), "1"), ev(None, "2")];
        assert_eq!(parse_all(b"event: a\r\ndata: 1\r\n\r\ndata: 2\r\n\r\n"), expected);
        assert_eq!(parse_all(b"event: a\rdata: 1\r\rdata: 2\r\r"), expected);
        assert_eq!(parse_all(b"event: a\ndata: 1\n\ndata: 2\n\n"), expected);
    }

    #[test]
    fn multi_line_data_comments_and_no_space() {
        let out = parse_all(b": keep-alive\ndata:line1\ndata: line2\ndata\n\n");
        assert_eq!(out, vec![ev(None, "line1\nline2\n")]);
    }

    #[test]
    fn event_without_data_is_not_dispatched() {
        let out = parse_all(b"event: ping\n\ndata: x\n\n");
        assert_eq!(out, vec![ev(None, "x")]);
    }

    #[test]
    fn empty_data_is_dispatched() {
        let out = parse_all(b"data:\n\n");
        assert_eq!(out, vec![ev(None, "")]);
    }

    #[test]
    fn id_persists_and_unknown_fields_ignored() {
        let out = parse_all(b"id: 7\nretry: 100\nfoo: bar\ndata: a\n\ndata: b\n\n");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id.as_deref(), Some("7"));
        assert_eq!(out[1].id.as_deref(), Some("7"));
    }

    #[test]
    fn chunks_split_anywhere_including_crlf_and_utf8() {
        let input = "\u{FEFF}event: message_start\r\ndata: {\"t\":\"héllo ✓\"}\r\n\r\n: c\r\ndata: a\r\ndata: b\r\n\r\n".as_bytes();
        let expected = vec![ev(Some("message_start"), "{\"t\":\"héllo ✓\"}"), ev(None, "a\nb")];
        for (i, got) in parse_split_everywhere(input).into_iter().enumerate() {
            assert_eq!(got, expected, "split variant {i}");
        }
    }

    #[test]
    fn trailing_event_without_blank_line_is_flushed() {
        let out = parse_all(b"data: last");
        assert_eq!(out, vec![ev(None, "last")]);
        let out = parse_all(b"data: last\r");
        assert_eq!(out, vec![ev(None, "last")]);
    }

    #[test]
    fn partial_line_is_kept_between_pushes() {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        p.push(b"data: hel", &mut out);
        assert!(out.is_empty());
        p.push(b"lo\n", &mut out);
        assert!(out.is_empty());
        p.push(b"\n", &mut out);
        assert_eq!(out, vec![ev(None, "hello")]);
    }
}
