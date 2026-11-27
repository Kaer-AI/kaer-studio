//! Minimal JSON Schema validation for tool inputs.
//!
//! With eager input streaming the provider no longer validates tool inputs,
//! so the run loop checks them before running a tool. Supported keywords:
//! `type` (string or list), `required`, `properties`, `items`, `enum`,
//! `const`, `anyOf` / `oneOf` (at least one branch must match), `allOf`.
//! Anything else is accepted as-is.

use serde_json::Value;

const MAX_DEPTH: usize = 64;

/// Validates `value` against `schema`. The error names the failing path,
/// e.g. `input.items[2].x: expected number, got string`.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    let mut path = String::from("input");
    check(schema, value, &mut path, 0)
}

fn check(schema: &Value, value: &Value, path: &mut String, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let Some(obj) = schema.as_object() else {
        return Ok(()); // `true` / `{}`-like schemas accept anything
    };
    if let Some(t) = obj.get("type") {
        check_type(t, value, path)?;
    }
    if let Some(Value::Array(options)) = obj.get("enum") {
        if !options.iter().any(|o| o == value) {
            return Err(format!("{path}: value is not one of the allowed options"));
        }
    }
    if let Some(c) = obj.get("const") {
        if c != value {
            return Err(format!("{path}: value must be {c}"));
        }
    }
    check_combinators(obj, value, path, depth)?;
    match value {
        Value::Object(map) => check_object(obj, map, path, depth),
        Value::Array(items) => check_items(obj, items, path, depth),
        _ => Ok(()),
    }
}

fn check_combinators(
    obj: &serde_json::Map<String, Value>,
    value: &Value,
    path: &mut String,
    depth: usize,
) -> Result<(), String> {
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(branches)) = obj.get(key) {
            let ok = branches.iter().any(|b| {
                let mut p = path.clone();
                check(b, value, &mut p, depth + 1).is_ok()
            });
            if !ok && !branches.is_empty() {
                return Err(format!("{path}: value matches none of the allowed shapes"));
            }
        }
    }
    if let Some(Value::Array(branches)) = obj.get("allOf") {
        for b in branches {
            check(b, value, path, depth + 1)?;
        }
    }
    Ok(())
}

fn check_object(
    schema: &serde_json::Map<String, Value>,
    map: &serde_json::Map<String, Value>,
    path: &mut String,
    depth: usize,
) -> Result<(), String> {
    if let Some(Value::Array(required)) = schema.get("required") {
        for key in required.iter().filter_map(Value::as_str) {
            if !map.contains_key(key) {
                return Err(format!("{path}: missing required field '{key}'"));
            }
        }
    }
    if let Some(Value::Object(props)) = schema.get("properties") {
        for (key, sub) in props {
            if let Some(v) = map.get(key) {
                let len = path.len();
                path.push('.');
                path.push_str(key);
                let r = check(sub, v, path, depth + 1);
                path.truncate(len);
                r?;
            }
        }
    }
    Ok(())
}

fn check_items(
    schema: &serde_json::Map<String, Value>,
    items: &[Value],
    path: &mut String,
    depth: usize,
) -> Result<(), String> {
    let Some(item_schema) = schema.get("items") else {
        return Ok(());
    };
    for (i, v) in items.iter().enumerate() {
        let len = path.len();
        path.push_str(&format!("[{i}]"));
        let r = check(item_schema, v, path, depth + 1);
        path.truncate(len);
        r?;
    }
    Ok(())
}

fn check_type(t: &Value, value: &Value, path: &str) -> Result<(), String> {
    let ok = match t {
        Value::String(name) => type_matches(name, value),
        Value::Array(names) => names.iter().filter_map(Value::as_str).any(|n| type_matches(n, value)),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{path}: expected {}, got {}", type_label(t), type_name(value)))
    }
}

fn type_matches(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => is_integer(value),
        _ => true,
    }
}

fn is_integer(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => false,
    }
}

fn type_label(t: &Value) -> String {
    match t {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "),
        _ => "any".to_string(),
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "scene": {"type": "string"},
                "count": {"type": "integer"},
                "mode": {"type": "string", "enum": ["a", "b"]},
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}},
                "target": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "opt": {"type": ["string", "null"]}
            },
            "required": ["scene"]
        })
    }

    #[test]
    fn accepts_valid() {
        let v = json!({"scene": "s", "count": 3, "mode": "a", "points": [[1, 2.5]], "target": ["x"], "opt": null});
        assert_eq!(validate(&schema(), &v), Ok(()));
        assert_eq!(validate(&schema(), &json!({"scene": "s", "count": 2.0})), Ok(()));
    }

    #[test]
    fn rejects_missing_required() {
        let err = validate(&schema(), &json!({})).unwrap_err();
        assert!(err.contains("missing required field 'scene'"), "{err}");
    }

    #[test]
    fn rejects_wrong_types_with_path() {
        let err = validate(&schema(), &json!({"scene": 1})).unwrap_err();
        assert_eq!(err, "input.scene: expected string, got number");
        let err = validate(&schema(), &json!({"scene": "s", "points": [[1, "x"]]})).unwrap_err();
        assert_eq!(err, "input.points[0][1]: expected number, got string");
        let err = validate(&schema(), &json!({"scene": "s", "count": 1.5})).unwrap_err();
        assert!(err.contains("expected integer"));
        assert!(validate(&schema(), &json!("str")).is_err());
    }

    #[test]
    fn enum_any_of_and_nullable() {
        assert!(validate(&schema(), &json!({"scene": "s", "mode": "c"})).is_err());
        assert!(validate(&schema(), &json!({"scene": "s", "target": 3})).is_err());
        assert!(validate(&schema(), &json!({"scene": "s", "opt": 3})).is_err());
    }

    #[test]
    fn permissive_schemas() {
        assert_eq!(validate(&json!({}), &json!({"anything": [1]})), Ok(()));
        assert_eq!(validate(&json!(true), &json!(5)), Ok(()));
    }
}
