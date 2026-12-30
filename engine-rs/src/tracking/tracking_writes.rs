//! Port of features/tracking/TrackingWrites.kt (interfaces only).
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::tracking_media::{TrackingMediaKind, TrackingMediaReference};
use super::tracking_provider::TrackingProviderId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackingListStatus {
    #[serde(rename = "watching")] Watching,
    #[serde(rename = "plantowatch")] PlanToWatch,
    #[serde(rename = "hold")] OnHold,
    #[serde(rename = "completed")] Completed,
    #[serde(rename = "dropped")] Dropped,
}
impl TrackingListStatus {
    pub fn wire_value(&self) -> &'static str {
        match self {
            Self::Watching => "watching",
            Self::PlanToWatch => "plantowatch",
            Self::OnHold => "hold",
            Self::Completed => "completed",
            Self::Dropped => "dropped",
        }
    }
    pub fn from_wire_value(value: Option<&str>) -> Option<TrackingListStatus> {
        let value = value?;
        [Self::Watching, Self::PlanToWatch, Self::OnHold, Self::Completed, Self::Dropped]
            .into_iter()
            .find(|s| s.wire_value().eq_ignore_ascii_case(value))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackingScrobbleAction {
    #[serde(rename = "start")] Start,
    #[serde(rename = "pause")] Pause,
    #[serde(rename = "stop")] Stop,
}
impl TrackingScrobbleAction {
    pub fn wire_value(&self) -> &'static str { match self { Self::Start => "start", Self::Pause => "pause", Self::Stop => "stop" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrackingSeekScrobblePolicy { #[default] None, StopAndRestart }

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingHistoryItem {
    pub media: TrackingMediaReference,
    pub watched_at_epoch_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingScrobbleEvent {
    pub media: TrackingMediaReference,
    pub progress_percent: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingMutationResolution {
    pub list_status: Option<TrackingListStatus>,
    pub media_kind: Option<TrackingMediaKind>,
    pub provider_subtype: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingMutationResult {
    pub attempted_count: i32,
    pub not_found_count: i32,
    pub resolutions: Vec<TrackingMutationResolution>,
}
impl TrackingMutationResult {
    pub fn resolved_list_statuses(&self) -> Vec<TrackingListStatus> { self.resolutions.iter().filter_map(|r| r.list_status).collect() }
    pub fn is_complete(&self) -> bool { self.not_found_count == 0 }
}

#[async_trait]
pub trait TrackingListWriter: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    async fn move_to_list(&self, profile_id: i32, items: &[TrackingMediaReference], destination: TrackingListStatus) -> anyhow::Result<TrackingMutationResult>;
    async fn remove_from_list(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult>;
}

#[async_trait]
pub trait TrackingHistoryWriter: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    async fn add_to_history(&self, profile_id: i32, items: &[TrackingHistoryItem]) -> anyhow::Result<TrackingMutationResult>;
    async fn remove_from_history(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult>;
}

#[async_trait]
pub trait TrackingScrobbler: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn seek_scrobble_policy(&self) -> TrackingSeekScrobblePolicy { TrackingSeekScrobblePolicy::None }
    async fn scrobble(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> anyhow::Result<()>;
}
