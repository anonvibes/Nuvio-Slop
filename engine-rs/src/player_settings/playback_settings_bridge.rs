//! Port of desktop-bridge PlaybackSettingsBridge.kt. Methods: playbackSettings.snapshot, playbackSettings.set,
//! playbackSettings.chooseExternalPlayer, playbackSettings.setAutoSkipType, playbackSettings.saveSkipCredential,
//! playbackSettings.speechModel. Topic: "playbackSettings".

use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::{Bridge, BridgeResult, Params};

pub const TOPIC: &str = "playbackSettings";

/// Kotlin `PlaybackSettingsBridge.snapshot()`.
pub fn snapshot(app: &Arc<App>) -> Value { let _ = app; todo!() }

/// Kotlin `PlaybackSettingsBridge.dispatch(method, params)`; `None` = not this bridge's method.
pub async fn dispatch(app: &Arc<App>, method: &str, params: Params) -> Option<BridgeResult> { let _ = (app, method, params); todo!() }

/// Registers the methods, the snapshot and the observer.
pub fn register(app: &Arc<App>, bridge: &Bridge) { let _ = (app, bridge); }
