//! Port of desktop-bridge BridgeSyncLifecycle.kt, features/AboutBridge.kt, AuthOptionsBridge.kt, ProfilesBridge.kt.
//! Bridge handlers for these are registered from `super::register` in stage 2.

use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

/// BridgeSyncLifecycle: starts/stops profile sync observers on auth and profile changes.
pub struct BridgeSyncLifecycle;
impl BridgeSyncLifecycle {
    pub fn start(_app: &Arc<App>) { todo!() }
}

pub fn register_profiles(_app: &Arc<App>, _bridge: &Bridge) { todo!() }
pub fn register_auth_options(_app: &Arc<App>, _bridge: &Bridge) { todo!() }
pub fn register_about(_app: &Arc<App>, _bridge: &Bridge) { todo!() }

/// ProfilesBridge snapshot (topic "profiles").
pub fn profiles_snapshot_json(_app: &App) -> Value { todo!() }
/// AuthOptions/session snapshot as the Kotlin bridge builds it.
pub fn auth_snapshot_json(_app: &App) -> Value { todo!() }
