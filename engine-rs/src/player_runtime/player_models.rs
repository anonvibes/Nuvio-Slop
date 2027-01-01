//! Port of `features/player/PlayerModels.kt` (desktop parts; Android/iOS engine enums dropped).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default)]
pub struct PlayerLaunch {
    pub profile_id: i32,
    pub title: String,
    pub source_url: String,
    pub source_headers: HashMap<String, String>,
    pub logo: Option<String>,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub stream_title: String,
    pub stream_subtitle: Option<String>,
    pub pause_description: Option<String>,
    pub provider_name: String,
    pub provider_addon_id: Option<String>,
    pub content_type: Option<String>,
    pub video_id: Option<String>,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub initial_position_ms: i64,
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
