//! Request parameters (Kotlin `params: JsonObject` plus the helpers in BridgeParams.kt).

use serde_json::{Map, Value};

use super::BridgeError;

/// The "params" object of a call. `params.0` is the raw map.
#[derive(Debug, Clone, Default)]
pub struct Params(pub Map<String, Value>);

impl Params {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    /// Kotlin `params[key]?.jsonPrimitive?.contentOrNull`: strings as they are, numbers and booleans as text.
    pub fn opt_str(&self, key: &str) -> Option<String> {
        match self.get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }

    /// Kotlin `requireParam(params, key)` then read: fails with "<key> is required" when missing or blank.
    pub fn str(&self, key: &str) -> Result<String, BridgeError> {
        self.opt_str(key).filter(|s| !s.trim().is_empty()).ok_or_else(|| BridgeError::failed(format!("{key} is required")))
    }

    pub fn opt_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(b) => Some(*b),
            Value::String(s) if s == "true" => Some(true),
            Value::String(s) if s == "false" => Some(false),
            _ => None,
        }
    }

    /// Kotlin `params.bool(key)`: fails with "<key> must be a boolean".
    pub fn bool(&self, key: &str) -> Result<bool, BridgeError> {
        self.opt_bool(key).ok_or_else(|| BridgeError::failed(format!("{key} must be a boolean")))
    }

    /// Kotlin `intOrNull` / `longOrNull`.
    pub fn opt_i64(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn i64(&self, key: &str) -> Result<i64, BridgeError> {
        self.opt_i64(key).ok_or_else(|| BridgeError::failed(format!("{key} must be a number")))
    }

    /// Kotlin `doubleOrNull` / `floatOrNull`.
    pub fn opt_f64(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn opt_object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.get(key)?.as_object()
    }

    pub fn opt_array(&self, key: &str) -> Option<&Vec<Value>> {
        self.get(key)?.as_array()
    }

    /// Decodes the whole params object into a typed struct.
    pub fn decode<T: serde::de::DeserializeOwned>(&self) -> Result<T, BridgeError> {
        serde_json::from_value(Value::Object(self.0.clone())).map_err(|e| BridgeError::failed(e.to_string()))
    }

    pub fn into_value(self) -> Value {
        Value::Object(self.0)
    }
}
