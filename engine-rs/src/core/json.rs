//! Kotlin `core/json/JsonReaders.kt`: readers that give None or nothing, never an error, when a field has
//! the wrong shape.

use serde_json::{Map, Value};

/// A primitive's text (kotlinx `contentOrNull`): strings as they are, numbers and booleans spelled out.
fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

pub fn string(object: &Value, name: &str) -> Option<String> {
    content(object.get(name)?)
}

/// kotlinx `booleanOrNull`: true/false, also as text, any letter case.
pub fn boolean(object: &Value, name: &str) -> Option<bool> {
    let text = content(object.get(name)?)?;
    if text.eq_ignore_ascii_case("true") {
        Some(true)
    } else if text.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub fn array<'a>(object: &'a Value, name: &str) -> &'a [Value] {
    object.get(name).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

pub fn object_value<'a>(object: &'a Value, name: &str) -> Option<&'a Map<String, Value>> {
    object.get(name)?.as_object()
}

pub fn string_list(object: &Value, name: &str) -> Vec<String> {
    array(object, name).iter().filter_map(content).filter(|text| !text.trim().is_empty()).collect()
}
