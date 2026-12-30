//! Kotlin `SyncedSettings`: the yes/no and text settings of one store that are synced for a profile.
//! The order of `keys` is the order of the exported payload, which sync compares as text.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::{profile_key, Store, StoreEdit};

pub struct SyncedSettings {
    store: Arc<Store>,
    keys: Vec<String>,
    text_keys: Vec<String>,
}

impl SyncedSettings {
    pub fn new(store: Arc<Store>, keys: &[&str], text_keys: &[&str]) -> Self {
        let own = |list: &[&str]| list.iter().map(|k| k.to_string()).collect();
        Self { store, keys: own(keys), text_keys: own(text_keys) }
    }

    pub fn export(&self, profile_id: i32) -> Value {
        let mut out = Map::new();
        for key in &self.keys {
            let scoped = profile_key(key, profile_id);
            if self.text_keys.contains(key) {
                if let Some(value) = self.store.get_string(&scoped) {
                    out.insert(key.clone(), json!({ "type": "string", "value": value }));
                }
            } else if let Some(value) = self.store.get_boolean(&scoped) {
                out.insert(key.clone(), json!({ "type": "boolean", "value": value }));
            }
        }
        Value::Object(out)
    }

    /// Call inside `store.update`: every synced key is cleared, then set from `payload` when present.
    pub fn replace_from(&self, edit: &mut StoreEdit<'_>, profile_id: i32, payload: &Value) {
        for key in &self.keys {
            edit.remove(&profile_key(key, profile_id));
        }
        for key in &self.keys {
            let scoped = profile_key(key, profile_id);
            let text = self.text_keys.contains(key);
            let kind = if text { "string" } else { "boolean" };
            let Some(value) = payload
                .get(key)
                .filter(|v| v.get("type").and_then(Value::as_str) == Some(kind))
                .and_then(|v| v.get("value"))
            else {
                continue;
            };
            let value = match value {
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            if text {
                edit.put_string(&scoped, Some(&value));
            } else if value.eq_ignore_ascii_case("true") {
                edit.put_boolean(&scoped, true);
            } else if value.eq_ignore_ascii_case("false") {
                edit.put_boolean(&scoped, false);
            }
        }
    }
}
