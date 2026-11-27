mod common;

use kaer_engine::catalog::{catalog, catalog_json, tool, validate, TOOL_NAMES};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const TOOLS_MD: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/TOOLS.md"));

/// Walk every sub-schema: arrays need `items`, enums are strings, no combinators.
fn walk(schema: &Value, at: &str, problems: &mut Vec<String>) {
    let Some(s) = schema.as_object() else { return };
    for k in ["oneOf", "anyOf", "allOf", "not", "$ref"] {
        if s.contains_key(k) {
            problems.push(format!("{at}: uses {k}"));
        }
    }
    if s.get("type") == Some(&json!("array")) && !s.contains_key("items") {
        problems.push(format!("{at}: array without items"));
    }
    if let Some(Value::Array(options)) = s.get("enum") {
        if options.iter().any(|o| !o.is_string()) {
            problems.push(format!("{at}: non-string enum"));
        }
    }
    if let Some(Value::Object(props)) = s.get("properties") {
        for (k, sub) in props {
            walk(sub, &format!("{at}.{k}"), problems);
        }
    }
    if let Some(items) = s.get("items") {
        walk(items, &format!("{at}[]"), problems);
    }
    if let Some(extra @ Value::Object(_)) = s.get("additionalProperties") {
        walk(extra, &format!("{at}.*"), problems);
    }
}

#[test]
fn seventeen_tools_with_simple_object_schemas() {
    let tools = catalog();
    assert_eq!(tools.len(), 17);
    let names: HashSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names.len(), 17, "tool names must be unique");
    let mut problems = Vec::new();
    for (t, name) in tools.iter().zip(TOOL_NAMES) {
        assert_eq!(t.name, name);
        assert!(!t.title.trim().is_empty() && t.description.len() > 40, "{name}: title/description");
        let root = t.input_schema.as_object().expect("schema is an object");
        assert_eq!(root.get("type"), Some(&json!("object")), "{name}: root type");
        walk(&t.input_schema, name, &mut problems);
        assert!(!(t.read_only && t.destructive), "{name}: read-only tools cannot be destructive");
        // the empty call must at least be well-formed JSON for the MCP listing
        let mcp = t.mcp();
        assert_eq!(mcp["name"], json!(name));
        assert!(mcp["annotations"]["readOnlyHint"].is_boolean());
    }
    assert!(problems.is_empty(), "schema problems: {problems:#?}");
    assert!(tool("guide").unwrap().read_only);
    assert!(!tool("edit").unwrap().read_only);
    let bytes = serde_json::to_string(&catalog_json()).unwrap().len();
    assert!(bytes < 40_000, "catalog JSON is {bytes} bytes");
}

#[test]
fn tools_md_examples_validate() {
    let mut checked: BTreeMap<String, usize> = BTreeMap::new();
    for (heading, info, body) in common::fences(TOOLS_MD) {
        if info != "json" {
            continue;
        }
        let Some(t) = tool(&heading) else { continue };
        let values = common::json_values(&body).unwrap_or_else(|e| panic!("TOOLS.md {heading}: bad JSON: {e}\n{body}"));
        assert!(!values.is_empty(), "TOOLS.md {heading}: empty block");
        for v in values {
            if let Err(e) = t.check(&v) {
                panic!("TOOLS.md {heading} example fails the schema: {}\n{v}", e.to_line());
            }
            if let Err(e) = common::mini_validate(&t.input_schema, &v, &heading) {
                panic!("TOOLS.md {heading} example fails the mini validator: {e}\n{v}");
            }
            *checked.entry(heading.clone()).or_default() += 1;
        }
    }
    for name in ["edit", "draw", "paint", "animate", "render", "library", "export", "film", "project", "scene"] {
        assert!(checked.get(name).copied().unwrap_or(0) > 0, "no TOOLS.md examples checked for {name}: {checked:?}");
    }
    assert!(checked["animate"] == 1 && checked["library"] >= 10 && checked["export"] >= 8, "{checked:?}");
}

#[test]
fn bad_arguments_are_located() {
    let animate = tool("animate").unwrap();
    let e = animate.check(&json!({"items": [{"preset": "move", "targt": "hana"}]})).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[0].targt"));
    assert!(e.hint.unwrap_or_default().contains("\"target\""));
    let e = animate.check(&json!({})).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items"));
    let draw = tool("draw").unwrap();
    let e = draw.check(&json!({"shapes": [{"kind": "star"}, {"kind": "hexagon"}]})).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("shapes[1].kind"));
    let e = tool("export").unwrap().check(&json!({"kind": "gif", "size": "big"})).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("size"));
    assert!(tool("job").unwrap().check(&json!({"action": "list"})).is_ok());
    assert!(tool("guide").unwrap().check(&Value::Null).is_ok());
    // the validator itself
    let schema = json!({"type": "object", "required": ["a"], "properties": {"a": {"type": "integer"}}});
    assert!(validate(&schema, &json!({"a": 3})).is_ok());
    assert_eq!(validate(&schema, &json!({"a": 3.5})).unwrap_err().at.as_deref(), Some("a"));
}
