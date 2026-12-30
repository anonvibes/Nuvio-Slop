//! Port of ExternalPlayerPlatform.kt, ExternalPlayerLauncherEffect.kt, ExternalPlayerLaunchCoordinator.kt,
//! ExternalPlaybackProgress.kt (desktop parts).

use std::collections::{BTreeSet, HashMap};

use crate::player_runtime::{PlayerLaunch, SkipInterval};
use crate::watch::WatchProgressPlaybackSession;

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalPlayerApp {
    pub id: String,
    pub name: String,
    pub supported_headers: Option<BTreeSet<String>>,
}

impl ExternalPlayerApp {
    pub fn supports_playback_options(&self) -> bool { todo!() }
    pub fn accepts_headers(&self, headers: Option<&HashMap<String, String>>) -> bool { let _ = headers; todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleInput {
    pub url: String,
    pub name: String,
    pub lang: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExternalPlayerPlaybackRequest {
    pub source_url: String,
    pub title: String,
    pub stream_title: Option<String>,
    pub source_headers: HashMap<String, String>,
    pub resume_position_ms: i64,
    pub subtitles: Option<Vec<SubtitleInput>>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_title: Option<String>,
    pub skip_segments_json: Option<String>,
    pub duration_ms: Option<i64>,
    pub playback_session: Option<WatchProgressPlaybackSession>,
}

impl ExternalPlayerPlaybackRequest {
    pub fn build_player_title(&self, include_episode_title: bool) -> String { let _ = include_episode_title; todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalPlayerOpenResult {
    Opened,
    NoPlayerAvailable,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalPlaybackResult {
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub ended_by_user: bool,
    pub playback_session: Option<WatchProgressPlaybackSession>,
    pub callback_id: Option<String>,
}

/// Kotlin `ExternalPlayerPlatform` (desktop actual).
pub struct ExternalPlayerPlatform;
impl ExternalPlayerPlatform {
    pub fn default_player_id() -> Option<String> { todo!() }
    pub fn available_players() -> Vec<ExternalPlayerApp> { todo!() }
    pub fn open(request: &ExternalPlayerPlaybackRequest, player_id: Option<&str>) -> ExternalPlayerOpenResult { let _ = (request, player_id); todo!() }
}

/// Kotlin `PlayerLaunch.externalPlaybackSession()`.
pub fn external_playback_session(launch: &PlayerLaunch) -> WatchProgressPlaybackSession { let _ = launch; todo!() }

/// Kotlin `List<SkipInterval>.toSkipSegmentsJson()`.
pub fn to_skip_segments_json(intervals: &[SkipInterval]) -> String { let _ = intervals; todo!() }

/// Kotlin `object ExternalPlayerLaunchCoordinator`.
pub struct ExternalPlayerLaunchCoordinator;
