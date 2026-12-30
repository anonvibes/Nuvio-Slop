//! Port of PlayerSettingsRepository.kt (store "nuvio_player_settings" via player_settings_storage).

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::player_runtime::{
    AutoSkipSegmentType, NextEpisodeThresholdMode, PlayerResizeMode,
    DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD,
};
use crate::streams::{StreamAutoPlayMode, StreamAutoPlaySource};

use super::external_player_platform::ExternalPlayerApp;
use super::player_language_preferences::{AudioLanguageOption, SubtitleLanguageOption};
use super::subtitle_audio_models::{NightMode, SubtitleStyleState};

pub const DEFAULT_SOURCE_FALLBACK_MAX_SOURCES: i32 = 3;
pub const SOURCE_FALLBACK_MAX_SOURCES_RANGE: std::ops::RangeInclusive<i32> = 1..=10;
pub const DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS: i32 = 15;
pub const SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE: std::ops::RangeInclusive<i32> = 5..=45;
pub const SOURCE_STARTUP_TIMEOUT_SECONDS_STEP: i32 = 5;

/// Kotlin `STREAM_AUTO_PLAY_TIMEOUT_VALUES` (list); filled in stage 2.
pub fn stream_auto_play_timeout_values() -> Vec<i32> {
    todo!()
}

pub fn snap_to_allowed_timeout(value: i32) -> i32 {
    let _ = value;
    todo!()
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSettingsUiState {
    // Kotlin androidPlaybackEngine is Android-only and not ported.
    pub use_legacy_player_layout: bool,
    pub show_loading_overlay: bool,
    pub show_player_loading_status: bool,
    pub pause_overlay_enabled: bool,
    pub seek_preview_enabled: bool,
    pub show_parental_guide: bool,
    pub resize_mode: PlayerResizeMode,
    pub hold_to_speed_enabled: bool,
    pub hold_to_speed_value: f32,
    pub touch_gestures_enabled: bool,
    pub external_player_enabled: bool,
    pub external_player_forward_subtitles: bool,
    pub external_player_id: Option<String>,
    pub external_player_app: Option<ExternalPlayerApp>,
    pub preferred_audio_language: String,
    pub secondary_preferred_audio_language: Option<String>,
    pub preferred_subtitle_language: String,
    pub secondary_preferred_subtitle_language: Option<String>,
    pub subtitle_style: SubtitleStyleState,
    pub ass_subtitle_style: SubtitleStyleState,
    pub stream_reuse_last_link_enabled: bool,
    pub stream_reuse_last_link_cache_hours: i32,
    pub auto_switch_playback_engine_on_error: bool,
    pub stream_auto_play_fallback_on_failure: bool,
    pub stream_auto_play_fallback_max_sources: i32,
    pub stream_auto_play_fallback_startup_timeout_seconds: i32,
    pub android_exo_chapters_enabled: bool,
    pub chapter_title_enabled: bool,
    pub remember_audio_delay_per_device: bool,
    pub persist_audio_amplification: bool,
    pub audio_amplification_db: i32,
    pub downmix_enabled: bool,
    pub center_mix_level_db: i32,
    pub night_mode: NightMode,
    pub decoder_priority: i32,
    pub stream_auto_play_mode: StreamAutoPlayMode,
    pub stream_auto_play_source: StreamAutoPlaySource,
    pub stream_auto_play_selected_addons: BTreeSet<String>,
    pub stream_auto_play_selected_plugins: BTreeSet<String>,
    pub stream_auto_play_regex: String,
    pub stream_auto_play_timeout_seconds: i32,
    pub skip_intro_enabled: bool,
    pub auto_skip_segment_types: std::collections::HashSet<AutoSkipSegmentType>,
    pub anime_skip_enabled: bool,
    pub anime_skip_client_id: String,
    pub intro_db_api_key: String,
    pub intro_submit_enabled: bool,
    pub stream_auto_play_next_episode_enabled: bool,
    pub stream_auto_play_next_episode_fallback_enabled: bool,
    pub stream_auto_play_prefer_binge_group: bool,
    pub stream_auto_play_reuse_binge_group: bool,
    pub next_episode_threshold_mode: NextEpisodeThresholdMode,
    pub next_episode_threshold_percent: f32,
    pub next_episode_threshold_minutes_before_end: f32,
    pub preload_next_episode_sources: bool,
    pub still_watching_enabled: bool,
    pub still_watching_episode_threshold: i32,
    pub use_libass: bool,
    pub nvidia_rtx_super_resolution_enabled: bool,
    pub nvidia_rtx_hdr_enabled: bool,
}

impl Default for PlayerSettingsUiState {
    /// Kotlin defaults on desktop (isDesktop = true).
    fn default() -> Self {
        Self {
            use_legacy_player_layout: false,
            show_loading_overlay: true,
            show_player_loading_status: true,
            pause_overlay_enabled: true,
            seek_preview_enabled: true,
            show_parental_guide: true,
            resize_mode: PlayerResizeMode::Fit,
            hold_to_speed_enabled: true,
            hold_to_speed_value: 2.0,
            touch_gestures_enabled: true,
            external_player_enabled: false,
            external_player_forward_subtitles: false,
            external_player_id: None, // ExternalPlayerPlatform.defaultPlayerId(): filled in stage 2
            external_player_app: None,
            preferred_audio_language: AudioLanguageOption::DEVICE.to_string(),
            secondary_preferred_audio_language: None,
            preferred_subtitle_language: SubtitleLanguageOption::NONE.to_string(),
            secondary_preferred_subtitle_language: None,
            subtitle_style: SubtitleStyleState::default(),
            ass_subtitle_style: SubtitleStyleState::default(),
            stream_reuse_last_link_enabled: false,
            stream_reuse_last_link_cache_hours: 24,
            auto_switch_playback_engine_on_error: true,
            stream_auto_play_fallback_on_failure: false,
            stream_auto_play_fallback_max_sources: DEFAULT_SOURCE_FALLBACK_MAX_SOURCES,
            stream_auto_play_fallback_startup_timeout_seconds: DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS,
            android_exo_chapters_enabled: true,
            chapter_title_enabled: true,
            remember_audio_delay_per_device: true,
            persist_audio_amplification: false,
            audio_amplification_db: 0,
            downmix_enabled: false,
            center_mix_level_db: 0,
            night_mode: NightMode::Off,
            decoder_priority: 1,
            stream_auto_play_mode: StreamAutoPlayMode::MANUAL,
            stream_auto_play_source: StreamAutoPlaySource::ALL_SOURCES,
            stream_auto_play_selected_addons: BTreeSet::new(),
            stream_auto_play_selected_plugins: BTreeSet::new(),
            stream_auto_play_regex: String::new(),
            stream_auto_play_timeout_seconds: 3,
            skip_intro_enabled: true,
            auto_skip_segment_types: std::collections::HashSet::new(),
            anime_skip_enabled: false,
            anime_skip_client_id: String::new(),
            intro_db_api_key: String::new(),
            intro_submit_enabled: false,
            stream_auto_play_next_episode_enabled: false,
            stream_auto_play_next_episode_fallback_enabled: true,
            stream_auto_play_prefer_binge_group: true,
            stream_auto_play_reuse_binge_group: false,
            next_episode_threshold_mode: NextEpisodeThresholdMode::Percentage,
            next_episode_threshold_percent: 99.0,
            next_episode_threshold_minutes_before_end: 2.0,
            preload_next_episode_sources: false,
            still_watching_enabled: false,
            still_watching_episode_threshold: DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD,
            use_libass: false,
            nvidia_rtx_super_resolution_enabled: false,
            nvidia_rtx_hdr_enabled: false,
        }
    }
}

impl PlayerSettingsUiState {
    /// Kotlin extension `PlayerSettingsUiState.streamAutoPlayFallbackActive`.
    pub fn stream_auto_play_fallback_active(&self) -> bool {
        todo!()
    }
    /// Kotlin extension `PlayerSettingsUiState.canOpenExternally(headers)`.
    pub fn can_open_externally(&self, headers: Option<&std::collections::HashMap<String, String>>) -> bool {
        let _ = headers;
        todo!()
    }
}

/// Kotlin `object PlayerSettingsRepository`.
pub struct PlayerSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<PlayerSettingsUiState>,
}

macro_rules! setters {
    ($($name:ident($arg:ident: $ty:ty);)*) => {
        $(pub fn $name(&self, $arg: $ty) { let _ = $arg; todo!() })*
    };
}

impl PlayerSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(PlayerSettingsUiState::default()) }
    }

    pub fn ensure_loaded(&self) {
        todo!()
    }
    pub fn on_profile_changed(&self) {
        todo!()
    }
    pub fn clear_local_state(&self) {
        todo!()
    }
    pub fn set_auto_skip_segment_type_enabled(&self, segment_type: AutoSkipSegmentType, enabled: bool) {
        let _ = (segment_type, enabled);
        todo!()
    }

    setters! {
        set_show_loading_overlay(enabled: bool);
        set_show_player_loading_status(enabled: bool);
        set_pause_overlay_enabled(enabled: bool);
        set_seek_preview_enabled(enabled: bool);
        set_show_parental_guide(enabled: bool);
        set_resize_mode(mode: PlayerResizeMode);
        set_hold_to_speed_enabled(enabled: bool);
        set_hold_to_speed_value(speed: f32);
        set_external_player_enabled(enabled: bool);
        set_external_player_id(player_id: Option<String>);
        set_external_player_forward_subtitles(enabled: bool);
        set_preferred_audio_language(language: String);
        set_secondary_preferred_audio_language(language: Option<String>);
        set_preferred_subtitle_language(language: String);
        set_secondary_preferred_subtitle_language(language: Option<String>);
        set_subtitle_style(style: SubtitleStyleState);
        set_ass_subtitle_style(style: SubtitleStyleState);
        set_stream_reuse_last_link_enabled(enabled: bool);
        set_stream_reuse_last_link_cache_hours(hours: i32);
        set_stream_auto_play_fallback_on_failure(enabled: bool);
        set_stream_auto_play_fallback_max_sources(count: i32);
        set_stream_auto_play_fallback_startup_timeout_seconds(seconds: i32);
        set_android_exo_chapters_enabled(enabled: bool);
        set_chapter_title_enabled(enabled: bool);
        set_remember_audio_delay_per_device(enabled: bool);
        set_persist_audio_amplification(enabled: bool);
        set_audio_amplification_db(db: i32);
        set_center_mix_level_db(db: i32);
        set_night_mode(mode: NightMode);
        set_decoder_priority(priority: i32);
        set_stream_auto_play_mode(mode: StreamAutoPlayMode);
        set_stream_auto_play_source(source: StreamAutoPlaySource);
        set_stream_auto_play_selected_addons(addons: BTreeSet<String>);
        set_stream_auto_play_selected_plugins(plugins: BTreeSet<String>);
        set_stream_auto_play_regex(regex: String);
        set_stream_auto_play_timeout_seconds(seconds: i32);
        set_skip_intro_enabled(enabled: bool);
        set_anime_skip_enabled(enabled: bool);
        set_anime_skip_client_id(client_id: String);
        set_intro_db_api_key(api_key: String);
        set_intro_submit_enabled(enabled: bool);
        set_stream_auto_play_next_episode_enabled(enabled: bool);
        set_stream_auto_play_next_episode_fallback_enabled(enabled: bool);
        set_stream_auto_play_prefer_binge_group(enabled: bool);
        set_stream_auto_play_reuse_binge_group(enabled: bool);
        set_next_episode_threshold_mode(mode: NextEpisodeThresholdMode);
        set_next_episode_threshold_percent(percent: f32);
        set_next_episode_threshold_minutes_before_end(minutes: f32);
        set_preload_next_episode_sources(enabled: bool);
        set_still_watching_enabled(enabled: bool);
        set_still_watching_episode_threshold(threshold: i32);
        set_use_libass(enabled: bool);
        set_nvidia_rtx_super_resolution_enabled(enabled: bool);
        set_nvidia_rtx_hdr_enabled(enabled: bool);
    }
}
