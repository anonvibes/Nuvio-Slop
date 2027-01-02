//! Port of features/tracking/RewatchRunPosition.kt.
use serde::{Deserialize, Serialize};

/// Where a rewatch run that is still open stands, in the catalogue's season numbers (season 0: flat).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RewatchRunPosition {
    pub content_id: String,
    pub match_keys: Vec<String>,
    pub season_number: i32,
    pub episode_number: i32,
    pub marked_at_epoch_ms: i64,
}

impl RewatchRunPosition {
    pub fn matches(&self, id: Option<&str>) -> bool {
        let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else { return false };
        let id = id.to_lowercase();
        self.content_id.to_lowercase() == id || self.match_keys.iter().any(|key| key.to_lowercase() == id)
    }
}
