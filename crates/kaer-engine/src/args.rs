//! Typed access to a tool's JSON arguments with agent-friendly errors
//! (`invalid_argument at frames[2]: expected a whole number ≥ 0`).
//!
//! The catalog schema has already been checked when a handler runs, so these
//! helpers mostly convert; they still validate ranges and give hints.

use kaer_core::{KaerError, Result};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// A tool's arguments (always an object; `null` becomes `{}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    map: Map<String, Value>,
}

impl Args {
    /// Wrap a JSON value. Anything other than an object or `null` is an error.
    pub fn new(value: Value) -> Result<Args> {
        match value {
            Value::Null => Ok(Args::default()),
            Value::Object(map) => Ok(Args { map }),
            other => Err(KaerError::invalid(format!("arguments must be a JSON object, got {}", kind_of(&other)))
                .with_hint("pass an object like {\"action\": \"list\"}")),
        }
    }

    /// Wrap a map.
    pub fn from_map(map: Map<String, Value>) -> Args {
        Args { map }
    }

    /// The underlying map.
    pub fn map(&self) -> &Map<String, Value> {
        &self.map
    }

    /// The whole object as a value (for logging / passing on).
    pub fn to_value(&self) -> Value {
        Value::Object(self.map.clone())
    }

    /// Raw value of a key (`None` when missing or `null`).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.map.get(key) {
            None | Some(Value::Null) => None,
            Some(v) => Some(v),
        }
    }

    /// True when the key is present and not `null`.
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Optional string.
    pub fn str(&self, key: &str) -> Result<Option<&str>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.as_str())),
            Some(v) => Err(type_err(key, "a string", v)),
        }
    }

    /// Optional non-empty trimmed string (empty → `None`).
    pub fn nonempty(&self, key: &str) -> Result<Option<&str>> {
        Ok(self.str(key)?.map(str::trim).filter(|s| !s.is_empty()))
    }

    /// Required string.
    pub fn req_str(&self, key: &str) -> Result<&str> {
        self.str(key)?.ok_or_else(|| missing(key))
    }

    /// The `action` field, defaulting to `default`.
    pub fn action<'a>(&'a self, default: &'a str) -> Result<&'a str> {
        Ok(self.str("action")?.unwrap_or(default))
    }

    /// Optional bool.
    pub fn bool(&self, key: &str) -> Result<Option<bool>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(v) => Err(type_err(key, "true or false", v)),
        }
    }

    /// Bool with a default.
    pub fn flag(&self, key: &str, default: bool) -> Result<bool> {
        Ok(self.bool(key)?.unwrap_or(default))
    }

    /// Optional finite number.
    pub fn f64(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => match v.as_f64() {
                Some(n) if n.is_finite() => Ok(Some(n)),
                _ => Err(type_err(key, "a number", v)),
            },
        }
    }

    /// Optional whole number ≥ 0 that fits in u32 (accepts `2.0`).
    pub fn u32(&self, key: &str) -> Result<Option<u32>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => as_u32(v).map(Some).ok_or_else(|| type_err(key, "a whole number ≥ 0", v)),
        }
    }

    /// Optional whole number ≥ 0 as u64.
    pub fn u64(&self, key: &str) -> Result<Option<u64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => as_u64(v).map(Some).ok_or_else(|| type_err(key, "a whole number ≥ 0", v)),
        }
    }

    /// Optional signed whole number.
    pub fn i64(&self, key: &str) -> Result<Option<i64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => match v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64)) {
                Some(n) => Ok(Some(n)),
                None => Err(type_err(key, "a whole number", v)),
            },
        }
    }

    /// `expect_rev` when given.
    pub fn expect_rev(&self) -> Result<Option<u64>> {
        self.u64("expect_rev")
    }

    /// The history note (`message`), trimmed, when given.
    pub fn message(&self) -> Result<Option<String>> {
        Ok(self.nonempty("message")?.map(|s| truncate_chars(s, 200)))
    }

    /// Optional array.
    pub fn array(&self, key: &str) -> Result<Option<&Vec<Value>>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Array(a)) => Ok(Some(a)),
            Some(v) => Err(type_err(key, "an array", v)),
        }
    }

    /// Optional object.
    pub fn object(&self, key: &str) -> Result<Option<&Map<String, Value>>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Object(o)) => Ok(Some(o)),
            Some(v) => Err(type_err(key, "an object", v)),
        }
    }

    /// Optional list of strings (a single string counts as a one-item list).
    pub fn strings(&self, key: &str) -> Result<Option<Vec<String>>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(vec![s.clone()])),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, it) in items.iter().enumerate() {
                    match it {
                        Value::String(s) => out.push(s.clone()),
                        v => return Err(type_err(&format!("{key}[{i}]"), "a string", v)),
                    }
                }
                Ok(Some(out))
            }
            Some(v) => Err(type_err(key, "a list of strings", v)),
        }
    }

    /// Optional `[x, y]` pair of numbers.
    pub fn point(&self, key: &str) -> Result<Option<[f64; 2]>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => nums::<2>(v).map(Some).ok_or_else(|| type_err(key, "[x, y]", v)),
        }
    }

    /// Optional `[x, y, w, h]` rectangle.
    pub fn rect(&self, key: &str) -> Result<Option<[f64; 4]>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => match nums::<4>(v) {
                Some(r) if r[2] > 0.0 && r[3] > 0.0 => Ok(Some(r)),
                _ => Err(type_err(key, "[x, y, w, h] with w and h > 0", v)),
            },
        }
    }

    /// Deserialize one key into a typed value (errors carry the key as `at`).
    pub fn parse<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| KaerError::invalid(e.to_string()).at(key)),
        }
    }

    /// Deserialize the whole object into a typed value.
    pub fn parse_all<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.to_value()).map_err(|e| KaerError::invalid(e.to_string()))
    }

    /// Reject keys that are not in `known` (did-you-mean hint). Use when a tool
    /// has several shapes and the schema cannot be strict.
    pub fn only(&self, known: &[&str]) -> Result<()> {
        for k in self.map.keys() {
            if !known.contains(&k.as_str()) {
                let mut err = KaerError::invalid(format!("unknown field \"{k}\""));
                if let Some(s) = kaer_core::props::suggest(k, known) {
                    err = err.with_hint(format!("did you mean \"{s}\"?"));
                } else {
                    err = err.with_hint(format!("known fields: {}", known.join(", ")));
                }
                return Err(err.at(k.as_str()));
            }
        }
        Ok(())
    }
}

/// Number of chars, cut with an ellipsis.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A whole number ≥ 0 that fits in u32 (accepts `2.0`).
pub fn as_u32(v: &Value) -> Option<u32> {
    as_u64(v).and_then(|n| u32::try_from(n).ok())
}

/// A whole number ≥ 0 (accepts `2.0`).
pub fn as_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 9e15).map(|f| f as u64))
}

/// `[n; N]` from a JSON array of exactly N finite numbers.
pub fn nums<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let a = v.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (i, x) in a.iter().enumerate() {
        let n = x.as_f64()?;
        if !n.is_finite() {
            return None;
        }
        out[i] = n;
    }
    Some(out)
}

/// `missing field "key"` at `key`.
pub fn missing(key: &str) -> KaerError {
    KaerError::invalid(format!("missing \"{key}\"")).at(key)
}

fn type_err(key: &str, want: &str, got: &Value) -> KaerError {
    KaerError::invalid(format!("expected {want}, got {}", kind_of(got))).at(key)
}

/// JSON type name for messages.
pub fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typed_access_and_errors() {
        let a = Args::new(json!({"frame": 12.0, "name": " sky ", "frames": [0, 12], "size": "big", "flag": true})).unwrap();
        assert_eq!(a.u32("frame").unwrap(), Some(12));
        assert_eq!(a.nonempty("name").unwrap(), Some("sky"));
        assert!(a.flag("flag", false).unwrap());
        assert!(a.u32("missing").unwrap().is_none());
        let e = a.u32("size").unwrap_err();
        assert_eq!(e.at.as_deref(), Some("size"));
        assert!(Args::new(json!([1])).is_err());
        assert!(Args::new(Value::Null).unwrap().map().is_empty());
    }

    #[test]
    fn only_suggests() {
        let a = Args::new(json!({"actoin": "list"})).unwrap();
        let e = a.only(&["action", "id"]).unwrap_err();
        assert_eq!(e.at.as_deref(), Some("actoin"));
        assert!(e.hint.unwrap().contains("action"));
    }

    #[test]
    fn points_and_rects() {
        let a = Args::new(json!({"p": [1, 2], "r": [0, 0, 10, 5], "bad": [0, 0, 0, 5]})).unwrap();
        assert_eq!(a.point("p").unwrap(), Some([1.0, 2.0]));
        assert_eq!(a.rect("r").unwrap(), Some([0.0, 0.0, 10.0, 5.0]));
        assert!(a.rect("bad").is_err());
    }
}
