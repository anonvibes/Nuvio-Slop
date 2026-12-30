//! Port of `BridgeParams.kt`: request parameter readers and nullable JSON writers.
//! Bridge handlers normally use `crate::bridge::Params`; these helpers serve code that holds a raw JSON map.

use serde_json::{Map, Value};

use crate::bridge::BridgeError;

/// Kotlin `jsonPrimitive.contentOrNull`: the text of a primitive, None for JSON null.
/// Kotlin's `jsonPrimitive` throws for arrays/objects; that surfaces as the same error as a missing key here.
fn content_or_null(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Kotlin `jsonPrimitive.intOrNull`: a string or number that parses as a 32-bit integer.
fn int_or_null(value: &Value) -> Option<i32> {
    match value {
        Value::Number(n) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        Value::String(s) => s.parse::<i32>().ok(),
        _ => None,
    }
}

/// Kotlin `JsonObject.str(key)`: "`key` is required" on failure.
pub fn str(params: &Map<String, Value>, key: &str) -> Result<String, BridgeError> {
    params.get(key).and_then(content_or_null).ok_or_else(|| BridgeError::failed(format!("{key} is required")))
}

/// Kotlin `JsonObject.optionalStr(key)`.
pub fn optional_str(params: &Map<String, Value>, key: &str) -> Option<String> {
    params.get(key).filter(|v| !v.is_null()).and_then(content_or_null)
}

/// Kotlin `JsonObject.int(key)`: "`key` must be an integer" on failure.
pub fn int(params: &Map<String, Value>, key: &str) -> Result<i32, BridgeError> {
    params.get(key).and_then(int_or_null).ok_or_else(|| BridgeError::failed(format!("{key} must be an integer")))
}

/// Kotlin `JsonObject.optionalInt(key)`.
pub fn optional_int(params: &Map<String, Value>, key: &str) -> Option<i32> {
    params.get(key).filter(|v| !v.is_null()).and_then(int_or_null)
}

/// Kotlin `putNullable(key, String?)` / `putNullable(key, Int?)`: writes JSON null for None.
pub fn put_nullable<V: Into<Value>>(target: &mut Map<String, Value>, key: &str, value: Option<V>) {
    target.insert(key.to_string(), value.map(Into::into).unwrap_or(Value::Null));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn readers_match_kotlin() {
        let p = map(json!({"a": "x", "n": 5, "s": "7", "z": null, "big": 5_000_000_000i64}));
        assert_eq!(str(&p, "a").unwrap(), "x");
        assert_eq!(str(&p, "n").unwrap(), "5");
        assert_eq!(str(&p, "missing").unwrap_err().message, "missing is required");
        assert_eq!(str(&p, "z").unwrap_err().message, "z is required");
        assert_eq!(optional_str(&p, "z"), None);
        assert_eq!(int(&p, "s").unwrap(), 7);
        assert_eq!(int(&p, "big").unwrap_err().message, "big must be an integer");
        assert_eq!(optional_int(&p, "n"), Some(5));
        let mut out = Map::new();
        put_nullable::<String>(&mut out, "k", None);
        put_nullable(&mut out, "i", Some(3));
        assert_eq!(Value::Object(out), json!({"k": null, "i": 3}));
    }
}
