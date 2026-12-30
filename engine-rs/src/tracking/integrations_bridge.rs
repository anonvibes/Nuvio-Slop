//! Port of desktop-bridge features/IntegrationsBridge.kt (interfaces only).
//! Methods: integrations.snapshot, tmdb.snapshot/set, mdblist.snapshot/set/setListVisible/setProviderEnabled/
//! connect/cancel/disconnect/resume/sync, debrid.snapshot/set/validateKey, simkl.snapshot/connect/disconnect/
//! resume/cancel/sync, trackingSettings.snapshot/set/refreshProgress. Registered in `super::register` (stage 2).
use serde_json::Value;

use crate::app::App;

pub fn reset(_app: &App) { todo!() }
pub fn snapshot(_app: &App) -> Value { todo!() }
pub fn tmdb_snapshot(_app: &App) -> Value { todo!() }
pub fn mdb_snapshot(_app: &App) -> Value { todo!() }
pub fn debrid_snapshot(_app: &App) -> Value { todo!() }
pub fn simkl_snapshot(_app: &App) -> Value { todo!() }
pub fn tracking_snapshot(_app: &App) -> Value { todo!() }
