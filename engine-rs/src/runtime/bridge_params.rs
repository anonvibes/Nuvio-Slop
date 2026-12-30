//! Port of `BridgeParams.kt`: request parameter readers and nullable JSON writers.
//! Bridge handlers normally use `crate::bridge::Params`; these helpers serve code that holds a raw JSON map.

use serde_json::{Map, Value};

use crate::bridge::BridgeError;

/// Kotlin `JsonObject.str(key)`: "`key` is required" on failure.
pub fn str(params: &Map<String, Value>, key: &str) -> Result<String, BridgeError> {
    let _ = (params, key);
    todo!()
}

/// Kotlin `JsonObject.optionalStr(key)`.
pub fn optional_str(params: &Map<String, Value>, key: &str) -> Option<String> {
    let _ = (params, key);
    todo!()
}

/// Kotlin `JsonObject.int(key)`: "`key` must be an integer" on failure.
pub fn int(params: &Map<String, Value>, key: &str) -> Result<i32, BridgeError> {
    let _ = (params, key);
    todo!()
}

/// Kotlin `JsonObject.optionalInt(key)`.
pub fn optional_int(params: &Map<String, Value>, key: &str) -> Option<i32> {
    let _ = (params, key);
    todo!()
}

/// Kotlin `putNullable(key, String?)` / `putNullable(key, Int?)`: writes JSON null for None.
pub fn put_nullable<V: Into<Value>>(target: &mut Map<String, Value>, key: &str, value: Option<V>) {
    let _ = (target, key, value);
    todo!()
}
