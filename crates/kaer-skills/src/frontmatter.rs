//! `SKILL.md` parsing and writing.
//!
//! A skill file starts with front matter between two `---` lines, followed by
//! markdown. The front matter is a small, tolerant subset of YAML:
//!
//! - `key: value` pairs at the top level (comments with `#`, blank lines ok)
//! - plain, `"double"` and `'single'` quoted scalars
//! - flow lists `[a, "b c"]` and block lists of `- item` lines
//! - block scalars `|` (literal) and `>` (folded), with `-` / `+` chomping
//! - plain scalars continued on indented lines (folded with spaces)
//!
//! Scalars `true`/`false`, `null`/`~` and numbers become JSON booleans, null and
//! numbers; list items always stay strings. Nested maps are not supported: a flow
//! map `{…}` is kept as its raw text.

use kaer_core::{KaerError, Result};
use serde_json::{Map, Value};

/// A parsed `SKILL.md`.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillMd {
    /// Front-matter fields in file order: strings, booleans, numbers, null, or lists of strings.
    pub fields: Map<String, Value>,
    /// Markdown after the front matter, with leading blank lines removed.
    pub body: String,
    /// False when the file has no `---` front matter block (then `body` is the whole file).
    pub has_front_matter: bool,
}

impl SkillMd {
    /// A scalar field as trimmed text (numbers and booleans are stringified). `None` when absent or empty.
    pub fn str_field(&self, key: &str) -> Option<String> {
        let s = match self.fields.get(key)? {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return None,
        };
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    /// The `name` field.
    pub fn name(&self) -> Option<String> {
        self.str_field("name")
    }

    /// The `description` field (newlines collapsed to spaces).
    pub fn description(&self) -> Option<String> {
        self.str_field("description").map(|d| collapse_ws(&d))
    }

    /// The `tags` field: a list, or a comma-separated string. Trimmed, de-duplicated, in order.
    pub fn tags(&self) -> Vec<String> {
        let raw: Vec<String> = match self.fields.get("tags") {
            Some(Value::Array(items)) => items.iter().map(value_text).collect(),
            Some(Value::String(s)) => s.split(',').map(str::to_string).collect(),
            _ => Vec::new(),
        };
        let mut seen = std::collections::HashSet::with_capacity(raw.len());
        let mut out: Vec<String> = Vec::with_capacity(raw.len());
        for t in raw {
            let t = t.trim();
            if !t.is_empty() && seen.insert(t.to_string()) {
                out.push(t.to_string());
            }
        }
        out
    }
}

/// Collapse runs of whitespace (including newlines) to single spaces and trim.
pub(crate) fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Parse a whole `SKILL.md`. Files without front matter parse with empty `fields`.
/// Errors: front matter opened with `---` but never closed, or a top-level line that
/// is not `key: value` (`at` is `SKILL.md:<line>`, counting lines from 1 at the top of the
/// file).
pub fn parse_skill_md(text: &str) -> Result<SkillMd> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match split_front_matter(text)? {
        None => Ok(SkillMd { fields: Map::new(), body: trim_leading_blank_lines(text).to_string(), has_front_matter: false }),
        Some((yaml, body)) => Ok(SkillMd {
            // The front matter starts on line 2, after the opening `---`.
            fields: to_map(top_entries(&split_lines(yaml), Some(1))?),
            body: trim_leading_blank_lines(body).to_string(),
            has_front_matter: true,
        }),
    }
}

fn trim_leading_blank_lines(s: &str) -> &str {
    let mut rest = s;
    loop {
        let end = rest.find('\n').map(|i| i + 1).unwrap_or(rest.len());
        if end == 0 || !rest[..end].trim().is_empty() {
            return rest;
        }
        rest = &rest[end..];
    }
}

/// Split `---\n<yaml>\n---\n<body>`. `Ok(None)` when the file does not start with `---`.
fn split_front_matter(text: &str) -> Result<Option<(&str, &str)>> {
    Ok(front_matter_bounds(text)?.map(|(start, end, body)| (&text[start..end], &text[body..])))
}

/// Byte offsets in `text` (BOM removed) of the front matter's first line, of the closing
/// `---` line, and of the body. `Ok(None)` when the file does not start with `---`.
fn front_matter_bounds(text: &str) -> Result<Option<(usize, usize, usize)>> {
    let first_end = text.find('\n').unwrap_or(text.len());
    if text[..first_end].trim_end() != "---" {
        return Ok(None);
    }
    let yaml_start = (first_end + 1).min(text.len());
    let mut pos = yaml_start;
    while pos < text.len() {
        let end = text[pos..].find('\n').map(|i| pos + i).unwrap_or(text.len());
        let line = text[pos..end].trim_end();
        if line == "---" || line == "..." {
            return Ok(Some((yaml_start, pos, (end + 1).min(text.len()))));
        }
        pos = end + 1;
    }
    Err(KaerError::invalid("SKILL.md front matter opened by the --- on line 1 is never closed")
        .with_hint("add a line containing only --- after the last front-matter field, before the markdown")
        .at("SKILL.md"))
}

/// Parse front-matter text (without the `---` lines) into an ordered map. Error line
/// numbers count from the first line of `yaml`.
pub fn parse_front_matter(yaml: &str) -> Result<Map<String, Value>> {
    Ok(to_map(top_entries(&split_lines(yaml), None)?))
}

/// Lines without their `\n` / `\r\n` endings.
fn split_lines(yaml: &str) -> Vec<&str> {
    yaml.split_inclusive('\n').map(line_text).collect()
}

/// One line of [`str::split_inclusive`] without its ending (and a stray `\r` before it).
fn line_text(piece: &str) -> &str {
    let l = match piece.strip_suffix('\n') {
        Some(l) => l.strip_suffix('\r').unwrap_or(l),
        None => piece,
    };
    l.strip_suffix('\r').unwrap_or(l)
}

/// One top-level `key: value` entry: its lines are `start..end`, every indented or blank
/// line under the key included (trailing blank lines not).
struct TopEntry {
    key: String,
    value: Value,
    start: usize,
    end: usize,
}

fn to_map(entries: Vec<TopEntry>) -> Map<String, Value> {
    let mut map = Map::new();
    for e in entries {
        map.insert(e.key, e.value);
    }
    map
}

/// Split front-matter lines into top-level entries, in order (a repeated key appears
/// twice; the last one wins in a map). `file_line` is the file line number of `lines[0]`
/// minus one, for errors that point into a whole `SKILL.md`; `None` numbers from 1.
fn top_entries(lines: &[&str], file_line: Option<usize>) -> Result<Vec<TopEntry>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || indent(line) > 0 {
            i += 1;
            continue;
        }
        let Some((key, rest)) = split_key(line) else {
            let (what, at) = match file_line {
                Some(offset) => (format!("SKILL.md line {}", offset + i + 1), format!("SKILL.md:{}", offset + i + 1)),
                None => (format!("front matter line {}", i + 1), "SKILL.md".to_string()),
            };
            return Err(KaerError::invalid(format!("{what} is not `key: value`: {:?}", clip(t, 60)))
                .with_hint(
                    "each front-matter line is `key: value` (e.g. `description: …`); indent continuation lines and list items under their key, and quote values that contain \": \"",
                )
                .at(at));
        };
        let (value, next) = parse_value(lines, i + 1, rest);
        // Indented lines the value did not use are ignored, but they still sit under this key.
        let mut end = next;
        while end < lines.len() && is_continuation(lines[end]) {
            end += 1;
        }
        while end > i + 1 && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        out.push(TopEntry { key, value, start: i, end });
        i = next;
    }
    Ok(out)
}

fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

fn is_continuation(line: &str) -> bool {
    line.trim().is_empty() || indent(line) > 0
}

fn is_dash_item(t: &str) -> bool {
    t == "-" || t.starts_with("- ") || t.starts_with("-\t")
}

/// `key: rest` → (key, rest). The key ends at the first `:` followed by whitespace or end of line.
fn split_key(line: &str) -> Option<(String, &str)> {
    let bytes = line.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b != b':' {
            continue;
        }
        let next = bytes.get(i + 1);
        if next.is_none() || matches!(next, Some(b' ') | Some(b'\t')) {
            let key = line[..i].trim();
            let key = unquote_key(key);
            if key.is_empty() || key.starts_with('-') {
                return None;
            }
            return Some((key, &line[i + 1..]));
        }
    }
    None
}

fn unquote_key(k: &str) -> String {
    let b = k.as_bytes();
    if b.len() >= 2 && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'')) {
        k[1..k.len() - 1].to_string()
    } else {
        k.to_string()
    }
}

/// Parse the value that starts with `rest` (after `key:`), consuming continuation
/// lines from `start`. Returns the value and the index of the next unconsumed line.
fn parse_value(lines: &[&str], start: usize, rest: &str) -> (Value, usize) {
    let rest = rest.trim();
    if rest.is_empty() || rest.starts_with('#') {
        return parse_nested(lines, start);
    }
    if let Some(header) = block_header(rest) {
        return parse_block(lines, start, header);
    }
    match rest.as_bytes()[0] {
        b'[' => parse_flow_list(lines, start, rest),
        b'"' | b'\'' => parse_quoted(lines, start, rest),
        b'{' => {
            let (text, next) = gather_flow(lines, start, rest, '{', '}');
            (Value::String(text), next)
        }
        _ => parse_plain(lines, start, rest),
    }
}

/// Lines after `key:` with nothing on the same line: a `- item` list, or a plain
/// scalar written on indented lines, or nothing (null).
fn parse_nested(lines: &[&str], start: usize) -> (Value, usize) {
    let mut j = start;
    while j < lines.len() {
        let l = lines[j];
        if is_continuation(l) || is_dash_item(l.trim_start()) {
            j += 1;
        } else {
            break;
        }
    }
    let body: Vec<&str> = lines[start..j].iter().map(|l| l.trim()).filter(|t| !t.starts_with('#')).collect();
    let first = body.iter().find(|t| !t.is_empty());
    match first {
        None => (Value::Null, j),
        Some(t) if is_dash_item(t) => (Value::Array(parse_dash_list(&body)), j),
        Some(_) => (plain_scalar(&fold_lines(&body)), j),
    }
}

fn parse_dash_list(body: &[&str]) -> Vec<Value> {
    let mut items: Vec<String> = Vec::new();
    for t in body {
        if t.is_empty() {
            continue;
        }
        if is_dash_item(t) {
            let raw = t[1..].trim();
            items.push(scalar_text(raw));
        } else if let Some(last) = items.last_mut() {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(&scalar_text(t));
        }
    }
    items.into_iter().map(Value::String).collect()
}

/// A single-line scalar as text: unquoted, comments stripped.
fn scalar_text(raw: &str) -> String {
    let raw = raw.trim();
    match raw.as_bytes().first() {
        Some(b'"') | Some(b'\'') => match close_quote(raw) {
            Some((text, _)) => text,
            None => raw[1..].to_string(),
        },
        _ => strip_comment(raw).to_string(),
    }
}

/// Join trimmed lines YAML-style: single line breaks become spaces, each blank line a `\n`.
fn fold_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for l in lines {
        if l.is_empty() {
            out.push('\n');
            pending_space = false;
        } else {
            if pending_space {
                out.push(' ');
            }
            out.push_str(l);
            pending_space = true;
        }
    }
    out.trim_matches('\n').to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Chomp {
    Clip,
    Strip,
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BlockHeader {
    literal: bool,
    chomp: Chomp,
    indent: Option<usize>,
}

fn block_header(rest: &str) -> Option<BlockHeader> {
    let mut chars = rest.chars();
    let literal = match chars.next()? {
        '|' => true,
        '>' => false,
        _ => return None,
    };
    let mut chomp = Chomp::Clip;
    let mut ind = None;
    let tail: String = chars.collect();
    let tail = strip_comment(tail.trim());
    for c in tail.chars() {
        match c {
            '-' => chomp = Chomp::Strip,
            '+' => chomp = Chomp::Keep,
            d if d.is_ascii_digit() && d != '0' => ind = d.to_digit(10).map(|n| n as usize),
            _ => return None,
        }
    }
    Some(BlockHeader { literal, chomp, indent: ind })
}

fn parse_block(lines: &[&str], start: usize, header: BlockHeader) -> (Value, usize) {
    let mut j = start;
    while j < lines.len() && is_continuation(lines[j]) {
        j += 1;
    }
    let raw = &lines[start..j];
    let block_indent = header
        .indent
        .or_else(|| raw.iter().find(|l| !l.trim().is_empty()).map(|l| indent(l)))
        .unwrap_or(0);
    let mut content: Vec<&str> = raw
        .iter()
        .map(|l| if l.trim().is_empty() { "" } else if indent(l) >= block_indent { &l[block_indent..] } else { l.trim_start() })
        .map(|l| l.trim_end())
        .collect();
    let mut trailing = 0;
    while content.last() == Some(&"") {
        content.pop();
        trailing += 1;
    }
    let mut text = if header.literal { content.join("\n") } else { fold_lines(&content) };
    if !text.is_empty() {
        match header.chomp {
            Chomp::Strip => {}
            Chomp::Clip => text.push('\n'),
            Chomp::Keep => text.push_str(&"\n".repeat(trailing + 1)),
        }
    }
    (Value::String(text), j)
}

/// Concatenate the value with continuation lines until the closing bracket is found.
/// Each line is scanned once, so an unclosed bracket costs linear time.
fn gather_flow(lines: &[&str], start: usize, rest: &str, open: char, close: char) -> (String, usize) {
    let mut text = rest.to_string();
    let mut scan = FlowScan::new(open, close);
    let mut j = start;
    while scan.advance(&text).is_none() && j < lines.len() && is_continuation(lines[j]) {
        text.push(' ');
        text.push_str(lines[j].trim());
        j += 1;
    }
    (text.trim().to_string(), j)
}

/// Byte index of the bracket closing the one at index 0, skipping quoted text.
fn find_flow_close(text: &str, open: char, close: char) -> Option<usize> {
    FlowScan::new(open, close).advance(text)
}

/// Bracket matching that resumes where it stopped when more text is appended.
struct FlowScan {
    open: char,
    close: char,
    depth: usize,
    quote: Option<char>,
    escaped: bool,
    /// Bytes of the text already scanned.
    pos: usize,
}

impl FlowScan {
    fn new(open: char, close: char) -> FlowScan {
        FlowScan { open, close, depth: 0, quote: None, escaped: false, pos: 0 }
    }

    /// Scan `text[pos..]` (`text` only grows between calls): the byte index of the bracket
    /// closing the one at index 0, once reached.
    fn advance(&mut self, text: &str) -> Option<usize> {
        let from = self.pos;
        for (off, c) in text[from..].char_indices() {
            let i = from + off;
            if let Some(q) = self.quote {
                if self.escaped {
                    self.escaped = false;
                } else if c == '\\' && q == '"' {
                    self.escaped = true;
                } else if c == q {
                    self.quote = None;
                }
                continue;
            }
            if c == '"' || c == '\'' {
                self.quote = Some(c);
            } else if c == self.open {
                self.depth += 1;
            } else if c == self.close {
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 0 {
                    self.pos = i;
                    return Some(i);
                }
            }
        }
        self.pos = text.len();
        None
    }
}

fn parse_flow_list(lines: &[&str], start: usize, rest: &str) -> (Value, usize) {
    let (text, next) = gather_flow(lines, start, rest, '[', ']');
    let inner_end = find_flow_close(&text, '[', ']').unwrap_or(text.len());
    let inner = &text[1..inner_end];
    let items = split_flow_items(inner).into_iter().map(|s| scalar_text(&s)).filter(|s| !s.is_empty()).map(Value::String).collect();
    (Value::Array(items), next)
}

fn split_flow_items(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in inner.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' && q == '"' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            ',' => items.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    items.push(cur);
    items.into_iter().map(|s| s.trim().to_string()).collect()
}

/// A quoted scalar, continued on indented lines until the closing quote (line breaks
/// fold to spaces, a blank line is `\n`). Unterminated quotes take every continuation line.
fn parse_quoted(lines: &[&str], start: usize, rest: &str) -> (Value, usize) {
    if let Some((value, _)) = close_quote(rest) {
        return (Value::String(value), start);
    }
    // Join the continuation lines once and scan the result once (rescanning after every
    // line was quadratic). Scanning stops at the first closing quote and never looks past
    // the end of a line to decide one, so the line that holds it ends the value.
    let mut text = rest.to_string();
    let mut ends: Vec<usize> = Vec::new();
    let mut j = start;
    while j < lines.len() && is_continuation(lines[j]) {
        let next = lines[j].trim();
        if next.is_empty() {
            text.push('\n');
        } else {
            if !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(next);
        }
        ends.push(text.len());
        j += 1;
    }
    match close_quote(&text) {
        Some((value, close)) => {
            let used = ends.iter().position(|&end| close <= end).map_or(ends.len(), |k| k + 1);
            (Value::String(value), start + used)
        }
        // Unterminated: tolerate and take everything after the opening quote.
        None => (Value::String(text[1..].trim().to_string()), j),
    }
}

/// Parse a quoted scalar at the start of `s`. Returns the unescaped text and the
/// byte index after the closing quote, or `None` if it is not closed.
fn close_quote(s: &str) -> Option<(String, usize)> {
    let mut chars = s.char_indices();
    let (_, q) = chars.next()?;
    let mut out = String::new();
    if q == '\'' {
        let mut it = chars.peekable();
        while let Some((i, c)) = it.next() {
            if c == '\'' {
                if matches!(it.peek(), Some((_, '\''))) {
                    it.next();
                    out.push('\'');
                } else {
                    return Some((out, i + 1));
                }
            } else {
                out.push(c);
            }
        }
        return None;
    }
    let mut it = chars;
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Some((out, i + 1)),
            '\\' => {
                let (_, e) = it.next()?;
                match e {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '0' => out.push('\0'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'e' => out.push('\u{1b}'),
                    ' ' | '"' | '\\' | '/' => out.push(e),
                    'x' | 'u' | 'U' => {
                        let len = match e {
                            'x' => 2,
                            'u' => 4,
                            _ => 8,
                        };
                        let hex: String = (0..len).filter_map(|_| it.next().map(|(_, h)| h)).collect();
                        match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            Some(ch) => out.push(ch),
                            None => {
                                out.push('\\');
                                out.push(e);
                                out.push_str(&hex);
                            }
                        }
                    }
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    None
}

fn strip_comment(s: &str) -> &str {
    let mut prev_ws = true;
    for (i, c) in s.char_indices() {
        if c == '#' && prev_ws {
            return s[..i].trim_end();
        }
        prev_ws = c == ' ' || c == '\t';
    }
    s.trim_end()
}

fn parse_plain(lines: &[&str], start: usize, rest: &str) -> (Value, usize) {
    let mut parts: Vec<&str> = vec![strip_comment(rest)];
    let mut j = start;
    while j < lines.len() && is_continuation(lines[j]) {
        let t = lines[j].trim();
        if !t.starts_with('#') {
            parts.push(strip_comment(t));
        }
        j += 1;
    }
    (plain_scalar(&fold_lines(&parts)), j)
}

/// Typed plain scalar: booleans, null, numbers; anything else stays a string.
fn plain_scalar(s: &str) -> Value {
    let t = s.trim();
    match t {
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        "" | "null" | "Null" | "NULL" | "~" => return Value::Null,
        _ => {}
    }
    if t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E')) && t.bytes().any(|b| b.is_ascii_digit()) {
        if let Ok(n) = t.parse::<i64>() {
            return Value::from(n);
        }
        if let Some(n) = t.parse::<f64>().ok().and_then(serde_json::Number::from_f64) {
            return Value::Number(n);
        }
    }
    Value::String(t.to_string())
}

/// Write a `SKILL.md`: front matter from `fields` (in order), a blank line, then `body`.
/// Output always parses back to the same fields with [`parse_skill_md`].
pub fn render_skill_md(fields: &Map<String, Value>, body: &str) -> String {
    let mut out = String::from("---\n");
    for (k, v) in fields {
        out.push_str(k);
        out.push(':');
        render_value(&mut out, v);
        out.push('\n');
    }
    out.push_str("---\n\n");
    let body = trim_leading_blank_lines(body);
    out.push_str(body);
    if !body.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Rewrite a whole `SKILL.md` (as read: BOM and line endings included) with the
/// front-matter fields in `set` changed (`None` removes one) and `body` as the markdown.
/// Every other front-matter line (other fields, comments, nested blocks this parser only
/// keeps as text) stays byte for byte, and so does a field whose value is unchanged. A
/// new field goes after the nearest field before it in `set` that the file has, else
/// before the nearest one after it, else at the end. `None` when `raw` has no front
/// matter, does not parse, or would not read back with the same fields; then render it
/// with [`render_skill_md`] instead.
pub(crate) fn rewrite_skill_md(raw: &str, set: &[(&str, Option<Value>)], body: &str) -> Option<String> {
    let bom = if raw.starts_with('\u{feff}') { "\u{feff}" } else { "" };
    let text = &raw[bom.len()..];
    let (yaml_start, yaml_end, body_start) = front_matter_bounds(text).ok()??;
    let pieces: Vec<&str> = text[yaml_start..yaml_end].split_inclusive('\n').collect();
    let lines: Vec<&str> = pieces.iter().map(|p| line_text(p)).collect();
    let entries = top_entries(&lines, Some(1)).ok()?;
    let nl = if text[..yaml_start].ends_with("\r\n") { "\r\n" } else { "\n" };
    let render = |key: &str, v: &Value| {
        let mut s = format!("{key}:");
        render_value(&mut s, v);
        s.push('\n');
        if nl == "\n" {
            s
        } else {
            s.replace('\n', nl)
        }
    };
    let first = |key: &str| entries.iter().find(|e| e.key == key);
    let last = |key: &str| entries.iter().rev().find(|e| e.key == key);

    // `before[i]` is written before line `i` (`before[lines.len()]` after the last one).
    let mut before: Vec<String> = vec![String::new(); lines.len() + 1];
    let mut skip = vec![false; lines.len()];
    for (i, (key, want)) in set.iter().enumerate() {
        let Some(want) = want else {
            for e in entries.iter().filter(|e| e.key == *key) {
                skip[e.start..e.end].fill(true);
            }
            continue;
        };
        match last(key) {
            Some(e) if e.value == *want => {}
            Some(e) => {
                // Earlier duplicates go too, so the file holds one copy of the field.
                for d in entries.iter().filter(|d| d.key == *key) {
                    skip[d.start..d.end].fill(true);
                }
                before[e.start].push_str(&render(key, want));
            }
            None => {
                let at = set[..i]
                    .iter()
                    .rev()
                    .find_map(|(k, _)| last(k).map(|e| e.end))
                    .or_else(|| set[i + 1..].iter().find_map(|(k, _)| first(k).map(|e| e.start)))
                    .unwrap_or(lines.len());
                before[at].push_str(&render(key, want));
            }
        }
    }

    let mut out = String::with_capacity(raw.len() + body.len() + 64);
    out.push_str(bom);
    out.push_str(&text[..yaml_start]);
    for (i, piece) in pieces.iter().enumerate() {
        out.push_str(&before[i]);
        if !skip[i] {
            out.push_str(piece);
        }
    }
    out.push_str(&before[lines.len()]);
    let closing = &text[yaml_end..body_start];
    out.push_str(closing);
    if !closing.ends_with('\n') {
        out.push_str(nl);
    }
    out.push_str(nl);
    let body = trim_leading_blank_lines(body);
    out.push_str(body);
    if !body.ends_with('\n') {
        out.push_str(nl);
    }

    let fields = parse_skill_md(&out).ok()?.fields;
    let mut expected = to_map(entries);
    for (key, want) in set {
        match want {
            Some(v) => expected.insert(key.to_string(), v.clone()),
            None => expected.remove(*key),
        };
    }
    let same = fields.len() == expected.len() && expected.iter().all(|(k, v)| fields.get(k) == Some(v));
    same.then_some(out)
}

fn render_value(out: &mut String, v: &Value) {
    match v {
        Value::Null => {}
        Value::Bool(_) | Value::Number(_) => {
            out.push(' ');
            out.push_str(&v.to_string());
        }
        Value::String(s) if s.contains('\n') => {
            out.push_str(if s.ends_with('\n') { " |" } else { " |-" });
            for line in s.trim_end_matches('\n').split('\n') {
                out.push('\n');
                if !line.is_empty() {
                    out.push_str("  ");
                    out.push_str(line);
                }
            }
        }
        Value::String(s) => {
            out.push(' ');
            out.push_str(&yaml_scalar(s, false));
        }
        Value::Array(items) => {
            out.push_str(" [");
            let parts: Vec<String> = items.iter().map(|i| yaml_scalar(&value_text(i), true)).collect();
            out.push_str(&parts.join(", "));
            out.push(']');
        }
        Value::Object(_) => {
            out.push(' ');
            out.push_str(&v.to_string());
        }
    }
}

/// A string as a YAML scalar: plain when that reads back identically, else double-quoted.
fn yaml_scalar(s: &str, in_flow: bool) -> String {
    if needs_quotes(s, in_flow) {
        serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace(['"', '\\'], "")))
    } else {
        s.to_string()
    }
}

fn needs_quotes(s: &str, in_flow: bool) -> bool {
    let Some(first) = s.chars().next() else { return true };
    if s.trim() != s || "-?:,[]{}#&*!|>'\"%@`".contains(first) {
        return true;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') || s.chars().any(char::is_control) {
        return true;
    }
    if in_flow && s.contains([',', '[', ']', '{', '}']) {
        return true;
    }
    !matches!(plain_scalar(s), Value::String(ref t) if t == s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fm(yaml: &str) -> Map<String, Value> {
        parse_front_matter(yaml).unwrap()
    }

    #[test]
    fn simple_pairs_and_body() {
        let md = parse_skill_md("---\nname: painting\ndescription: Paint things. # comment\n---\n\n# Title\nBody\n").unwrap();
        assert!(md.has_front_matter);
        assert_eq!(md.name().as_deref(), Some("painting"));
        assert_eq!(md.description().as_deref(), Some("Paint things."));
        assert_eq!(md.body, "# Title\nBody\n");
    }

    #[test]
    fn crlf_and_bom() {
        let md = parse_skill_md("\u{feff}---\r\nname: a\r\ndescription: \"x: y\"\r\n---\r\n\r\nhello\r\n").unwrap();
        assert_eq!(md.name().as_deref(), Some("a"));
        assert_eq!(md.description().as_deref(), Some("x: y"));
        assert!(md.body.starts_with("hello"));
    }

    #[test]
    fn no_front_matter() {
        let md = parse_skill_md("# Just markdown\n").unwrap();
        assert!(!md.has_front_matter);
        assert!(md.fields.is_empty());
        assert_eq!(md.body, "# Just markdown\n");
    }

    #[test]
    fn unclosed_front_matter_errors() {
        let e = parse_skill_md("---\nname: a\n").unwrap_err();
        assert!(e.hint.is_some());
    }

    #[test]
    fn bad_line_errors() {
        assert!(parse_front_matter("name a").is_err());
    }

    #[test]
    fn quoted_scalars() {
        let m = fm("a: \"tab\\there \\\"q\\\" \\u00e9\"\nb: 'it''s'\nc: \"multi\n  line\"");
        assert_eq!(m["a"], json!("tab\there \"q\" é"));
        assert_eq!(m["b"], json!("it's"));
        assert_eq!(m["c"], json!("multi line"));
    }

    #[test]
    fn flow_and_block_lists() {
        let m = fm("tags: [anime, \"cel, shading\", 'x' ]\nmore:\n  - one\n  - \"two\"\n  - three # c\nzero:\n- a\n- b\nlong: [a,\n  b]");
        assert_eq!(m["tags"], json!(["anime", "cel, shading", "x"]));
        assert_eq!(m["more"], json!(["one", "two", "three"]));
        assert_eq!(m["zero"], json!(["a", "b"]));
        assert_eq!(m["long"], json!(["a", "b"]));
    }

    #[test]
    fn block_scalars() {
        let m = fm("lit: |\n  line one\n  line two\n\nfold: >\n  folded\n  text\n\n  para\nstrip: |-\n  x\nkeep: |+\n  y\n\nnext: z");
        assert_eq!(m["lit"], json!("line one\nline two\n"));
        assert_eq!(m["fold"], json!("folded text\npara\n"));
        assert_eq!(m["strip"], json!("x"));
        assert_eq!(m["keep"], json!("y\n\n"));
        assert_eq!(m["next"], json!("z"));
    }

    #[test]
    fn plain_continuation_and_types() {
        let m = fm("description: first part\n  second part\nflag: true\nn: 42\nf: 1.5\nnothing:\nv: 1.2.3\n# comment\nurl: http://x.y/z");
        assert_eq!(m["description"], json!("first part second part"));
        assert_eq!(m["flag"], json!(true));
        assert_eq!(m["n"], json!(42));
        assert_eq!(m["f"], json!(1.5));
        assert_eq!(m["nothing"], Value::Null);
        assert_eq!(m["v"], json!("1.2.3"));
        assert_eq!(m["url"], json!("http://x.y/z"));
    }

    #[test]
    fn tags_from_string_and_dedupe() {
        let md = parse_skill_md("---\ntags: a, b , a\n---\n").unwrap();
        assert_eq!(md.tags(), vec!["a", "b"]);
    }

    #[test]
    fn errors_name_the_file_line() {
        let e = parse_skill_md("---\nname: a\ndescription b\n---\n").unwrap_err();
        assert_eq!(e.at.as_deref(), Some("SKILL.md:3"), "{e}");
        assert!(e.message.contains("line 3"), "{e}");
        let e = parse_skill_md("\u{feff}---\r\nname: a\r\n\r\n- stray\r\n---\r\n").unwrap_err();
        assert_eq!(e.at.as_deref(), Some("SKILL.md:4"), "{e}");
    }

    #[test]
    fn unterminated_values_in_a_huge_front_matter_parse_in_linear_time() {
        // Joining continuation lines and rescanning the whole value per line was quadratic.
        let lines = "  more words here\n".repeat(20_000);
        for opener in ["\"", "[", "{"] {
            let yaml = format!("description: {opener}{lines}name: x\n");
            let t = std::time::Instant::now();
            let m = parse_front_matter(&yaml).unwrap();
            assert_eq!(m["name"], json!("x"));
            assert!(t.elapsed() < std::time::Duration::from_secs(2), "{opener}: {:?}", t.elapsed());
        }
        let many = (0..30_000).map(|i| format!("t{i}")).collect::<Vec<_>>().join(", ");
        let t = std::time::Instant::now();
        let md = parse_skill_md(&format!("---\ntags: [{many}]\n---\n")).unwrap();
        assert_eq!(md.tags().len(), 30_000);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "tags: {:?}", t.elapsed());
    }

    #[test]
    fn rewrite_changes_only_the_named_fields() {
        let raw = "\u{feff}---\r\nname: x\r\ndescription: >\r\n  old\r\n  words\r\nextra:\r\n  nested: map # kept\r\n\r\n# note\r\ntags: [a]\r\n---\r\nold body\r\n";
        let set = [("name", Some(json!("x"))), ("description", Some(json!("New"))), ("tags", None), ("license", Some(json!("MIT")))];
        let out = rewrite_skill_md(raw, &set, "new body\n").unwrap();
        // `license` takes the place of the removed `tags`, the field before it in `set`.
        assert_eq!(
            out,
            "\u{feff}---\r\nname: x\r\ndescription: New\r\nextra:\r\n  nested: map # kept\r\n\r\n# note\r\nlicense: MIT\r\n---\r\n\r\nnew body\n"
        );
        // Unchanged values keep their text; a file without front matter is not rewritten.
        let same = rewrite_skill_md("---\nname: 'x'\n---\nbody\n", &[("name", Some(json!("x")))], "body\n").unwrap();
        assert_eq!(same, "---\nname: 'x'\n---\n\nbody\n");
        assert!(rewrite_skill_md("# no front matter\n", &set, "b").is_none());
        // Repeated keys: the field ends up written once.
        let dup = rewrite_skill_md("---\ntags: [a]\nname: x\ntags: [b]\n---\n", &[("tags", Some(json!(["c"])))], "").unwrap();
        assert_eq!(dup, "---\nname: x\ntags: [c]\n---\n\n\n");
    }

    #[test]
    fn render_round_trips() {
        let mut fields = Map::new();
        fields.insert("name".into(), json!("neon-signs"));
        fields.insert("description".into(), json!("Glow: how to paint #neon, 'quotes' and \"more\""));
        fields.insert("tags".into(), json!(["light", "a, b", "true"]));
        fields.insert("version".into(), json!(2));
        fields.insert("notes".into(), json!("line 1\nline 2"));
        fields.insert("plain".into(), json!("true"));
        let text = render_skill_md(&fields, "\n\n# Body\n");
        let md = parse_skill_md(&text).unwrap();
        assert_eq!(md.fields, fields);
        assert_eq!(md.body, "# Body\n");
    }
}
