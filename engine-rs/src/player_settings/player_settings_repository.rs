//! Port of PlayerSettingsRepository.kt (store "nuvio_player_settings" via player_settings_storage).

use std::collections::BTreeSet;
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};

use crate::core::{Core, StateFlow};
use crate::player_runtime::{
    AutoSkipSegmentType, NextEpisodeThresholdMode, PlayerResizeMode,
    DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD, MAX_STILL_WATCHING_EPISODE_THRESHOLD, MIN_STILL_WATCHING_EPISODE_THRESHOLD,
};
use crate::streams::{StreamAutoPlayMode, StreamAutoPlaySource};

use super::external_player_platform::{ExternalPlayerApp, ExternalPlayerPlatform};
use super::player_language_preferences::{normalize_language_code, AudioLanguageOption, SubtitleLanguageOption};
use super::player_settings_storage::PlayerSettingsStorage;
use super::player_track_selection::has_preferred_subtitle_language;
use super::subtitle_appearance::{decode_ass_subtitle_style, decode_subtitle_appearance, encode_ass_style};
use super::subtitle_audio_models::{
    subtitle_color_from_storage, NightMode, SubtitleStyleState, AUDIO_AMPLIFICATION_MAX_DB, AUDIO_AMPLIFICATION_MIN_DB,
    CENTER_MIX_LEVEL_MAX_DB, CENTER_MIX_LEVEL_MIN_DB, SUBTITLE_FONT_SIZE_RANGE_SP, SUBTITLE_OUTLINE_WIDTH_RANGE,
};

pub const DEFAULT_SOURCE_FALLBACK_MAX_SOURCES: i32 = 3;
pub const SOURCE_FALLBACK_MAX_SOURCES_RANGE: std::ops::RangeInclusive<i32> = 1..=10;
pub const DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS: i32 = 15;
pub const SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE: std::ops::RangeInclusive<i32> = 5..=45;
pub const SOURCE_STARTUP_TIMEOUT_SECONDS_STEP: i32 = 5;

/// Kotlin `STREAM_AUTO_PLAY_TIMEOUT_VALUES`.
pub fn stream_auto_play_timeout_values() -> Vec<i32> {
    (0..=10).chain([15, 20, 25, 30, i32::MAX]).collect()
}

pub fn snap_to_allowed_timeout(value: i32) -> i32 {
    stream_auto_play_timeout_values()
        .into_iter()
        .min_by_key(|allowed| (*allowed as i64 - value as i64).abs())
        .unwrap_or(value)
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
            external_player_id: None, // ExternalPlayerPlatform.defaultPlayerId() is null on desktop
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
        self.stream_auto_play_fallback_on_failure
            && self.stream_auto_play_mode != StreamAutoPlayMode::MANUAL
            && !self.external_player_enabled
    }
    /// Kotlin extension `PlayerSettingsUiState.canOpenExternally(headers)`.
    pub fn can_open_externally(&self, headers: Option<&std::collections::HashMap<String, String>>) -> bool {
        self.external_player_app.as_ref().is_some_and(|app| app.accepts_headers(headers))
    }
}

/// The Kotlin object's private fields. `values` holds the raw values; `publish` derives the UI state.
#[derive(Default)]
struct Inner {
    has_loaded: bool,
    loaded_profile_id: Option<i32>,
    values: PlayerSettingsUiState,
}

/// Kotlin `object PlayerSettingsRepository`.
pub struct PlayerSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<PlayerSettingsUiState>,
    inner: Mutex<Inner>,
}

impl PlayerSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(PlayerSettingsUiState::default()), inner: Mutex::new(Inner::default()) }
    }

    fn storage(&self) -> PlayerSettingsStorage {
        PlayerSettingsStorage::new(self.core.clone())
    }

    fn profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    fn mark_integration_preferences_changed(&self) {
        self.core.app().account.profile_settings_sync.mark_integration_preferences_changed();
    }

    fn record_local_edit(&self, provider: &str, value: &str) {
        self.core.app().account.provider_credential_sync.record_local_edit(provider, value);
    }

    /// Lock, then Kotlin `ensureLoaded()`.
    fn loaded(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock();
        if !inner.has_loaded || inner.loaded_profile_id != Some(self.profile_id()) {
            self.load_from_disk(&mut inner);
        }
        inner
    }

    pub fn ensure_loaded(&self) {
        drop(self.loaded());
    }

    pub fn on_profile_changed(&self) {
        let mut inner = self.inner.lock();
        self.load_from_disk(&mut inner);
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        inner.has_loaded = false;
        inner.values = PlayerSettingsUiState::default();
        self.publish(&inner);
    }

    fn publish(&self, inner: &Inner) {
        let mut state = inner.values.clone();
        state.external_player_forward_subtitles = state.external_player_forward_subtitles
            && state.external_player_app.as_ref().map(|app| app.supports_playback_options()) != Some(false);
        state.ass_subtitle_style.strip_sdh = state.subtitle_style.strip_sdh;
        state.ass_subtitle_style.use_forced_subtitles = state.subtitle_style.use_forced_subtitles;
        state.ass_subtitle_style.show_only_preferred_languages = state.subtitle_style.show_only_preferred_languages;
        self.ui_state.set(state);
    }

    fn load_from_disk(&self, inner: &mut Inner) {
        inner.has_loaded = true;
        inner.loaded_profile_id = Some(self.profile_id());
        let store = self.storage();
        let defaults = PlayerSettingsUiState::default();
        let flag = |key: &str, fallback: bool| store.load_bool(key).unwrap_or(fallback);
        let int = |key: &str, fallback: i32| store.load_int(key).unwrap_or(fallback);
        let text = |key: &str| store.load_string(key);
        let language = |key: &str| normalize_language_code(store.load_string(key).as_deref());
        let color = |key: &str, fallback| subtitle_color_from_storage(store.load_string(key).as_deref()).unwrap_or(fallback);
        let set = |key: &str| {
            store.load_string_set(key).map(|v| v.into_iter().collect::<BTreeSet<String>>()).unwrap_or_default()
        };
        let v = &mut inner.values;

        v.use_legacy_player_layout = flag("use_legacy_player_layout", false);
        v.show_loading_overlay = flag("show_loading_overlay", true);
        v.show_player_loading_status = flag("show_player_loading_status", true);
        v.pause_overlay_enabled = flag("pause_overlay_enabled", true);
        v.seek_preview_enabled = flag("seek_preview_enabled", true);
        v.show_parental_guide = flag("show_parental_guide", true);
        v.resize_mode = match text("resize_mode").as_deref() {
            Some("Fill") => PlayerResizeMode::Fill,
            Some("Zoom") => PlayerResizeMode::Zoom,
            Some("Stretch") => PlayerResizeMode::Stretch,
            _ => PlayerResizeMode::Fit,
        };
        v.hold_to_speed_enabled = flag("hold_to_speed_enabled", true);
        v.hold_to_speed_value = store.load_float("hold_to_speed_value").unwrap_or(2.0);
        v.touch_gestures_enabled = flag("touch_gestures_enabled", true);
        v.external_player_enabled = flag("desktop_external_player_enabled", false);
        v.external_player_forward_subtitles = flag("external_player_forward_subtitles", false);
        v.external_player_id = text("desktop_external_player_id").or_else(ExternalPlayerPlatform::default_player_id);
        let installed = ExternalPlayerPlatform::available_players();
        let selected = installed.iter().find(|p| Some(&p.id) == v.external_player_id.as_ref()).cloned();
        if selected.is_none() {
            v.external_player_enabled = false;
        }
        v.external_player_app = selected.or_else(|| installed.first().cloned());
        v.external_player_id = v.external_player_app.as_ref().map(|p| p.id.clone());
        v.preferred_audio_language =
            language("preferred_audio_language").unwrap_or_else(|| AudioLanguageOption::DEVICE.to_string());
        v.secondary_preferred_audio_language = language("secondary_preferred_audio_language");
        v.preferred_subtitle_language =
            language("preferred_subtitle_language").unwrap_or_else(|| SubtitleLanguageOption::NONE.to_string());
        v.secondary_preferred_subtitle_language = language("secondary_preferred_subtitle_language");
        let style = &defaults.subtitle_style;
        v.subtitle_style = SubtitleStyleState {
            text_color: color("subtitle_text_color", style.text_color),
            background_color: color("subtitle_background_color", style.background_color),
            outline_color: color("subtitle_outline_color", style.outline_color),
            outline_enabled: flag("subtitle_outline_enabled", style.outline_enabled),
            outline_width: int("subtitle_outline_width", style.outline_width)
                .clamp(*SUBTITLE_OUTLINE_WIDTH_RANGE.start(), *SUBTITLE_OUTLINE_WIDTH_RANGE.end()),
            bold: flag("subtitle_bold", style.bold),
            font_size_sp: int("subtitle_font_size_sp", style.font_size_sp)
                .clamp(*SUBTITLE_FONT_SIZE_RANGE_SP.start(), *SUBTITLE_FONT_SIZE_RANGE_SP.end()),
            bottom_offset: int("subtitle_bottom_offset", style.bottom_offset),
            strip_sdh: flag("subtitle_strip_sdh", style.strip_sdh),
            use_forced_subtitles: flag("subtitle_use_forced_subtitles", style.use_forced_subtitles),
            show_only_preferred_languages: flag(
                "subtitle_show_only_preferred_languages",
                style.show_only_preferred_languages,
            ),
            appearance: decode_subtitle_appearance(text("subtitle_appearance").as_deref()),
        };
        v.ass_subtitle_style = decode_ass_subtitle_style(text("subtitle_ass_style").as_deref());
        v.stream_reuse_last_link_enabled = flag("stream_reuse_last_link_enabled", false);
        v.stream_reuse_last_link_cache_hours = int("stream_reuse_last_link_cache_hours", 24);
        v.auto_switch_playback_engine_on_error = flag("auto_switch_playback_engine_on_error", true);
        v.stream_auto_play_fallback_on_failure = flag("stream_auto_play_fallback_on_failure", false);
        v.stream_auto_play_fallback_max_sources = store
            .load_int("stream_auto_play_fallback_max_sources")
            .map(|n| n.clamp(*SOURCE_FALLBACK_MAX_SOURCES_RANGE.start(), *SOURCE_FALLBACK_MAX_SOURCES_RANGE.end()))
            .unwrap_or(DEFAULT_SOURCE_FALLBACK_MAX_SOURCES);
        v.stream_auto_play_fallback_startup_timeout_seconds = store
            .load_int("stream_auto_play_fallback_startup_timeout_seconds")
            .map(|n| {
                n.clamp(*SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE.start(), *SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE.end())
            })
            .unwrap_or(DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS);
        v.android_exo_chapters_enabled = flag("android_exo_chapters_enabled", true);
        v.chapter_title_enabled = flag("chapter_title_enabled", true);
        v.remember_audio_delay_per_device = flag("remember_audio_delay_per_device", true);
        v.persist_audio_amplification = flag("persist_audio_amplification", false);
        v.audio_amplification_db =
            int("audio_amplification_db", 0).clamp(AUDIO_AMPLIFICATION_MIN_DB, AUDIO_AMPLIFICATION_MAX_DB);
        v.downmix_enabled = flag("downmix_enabled", false);
        v.center_mix_level_db = int("center_mix_level_db", 0).clamp(CENTER_MIX_LEVEL_MIN_DB, CENTER_MIX_LEVEL_MAX_DB);
        v.night_mode = NightMode::from_setting_value(text("night_mode").as_deref());
        v.decoder_priority = int("decoder_priority", 1);
        v.stream_auto_play_mode = match text("stream_auto_play_mode").as_deref() {
            Some("FIRST_STREAM") => StreamAutoPlayMode::FIRST_STREAM,
            Some("REGEX_MATCH") => StreamAutoPlayMode::REGEX_MATCH,
            _ => StreamAutoPlayMode::MANUAL,
        };
        v.stream_auto_play_source = match text("stream_auto_play_source").as_deref() {
            Some("INSTALLED_ADDONS_ONLY") => StreamAutoPlaySource::INSTALLED_ADDONS_ONLY,
            Some("ENABLED_PLUGINS_ONLY") => StreamAutoPlaySource::ENABLED_PLUGINS_ONLY,
            _ => StreamAutoPlaySource::ALL_SOURCES,
        };
        v.stream_auto_play_selected_addons = set("stream_auto_play_selected_addons");
        v.stream_auto_play_selected_plugins = set("stream_auto_play_selected_plugins");
        v.stream_auto_play_regex = text("stream_auto_play_regex").unwrap_or_default();
        v.stream_auto_play_timeout_seconds = int("stream_auto_play_timeout_seconds", 3);
        // Legacy migration: 11 was the old sentinel for "unlimited".
        if v.stream_auto_play_timeout_seconds == 11 {
            v.stream_auto_play_timeout_seconds = i32::MAX;
            store.save_int("stream_auto_play_timeout_seconds", i32::MAX);
        } else if !stream_auto_play_timeout_values().contains(&v.stream_auto_play_timeout_seconds) {
            v.stream_auto_play_timeout_seconds = snap_to_allowed_timeout(v.stream_auto_play_timeout_seconds);
            store.save_int("stream_auto_play_timeout_seconds", v.stream_auto_play_timeout_seconds);
        }
        v.skip_intro_enabled = flag("skip_intro_enabled", true);
        v.auto_skip_segment_types = match store.load_string_set("auto_skip_segment_types") {
            Some(values) => values.iter().filter_map(|s| AutoSkipSegmentType::from_stored_value(s)).collect(),
            None => (store.load_bool("auto_skip_movie_credits") == Some(true))
                .then_some(AutoSkipSegmentType::MovieCredits)
                .into_iter()
                .collect(),
        };
        v.anime_skip_enabled = flag("animeskip_enabled", false);
        v.anime_skip_client_id = text("animeskip_client_id").unwrap_or_default();
        v.intro_db_api_key = text("introdb_api_key").unwrap_or_default();
        v.intro_submit_enabled = flag("intro_submit_enabled", false);
        v.stream_auto_play_next_episode_enabled = flag("stream_auto_play_next_episode_enabled", false);
        v.stream_auto_play_next_episode_fallback_enabled = flag("stream_auto_play_next_episode_fallback_enabled", true);
        v.stream_auto_play_prefer_binge_group = flag("stream_auto_play_prefer_binge_group", true);
        v.stream_auto_play_reuse_binge_group = flag("stream_auto_play_reuse_binge_group", false);
        v.next_episode_threshold_mode = match text("next_episode_threshold_mode").as_deref() {
            Some("MINUTES_BEFORE_END") => NextEpisodeThresholdMode::MinutesBeforeEnd,
            _ => NextEpisodeThresholdMode::Percentage,
        };
        v.next_episode_threshold_percent = store.load_float("next_episode_threshold_percent_v2").unwrap_or(99.0);
        v.next_episode_threshold_minutes_before_end =
            store.load_float("next_episode_threshold_minutes_before_end_v2").unwrap_or(2.0);
        v.preload_next_episode_sources = flag("preload_next_episode_sources", false);
        v.still_watching_enabled = flag("still_watching_enabled", false);
        v.still_watching_episode_threshold =
            int("still_watching_episode_threshold", DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD)
                .clamp(MIN_STILL_WATCHING_EPISODE_THRESHOLD, MAX_STILL_WATCHING_EPISODE_THRESHOLD);
        v.use_libass = flag("use_libass", false);
        v.nvidia_rtx_super_resolution_enabled = flag("nvidia_rtx_super_resolution_enabled", false);
        v.nvidia_rtx_hdr_enabled = flag("nvidia_rtx_hdr_enabled", false);
        self.publish(inner);
    }

    pub fn set_show_loading_overlay(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.show_loading_overlay == value {
            return;
        }
        inner.values.show_loading_overlay = value;
        self.publish(&inner);
        self.storage().save_bool("show_loading_overlay", value);
    }

    pub fn set_show_player_loading_status(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.show_player_loading_status == value {
            return;
        }
        inner.values.show_player_loading_status = value;
        self.publish(&inner);
        self.storage().save_bool("show_player_loading_status", value);
    }

    pub fn set_pause_overlay_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.pause_overlay_enabled == value {
            return;
        }
        inner.values.pause_overlay_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("pause_overlay_enabled", value);
    }

    pub fn set_seek_preview_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.seek_preview_enabled == value {
            return;
        }
        inner.values.seek_preview_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("seek_preview_enabled", value);
    }

    pub fn set_show_parental_guide(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.show_parental_guide == value {
            return;
        }
        inner.values.show_parental_guide = value;
        self.publish(&inner);
        self.storage().save_bool("show_parental_guide", value);
    }

    pub fn set_resize_mode(&self, value: PlayerResizeMode) {
        let mut inner = self.loaded();
        if inner.values.resize_mode == value {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.resize_mode = value;
        self.publish(&inner);
        self.storage().save_string("resize_mode", Some(match value {
            PlayerResizeMode::Fit => "Fit",
            PlayerResizeMode::Fill => "Fill",
            PlayerResizeMode::Zoom => "Zoom",
            PlayerResizeMode::Stretch => "Stretch",
        }));
    }

    pub fn set_hold_to_speed_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.hold_to_speed_enabled == value {
            return;
        }
        inner.values.hold_to_speed_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("hold_to_speed_enabled", value);
    }

    pub fn set_hold_to_speed_value(&self, value: f32) {
        let mut inner = self.loaded();
        let value = value.clamp(1.0, 4.0);
        if inner.values.hold_to_speed_value == value {
            return;
        }
        inner.values.hold_to_speed_value = value;
        self.publish(&inner);
        self.storage().save_float("hold_to_speed_value", value);
    }

    pub fn set_stream_reuse_last_link_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_reuse_last_link_enabled == value {
            return;
        }
        inner.values.stream_reuse_last_link_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("stream_reuse_last_link_enabled", value);
    }

    pub fn set_stream_reuse_last_link_cache_hours(&self, value: i32) {
        let mut inner = self.loaded();
        if inner.values.stream_reuse_last_link_cache_hours == value {
            return;
        }
        inner.values.stream_reuse_last_link_cache_hours = value;
        self.publish(&inner);
        self.storage().save_int("stream_reuse_last_link_cache_hours", value);
    }

    pub fn set_stream_auto_play_fallback_on_failure(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_fallback_on_failure == value {
            return;
        }
        inner.values.stream_auto_play_fallback_on_failure = value;
        self.publish(&inner);
        self.storage().save_bool("stream_auto_play_fallback_on_failure", value);
    }

    pub fn set_stream_auto_play_fallback_max_sources(&self, value: i32) {
        let mut inner = self.loaded();
        let value = value.clamp(*SOURCE_FALLBACK_MAX_SOURCES_RANGE.start(), *SOURCE_FALLBACK_MAX_SOURCES_RANGE.end());
        if inner.values.stream_auto_play_fallback_max_sources == value {
            return;
        }
        inner.values.stream_auto_play_fallback_max_sources = value;
        self.publish(&inner);
        self.storage().save_int("stream_auto_play_fallback_max_sources", value);
    }

    pub fn set_stream_auto_play_fallback_startup_timeout_seconds(&self, value: i32) {
        let mut inner = self.loaded();
        let value = value.clamp(*SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE.start(), *SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE.end());
        if inner.values.stream_auto_play_fallback_startup_timeout_seconds == value {
            return;
        }
        inner.values.stream_auto_play_fallback_startup_timeout_seconds = value;
        self.publish(&inner);
        self.storage().save_int("stream_auto_play_fallback_startup_timeout_seconds", value);
    }

    pub fn set_android_exo_chapters_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.android_exo_chapters_enabled == value {
            return;
        }
        inner.values.android_exo_chapters_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("android_exo_chapters_enabled", value);
    }

    pub fn set_chapter_title_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.chapter_title_enabled == value {
            return;
        }
        inner.values.chapter_title_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("chapter_title_enabled", value);
    }

    pub fn set_remember_audio_delay_per_device(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.remember_audio_delay_per_device == value {
            return;
        }
        inner.values.remember_audio_delay_per_device = value;
        self.publish(&inner);
        self.storage().save_bool("remember_audio_delay_per_device", value);
    }

    pub fn set_persist_audio_amplification(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.persist_audio_amplification == value {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.persist_audio_amplification = value;
        self.publish(&inner);
        self.storage().save_bool("persist_audio_amplification", value);
    }

    pub fn set_audio_amplification_db(&self, value: i32) {
        let mut inner = self.loaded();
        let value = value.clamp(AUDIO_AMPLIFICATION_MIN_DB, AUDIO_AMPLIFICATION_MAX_DB);
        if inner.values.audio_amplification_db == value {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.audio_amplification_db = value;
        self.publish(&inner);
        self.storage().save_int("audio_amplification_db", value);
    }

    pub fn set_center_mix_level_db(&self, value: i32) {
        let mut inner = self.loaded();
        let value = value.clamp(CENTER_MIX_LEVEL_MIN_DB, CENTER_MIX_LEVEL_MAX_DB);
        if inner.values.center_mix_level_db == value {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.center_mix_level_db = value;
        self.publish(&inner);
        self.storage().save_int("center_mix_level_db", value);
    }

    pub fn set_night_mode(&self, value: NightMode) {
        let mut inner = self.loaded();
        if inner.values.night_mode == value {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.night_mode = value;
        self.publish(&inner);
        self.storage().save_string("night_mode", Some(value.setting_value()));
    }

    pub fn set_decoder_priority(&self, value: i32) {
        let mut inner = self.loaded();
        if inner.values.decoder_priority == value {
            return;
        }
        inner.values.decoder_priority = value;
        self.publish(&inner);
        self.storage().save_int("decoder_priority", value);
    }

    pub fn set_stream_auto_play_mode(&self, value: StreamAutoPlayMode) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_mode == value {
            return;
        }
        inner.values.stream_auto_play_mode = value;
        self.publish(&inner);
        self.storage().save_string("stream_auto_play_mode", Some(match value {
            StreamAutoPlayMode::MANUAL => "MANUAL",
            StreamAutoPlayMode::FIRST_STREAM => "FIRST_STREAM",
            StreamAutoPlayMode::REGEX_MATCH => "REGEX_MATCH",
        }));
    }

    pub fn set_stream_auto_play_source(&self, value: StreamAutoPlaySource) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_source == value {
            return;
        }
        inner.values.stream_auto_play_source = value;
        self.publish(&inner);
        self.storage().save_string("stream_auto_play_source", Some(match value {
            StreamAutoPlaySource::ALL_SOURCES => "ALL_SOURCES",
            StreamAutoPlaySource::INSTALLED_ADDONS_ONLY => "INSTALLED_ADDONS_ONLY",
            StreamAutoPlaySource::ENABLED_PLUGINS_ONLY => "ENABLED_PLUGINS_ONLY",
        }));
    }

    pub fn set_stream_auto_play_selected_addons(&self, addons: BTreeSet<String>) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_selected_addons == addons {
            return;
        }
        let list: Vec<String> = addons.iter().cloned().collect();
        inner.values.stream_auto_play_selected_addons = addons;
        self.publish(&inner);
        self.storage().save_string_set("stream_auto_play_selected_addons", &list);
    }

    pub fn set_stream_auto_play_selected_plugins(&self, plugins: BTreeSet<String>) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_selected_plugins == plugins {
            return;
        }
        let list: Vec<String> = plugins.iter().cloned().collect();
        inner.values.stream_auto_play_selected_plugins = plugins;
        self.publish(&inner);
        self.storage().save_string_set("stream_auto_play_selected_plugins", &list);
    }

    pub fn set_stream_auto_play_regex(&self, regex: String) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_regex == regex {
            return;
        }
        inner.values.stream_auto_play_regex = regex.clone();
        self.publish(&inner);
        self.storage().save_string("stream_auto_play_regex", Some(&regex));
    }

    pub fn set_stream_auto_play_timeout_seconds(&self, value: i32) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_timeout_seconds == value {
            return;
        }
        inner.values.stream_auto_play_timeout_seconds = value;
        self.publish(&inner);
        self.storage().save_int("stream_auto_play_timeout_seconds", value);
    }

    pub fn set_next_episode_threshold_mode(&self, value: NextEpisodeThresholdMode) {
        let mut inner = self.loaded();
        if inner.values.next_episode_threshold_mode == value {
            return;
        }
        inner.values.next_episode_threshold_mode = value;
        self.publish(&inner);
        self.storage().save_string("next_episode_threshold_mode", Some(match value {
            NextEpisodeThresholdMode::Percentage => "PERCENTAGE",
            NextEpisodeThresholdMode::MinutesBeforeEnd => "MINUTES_BEFORE_END",
        }));
    }

    pub fn set_next_episode_threshold_percent(&self, value: f32) {
        let mut inner = self.loaded();
        if inner.values.next_episode_threshold_percent == value {
            return;
        }
        inner.values.next_episode_threshold_percent = value;
        self.publish(&inner);
        self.storage().save_float("next_episode_threshold_percent_v2", value);
    }

    pub fn set_next_episode_threshold_minutes_before_end(&self, value: f32) {
        let mut inner = self.loaded();
        if inner.values.next_episode_threshold_minutes_before_end == value {
            return;
        }
        inner.values.next_episode_threshold_minutes_before_end = value;
        self.publish(&inner);
        self.storage().save_float("next_episode_threshold_minutes_before_end_v2", value);
    }

    pub fn set_preload_next_episode_sources(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.preload_next_episode_sources == value {
            return;
        }
        inner.values.preload_next_episode_sources = value;
        self.publish(&inner);
        self.storage().save_bool("preload_next_episode_sources", value);
    }

    pub fn set_still_watching_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.still_watching_enabled == value {
            return;
        }
        inner.values.still_watching_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("still_watching_enabled", value);
    }

    pub fn set_still_watching_episode_threshold(&self, value: i32) {
        let mut inner = self.loaded();
        let value = value.clamp(MIN_STILL_WATCHING_EPISODE_THRESHOLD, MAX_STILL_WATCHING_EPISODE_THRESHOLD);
        if inner.values.still_watching_episode_threshold == value {
            return;
        }
        inner.values.still_watching_episode_threshold = value;
        self.publish(&inner);
        self.storage().save_int("still_watching_episode_threshold", value);
    }

    pub fn set_use_libass(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.use_libass == value {
            return;
        }
        inner.values.use_libass = value;
        self.publish(&inner);
        self.storage().save_bool("use_libass", value);
    }

    pub fn set_nvidia_rtx_super_resolution_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.nvidia_rtx_super_resolution_enabled == value {
            return;
        }
        inner.values.nvidia_rtx_super_resolution_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("nvidia_rtx_super_resolution_enabled", value);
    }

    pub fn set_nvidia_rtx_hdr_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.nvidia_rtx_hdr_enabled == value {
            return;
        }
        inner.values.nvidia_rtx_hdr_enabled = value;
        self.publish(&inner);
        self.storage().save_bool("nvidia_rtx_hdr_enabled", value);
    }

    pub fn set_skip_intro_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.skip_intro_enabled == value {
            return;
        }
        inner.values.skip_intro_enabled = value;
        self.storage().save_bool("skip_intro_enabled", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_anime_skip_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.anime_skip_enabled == value {
            return;
        }
        inner.values.anime_skip_enabled = value;
        self.storage().save_bool("animeskip_enabled", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_intro_submit_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.intro_submit_enabled == value {
            return;
        }
        inner.values.intro_submit_enabled = value;
        self.storage().save_bool("intro_submit_enabled", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_stream_auto_play_next_episode_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_next_episode_enabled == value {
            return;
        }
        inner.values.stream_auto_play_next_episode_enabled = value;
        self.storage().save_bool("stream_auto_play_next_episode_enabled", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_stream_auto_play_next_episode_fallback_enabled(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_next_episode_fallback_enabled == value {
            return;
        }
        inner.values.stream_auto_play_next_episode_fallback_enabled = value;
        self.storage().save_bool("stream_auto_play_next_episode_fallback_enabled", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_stream_auto_play_prefer_binge_group(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_prefer_binge_group == value {
            return;
        }
        inner.values.stream_auto_play_prefer_binge_group = value;
        self.storage().save_bool("stream_auto_play_prefer_binge_group", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_stream_auto_play_reuse_binge_group(&self, value: bool) {
        let mut inner = self.loaded();
        if inner.values.stream_auto_play_reuse_binge_group == value {
            return;
        }
        inner.values.stream_auto_play_reuse_binge_group = value;
        self.storage().save_bool("stream_auto_play_reuse_binge_group", value);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_anime_skip_client_id(&self, value: String) {
        let mut inner = self.loaded();
        if inner.values.anime_skip_client_id == value {
            return;
        }
        self.record_local_edit("animeskip", value.trim());
        inner.values.anime_skip_client_id = value.clone();
        self.storage().save_string("animeskip_client_id", Some(&value));
        self.publish(&inner);
    }

    pub fn set_intro_db_api_key(&self, value: String) {
        let mut inner = self.loaded();
        if inner.values.intro_db_api_key == value {
            return;
        }
        self.record_local_edit("introdb", value.trim());
        inner.values.intro_db_api_key = value.clone();
        self.storage().save_string("introdb_api_key", Some(&value));
        self.publish(&inner);
    }

    pub fn set_auto_skip_segment_type_enabled(&self, segment_type: AutoSkipSegmentType, enabled: bool) {
        let mut inner = self.loaded();
        let mut updated = inner.values.auto_skip_segment_types.clone();
        if enabled {
            updated.insert(segment_type);
        } else {
            updated.remove(&segment_type);
        }
        if inner.values.auto_skip_segment_types == updated {
            return;
        }
        let stored: Vec<String> = AutoSkipSegmentType::ENTRIES
            .iter()
            .filter(|t| updated.contains(t))
            .map(|t| t.stored_value().to_string())
            .collect();
        inner.values.auto_skip_segment_types = updated;
        self.storage().save_string_set("auto_skip_segment_types", &stored);
        self.mark_integration_preferences_changed();
        self.publish(&inner);
    }

    pub fn set_external_player_enabled(&self, enabled: bool) {
        let mut inner = self.loaded();
        if enabled {
            let installed = ExternalPlayerPlatform::available_players();
            let player = match &inner.values.external_player_id {
                None => installed.first(),
                Some(id) => installed.iter().find(|p| &p.id == id),
            };
            let Some(player) = player.cloned() else { return };
            inner.values.external_player_id = Some(player.id.clone());
            self.storage().save_string("desktop_external_player_id", Some(&player.id));
            inner.values.external_player_app = Some(player);
        }
        if inner.values.external_player_enabled == enabled {
            self.publish(&inner);
            return;
        }
        inner.values.external_player_enabled = enabled;
        self.publish(&inner);
        self.storage().save_bool("desktop_external_player_enabled", enabled);
    }

    pub fn set_external_player_id(&self, player_id: Option<String>) {
        let mut inner = self.loaded();
        let normalized = player_id.filter(|id| !id.trim().is_empty());
        if inner.values.external_player_id == normalized {
            return;
        }
        inner.values.external_player_app = ExternalPlayerPlatform::available_players()
            .into_iter()
            .find(|p| Some(&p.id) == normalized.as_ref());
        inner.values.external_player_id = normalized.clone();
        self.publish(&inner);
        self.storage().save_string("desktop_external_player_id", normalized.as_deref());
    }

    pub fn set_external_player_forward_subtitles(&self, enabled: bool) {
        let mut inner = self.loaded();
        if inner.values.external_player_forward_subtitles == enabled {
            return;
        }
        inner.values.external_player_forward_subtitles = enabled;
        self.publish(&inner);
        self.storage().save_bool("external_player_forward_subtitles", enabled);
    }

    pub fn set_preferred_audio_language(&self, language: String) {
        let mut inner = self.loaded();
        let normalized = normalize_language_code(Some(&language)).unwrap_or_else(|| AudioLanguageOption::DEVICE.to_string());
        if inner.values.preferred_audio_language == normalized {
            return;
        }
        inner.values.preferred_audio_language = normalized.clone();
        self.publish(&inner);
        self.storage().save_string("preferred_audio_language", Some(&normalized));
    }

    pub fn set_secondary_preferred_audio_language(&self, language: Option<String>) {
        let mut inner = self.loaded();
        let normalized = normalize_language_code(language.as_deref());
        if inner.values.secondary_preferred_audio_language == normalized {
            return;
        }
        inner.values.secondary_preferred_audio_language = normalized.clone();
        self.publish(&inner);
        self.storage().save_string("secondary_preferred_audio_language", normalized.as_deref().filter(|v| !v.trim().is_empty()));
    }

    pub fn set_preferred_subtitle_language(&self, language: String) {
        let mut inner = self.loaded();
        let normalized = normalize_language_code(Some(&language)).unwrap_or_else(|| SubtitleLanguageOption::NONE.to_string());
        if inner.values.preferred_subtitle_language == normalized {
            return;
        }
        inner.values.preferred_subtitle_language = normalized.clone();
        self.clear_show_only_preferred_without_language(&mut inner);
        self.publish(&inner);
        self.storage().save_string("preferred_subtitle_language", Some(&normalized));
    }

    pub fn set_secondary_preferred_subtitle_language(&self, language: Option<String>) {
        let mut inner = self.loaded();
        let normalized = normalize_language_code(language.as_deref());
        if inner.values.secondary_preferred_subtitle_language == normalized {
            return;
        }
        inner.values.secondary_preferred_subtitle_language = normalized.clone();
        self.clear_show_only_preferred_without_language(&mut inner);
        self.publish(&inner);
        self.storage().save_string("secondary_preferred_subtitle_language", normalized.as_deref().filter(|v| !v.trim().is_empty()));
    }

    fn clear_show_only_preferred_without_language(&self, inner: &mut Inner) {
        if !inner.values.subtitle_style.show_only_preferred_languages {
            return;
        }
        if has_preferred_subtitle_language(
            &inner.values.preferred_subtitle_language,
            inner.values.secondary_preferred_subtitle_language.as_deref(),
        ) {
            return;
        }
        inner.values.subtitle_style.show_only_preferred_languages = false;
        self.storage().save_bool("subtitle_show_only_preferred_languages", false);
    }

    pub fn set_subtitle_style(&self, style: SubtitleStyleState) {
        let mut inner = self.loaded();
        self.apply_subtitle_style(&mut inner, style);
    }

    fn apply_subtitle_style(&self, inner: &mut Inner, style: SubtitleStyleState) {
        let normalized = with_clamped_values(style);
        if inner.values.subtitle_style == normalized {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.subtitle_style = normalized.clone();
        self.publish(inner);
        let store = self.storage();
        store.save_string("subtitle_text_color", Some(&normalized.text_color.to_storage_hex_string()));
        store.save_string("subtitle_background_color", Some(&normalized.background_color.to_storage_hex_string()));
        store.save_string("subtitle_appearance", Some(&normalized.appearance.encode()));
        store.save_string("subtitle_outline_color", Some(&normalized.outline_color.to_storage_hex_string()));
        store.save_bool("subtitle_outline_enabled", normalized.outline_enabled);
        store.save_int("subtitle_outline_width", normalized.outline_width);
        store.save_bool("subtitle_bold", normalized.bold);
        store.save_int("subtitle_font_size_sp", normalized.font_size_sp);
        store.save_int("subtitle_bottom_offset", normalized.bottom_offset);
        store.save_bool("subtitle_strip_sdh", normalized.strip_sdh);
        store.save_bool("subtitle_use_forced_subtitles", normalized.use_forced_subtitles);
        store.save_bool("subtitle_show_only_preferred_languages", normalized.show_only_preferred_languages);
    }

    pub fn set_ass_subtitle_style(&self, style: SubtitleStyleState) {
        let mut inner = self.loaded();
        let mut plain = inner.values.subtitle_style.clone();
        plain.strip_sdh = style.strip_sdh;
        plain.use_forced_subtitles = style.use_forced_subtitles;
        plain.show_only_preferred_languages = style.show_only_preferred_languages;
        self.apply_subtitle_style(&mut inner, plain);
        let normalized = with_clamped_values(style);
        if inner.values.ass_subtitle_style == normalized {
            return;
        }
        self.mark_integration_preferences_changed();
        inner.values.ass_subtitle_style = normalized.clone();
        self.publish(&inner);
        self.storage().save_string("subtitle_ass_style", Some(&encode_ass_style(&normalized)));
    }
}

fn with_clamped_values(mut style: SubtitleStyleState) -> SubtitleStyleState {
    style.font_size_sp =
        style.font_size_sp.clamp(*SUBTITLE_FONT_SIZE_RANGE_SP.start(), *SUBTITLE_FONT_SIZE_RANGE_SP.end());
    style.outline_width =
        style.outline_width.clamp(*SUBTITLE_OUTLINE_WIDTH_RANGE.start(), *SUBTITLE_OUTLINE_WIDTH_RANGE.end());
    style.bottom_offset = style.bottom_offset.clamp(0, 200);
    style.appearance = style.appearance.normalized();
    style
}
