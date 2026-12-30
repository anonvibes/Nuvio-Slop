//! Port of desktop-bridge ServersBridge.kt: `servers.*` methods and the "servers" topic.

use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

/// Kotlin `ServersBridge.snapshot()`.
pub fn snapshot(app: &App) -> Value {
    let _ = app;
    todo!()
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    let _ = (app, bridge);
}
