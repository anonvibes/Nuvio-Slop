//! core/json/JsonReaders.kt as this area uses it (kotlinx JsonPrimitive rules on serde_json).

use serde_json::{Map, Value};

/// `JsonPrimitive.contentOrNull`: null and non-primitives give None.
pub(crate) fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn string(obj: &Map<String, Value>, name: &str) -> Option<String> {
    obj.get(name).and_then(content)
}

/// `JsonPrimitive.booleanOrNull`: booleans and the texts "true"/"false" in any case.
pub(crate) fn boolean_value(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Some(true),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

pub(crate) fn boolean(obj: &Map<String, Value>, name: &str) -> Option<bool> {
    obj.get(name).and_then(boolean_value)
}

pub(crate) fn int(obj: &Map<String, Value>, name: &str) -> Option<i32> {
    obj.get(name).and_then(content).and_then(|v| v.parse().ok())
}

pub(crate) fn long(obj: &Map<String, Value>, name: &str) -> Option<i64> {
    obj.get(name).and_then(content).and_then(|v| v.parse().ok())
}

pub(crate) fn array<'a>(obj: &'a Map<String, Value>, name: &str) -> &'a [Value] {
    obj.get(name).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

pub(crate) fn object<'a>(obj: &'a Map<String, Value>, name: &str) -> Option<&'a Map<String, Value>> {
    obj.get(name).and_then(Value::as_object)
}

pub(crate) fn string_list(obj: &Map<String, Value>, name: &str) -> Vec<String> {
    array(obj, name).iter().filter_map(content).filter(|v| !v.trim().is_empty()).collect()
}
