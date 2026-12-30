//! Port of PlayerTrackPreferenceStorage(.desktop).kt, store "nuvio_player_track_preferences".

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::Core;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersistedPlayerTrackPreference {
    pub subtitle_type: Option<String>,
    pub subtitle_language: Option<String>,
    pub subtitle_name: Option<String>,
    pub subtitle_track_id: Option<String>,
    pub addon_subtitle_id: Option<String>,
    pub addon_subtitle_url: Option<String>,
    pub addon_subtitle_item_id: Option<String>,
    pub addon_subtitle_addon_name: Option<String>,
    pub audio_language: Option<String>,
    pub audio_name: Option<String>,
    pub audio_track_id: Option<String>,
    pub subtitle_is_forced: Option<bool>,
}

pub struct PersistedSubtitleSelectionType;
impl PersistedSubtitleSelectionType {
    pub const INTERNAL: &'static str = "INTERNAL";
    pub const ADDON: &'static str = "ADDON";
    pub const DISABLED: &'static str = "DISABLED";
}

pub struct PlayerTrackPreferenceStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl PlayerTrackPreferenceStorage {
    pub const STORE_NAME: &'static str = "nuvio_player_track_preferences";
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load(&self, content_id: &str) -> Option<PersistedPlayerTrackPreference> {
        let _ = content_id;
        todo!()
    }
    pub fn save(&self, content_id: &str, preference: &PersistedPlayerTrackPreference) {
        let _ = (content_id, preference);
        todo!()
    }
    pub fn load_subtitle_delay_ms(&self, video_id: &str) -> Option<i32> {
        let _ = video_id;
        todo!()
    }
    pub fn save_subtitle_delay_ms(&self, video_id: &str, delay_ms: i32) {
        let _ = (video_id, delay_ms);
        todo!()
    }
    pub fn load_audio_delay_ms(&self, audio_output_key: &str) -> Option<i32> {
        let _ = audio_output_key;
        todo!()
    }
    pub fn save_audio_delay_ms(&self, audio_output_key: &str, delay_ms: i32) {
        let _ = (audio_output_key, delay_ms);
        todo!()
    }
}
