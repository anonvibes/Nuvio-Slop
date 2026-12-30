use serde::{Deserialize, Serialize};

use crate::tracking::tracking_writes::TrackingListStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SimklListStatus {
    #[serde(rename = "watching")] Watching,
    #[serde(rename = "plantowatch")] PlanToWatch,
    #[serde(rename = "hold")] OnHold,
    #[serde(rename = "completed")] Completed,
    #[serde(rename = "dropped")] Dropped,
}
impl SimklListStatus {
    pub fn api_value(&self) -> &'static str { todo!() }
}

/// Opaque in stage 1; full field set ported in stage 2 from SimklSyncModels.kt.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SimklSyncSnapshot {}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SimklSyncUiState {
    pub snapshot: SimklSyncSnapshot,
    pub is_loading: bool,
    pub has_loaded: bool,
    pub error_message: Option<String>,
    pub projection_version: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SimklLibraryStatusDefinition {
    pub status: SimklListStatus,
    pub key: String,
    pub title: String,
    pub tracking_status: TrackingListStatus,
    pub supported_content_types: Vec<String>,
}

/// Kotlin `simklLibraryStatusDefinitions`.
pub fn simkl_library_status_definitions() -> Vec<SimklLibraryStatusDefinition> { todo!() }
