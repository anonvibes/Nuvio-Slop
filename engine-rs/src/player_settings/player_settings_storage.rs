//! Port of PlayerSettingsStorage(.desktop).kt, store "nuvio_player_settings" (profile-scoped keys).
//! The Kotlin's typed load/save pairs are the generic accessors here, called with the exact key base name.

use std::sync::Arc;

use serde_json::{Map, Value};

use crate::account::sync::{
    decode_sync_boolean, decode_sync_float, decode_sync_int, decode_sync_string, decode_sync_string_set,
    encode_sync_boolean, encode_sync_float, encode_sync_int, encode_sync_string, encode_sync_string_set,
};
use crate::core::storage::{profile_key, Store};
use crate::core::Core;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bool,
    Int,
    Float,
    Str,
    /// Saved through `saveOptionalString`: a blank value removes the key.
    OptStr,
    Set,
    /// Read from a payload but neither exported nor cleared (as in the Kotlin).
    ImportOnlyStr,
    ImportOnlyBool,
}

/// The synced keys, in Kotlin export order.
const SYNC_KEYS: &[(&str, Kind)] = &[
    ("show_loading_overlay", Kind::Bool),
    ("show_player_loading_status", Kind::Bool),
    ("pause_overlay_enabled", Kind::Bool),
    ("seek_preview_enabled", Kind::Bool),
    ("show_parental_guide", Kind::Bool),
    ("resize_mode", Kind::Str),
    ("hold_to_speed_enabled", Kind::Bool),
    ("hold_to_speed_value", Kind::Float),
    ("touch_gestures_enabled", Kind::Bool),
    ("external_player_forward_subtitles", Kind::Bool),
    ("external_player_send_skip_segments", Kind::Bool),
    ("preferred_audio_language", Kind::Str),
    ("secondary_preferred_audio_language", Kind::OptStr),
    ("preferred_subtitle_language", Kind::Str),
    ("secondary_preferred_subtitle_language", Kind::OptStr),
    ("subtitle_text_color", Kind::Str),
    ("subtitle_appearance", Kind::Str),
    ("subtitle_ass_style", Kind::Str),
    ("subtitle_background_color", Kind::Str),
    ("subtitle_outline_color", Kind::Str),
    ("subtitle_outline_enabled", Kind::Bool),
    ("subtitle_outline_width", Kind::Int),
    ("subtitle_bold", Kind::Bool),
    ("subtitle_font_size_sp", Kind::Int),
    ("subtitle_bottom_offset", Kind::Int),
    ("subtitle_strip_sdh", Kind::Bool),
    ("subtitle_use_forced_subtitles", Kind::Bool),
    ("subtitle_show_only_preferred_languages", Kind::Bool),
    ("addon_subtitle_startup_mode", Kind::Str),
    ("stream_reuse_last_link_enabled", Kind::Bool),
    ("stream_reuse_last_link_cache_hours", Kind::Int),
    ("android_playback_engine", Kind::Str),
    ("auto_switch_playback_engine_on_error", Kind::Bool),
    ("android_libmpv_video_output", Kind::Str),
    ("android_libmpv_hardware_decoding_enabled", Kind::Bool),
    ("android_libmpv_yuv420p_enabled", Kind::Bool),
    ("android_exo_chapters_enabled", Kind::Bool),
    ("chapter_title_enabled", Kind::Bool),
    ("remember_audio_delay_per_device", Kind::Bool),
    ("persist_audio_amplification", Kind::Bool),
    ("audio_amplification_db", Kind::Int),
    ("downmix_enabled", Kind::Bool),
    ("audio_output_channels", Kind::Str),
    ("maintain_original_audio_on_downmix", Kind::Bool),
    ("center_mix_level_db", Kind::Int),
    ("night_mode", Kind::Str),
    ("decoder_priority", Kind::Int),
    ("map_dv7_to_hevc", Kind::Bool),
    ("tunneling_enabled", Kind::Bool),
    ("stream_auto_play_mode", Kind::Str),
    ("stream_auto_play_source", Kind::Str),
    ("stream_auto_play_selected_addons", Kind::Set),
    ("stream_auto_play_selected_plugins", Kind::Set),
    ("stream_auto_play_regex", Kind::Str),
    ("stream_auto_play_timeout_seconds", Kind::Int),
    ("stream_auto_play_fallback_on_failure", Kind::Bool),
    ("stream_auto_play_fallback_max_sources", Kind::Int),
    ("stream_auto_play_fallback_startup_timeout_seconds", Kind::Int),
    ("skip_intro_enabled", Kind::Bool),
    ("preload_next_episode_sources", Kind::Bool),
    ("still_watching_enabled", Kind::Bool),
    ("still_watching_episode_threshold", Kind::Int),
    ("auto_skip_movie_credits", Kind::Bool),
    ("auto_skip_post_credits", Kind::Bool),
    ("auto_skip_segment_types", Kind::Set),
    ("animeskip_enabled", Kind::Bool),
    ("animeskip_client_id", Kind::Str),
    ("introdb_api_key", Kind::ImportOnlyStr),
    ("intro_submit_enabled", Kind::ImportOnlyBool),
    ("stream_auto_play_next_episode_enabled", Kind::Bool),
    ("stream_auto_play_next_episode_fallback_enabled", Kind::Bool),
    ("stream_auto_play_prefer_binge_group", Kind::Bool),
    ("stream_auto_play_reuse_binge_group", Kind::Bool),
    ("next_episode_threshold_mode", Kind::Str),
    ("next_episode_threshold_percent_v2", Kind::Float),
    ("next_episode_threshold_minutes_before_end_v2", Kind::Float),
    ("use_libass", Kind::Bool),
    ("libass_render_type", Kind::Str),
    ("libass_render_scale", Kind::Str),
    ("libass_render_mode", Kind::Str),
    ("ios_video_output_preset", Kind::Str),
    ("ios_tone_mapping_mode", Kind::Str),
    ("ios_target_primaries", Kind::Str),
    ("ios_target_transfer", Kind::Str),
    ("ios_hardware_decoder_mode", Kind::Str),
    ("ios_audio_output_mode", Kind::Str),
    ("ios_extended_dynamic_range_enabled", Kind::Bool),
    ("ios_target_colorspace_hint_enabled", Kind::Bool),
    ("ios_hdr_compute_peak_enabled", Kind::Bool),
    ("ios_deband_enabled", Kind::Bool),
    ("ios_interpolation_enabled", Kind::Bool),
    ("ios_brightness", Kind::Int),
    ("ios_contrast", Kind::Int),
    ("ios_saturation", Kind::Int),
    ("ios_gamma", Kind::Int),
    ("nvidia_rtx_super_resolution_enabled", Kind::Bool),
    ("nvidia_rtx_hdr_enabled", Kind::Bool),
];

const PENDING_EXTERNAL_PLAYBACK_KEY: &str = "pending_external_playback";
const CUSTOM_PLAYER_PATH_KEY: &str = "desktop_custom_player_path";
const ADDON_SUBTITLE_STARTUP_MODE_KEY: &str = "addon_subtitle_startup_mode";

pub struct PlayerSettingsStorage {
    core: Arc<Core>,
}

impl PlayerSettingsStorage {
    pub const STORE_NAME: &'static str = "nuvio_player_settings";
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    fn store(&self) -> Arc<Store> {
        self.core.storage.store(Self::STORE_NAME)
    }

    fn profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    fn scoped(&self, key: &str) -> String {
        profile_key(key, self.profile_id())
    }

    /// Not profile scoped.
    pub fn load_pending_external_playback(&self) -> Option<String> {
        self.store().get_string(PENDING_EXTERNAL_PLAYBACK_KEY)
    }
    pub fn save_pending_external_playback(&self, value: Option<&str>) {
        self.store().put_string(PENDING_EXTERNAL_PLAYBACK_KEY, value);
    }
    pub fn load_custom_player_path(&self) -> Option<String> {
        self.load_string(CUSTOM_PLAYER_PATH_KEY)
    }
    pub fn save_custom_player_path(&self, path: Option<&str>) {
        self.save_string(CUSTOM_PLAYER_PATH_KEY, path.filter(|p| !p.trim().is_empty()));
    }
    pub fn load_addon_subtitle_startup_mode(&self) -> Option<String> {
        self.load_string(ADDON_SUBTITLE_STARTUP_MODE_KEY)
    }
    pub fn save_addon_subtitle_startup_mode(&self, mode: &str) {
        self.save_string(ADDON_SUBTITLE_STARTUP_MODE_KEY, Some(mode));
    }
    /// Every other Kotlin `loadX(): Boolean?` / `saveX(Boolean)`, by Kotlin key base name.
    pub fn load_bool(&self, key: &str) -> Option<bool> {
        self.store().get_boolean(&self.scoped(key))
    }
    pub fn save_bool(&self, key: &str, value: bool) {
        self.store().put_boolean(&self.scoped(key), value);
    }
    pub fn load_int(&self, key: &str) -> Option<i32> {
        self.store().get_int(&self.scoped(key))
    }
    pub fn save_int(&self, key: &str, value: i32) {
        self.store().put_int(&self.scoped(key), value);
    }
    pub fn load_float(&self, key: &str) -> Option<f32> {
        self.store().get_float(&self.scoped(key))
    }
    pub fn save_float(&self, key: &str, value: f32) {
        self.store().put_float(&self.scoped(key), value);
    }
    pub fn load_string(&self, key: &str) -> Option<String> {
        self.store().get_string(&self.scoped(key))
    }
    pub fn save_string(&self, key: &str, value: Option<&str>) {
        self.store().put_string(&self.scoped(key), value);
    }
    pub fn load_string_set(&self, key: &str) -> Option<Vec<String>> {
        self.store().get_string_set(&self.scoped(key))
    }
    pub fn save_string_set(&self, key: &str, value: &[String]) {
        self.store().put_string_set(&self.scoped(key), value);
    }

    pub fn export_to_sync_payload(&self) -> Map<String, Value> {
        let mut payload = Map::new();
        for &(key, kind) in SYNC_KEYS {
            let value = match kind {
                Kind::Bool => self.load_bool(key).map(encode_sync_boolean),
                Kind::Int => self.load_int(key).map(encode_sync_int),
                Kind::Float => self.load_float(key).map(encode_sync_float),
                Kind::Str | Kind::OptStr => self.load_string(key).map(|v| encode_sync_string(&v)),
                Kind::Set => self
                    .load_string_set(key)
                    .map(|v| encode_sync_string_set(&v.into_iter().collect())),
                Kind::ImportOnlyStr | Kind::ImportOnlyBool => None,
            };
            if let Some(value) = value {
                payload.insert(key.to_string(), value);
            }
        }
        payload
    }

    pub fn replace_from_sync_payload(&self, payload: &Map<String, Value>) {
        let profile_id = self.profile_id();
        let result: Result<(), std::convert::Infallible> = self.store().update(|edit| {
            for &(key, kind) in SYNC_KEYS {
                if !matches!(kind, Kind::ImportOnlyStr | Kind::ImportOnlyBool) {
                    edit.remove(&profile_key(key, profile_id));
                }
            }
            for &(key, kind) in SYNC_KEYS {
                let scoped = profile_key(key, profile_id);
                match kind {
                    Kind::Bool | Kind::ImportOnlyBool => {
                        if let Some(v) = decode_sync_boolean(payload, key) {
                            edit.put_boolean(&scoped, v);
                        }
                    }
                    Kind::Int => {
                        if let Some(v) = decode_sync_int(payload, key) {
                            edit.put_int(&scoped, v);
                        }
                    }
                    Kind::Float => {
                        if let Some(v) = decode_sync_float(payload, key) {
                            edit.put_float(&scoped, v);
                        }
                    }
                    Kind::Str | Kind::ImportOnlyStr => {
                        if let Some(v) = decode_sync_string(payload, key) {
                            edit.put_string(&scoped, Some(&v));
                        }
                    }
                    Kind::OptStr => {
                        if let Some(v) = decode_sync_string(payload, key) {
                            edit.put_string(&scoped, Some(v.as_str()).filter(|v| !v.trim().is_empty()));
                        }
                    }
                    Kind::Set => {
                        if let Some(v) = decode_sync_string_set(payload, key) {
                            let values: Vec<String> = v.into_iter().collect();
                            if let Ok(json) = serde_json::to_string(&values) {
                                edit.put_string(&scoped, Some(&json));
                            }
                        }
                    }
                }
            }
            Ok(())
        });
        let Ok(()) = result;
    }
}
