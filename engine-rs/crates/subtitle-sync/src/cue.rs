use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSyncCue {
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub text: String,
}
