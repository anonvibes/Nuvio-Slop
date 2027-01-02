//! Port of features/tracking/TrackingWrites.kt.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::tracking_media::TrackingMediaReference;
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
    pub const ENTRIES: [TrackingListStatus; 5] = [Self::Watching, Self::PlanToWatch, Self::OnHold, Self::Completed, Self::Dropped];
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
    /// A repeat viewing, to be booked in a rewatch session (Simkl).
    pub is_rewatch: bool,
    /// The running session the write joins.
    pub rewatch_id: Option<i64>,
}

impl TrackingHistoryItem {
    pub fn new(media: TrackingMediaReference, watched_at_epoch_ms: Option<i64>) -> Self {
        Self { media, watched_at_epoch_ms, is_rewatch: false, rewatch_id: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingScrobbleEvent {
    pub media: TrackingMediaReference,
    pub progress_percent: f64,
    /// Where the credits start, as a percentage of the playback.
    pub content_end_percent: Option<f64>,
    /// Sent although no scrobble session is open; only some trackers want to hear it.
    pub sessionless: bool,
    /// False when this playback never opened a session (it began above the completion bar).
    pub has_playback_session: bool,
    pub start_progress_percent: Option<f64>,
}

impl TrackingScrobbleEvent {
    pub fn new(media: TrackingMediaReference, progress_percent: f64) -> Self {
        Self {
            media,
            progress_percent,
            content_end_percent: None,
            sessionless: false,
            has_playback_session: true,
            start_progress_percent: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingMutationResolution {
    pub list_status: Option<TrackingListStatus>,
    /// What the account did with a write that asked for a repeat viewing.
    pub rewatch_status: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingMutationResult {
    pub attempted_count: i32,
    pub not_found_count: i32,
    /// Episodes the account says it actually marked.
    pub added_count: i32,
    pub resolutions: Vec<TrackingMutationResolution>,
}
impl TrackingMutationResult {
    pub fn resolved_list_statuses(&self) -> Vec<TrackingListStatus> { self.resolutions.iter().filter_map(|r| r.list_status).collect() }
    pub fn is_complete(&self) -> bool { self.not_found_count == 0 }
}

#[async_trait]
pub trait TrackingHistoryWriter: Send + Sync {
    async fn add_to_history(&self, profile_id: i32, items: &[TrackingHistoryItem]) -> anyhow::Result<TrackingMutationResult>;
    async fn remove_from_history(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult>;
}

#[async_trait]
pub trait TrackingScrobbler: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn seek_scrobble_policy(&self) -> TrackingSeekScrobblePolicy { TrackingSeekScrobblePolicy::None }
    async fn scrobble(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> anyhow::Result<()>;
    /// Called before a playback begins. True: the user should be asked about a rewatch first.
    async fn prepare_playback(&self, _profile_id: i32, _media: &TrackingMediaReference, _progress_percent: f64) -> bool {
        false
    }
    fn accepts_sessionless_scrobbles(&self) -> bool { false }
}
