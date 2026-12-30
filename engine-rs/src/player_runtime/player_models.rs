//! Port of `features/player/PlayerModels.kt` (desktop parts; Android/iOS engine enums dropped).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::player_settings::SubtitleRequestExtras;
use crate::streams::{StreamItem, StreamSubtitle};

#[derive(Clone, Debug, Default)]
pub struct PlayerLaunch {
    pub profile_id: i32,
    pub title: String,
    pub source_url: String,
    pub source_audio_url: Option<String>,
    pub source_headers: HashMap<String, String>,
    pub source_response_headers: HashMap<String, String>,
    pub external_subtitles: Vec<StreamSubtitle>,
    pub stream_type: Option<String>,
    pub logo: Option<String>,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub stream_title: String,
    pub stream_subtitle: Option<String>,
    pub binge_group: Option<String>,
    pub pause_description: Option<String>,
    pub provider_name: String,
    pub provider_addon_id: Option<String>,
    pub content_type: Option<String>,
    pub video_id: Option<String>,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub torrent_info_hash: Option<String>,
    pub torrent_file_idx: Option<i32>,
    pub torrent_filename: Option<String>,
    pub torrent_trackers: Vec<String>,
    pub initial_position_ms: i64,
    pub initial_progress_fraction: Option<f32>,
    pub content_language: Option<String>,
    pub subtitle_extras: Option<SubtitleRequestExtras>,
    pub source_filename: Option<String>,
    pub stream: Option<StreamItem>,
    /// The source was taken from the reuse-last-link cache, not picked fresh from add-ons.
    pub source_from_link_cache: bool,
    /// The source was picked by auto source selection (or reused from the link cache).
    pub source_auto_selected: bool,
}

/// Stored by name (`Fit`, `Fill`, ...), as Kotlin `enum.name`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlayerResizeMode {
    #[default]
    Fit,
    Fill,
    Zoom,
    Stretch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackKey {
    pub source_identity: String,
    pub video_id: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerPlaybackSnapshot {
    pub is_loading: bool,
    /// The engine is still opening the source and has not read its tracks yet.
    pub is_opening: bool,
    pub is_playing: bool,
    pub is_ended: bool,
    pub duration_ms: i64,
    pub position_ms: i64,
    pub buffered_position_ms: i64,
    pub playback_speed: f32,
    pub video_width: i32,
    pub video_height: i32,
}

impl Default for PlayerPlaybackSnapshot {
    fn default() -> Self {
        Self {
            is_loading: true,
            is_opening: true,
            is_playing: false,
            is_ended: false,
            duration_ms: 0,
            position_ms: 0,
            buffered_position_ms: 0,
            playback_speed: 1.0,
            video_width: 0,
            video_height: 0,
        }
    }
}
