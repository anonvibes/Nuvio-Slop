//! Port of PlayerTrackPreferenceStorage(.desktop).kt, store "nuvio_player_track_preferences".

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::storage::{profile_key, Store};
use crate::core::Core;

use super::subtitle_audio_models::{
    AUDIO_DELAY_MAX_MS, AUDIO_DELAY_MIN_MS, SUBTITLE_DELAY_MAX_MS, SUBTITLE_DELAY_MIN_MS,
};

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
    core: Arc<Core>,
}

impl PlayerTrackPreferenceStorage {
    pub const STORE_NAME: &'static str = "nuvio_player_track_preferences";
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    fn store(&self) -> Arc<Store> {
        self.core.storage.store(Self::STORE_NAME)
    }

    fn scoped_key(&self, field: &str, content_id: &str) -> String {
        let profile_id = self.core.app().account.profile_repository.active_profile_id();
        profile_key(&format!("{field}|{content_id}"), profile_id)
    }

    fn load_string(&self, field: &str, id: &str) -> Option<String> {
        self.store().get_string(&self.scoped_key(field, id)).filter(|v| !v.trim().is_empty())
    }

    pub fn load(&self, content_id: &str) -> Option<PersistedPlayerTrackPreference> {
        let id = storage_id(content_id)?;
        let preference = PersistedPlayerTrackPreference {
            subtitle_type: self.load_string("subtitle_type", id),
            subtitle_language: self.load_string("subtitle_language", id),
            subtitle_name: self.load_string("subtitle_name", id),
            subtitle_track_id: self.load_string("subtitle_track_id", id),
            subtitle_is_forced: self.store().get_boolean(&self.scoped_key("subtitle_is_forced", id)),
            addon_subtitle_id: self.load_string("addon_subtitle_id", id),
            addon_subtitle_url: self.load_string("addon_subtitle_url", id),
            addon_subtitle_item_id: self.load_string("addon_subtitle_item_id", id),
            addon_subtitle_addon_name: self.load_string("addon_subtitle_addon_name", id),
            audio_language: self.load_string("audio_language", id),
            audio_name: self.load_string("audio_name", id),
            audio_track_id: self.load_string("audio_track_id", id),
        };
        let p = &preference;
        let any = [
            &p.subtitle_type,
            &p.subtitle_language,
            &p.subtitle_name,
            &p.subtitle_track_id,
            &p.addon_subtitle_id,
            &p.addon_subtitle_url,
            &p.addon_subtitle_item_id,
            &p.addon_subtitle_addon_name,
            &p.audio_language,
            &p.audio_name,
            &p.audio_track_id,
        ]
        .into_iter()
        .any(|v| v.is_some());
        any.then_some(preference)
    }

    pub fn save(&self, content_id: &str, preference: &PersistedPlayerTrackPreference) {
        let Some(id) = storage_id(content_id) else { return };
        let put = |field: &str, value: &Option<String>| {
            let value = value.as_deref().filter(|v| !v.trim().is_empty());
            self.store().put_string(&self.scoped_key(field, id), value);
        };
        put("subtitle_type", &preference.subtitle_type);
        put("subtitle_language", &preference.subtitle_language);
        put("subtitle_name", &preference.subtitle_name);
        put("subtitle_track_id", &preference.subtitle_track_id);
        let forced_key = self.scoped_key("subtitle_is_forced", id);
        match preference.subtitle_is_forced {
            Some(value) => self.store().put_boolean(&forced_key, value),
            None => self.store().remove(&forced_key),
        }
        put("addon_subtitle_id", &preference.addon_subtitle_id);
        put("addon_subtitle_url", &preference.addon_subtitle_url);
        put("addon_subtitle_item_id", &preference.addon_subtitle_item_id);
        put("addon_subtitle_addon_name", &preference.addon_subtitle_addon_name);
        put("audio_language", &preference.audio_language);
        put("audio_name", &preference.audio_name);
        put("audio_track_id", &preference.audio_track_id);
    }

    pub fn load_subtitle_delay_ms(&self, video_id: &str) -> Option<i32> {
        let id = storage_id(video_id)?;
        self.store().get_int(&self.scoped_key("subtitle_delay_ms", id))
    }

    pub fn save_subtitle_delay_ms(&self, video_id: &str, delay_ms: i32) {
        let Some(id) = storage_id(video_id) else { return };
        let value = delay_ms.clamp(SUBTITLE_DELAY_MIN_MS, SUBTITLE_DELAY_MAX_MS);
        self.store().put_int(&self.scoped_key("subtitle_delay_ms", id), value);
    }

    pub fn load_audio_delay_ms(&self, audio_output_key: &str) -> Option<i32> {
        let id = storage_id(audio_output_key)?;
        self.store().get_int(&self.scoped_key("audio_delay_ms", id))
    }

    pub fn save_audio_delay_ms(&self, audio_output_key: &str, delay_ms: i32) {
        let Some(id) = storage_id(audio_output_key) else { return };
        let value = delay_ms.clamp(AUDIO_DELAY_MIN_MS, AUDIO_DELAY_MAX_MS);
        self.store().put_int(&self.scoped_key("audio_delay_ms", id), value);
    }
}

fn storage_id(value: &str) -> Option<&str> {
    Some(value.trim()).filter(|v| !v.is_empty())
}
