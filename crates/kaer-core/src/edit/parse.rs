//! Parse agent JSON into [`EditOp`]s with located errors and did-you-mean hints
//! (unknown op kinds, fields, eases and enum values).

use super::EditOp;
use crate::error::{KaerError, Result};
use crate::model::Ease;
use crate::props;
use serde_json::{Map, Value};

/// Every op kind, as agents write it.
pub const OP_NAMES: &[&str] = &["create", "update", "delete", "move", "group", "ungroup", "duplicate", "key", "keys", "unkey", "move_key", "scene", "align"];

const Z_ORDERS: &[&str] = &["front", "back", "forward", "backward"];
const ALIGNS: &[&str] = &["left", "center", "right", "top", "middle", "bottom"];
const KEY_FIELDS: &[&str] = &["frame", "value", "ease"];

fn fields(op: &str) -> &'static [&'static str] {
    match op {
        "create" => &["op", "node", "parent", "index", "above", "below"],
        "update" => &["op", "target", "targets", "set"],
        "delete" => &["op", "target", "targets"],
        "move" => &["op", "target", "parent", "index", "above", "below", "to"],
        "group" => &["op", "targets", "name", "id"],
        "ungroup" => &["op", "target"],
        "duplicate" => &["op", "target", "name", "id", "dx", "dy", "parent"],
        "key" => &["op", "target", "prop", "frame", "value", "ease"],
        "keys" => &["op", "target", "prop", "keys", "replace"],
        "unkey" => &["op", "target", "prop", "frame"],
        "move_key" => &["op", "target", "prop", "from", "to"],
        "scene" => &["op", "set"],
        "align" => &["op", "targets", "to", "relative"],
        _ => &["op"],
    }
}

fn example(op: &str) -> &'static str {
    match op {
        "create" => r##"{"op":"create","node":{"type":"rect","w":200,"h":100,"fill":"#4a90d9"},"parent":"bg","index":0}"##,
        "update" => r##"{"op":"update","target":"sun","set":{"fill":"#ffcf70","blur":2}}"##,
        "delete" => r#"{"op":"delete","target":"old-sketch"}"#,
        "move" => r#"{"op":"move","target":"hana","above":"street"}"#,
        "group" => r#"{"op":"group","targets":["arm-l","hand-l"],"name":"left arm"}"#,
        "ungroup" => r#"{"op":"ungroup","target":"temp"}"#,
        "duplicate" => r#"{"op":"duplicate","target":"tree-1","dx":240}"#,
        "key" => r#"{"op":"key","target":"hana","prop":"x","frame":0,"value":200,"ease":"ease-out"}"#,
        "keys" => r#"{"op":"keys","target":"camera","prop":"zoom","keys":[{"frame":0,"value":1},{"frame":71,"value":1.15}]}"#,
        "unkey" => r#"{"op":"unkey","target":"hana","prop":"x","frame":0}"#,
        "move_key" => r#"{"op":"move_key","target":"hana","prop":"x","from":24,"to":30}"#,
        "scene" => r##"{"op":"scene","set":{"duration":96,"background":"#000"}}"##,
        "align" => r#"{"op":"align","targets":["title"],"to":"center"}"#,
        _ => r#"{"op":"update","target":"sun","set":{"opacity":0.5}}"#,
    }
}

/// Parse the `ops` array of an `edit` call. Errors are located at `ops[i]…`.
pub fn parse_edits(ops: &Value) -> Result<Vec<EditOp>> {
    let arr = ops.as_array().ok_or_else(|| {
        KaerError::invalid("\"ops\" must be an array of edit ops").with_hint(format!("e.g. [{}]", example("update"))).at("ops")
    })?;
    arr.iter().enumerate().map(|(i, v)| parse_edit(v).map_err(|e| e.at(format!("ops[{i}]")))).collect()
}

/// Parse one edit op. Errors are located relative to the op (`set`, `keys[2].ease`).
pub fn parse_edit(v: &Value) -> Result<EditOp> {
    let obj = v.as_object().ok_or_else(|| KaerError::invalid("an edit op must be a JSON object").with_hint(example("update")))?;
    let raw = match obj.get("op") {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(KaerError::invalid("\"op\" must be a string").with_hint(format!("one of: {}", OP_NAMES.join(", "))).at("op")),
        None => return Err(KaerError::invalid("missing \"op\"").with_hint(format!("one of: {}", OP_NAMES.join(", "))).at("op")),
    };
    let op = raw.trim().to_ascii_lowercase().replace('-', "_");
    if !OP_NAMES.contains(&op.as_str()) {
        return Err(unknown("edit op", raw, OP_NAMES).at("op"));
    }
    check_fields(obj, fields(&op), &format!("{op} op"))?;
    check_enums(&op, obj)?;
    let value = if op == raw {
        v.clone()
    } else {
        let mut fixed = obj.clone();
        fixed.insert("op".into(), Value::String(op.clone()));
        Value::Object(fixed)
    };
    serde_json::from_value::<EditOp>(value).map_err(|e| serde_error(&op, &e.to_string()))
}

fn check_fields(obj: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<()> {
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(unknown(&format!("field of a {what}"), k, allowed).at(k.as_str()));
        }
    }
    Ok(())
}

fn check_enums(op: &str, obj: &Map<String, Value>) -> Result<()> {
    match op {
        "key" => check_ease(obj.get("ease"), "ease")?,
        "keys" => {
            if let Some(Value::Array(keys)) = obj.get("keys") {
                for (j, k) in keys.iter().enumerate() {
                    let at = format!("keys[{j}]");
                    let Some(ko) = k.as_object() else {
                        return Err(KaerError::invalid("a key must be an object").with_hint(r#"{"frame":0,"value":1,"ease":"ease-out"}"#).at(at));
                    };
                    check_fields(ko, KEY_FIELDS, "key").map_err(|e| e.at(at.as_str()))?;
                    check_ease(ko.get("ease"), "ease").map_err(|e| e.at(at.as_str()))?;
                }
            }
        }
        "move" => check_choice(obj.get("to"), "to", "z-order", Z_ORDERS)?,
        "align" => check_choice(obj.get("to"), "to", "alignment", ALIGNS)?,
        _ => {}
    }
    Ok(())
}

fn check_ease(v: Option<&Value>, at: &str) -> Result<()> {
    match v {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if Ease::parse(s).is_some() => Ok(()),
        Some(Value::String(s)) => Err(unknown("ease", s, Ease::NAMES).at(at)),
        Some(_) => Err(KaerError::invalid("\"ease\" must be a string").with_hint(format!("one of: {}", Ease::NAMES.join(", "))).at(at)),
    }
}

fn check_choice(v: Option<&Value>, at: &str, what: &str, options: &[&str]) -> Result<()> {
    match v {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if options.contains(&s.as_str()) => Ok(()),
        Some(Value::String(s)) => Err(unknown(what, s, options).at(at)),
        Some(_) => Err(KaerError::invalid(format!("\"{at}\" must be a string")).with_hint(format!("one of: {}", options.join(", "))).at(at)),
    }
}

/// "unknown X" with a did-you-mean hint that prefers the closest spelling
/// (`ease-outt` → `ease-out`, not the prefix `ease`).
fn unknown(what: &str, got: &str, options: &[&str]) -> KaerError {
    let g = got.trim().to_ascii_lowercase();
    let best = options
        .iter()
        .map(|o| (props::levenshtein(&g, &o.to_ascii_lowercase()), *o))
        .min_by_key(|(d, _)| *d)
        .filter(|(d, _)| *d <= 3.max(g.chars().count() / 3));
    let hint = match best {
        Some((_, o)) => format!("did you mean \"{o}\"? valid: {}", options.join(", ")),
        None => format!("valid: {}", options.join(", ")),
    };
    KaerError::invalid(format!("unknown {what} \"{got}\"")).with_hint(hint)
}

/// Turn a serde message into a located error (`missing field `node``  → at `node`).
fn serde_error(op: &str, msg: &str) -> KaerError {
    let mut e = KaerError::invalid(format!("bad {op} op: {msg}")).with_hint(example(op));
    if let Some(rest) = msg.strip_prefix("missing field `") {
        if let Some(field) = rest.split('`').next() {
            e = e.at(field);
        }
    }
    e
}
