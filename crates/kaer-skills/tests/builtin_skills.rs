//! Checks on the embedded built-in skills: they parse, are named after their
//! folders, have short descriptions and sensible length, every JSON example is
//! valid JSON, and tool calls (JSON examples and `tool {…}` / `tool action` spans
//! in the prose) use real tools, actions, arguments, ops, presets, brushes,
//! eases, blends and properties. Tool arguments are read from the engine's
//! catalog source (crates/kaer-engine/src/catalog.rs, presets.rs); node
//! properties come from kaer-core's tables.
//!
//! JSON block convention (see skills/README.md): a ```json fence holds one JSON
//! value, or several values separated by whitespace (normally a blank line).

use kaer_core::edit::EditOp;
use kaer_core::model::Ease;
use kaer_core::props;
use kaer_skills::{builtin_files, parse_skill_md, SkillRegistry, SkillSource};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const EXPECTED: &[&str] = &[
    "animation-timing",
    "anime-production",
    "backgrounds",
    "character-design",
    "color-scripting",
    "effects",
    "kaer-studio-basics",
    "line-art-and-color",
    "painting",
    "storyboarding",
];

// The engine's tool definitions. This crate cannot depend on kaer-engine (which
// depends on it), so the checks read its source; `catalog_source_parses` fails
// loudly if that stops working.
const CATALOG_RS: &str = include_str!("../../kaer-engine/src/catalog.rs");
const PRESETS_RS: &str = include_str!("../../kaer-engine/src/presets.rs");

/// Keys of one schema object, with the values allowed for its string enums.
#[derive(Debug, Default)]
struct Obj {
    keys: Vec<String>,
    enums: BTreeMap<String, Vec<String>>,
    /// Objects written inline as a key's value (scene `shot`, ext `place`).
    nested: BTreeMap<String, Obj>,
}

impl Obj {
    fn has(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }

    fn values(&self, key: &str) -> &[String] {
        self.enums.get(key).map_or(&[], Vec::as_slice)
    }
}

/// One tool: its root arguments, and the objects its spec builds with `let name = obj(…)`.
#[derive(Debug)]
struct Tool {
    root: Obj,
    objs: BTreeMap<String, Obj>,
}

struct Catalog {
    tools: BTreeMap<String, Tool>,
    /// Preset -> the item fields it reads (presets.rs `uses`).
    preset_fields: BTreeMap<String, Vec<String>>,
}

impl Catalog {
    fn tool(&self, name: &str) -> &Tool {
        self.tools.get(name).unwrap_or_else(|| panic!("catalog.rs has no tool {name:?}"))
    }

    fn obj(&self, tool: &str, var: &str) -> &Obj {
        self.tool(tool).objs.get(var).unwrap_or_else(|| panic!("catalog.rs: {tool} has no `let {var} = obj(…)`"))
    }
}

fn catalog() -> &'static Catalog {
    static CELL: OnceLock<Catalog> = OnceLock::new();
    CELL.get_or_init(|| Catalog { tools: parse_tools(CATALOG_RS), preset_fields: parse_preset_fields(PRESETS_RS) })
}

fn after<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    s.find(pat).map(|i| &s[i + pat.len()..])
}

/// The `"…"` strings in `s`, in order (for text without escaped quotes).
fn quoted(s: &str) -> Vec<String> {
    s.split('"').skip(1).step_by(2).map(str::to_string).collect()
}

/// Every `fn x_spec() -> Spec { … }` in catalog.rs, by tool name.
fn parse_tools(src: &str) -> BTreeMap<String, Tool> {
    let mut out = BTreeMap::new();
    let mut rest = src;
    while let Some(i) = rest.find("_spec() -> Spec {") {
        let section = &rest[i..];
        let end = section.find("\n}\n").map_or(section.len(), |e| e + 3);
        let section = &section[..end];
        rest = &rest[i + end..];
        let Some(name) = after(section, "name: \"").and_then(|s| s.split('"').next()) else { continue };
        let root = after(section, "schema: root(").and_then(|s| after(s, "vec![")).map(parse_obj).unwrap_or_default();
        let mut objs = BTreeMap::new();
        let mut scan = section;
        while let Some(j) = scan.find("let ") {
            scan = &scan[j + 4..];
            let Some((var, value)) = scan.split_once(" = ") else { break };
            if value.starts_with("obj(") && var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                objs.insert(var.to_string(), after(value, "vec![").map(parse_obj).unwrap_or_default());
            }
        }
        out.insert(name.to_string(), Tool { root, objs });
    }
    out
}

/// The `("key", value)` entries of the `vec![…]` that `s` starts inside.
fn parse_obj(s: &str) -> Obj {
    let mut obj = Obj::default();
    for (key, value) in entries(s) {
        let value = value.trim_start();
        if value.starts_with("en(") || value.starts_with("actions(") {
            let list = after(value, "&[").and_then(|l| l.split(']').next()).unwrap_or("");
            obj.enums.insert(key.clone(), quoted(list));
        } else if value.starts_with("obj(") {
            obj.nested.insert(key.clone(), after(value, "vec![").map(parse_obj).unwrap_or_default());
        }
        obj.keys.push(key);
    }
    obj
}

/// Split the inside of a `vec![…]` (from just after `vec![`) into its top-level
/// tuples: (first string literal, the text after it).
fn entries(s: &str) -> Vec<(String, String)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut start, mut i) = (0usize, 0usize, 0usize);
    while i < b.len() {
        match b[i] {
            b'"' | b'r' if literal_len(&s[i..]) > 0 => {
                i += literal_len(&s[i..]);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = s[i..].find('\n').map_or(b.len(), |e| i + e);
                continue;
            }
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            b')' | b']' | b'}' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                if depth == 0 && b[i] == b')' {
                    let tuple = s[start..i].trim_start();
                    let n = literal_len(tuple);
                    if tuple.starts_with('"') && n > 1 {
                        out.push((tuple[1..n - 1].to_string(), tuple[n..].trim_start().trim_start_matches(',').to_string()));
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Length of the Rust string literal (`"…"` or `r#"…"#`) that `s` starts with, else 0.
fn literal_len(s: &str) -> usize {
    let b = s.as_bytes();
    match b.first() {
        Some(b'"') => {
            let mut i = 1;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 2,
                    b'"' => return i + 1,
                    _ => i += 1,
                }
            }
            b.len()
        }
        Some(b'r') => {
            let hashes = b[1..].iter().take_while(|&&c| c == b'#').count();
            if b.get(1 + hashes) != Some(&b'"') {
                return 0;
            }
            let close = format!("\"{}", "#".repeat(hashes));
            s[2 + hashes..].find(&close).map_or(b.len(), |e| 2 + hashes + e + close.len())
        }
        _ => 0,
    }
}

/// presets.rs `fn uses`: `"move" | "pan" => &["target", …],` arms.
fn parse_preset_fields(src: &str) -> BTreeMap<String, Vec<String>> {
    let body = after(src, "fn uses(").expect("presets.rs has fn uses");
    let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
    let mut out = BTreeMap::new();
    for line in body.lines() {
        let Some((names, fields)) = line.split_once("=> &[") else { continue };
        let fields = quoted(fields);
        for name in quoted(names) {
            out.insert(name, fields.clone());
        }
    }
    out
}

/// Built-in files grouped by skill folder: skill -> [(path, text)].
fn skills() -> BTreeMap<String, Vec<(String, String)>> {
    let mut out: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (path, bytes) in builtin_files() {
        let Some((skill, _)) = path.split_once('/') else { continue };
        let text = String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| panic!("{path} is not UTF-8"));
        out.entry(skill.to_string()).or_default().push((path, text));
    }
    out
}

/// (first line number, block text) of every ```json fence in a markdown file.
fn json_blocks(md: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    for (i, line) in md.lines().enumerate() {
        let t = line.trim();
        match &mut cur {
            None => {
                if t.starts_with("```") {
                    let lang = t.trim_start_matches('`').trim();
                    if lang == "json" {
                        cur = Some((i + 2, String::new()));
                    } else {
                        assert!(!lang.starts_with("json"), "use ```json, not ```{lang} (line {})", i + 1);
                        cur = Some((0, String::new()));
                    }
                }
            }
            Some((start, buf)) => {
                if t.starts_with("```") {
                    if *start > 0 {
                        out.push((*start, std::mem::take(buf)));
                    }
                    cur = None;
                } else {
                    buf.push_str(line);
                    buf.push('\n');
                }
            }
        }
    }
    assert!(cur.is_none(), "unclosed code fence");
    out
}

fn parse_values(text: &str) -> Result<Vec<Value>, String> {
    let mut values = Vec::new();
    for v in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        values.push(v.map_err(|e| e.to_string())?);
    }
    if values.is_empty() {
        return Err("empty JSON block".into());
    }
    Ok(values)
}

/// (line number, text) of every `inline code` span outside fenced blocks.
fn code_spans(md: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence = false;
    for (i, line) in md.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let mut parts = line.split('`').skip(1);
        while let (Some(code), Some(_)) = (parts.next(), parts.next()) {
            out.push((i + 1, code.to_string()));
        }
    }
    out
}

/// Check call arguments against `tool`: every key is one of its arguments and every
/// string enum argument has an allowed value.
fn fits(tool: &Tool, args: &Map<String, Value>) -> Result<(), String> {
    for (k, v) in args {
        check_arg(tool, k, v.as_str())?;
    }
    Ok(())
}

fn check_arg(tool: &Tool, key: &str, value: Option<&str>) -> Result<(), String> {
    if !tool.root.has(key) {
        return Err(format!("unknown argument {key:?} (arguments: {})", tool.root.keys.join(", ")));
    }
    match (tool.root.enums.get(key), value) {
        (Some(allowed), Some(v)) if !allowed.iter().any(|a| a == v) => Err(format!("{key} {v:?} is not one of {}", allowed.join(", "))),
        _ => Ok(()),
    }
}

/// [`fits`] for JSON with placeholders (`…`, `[x, y, 400, 400]`): the keys of the
/// outer object and the quoted values of its enum arguments.
fn fits_loose(tool: &Tool, text: &str) -> Result<(), String> {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0i32, 0usize);
    while i < b.len() {
        match b[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let n = literal_len(&text[i..]);
                let rest = text[i + n..].trim_start();
                if depth == 1 && n > 1 && rest.starts_with(':') {
                    let value = rest[1..].trim_start();
                    let text_value = value.starts_with('"').then(|| &value[1..literal_len(value).max(2) - 1]);
                    check_arg(tool, &text[i + 1..i + n - 1], text_value)?;
                }
                i += n;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

#[test]
fn all_expected_skills_are_embedded() {
    let found: Vec<String> = skills().keys().cloned().collect();
    for name in EXPECTED {
        assert!(found.iter().any(|f| f == name), "missing built-in skill {name}");
    }
    assert!(builtin_files().iter().any(|(p, _)| p == "README.md"), "skills/README.md is embedded");
}

#[test]
fn every_skill_md_parses_and_is_well_formed() {
    for (skill, files) in skills() {
        let (_, text) = files.iter().find(|(p, _)| *p == format!("{skill}/SKILL.md")).unwrap_or_else(|| panic!("{skill} has no SKILL.md"));
        let md = parse_skill_md(text).unwrap_or_else(|e| panic!("{skill}: {e}"));
        assert!(md.has_front_matter, "{skill}: no front matter");
        assert_eq!(md.name().as_deref(), Some(skill.as_str()), "{skill}: name must equal the folder name");
        kaer_skills::validate_name(&skill).unwrap();
        let desc = md.description().unwrap_or_else(|| panic!("{skill}: no description"));
        assert!(desc.chars().count() <= 300, "{skill}: description is {} chars (max 300)", desc.chars().count());
        let lines = text.lines().count();
        assert!((120..=350).contains(&lines), "{skill}: SKILL.md has {lines} lines (want 120-350)");
        assert!(!md.tags().is_empty(), "{skill}: add tags");
        assert!(!text.contains('\t'), "{skill}: use spaces, not tabs");
    }
}

#[test]
fn registry_lists_every_builtin() {
    let tmp = tempfile::tempdir().unwrap();
    let reg = SkillRegistry::new(tmp.path().join("skills"), tmp.path().join("state.json"));
    let list = reg.list();
    for name in EXPECTED {
        let s = list.iter().find(|s| s.name == *name).unwrap_or_else(|| panic!("{name} not listed"));
        assert_eq!(s.source, SkillSource::BuiltIn);
        assert!(s.enabled && !s.shadowed);
        for f in &s.files {
            let text = reg.file(name, f).unwrap_or_else(|e| panic!("{name}/{f}: {e}"));
            assert!(!text.is_empty());
        }
    }
}

#[test]
fn every_json_example_is_valid_and_uses_real_names() {
    let mut blocks = 0;
    let mut failures: Vec<String> = Vec::new();
    for files in skills().into_values() {
        for (path, text) in files {
            let values: Vec<(String, Value)> = if path.ends_with(".json") {
                let vals = parse_values(&text).unwrap_or_else(|e| panic!("{path}: invalid JSON: {e}"));
                vals.into_iter().map(|v| (path.clone(), v)).collect()
            } else if path.ends_with(".md") {
                let mut out = Vec::new();
                for (line, block) in json_blocks(&text) {
                    let at = format!("{path}:{line}");
                    let vals = parse_values(&block).unwrap_or_else(|e| panic!("{at}: invalid JSON: {e}\n{block}"));
                    out.extend(vals.into_iter().map(|v| (at.clone(), v)));
                }
                out
            } else {
                continue;
            };
            for (at, v) in values {
                blocks += 1;
                let mut errs = Vec::new();
                check_call(&v, &path, &mut errs);
                check(&v, &mut errs, "$");
                if !errs.is_empty() {
                    failures.push(format!("{at}:\n  {}", errs.join("\n  ")));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(blocks > 50, "expected plenty of JSON examples, found {blocks}");
}

/// A JSON example is a tool call: its keys and enum values fit some tool. A reference
/// `.json` file with `shots` holds scene calls instead (shot-template.json).
fn check_call(v: &Value, path: &str, errs: &mut Vec<String>) {
    let cat = catalog();
    if let (true, Some(shots)) = (path.ends_with(".json"), v.get("shots").and_then(Value::as_array)) {
        for (i, shot) in shots.iter().enumerate() {
            match shot.as_object().map(|o| fits(cat.tool("scene"), o)) {
                Some(Ok(())) => {}
                Some(Err(e)) => errs.push(format!("$.shots[{i}]: not a scene call: {e}")),
                None => errs.push(format!("$.shots[{i}]: must be an object")),
            }
        }
        return;
    }
    let Some(o) = v.as_object() else {
        errs.push("$: a JSON example must be one tool call's arguments (an object)".into());
        return;
    };
    if !cat.tools.values().any(|t| fits(t, o).is_ok()) {
        let keys: Vec<&str> = o.keys().map(String::as_str).collect();
        errs.push(format!("$: no tool takes these arguments and values: {}", keys.join(", ")));
    }
}

/// Check the `tool {…}` and `tool action` spans of one markdown file: (spans seen, problems).
fn check_prose(path: &str, text: &str) -> (usize, Vec<String>) {
    let cat = catalog();
    let mut seen = 0;
    let mut failures: Vec<String> = Vec::new();
    for (line, span) in code_spans(text) {
        let Some((name, rest)) = span.split_once(' ') else { continue };
        let Some(tool) = cat.tools.get(name) else { continue };
        let rest = rest.trim();
        let at = format!("{path}:{line}: `{span}`");
        if rest.starts_with('{') {
            seen += 1;
            let result = match serde_json::from_str::<Value>(rest) {
                Ok(Value::Object(args)) => {
                    let mut errs = Vec::new();
                    check(&Value::Object(args.clone()), &mut errs, "$");
                    fits(tool, &args).and_then(|_| if errs.is_empty() { Ok(()) } else { Err(errs.join("; ")) })
                }
                _ => fits_loose(tool, rest),
            };
            if let Err(e) = result {
                failures.push(format!("{at}: {e}"));
            }
        } else if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            // `history undo`, `render frames`, `edit update`: an action, argument or op.
            seen += 1;
            let named = |o: &Obj| o.has(rest) || o.enums.values().flatten().any(|v| v == rest);
            if !named(&tool.root) && !tool.objs.values().any(|o| o.values("op").iter().any(|v| v == rest)) {
                failures.push(format!("{at}: {name} has no action, argument or op {rest:?}"));
            }
        }
    }
    (seen, failures)
}

#[test]
fn prose_tool_calls_use_real_tools_and_arguments() {
    let mut seen = 0;
    let mut failures: Vec<String> = Vec::new();
    for files in skills().into_values() {
        for (path, text) in files.iter().filter(|(p, _)| p.ends_with(".md")) {
            let (n, errs) = check_prose(path, text);
            seen += n;
            failures.extend(errs);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(seen > 30, "expected tool calls in the prose, found {seen}");
}

#[test]
fn checks_reject_wrong_calls() {
    // Each span below has one mistake; the fenced block is not prose.
    let md = "`history undoo` `render {\"regoin\": [\u{2026}], \"size\": 600}` `export {\"kind\":\"movie\"}`\n\
              `edit {\"ops\":[{\"op\":\"update\",\"target\":\"a\",\"set\":{\"colour\":\"#fff\"}}]}` `review {\"action\":\"ask\", \u{2026}}`\n\
              ```\n`history nope`\n```\n`render frames` `edit update` `film {\"action\":\"get\"}`\n";
    let (seen, errs) = check_prose("x.md", md);
    assert_eq!(seen, 8, "{errs:?}");
    assert_eq!(errs.len(), 5, "{errs:#?}");
    let calls = [
        serde_json::json!({ "layer": "ink", "fills": [{ "x": 1, "y": 2 }], "rect": [0, 0, 1, 1] }),
        serde_json::json!({ "kind": "film", "fromat": "mp4" }),
        serde_json::json!({ "ink": [{ "points": [[0, 0], [9, 9]], "nmae": "line" }] }),
        serde_json::json!({ "shapes": [{ "kind": "hexagon" }] }),
        serde_json::json!({ "items": [{ "preset": "pop", "target": "a", "amplitude": 3 }] }),
    ];
    for v in &calls {
        let mut errs = Vec::new();
        check_call(v, "x.md", &mut errs);
        check(v, &mut errs, "$");
        assert!(!errs.is_empty(), "accepted {v}");
    }
    let ok = serde_json::json!({ "ink": [{ "points": [[0, 0], [9, 9]], "name": "line" }], "group": "lines", "merge": true });
    let mut errs = Vec::new();
    check_call(&ok, "x.md", &mut errs);
    check(&ok, &mut errs, "$");
    assert!(errs.is_empty(), "{errs:?}");
}

#[test]
fn referenced_files_exist() {
    let all = skills();
    let mut failures: Vec<String> = Vec::new();
    for (skill, files) in &all {
        for (path, text) in files.iter().filter(|(p, _)| p.ends_with(".md")) {
            for (i, line) in text.lines().enumerate() {
                for (pos, _) in line.match_indices("references/") {
                    let rel: String = line[pos..].chars().take_while(|c| c.is_ascii_alphanumeric() || "-_./".contains(*c)).collect();
                    let rel = rel.trim_end_matches('.');
                    // The file belongs to this skill or to a skill named on the same line.
                    let owners: Vec<&String> = all.keys().filter(|s| *s == skill || line.contains(s.as_str())).collect();
                    let found = owners.iter().any(|o| all[*o].iter().any(|(p, _)| *p == format!("{o}/{rel}")));
                    if !found {
                        failures.push(format!("{path}:{}: no {rel} in {}", i + 1, owners.iter().map(|o| o.as_str()).collect::<Vec<_>>().join(" or ")));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn catalog_source_parses() {
    let cat = catalog();
    let names = quoted(after(CATALOG_RS, "pub const TOOL_NAMES").and_then(|s| s.split_once("];")).map_or("", |(l, _)| l));
    assert!(names.len() >= 17, "TOOL_NAMES not found in catalog.rs");
    for n in &names {
        assert!(!cat.tool(n).root.keys.is_empty(), "no arguments parsed for {n}");
    }
    // Spot checks, so that a parser bug cannot make every check pass.
    assert!(cat.tool("paint").root.has("strokes") && !cat.tool("paint").root.has("rect"));
    assert!(cat.obj("paint", "gradient").has("rect"));
    assert!(cat.obj("paint", "stroke").values("brush").iter().any(|b| b == "watercolor"));
    assert!(cat.tool("project").root.values("action").iter().any(|a| a == "info"));
    assert!(cat.tool("scene").root.nested.get("shot").is_some_and(|s| s.values("status").iter().any(|v| v == "done")));
    assert!(cat.tool("scene").root.has("order"), "keys after a raw string are found");
    assert!(cat.obj("edit", "op").values("op").iter().any(|o| o == "move_key"));
    assert!(cat.obj("draw", "shape").values("kind").iter().any(|k| k == "speed_lines"));
    assert!(cat.obj("animate", "item").values("preset").iter().all(|p| cat.preset_fields.contains_key(p)), "presets.rs `uses` covers every preset");
}

#[test]
fn json_block_extraction() {
    let md = "x\n```json\n{\"a\": 1}\n\n{\"b\": 2}\n```\n```text\nnot json\n```\n";
    let blocks = json_blocks(md);
    assert_eq!(blocks.len(), 1);
    assert_eq!(parse_values(&blocks[0].1).unwrap().len(), 2);
    assert!(parse_values("{\"a\": 1} // no").is_err());
    assert!(parse_values("").is_err());
}

// ---- semantic checks ----

fn check(v: &Value, errs: &mut Vec<String>, at: &str) {
    match v {
        Value::Object(o) => {
            check_object(o, errs, at);
            for (k, child) in o {
                check(child, errs, &format!("{at}.{k}"));
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                check(child, errs, &format!("{at}[{i}]"));
            }
        }
        _ => {}
    }
}

fn check_object(o: &Map<String, Value>, errs: &mut Vec<String>, at: &str) {
    let cat = catalog();
    if let Some(e) = o.get("ease").and_then(Value::as_str) {
        if Ease::parse(e).is_none() {
            errs.push(format!("{at}: unknown ease {e:?}"));
        }
    }
    if let Some(b) = o.get("blend").and_then(Value::as_str) {
        if !props::BLENDS.contains(&b) {
            errs.push(format!("{at}: unknown blend {b:?}"));
        }
    }
    if let Some(shot) = o.get("shot").and_then(Value::as_object) {
        let spec = cat.tool("scene").root.nested.get("shot").expect("scene has a shot object");
        only_keys(shot, &spec.keys, "shot", errs, &format!("{at}.shot"));
        if let Some(s) = shot.get("status").and_then(Value::as_str) {
            if !spec.values("status").iter().any(|v| v == s) {
                errs.push(format!("{at}.shot.status: {s:?}"));
            }
        }
    }
    if let Some(Value::Array(ops)) = o.get("ops") {
        only_keys(o, &cat.tool("edit").root.keys, "edit", errs, at);
        for (i, op) in ops.iter().enumerate() {
            check_op(op, errs, &format!("{at}.ops[{i}]"));
        }
    }
    if let Some(Value::Array(items)) = o.get("items") {
        only_keys(o, &cat.tool("animate").root.keys, "animate", errs, at);
        for (i, item) in items.iter().enumerate() {
            check_preset(item, errs, &format!("{at}.items[{i}]"));
        }
    }
    if o.contains_key("strokes") || o.contains_key("fills") || (o.contains_key("gradient") && o.contains_key("layer")) {
        only_keys(o, &cat.tool("paint").root.keys, "paint", errs, at);
        for s in o.get("strokes").and_then(Value::as_array).into_iter().flatten() {
            check_stroke(s, errs, at);
        }
        let fill = cat.obj("paint", "fill");
        for f in o.get("fills").and_then(Value::as_array).into_iter().flatten() {
            if let Some(f) = f.as_object() {
                only_keys(f, &fill.keys, "fill", errs, at);
                if let Some(s) = f.get("sample").and_then(Value::as_str) {
                    if !fill.values("sample").iter().any(|v| v == s) {
                        errs.push(format!("{at}: fill sample {s:?}"));
                    }
                }
                check_color_field(f, "color", errs, at);
            }
        }
        if let Some(g) = o.get("gradient") {
            check_paint_value("fill", g, errs, &format!("{at}.gradient"));
        }
    }
    if !o.contains_key("preset") && (o.contains_key("ink") || o.contains_key("shapes") || o.contains_key("svg")) {
        only_keys(o, &cat.tool("draw").root.keys, "draw", errs, at);
        let ink = cat.obj("draw", "ink");
        for s in o.get("ink").and_then(Value::as_array).into_iter().flatten() {
            if let Some(s) = s.as_object() {
                // Path props (name, id, blend…) pass through to the created path.
                for k in s.keys().filter(|k| !ink.has(k)) {
                    if let Err(e) = props::node_spec("path", k) {
                        errs.push(format!("{at}: ink stroke key {k:?}: {e}"));
                    }
                }
                check_points(s.get("points"), errs, at);
                check_color_field(s, "color", errs, at);
            }
        }
        let kinds = cat.obj("draw", "shape").values("kind");
        for s in o.get("shapes").and_then(Value::as_array).into_iter().flatten() {
            let kind = s.get("kind").and_then(Value::as_str).unwrap_or("");
            if !kinds.iter().any(|k| k == kind) {
                errs.push(format!("{at}: unknown draw shape kind {kind:?}"));
            }
        }
    }
}

fn only_keys(o: &Map<String, Value>, allowed: &[String], what: &str, errs: &mut Vec<String>, at: &str) {
    for k in o.keys() {
        if !allowed.contains(k) {
            errs.push(format!("{at}: unknown {what} key {k:?} (allowed: {})", allowed.join(", ")));
        }
    }
}

fn check_color_field(o: &Map<String, Value>, key: &str, errs: &mut Vec<String>, at: &str) {
    if let Some(c) = o.get(key).and_then(Value::as_str) {
        if let Err(e) = kaer_core::color::parse_color(c) {
            errs.push(format!("{at}.{key}: {e}"));
        }
    }
}

fn check_points(p: Option<&Value>, errs: &mut Vec<String>, at: &str) {
    let ok = p.and_then(Value::as_array).is_some_and(|pts| {
        !pts.is_empty()
            && pts.iter().all(|pt| pt.as_array().is_some_and(|xy| (2..=3).contains(&xy.len()) && xy.iter().all(Value::is_number)))
    });
    if !ok {
        errs.push(format!("{at}: points must be [[x, y] or [x, y, pressure], …]"));
    }
}

fn check_stroke(s: &Value, errs: &mut Vec<String>, at: &str) {
    let Some(s) = s.as_object() else {
        errs.push(format!("{at}: stroke must be an object"));
        return;
    };
    let stroke = catalog().obj("paint", "stroke");
    only_keys(s, &stroke.keys, "stroke", errs, at);
    let brush = s.get("brush").and_then(Value::as_str).unwrap_or("round");
    if !stroke.values("brush").iter().any(|b| b == brush) {
        errs.push(format!("{at}: unknown brush {brush:?}"));
    }
    check_points(s.get("points"), errs, at);
    check_color_field(s, "color", errs, at);
}

fn check_preset(item: &Value, errs: &mut Vec<String>, at: &str) {
    let Some(o) = item.as_object() else { return };
    let name = o.get("preset").and_then(Value::as_str).unwrap_or("");
    let Some(keys) = catalog().preset_fields.get(name) else {
        errs.push(format!("{at}: unknown preset {name:?}"));
        return;
    };
    for k in o.keys() {
        if k != "preset" && !keys.contains(k) {
            errs.push(format!("{at}: preset {name} has no key {k:?} (keys: {})", keys.join(", ")));
        }
    }
    if let (Some(s), Some(e)) = (o.get("start").and_then(Value::as_u64), o.get("end").and_then(Value::as_u64)) {
        if e < s {
            errs.push(format!("{at}: end before start"));
        }
    }
}

fn check_op(op: &Value, errs: &mut Vec<String>, at: &str) {
    let parsed: EditOp = match serde_json::from_value(op.clone()) {
        Ok(p) => p,
        Err(e) => {
            errs.push(format!("{at}: not a valid edit op: {e}"));
            return;
        }
    };
    match parsed {
        EditOp::Create { node, .. } => check_node(&node, errs, &format!("{at}.node")),
        EditOp::Update { set, .. } => {
            for (k, v) in &set {
                match props::NODE_PROPS.iter().find(|s| s.name == k) {
                    Some(spec) => {
                        if let Err(e) = props::check_value(spec, v) {
                            errs.push(format!("{at}.set.{k}: {e}"));
                        }
                    }
                    None => errs.push(format!("{at}.set: unknown prop {k:?}")),
                }
            }
        }
        EditOp::Key { target, prop, value, .. } => check_key_value(&target, &prop, value.as_ref(), errs, at),
        EditOp::Keys { target, prop, keys, .. } => {
            for (i, k) in keys.iter().enumerate() {
                check_key_value(&target, &prop, Some(&k.value), errs, &format!("{at}.keys[{i}]"));
            }
            if keys.windows(2).any(|w| w[1].frame <= w[0].frame) {
                errs.push(format!("{at}: keys must be in increasing frame order"));
            }
        }
        EditOp::Scene { set } => {
            for (k, v) in &set {
                match props::scene_spec(k) {
                    Ok(spec) => {
                        if let Err(e) = props::check_value(spec, v) {
                            errs.push(format!("{at}.set.{k}: {e}"));
                        }
                    }
                    Err(e) => errs.push(format!("{at}.set: {e}")),
                }
            }
        }
        _ => {}
    }
}

fn check_key_value(target: &str, prop: &str, value: Option<&Value>, errs: &mut Vec<String>, at: &str) {
    if target == "camera" {
        if let Err(e) = props::camera_prop(prop) {
            errs.push(format!("{at}: {e}"));
        }
        return;
    }
    let Some(spec) = props::NODE_PROPS.iter().find(|s| s.name == prop) else {
        errs.push(format!("{at}: unknown prop {prop:?}"));
        return;
    };
    if spec.anim == props::Anim::No {
        errs.push(format!("{at}: {prop:?} cannot be animated"));
    }
    if let Some(v) = value {
        if let Err(e) = props::check_value(spec, v) {
            errs.push(format!("{at}: {e}"));
        }
    }
}

fn check_paint_value(prop: &str, v: &Value, errs: &mut Vec<String>, at: &str) {
    if let Some(spec) = props::NODE_PROPS.iter().find(|s| s.name == prop) {
        if let Err(e) = props::check_value(spec, v) {
            errs.push(format!("{at}: {e}"));
        }
    }
}

fn check_node(node: &Value, errs: &mut Vec<String>, at: &str) {
    let Some(o) = node.as_object() else {
        errs.push(format!("{at}: node must be an object"));
        return;
    };
    let Some(ty) = o.get("type").and_then(Value::as_str) else {
        errs.push(format!("{at}: node needs a type"));
        return;
    };
    if let Err(e) = props::check_type(ty) {
        errs.push(format!("{at}: {e}"));
        return;
    }
    if let Some(id) = o.get("id").and_then(Value::as_str) {
        if !kaer_core::ids::valid_id(id) {
            errs.push(format!("{at}: invalid id {id:?}"));
        }
    }
    for (k, v) in o {
        match k.as_str() {
            "type" | "id" => {}
            "children" => {
                if ty != "group" {
                    errs.push(format!("{at}: only groups have children"));
                }
                for (i, c) in v.as_array().into_iter().flatten().enumerate() {
                    check_node(c, errs, &format!("{at}.children[{i}]"));
                }
            }
            _ => match props::node_spec(ty, k) {
                Ok(spec) => {
                    if let Err(e) = props::check_value(spec, v) {
                        errs.push(format!("{at}.{k}: {e}"));
                    }
                }
                Err(e) => errs.push(format!("{at}.{k}: {e}")),
            },
        }
    }
    if let Some(sw) = o.get("switch").and_then(Value::as_str) {
        let names: Vec<&str> = o
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("name").and_then(Value::as_str))
            .collect();
        if !names.is_empty() && !names.contains(&sw) {
            errs.push(format!("{at}: switch {sw:?} names no child (children: {})", names.join(", ")));
        }
    }
}
