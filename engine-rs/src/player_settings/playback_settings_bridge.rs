//! Port of desktop-bridge PlaybackSettingsBridge.kt. Methods: playbackSettings.snapshot, playbackSettings.set,
//! playbackSettings.chooseExternalPlayer, playbackSettings.setAutoSkipType, playbackSettings.saveSkipCredential,
//! playbackSettings.speechModel, p2p.*. Topics: "playbackSettings", "p2p" (its observer is the desktop runtime's).

use std::collections::{BTreeSet, HashSet};
use std::fmt::Display;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::app::App;
use crate::audiosync::AudioSamplingMode;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::debrid::{P2pCacheSize, P2pStreamingState, P2pTorrentProfile};
use crate::player_runtime::{
    AutoSkipSegmentType, NextEpisodeThresholdMode, MAX_STILL_WATCHING_EPISODE_THRESHOLD,
    MIN_STILL_WATCHING_EPISODE_THRESHOLD,
};
use crate::streams::{StreamAutoPlayMode, StreamAutoPlayPolicy, StreamAutoPlaySource};

use super::external_player_platform::ExternalPlayerPlatform;
use super::player_language_preferences::available_language_options;
use super::player_settings_repository::{
    stream_auto_play_timeout_values, SOURCE_FALLBACK_MAX_SOURCES_RANGE, SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE,
    SOURCE_STARTUP_TIMEOUT_SECONDS_STEP,
};
use super::subtitle_audio_models::{subtitle_color_from_storage, Color, SubtitleStyleState};

pub const TOPIC: &str = "playbackSettings";
pub const P2P_TOPIC: &str = "p2p";

const SEEKR_STORE: &str = "nuvio_player_settings";
const SEEKR_KEY: &str = "seekr_api_key";

const METHODS: [&str; 5] = [
    "playbackSettings.snapshot",
    "playbackSettings.set",
    "playbackSettings.setAutoSkipType",
    "playbackSettings.saveSkipCredential",
    "playbackSettings.speechModel",
];
const P2P_METHODS: [&str; 7] = [
    "p2p.snapshot",
    "p2p.setEnabled",
    "p2p.setUploadEnabled",
    "p2p.setHideStats",
    "p2p.setTorrentProfile",
    "p2p.setCacheSize",
    "p2p.clearCache",
];
const CHOOSE_EXTERNAL_PLAYER: &str = "playbackSettings.chooseExternalPlayer";

fn error(code: &str, message: impl Into<String>) -> BridgeError {
    BridgeError::new(code, message)
}

fn argument(message: impl Into<String>) -> BridgeError {
    error("INVALID_ARGUMENT", message)
}

fn invalid(key: &str) -> BridgeError {
    argument(format!("Invalid value for {key}"))
}

/// Kotlin `jsonPrimitive.contentOrNull`.
fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn as_string(value: &Value, key: &str) -> Result<String, BridgeError> {
    content(value).ok_or_else(|| argument(format!("{key} must be a string")))
}

fn as_nullable_string(value: &Value, key: &str) -> Result<Option<String>, BridgeError> {
    if value.is_null() {
        Ok(None)
    } else {
        as_string(value, key).map(Some)
    }
}

fn boolean(value: &Value) -> Option<bool> {
    content(value).and_then(|c| c.parse().ok())
}

fn as_bool(value: &Value, key: &str) -> Result<bool, BridgeError> {
    boolean(value).ok_or_else(|| argument(format!("{key} must be a boolean")))
}

fn as_int(value: &Value, key: &str) -> Result<i32, BridgeError> {
    content(value).and_then(|c| c.parse().ok()).ok_or_else(|| argument(format!("{key} must be an integer")))
}

fn as_float(value: &Value, key: &str) -> Result<f32, BridgeError> {
    content(value)
        .and_then(|c| c.parse::<f64>().ok())
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .ok_or_else(|| argument(format!("{key} must be a finite number")))
}

fn as_string_set(value: &Value, key: &str) -> Result<BTreeSet<String>, BridgeError> {
    value
        .as_array()
        .ok_or_else(|| argument(format!("{key} must be an array of strings")))?
        .iter()
        .map(|v| as_string(v, key))
        .collect()
}

fn required_string(params: &Params, key: &str) -> Result<String, BridgeError> {
    let value = params.0.get(key).ok_or_else(|| argument(format!("{key} is required")))?;
    as_string(value, key)
}

fn required_bool(params: &Params, key: &str) -> Result<bool, BridgeError> {
    params.0.get(key).and_then(boolean).ok_or_else(|| argument(format!("{key} must be a boolean")))
}

/// Case-insensitive `enumValues` lookup by name.
fn enum_value<T: Copy, N: Display>(
    type_name: &str,
    value: &str,
    entries: &[(N, T)],
) -> Result<T, BridgeError> {
    entries
        .iter()
        .find(|(name, _)| name.to_string().eq_ignore_ascii_case(value))
        .map(|(_, entry)| *entry)
        .ok_or_else(|| argument(format!("Unknown {type_name}: {value}")))
}

fn threshold_mode_name(mode: NextEpisodeThresholdMode) -> &'static str {
    match mode {
        NextEpisodeThresholdMode::Percentage => "PERCENTAGE",
        NextEpisodeThresholdMode::MinutesBeforeEnd => "MINUTES_BEFORE_END",
    }
}

fn segment_type_name(segment: AutoSkipSegmentType) -> &'static str {
    match segment {
        AutoSkipSegmentType::Intro => "INTRO",
        AutoSkipSegmentType::Recap => "RECAP",
        AutoSkipSegmentType::Outro => "OUTRO",
        AutoSkipSegmentType::MovieCredits => "MOVIE_CREDITS",
    }
}

fn seekr_api_key_configured(app: &Arc<App>) -> bool {
    app.core.storage.store(SEEKR_STORE).get_string(SEEKR_KEY).is_some_and(|k| !k.is_empty())
}

/// A blank value removes the key. False for something that cannot be a key.
fn set_seekr_api_key(app: &Arc<App>, value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.len() > 256 || trimmed.chars().any(|c| !('!'..='~').contains(&c)) {
        return false;
    }
    let stored = Some(trimmed).filter(|v| !v.is_empty());
    app.core.storage.store(SEEKR_STORE).put_string(SEEKR_KEY, stored);
    true
}

fn audio_sync_snapshot(app: &Arc<App>) -> Value {
    app.audiosync.ensure_audio_sync_initialized();
    let model = app.audiosync.subtitle_sync_status.speech_model.value();
    let settings = &app.audiosync.audio_sync_settings;
    json!({
        "enabled": settings.fallback_enabled.value(),
        // The desktop sync always samples ahead, so a stored "off" counts as low.
        "samplingMode": if settings.sampling_mode.value() == AudioSamplingMode::High { "HIGH" } else { "LOW" },
        "model": {
            "supported": model.supported,
            "sizeMb": model.size_mb,
            "downloaded": model.downloaded,
            "downloading": model.downloading,
            "percent": (model.progress * 100.0) as i32,
            "failed": model.error.is_some(),
        },
    })
}

fn style_json(style: &SubtitleStyleState) -> Value {
    json!({
        "textColor": style.text_color.to_storage_hex_string(),
        "backgroundColor": style.background_color.to_storage_hex_string(),
        "outlineColor": style.outline_color.to_storage_hex_string(),
        "outlineEnabled": style.outline_enabled,
        "outlineWidth": style.outline_width,
        "bold": style.bold,
        "fontSizeSp": style.font_size_sp,
        "bottomOffset": style.bottom_offset,
        "stripSdh": style.strip_sdh,
        "useForcedSubtitles": style.use_forced_subtitles,
        "showOnlyPreferredLanguages": style.show_only_preferred_languages,
        "fontId": style.appearance.font_id,
        "backgroundRadius": style.appearance.background_radius,
        "shadowEnabled": style.appearance.shadow_enabled,
        "shadowOpacity": style.appearance.shadow_opacity,
        "shadowSize": style.appearance.shadow_size,
    })
}

/// Kotlin `PlaybackSettingsBridge.snapshot()`.
pub fn snapshot(app: &Arc<App>) -> Value {
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    let state = repository.ui_state.value();
    let auto_sync = &app.subsync_load.auto_sync_preferences_repository;
    auto_sync.ensure_loaded();

    let mut out = Map::new();
    macro_rules! put {
        ($key:literal, $value:expr) => {
            out.insert($key.to_string(), json!($value));
        };
    }
    put!("chaptersEnabled", state.android_exo_chapters_enabled);
    put!("chapterTitleEnabled", state.chapter_title_enabled);
    put!("rememberAudioDelayPerDevice", state.remember_audio_delay_per_device);
    put!("streamAutoPlayFallbackOnFailure", state.stream_auto_play_fallback_on_failure);
    put!("streamAutoPlayFallbackMaxSources", state.stream_auto_play_fallback_max_sources);
    put!("streamAutoPlayFallbackStartupTimeoutSeconds", state.stream_auto_play_fallback_startup_timeout_seconds);
    put!("audioSync", audio_sync_snapshot(app));
    put!("subtitleAutoSync", json!({
        "enabled": auto_sync.preferred_subtitle_auto_sync_on_start.value(),
        "aggressiveMode": auto_sync.aggressive_mode.value(),
        "toleranceMs": auto_sync.sync_tolerance_ms.value(),
    }));
    put!("showLoadingOverlay", state.show_loading_overlay);
    put!("showPlayerLoadingStatus", state.show_player_loading_status);
    put!("pauseOverlayEnabled", state.pause_overlay_enabled);
    put!("seekPreviewEnabled", state.seek_preview_enabled);
    // Only whether a key is saved: the key itself never goes back to the screen.
    put!("seekrApiKeyConfigured", seekr_api_key_configured(app));
    put!("showParentalGuide", state.show_parental_guide);
    put!("preferredAudioLanguage", state.preferred_audio_language);
    put!("availableLanguages", available_language_options().into_iter().map(|o| o.code).collect::<Vec<_>>());
    put!("secondaryPreferredAudioLanguage", state.secondary_preferred_audio_language);
    put!("preferredSubtitleLanguage", state.preferred_subtitle_language);
    put!("secondaryPreferredSubtitleLanguage", state.secondary_preferred_subtitle_language);
    put!("subtitleStyle", style_json(&state.subtitle_style));
    put!("streamReuseLastLinkEnabled", state.stream_reuse_last_link_enabled);
    put!("streamReuseLastLinkCacheHours", state.stream_reuse_last_link_cache_hours);
    put!("streamAutoPlayMode", format!("{:?}", state.stream_auto_play_mode));
    put!("streamAutoPlaySource", format!("{:?}", state.stream_auto_play_source));
    put!("streamAutoPlaySelectedAddons", state.stream_auto_play_selected_addons);
    put!("streamAutoPlaySelectedPlugins", state.stream_auto_play_selected_plugins);
    put!("streamAutoPlayRegex", state.stream_auto_play_regex);
    put!(
        "streamAutoPlayRegexUsable",
        StreamAutoPlayPolicy::is_regex_selection_configured(&state.stream_auto_play_regex)
    );
    put!("streamAutoPlayTimeoutSeconds", state.stream_auto_play_timeout_seconds);
    put!("decoderPriority", state.decoder_priority);
    put!("holdToSpeedEnabled", state.hold_to_speed_enabled);
    put!("holdToSpeedValue", state.hold_to_speed_value);
    put!("skipIntroEnabled", state.skip_intro_enabled);
    let mut segments: Vec<&str> = state.auto_skip_segment_types.iter().map(|s| segment_type_name(*s)).collect();
    segments.sort_unstable();
    put!("autoSkipSegmentTypes", segments);
    put!("animeSkipEnabled", state.anime_skip_enabled);
    // These two editable fields mirror the Kotlin settings rows/dialogs.
    put!("animeSkipClientId", state.anime_skip_client_id);
    put!("introDbApiKey", state.intro_db_api_key);
    put!("introSubmitEnabled", state.intro_submit_enabled);
    put!("streamAutoPlayNextEpisodeEnabled", state.stream_auto_play_next_episode_enabled);
    put!("streamAutoPlayNextEpisodeFallbackEnabled", state.stream_auto_play_next_episode_fallback_enabled);
    put!("stillWatchingEnabled", state.still_watching_enabled);
    put!("stillWatchingEpisodeThreshold", state.still_watching_episode_threshold);
    put!("streamAutoPlayPreferBingeGroup", state.stream_auto_play_prefer_binge_group);
    put!("streamAutoPlayReuseBingeGroup", state.stream_auto_play_reuse_binge_group);
    put!("nextEpisodeThresholdMode", threshold_mode_name(state.next_episode_threshold_mode));
    put!("nextEpisodeThresholdPercent", state.next_episode_threshold_percent);
    put!("nextEpisodeThresholdMinutesBeforeEnd", state.next_episode_threshold_minutes_before_end);
    put!("preloadNextEpisodeSources", state.preload_next_episode_sources);
    put!("useLibass", state.use_libass);
    put!("externalPlayerSupported", true);
    put!("externalPlayerEnabled", state.external_player_enabled);
    put!("externalPlayerForwardSubtitles", state.external_player_forward_subtitles);
    put!("externalPlayerId", state.external_player_id);
    let players: Vec<Value> = ExternalPlayerPlatform::available_players()
        .into_iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "supportsPlaybackOptions": p.supports_playback_options() }))
        .collect();
    put!("externalPlayers", players);
    Value::Object(out)
}

fn p2p_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.debrid.p2p_settings_repository;
    repository.ensure_loaded();
    let preferences = repository.ui_state.value();
    let cache = app.debrid.p2p_streaming_engine.cache_state.value();
    let stream = match app.debrid.p2p_streaming_engine.state.value() {
        P2pStreamingState::Idle => json!({ "state": "idle" }),
        P2pStreamingState::Connecting { phase, download_speed, upload_speed, peers, seeds } => json!({
            "state": "connecting", "phase": phase, "downloadSpeed": download_speed,
            "uploadSpeed": upload_speed, "peers": peers, "seeds": seeds,
        }),
        P2pStreamingState::Streaming {
            download_speed, upload_speed, peers, seeds, buffer_progress, total_progress, ..
        } => json!({
            "state": "streaming", "downloadSpeed": download_speed, "uploadSpeed": upload_speed, "peers": peers,
            "seeds": seeds, "bufferProgress": buffer_progress, "totalProgress": total_progress,
        }),
        P2pStreamingState::Error { message } => json!({ "state": "error", "errorMessage": message }),
    };
    json!({
        "available": repository.is_visible(),
        "enabled": preferences.p2p_enabled,
        "enableUpload": preferences.enable_upload,
        "hideTorrentStats": preferences.hide_torrent_stats,
        "torrentProfile": format!("{:?}", preferences.torrent_profile),
        "cacheSize": format!("{:?}", preferences.cache_size),
        "cache": {
            "usedBytes": cache.used_bytes,
            "protectedBytes": cache.protected_bytes,
            "isClearing": cache.is_clearing,
            "hasMeasurement": cache.has_measurement,
        },
        "stream": stream,
    })
}

fn parse_subtitle_style(app: &Arc<App>, object: &Map<String, Value>) -> Result<SubtitleStyleState, BridgeError> {
    let defaults = app.player_settings.player_settings_repository.ui_state.value().subtitle_style;
    let color = |key: &str, fallback: Color| -> Result<Color, BridgeError> {
        let Some(element) = object.get(key) else { return Ok(fallback) };
        subtitle_color_from_storage(Some(&as_string(element, key)?))
            .ok_or_else(|| argument(format!("{key} must be a hexadecimal color")))
    };
    let flag = |key: &str, fallback: bool| object.get(key).map_or(Ok(fallback), |v| as_bool(v, key));
    let int = |key: &str, fallback: i32| object.get(key).map_or(Ok(fallback), |v| as_int(v, key));
    let font_size = int("fontSizeSp", defaults.font_size_sp)?;
    let outline_width = int("outlineWidth", defaults.outline_width)?;
    let bottom_offset = int("bottomOffset", defaults.bottom_offset)?;
    if !(6..=40).contains(&font_size) || !(1..=5).contains(&outline_width) || !(0..=200).contains(&bottom_offset) {
        return Err(argument("Subtitle style values are out of range"));
    }
    let font_id = match object.get("fontId") {
        Some(v) => as_string(v, "fontId")?,
        None => defaults.appearance.font_id.clone(),
    };
    let radius = int("backgroundRadius", defaults.appearance.background_radius)?;
    let opacity = int("shadowOpacity", defaults.appearance.shadow_opacity)?;
    let size = int("shadowSize", defaults.appearance.shadow_size)?;
    if !["default", "sans", "serif", "mono"].contains(&font_id.as_str()) && font_id != defaults.appearance.font_id {
        return Err(invalid("fontId"));
    }
    if !(0..=24).contains(&radius) || !(0..=100).contains(&opacity) || !(1..=8).contains(&size) {
        return Err(invalid("appearance"));
    }
    let mut style = defaults.clone();
    style.appearance.font_id = font_id;
    style.appearance.background_radius = radius;
    style.appearance.shadow_enabled = flag("shadowEnabled", defaults.appearance.shadow_enabled)?;
    style.appearance.shadow_opacity = opacity;
    style.appearance.shadow_size = size;
    style.text_color = color("textColor", defaults.text_color)?;
    style.background_color = color("backgroundColor", defaults.background_color)?;
    style.outline_color = color("outlineColor", defaults.outline_color)?;
    style.outline_enabled = flag("outlineEnabled", defaults.outline_enabled)?;
    style.outline_width = outline_width;
    style.bold = flag("bold", defaults.bold)?;
    style.font_size_sp = font_size;
    style.bottom_offset = bottom_offset;
    style.strip_sdh = flag("stripSdh", defaults.strip_sdh)?;
    style.use_forced_subtitles = flag("useForcedSubtitles", defaults.use_forced_subtitles)?;
    style.show_only_preferred_languages =
        flag("showOnlyPreferredLanguages", defaults.show_only_preferred_languages)?;
    Ok(style)
}

fn set(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    let key = required_string(params, "key")?;
    let key = key.as_str();
    let value = params.0.get("value").ok_or_else(|| argument("value is required"))?;
    let before = repository.ui_state.value();
    let auto_sync = &app.subsync_load.auto_sync_preferences_repository;
    let flag = || as_bool(value, key);
    let int = || as_int(value, key);
    let float = || as_float(value, key);
    let text = || as_string(value, key);
    match key {
        "chaptersEnabled" => repository.set_android_exo_chapters_enabled(flag()?),
        "chapterTitleEnabled" => repository.set_chapter_title_enabled(flag()?),
        "rememberAudioDelayPerDevice" => repository.set_remember_audio_delay_per_device(flag()?),
        "streamAutoPlayFallbackOnFailure" => repository.set_stream_auto_play_fallback_on_failure(flag()?),
        "streamAutoPlayFallbackMaxSources" => {
            let count = int()?;
            if !SOURCE_FALLBACK_MAX_SOURCES_RANGE.contains(&count) {
                return Err(invalid(key));
            }
            repository.set_stream_auto_play_fallback_max_sources(count);
        }
        "streamAutoPlayFallbackStartupTimeoutSeconds" => {
            let seconds = int()?;
            if !SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE.contains(&seconds)
                || seconds % SOURCE_STARTUP_TIMEOUT_SECONDS_STEP != 0
            {
                return Err(invalid(key));
            }
            repository.set_stream_auto_play_fallback_startup_timeout_seconds(seconds);
        }
        "subtitleAutoSyncEnabled" => auto_sync.set_preferred_subtitle_auto_sync_on_start(flag()?),
        "subtitleAutoSyncAggressiveMode" => auto_sync.set_aggressive_mode(flag()?),
        "subtitleAutoSyncToleranceMs" => {
            let tolerance = int()?;
            if !auto_sync.sync_tolerance_options_ms().contains(&tolerance) {
                return Err(invalid(key));
            }
            auto_sync.set_sync_tolerance_ms(tolerance);
        }
        "audioSyncEnabled" => {
            app.audiosync.ensure_audio_sync_initialized();
            app.audiosync.audio_sync_settings.set_fallback_enabled(flag()?);
        }
        "audioSyncSamplingMode" => {
            let mode = match text()?.as_str() {
                "LOW" => AudioSamplingMode::Low,
                "HIGH" => AudioSamplingMode::High,
                _ => return Err(invalid(key)),
            };
            app.audiosync.ensure_audio_sync_initialized();
            app.audiosync.audio_sync_settings.set_sampling_mode(mode);
        }
        "showLoadingOverlay" => repository.set_show_loading_overlay(flag()?),
        "showPlayerLoadingStatus" => repository.set_show_player_loading_status(flag()?),
        "pauseOverlayEnabled" => repository.set_pause_overlay_enabled(flag()?),
        "seekPreviewEnabled" => repository.set_seek_preview_enabled(flag()?),
        "seekrApiKey" => {
            if !set_seekr_api_key(app, &text()?) {
                return Err(invalid(key));
            }
        }
        "showParentalGuide" => repository.set_show_parental_guide(flag()?),
        "preferredAudioLanguage" => repository.set_preferred_audio_language(text()?),
        "secondaryPreferredAudioLanguage" => {
            repository.set_secondary_preferred_audio_language(as_nullable_string(value, key)?)
        }
        "preferredSubtitleLanguage" => repository.set_preferred_subtitle_language(text()?),
        "secondaryPreferredSubtitleLanguage" => {
            repository.set_secondary_preferred_subtitle_language(as_nullable_string(value, key)?)
        }
        "subtitleStyle" => {
            let object = value.as_object().ok_or_else(|| invalid(key))?;
            let style = parse_subtitle_style(app, object)?;
            repository.set_subtitle_style(style);
        }
        "streamReuseLastLinkEnabled" => repository.set_stream_reuse_last_link_enabled(flag()?),
        "streamReuseLastLinkCacheHours" => {
            let hours = int()?;
            if ![1, 2, 3, 6, 12, 24, 48, 72, 168].contains(&hours) {
                return Err(invalid(key));
            }
            repository.set_stream_reuse_last_link_cache_hours(hours);
        }
        "streamAutoPlayMode" => {
            use StreamAutoPlayMode::*;
            let entries = [("MANUAL", MANUAL), ("FIRST_STREAM", FIRST_STREAM), ("REGEX_MATCH", REGEX_MATCH)];
            repository.set_stream_auto_play_mode(enum_value("StreamAutoPlayMode", &text()?, &entries)?);
        }
        "streamAutoPlaySource" => {
            use StreamAutoPlaySource::*;
            let entries = [
                ("ALL_SOURCES", ALL_SOURCES),
                ("INSTALLED_ADDONS_ONLY", INSTALLED_ADDONS_ONLY),
                ("ENABLED_PLUGINS_ONLY", ENABLED_PLUGINS_ONLY),
            ];
            repository.set_stream_auto_play_source(enum_value("StreamAutoPlaySource", &text()?, &entries)?);
        }
        "streamAutoPlaySelectedAddons" => {
            let selected = as_string_set(value, key)?;
            let addons = app.content.addon_repository.ui_state.value().addons;
            // Only new picks must be active; earlier picks since turned off or removed must not block a change.
            let current = repository.ui_state.value().stream_auto_play_selected_addons;
            let active: HashSet<String> = addons.iter().filter(|a| a.is_active()).map(|a| a.display_title()).collect();
            if selected.difference(&current).any(|name| !active.contains(name)) {
                return Err(argument("Selected add-ons must be installed and active"));
            }
            let installed: HashSet<String> = addons.iter().map(|a| a.display_title()).collect();
            repository.set_stream_auto_play_selected_addons(
                selected.into_iter().filter(|name| installed.contains(name)).collect(),
            );
        }
        "streamAutoPlaySelectedPlugins" => {
            let selected = as_string_set(value, key)?;
            let scrapers = app.streams.plugin_repository.ui_state.value().scrapers;
            let current = repository.ui_state.value().stream_auto_play_selected_plugins;
            let enabled: HashSet<&str> = scrapers.iter().filter(|s| s.enabled).map(|s| s.name.as_str()).collect();
            if selected.difference(&current).any(|name| !enabled.contains(name.as_str())) {
                return Err(argument("Selected plugins must be installed and enabled"));
            }
            let installed: HashSet<&str> = scrapers.iter().map(|s| s.name.as_str()).collect();
            repository.set_stream_auto_play_selected_plugins(
                selected.into_iter().filter(|name| installed.contains(name.as_str())).collect(),
            );
        }
        "streamAutoPlayRegex" => repository.set_stream_auto_play_regex(text()?),
        "streamAutoPlayTimeoutSeconds" => {
            let timeout = int()?;
            if !stream_auto_play_timeout_values().contains(&timeout) {
                return Err(argument("Unsupported stream timeout"));
            }
            repository.set_stream_auto_play_timeout_seconds(timeout);
        }
        "decoderPriority" => {
            let priority = int()?;
            if !(0..=2).contains(&priority) {
                return Err(invalid(key));
            }
            repository.set_decoder_priority(priority);
        }
        "holdToSpeedEnabled" => repository.set_hold_to_speed_enabled(flag()?),
        "holdToSpeedValue" => {
            let speed = float()?;
            if !(1.0..=4.0).contains(&speed) || (speed * 4.0) % 1.0 != 0.0 {
                return Err(invalid(key));
            }
            repository.set_hold_to_speed_value(speed);
        }
        "skipIntroEnabled" => repository.set_skip_intro_enabled(flag()?),
        "animeSkipEnabled" => repository.set_anime_skip_enabled(flag()?),
        "introSubmitEnabled" => repository.set_intro_submit_enabled(flag()?),
        "streamAutoPlayNextEpisodeEnabled" => repository.set_stream_auto_play_next_episode_enabled(flag()?),
        "streamAutoPlayNextEpisodeFallbackEnabled" => {
            repository.set_stream_auto_play_next_episode_fallback_enabled(flag()?)
        }
        "stillWatchingEnabled" => repository.set_still_watching_enabled(flag()?),
        "stillWatchingEpisodeThreshold" => {
            let threshold = int()?;
            if !(MIN_STILL_WATCHING_EPISODE_THRESHOLD..=MAX_STILL_WATCHING_EPISODE_THRESHOLD).contains(&threshold) {
                return Err(invalid(key));
            }
            repository.set_still_watching_episode_threshold(threshold);
        }
        "streamAutoPlayPreferBingeGroup" => repository.set_stream_auto_play_prefer_binge_group(flag()?),
        "streamAutoPlayReuseBingeGroup" => repository.set_stream_auto_play_reuse_binge_group(flag()?),
        "nextEpisodeThresholdMode" => {
            let entries = [
                ("PERCENTAGE", NextEpisodeThresholdMode::Percentage),
                ("MINUTES_BEFORE_END", NextEpisodeThresholdMode::MinutesBeforeEnd),
            ];
            repository.set_next_episode_threshold_mode(enum_value("NextEpisodeThresholdMode", &text()?, &entries)?);
        }
        "nextEpisodeThresholdPercent" => {
            let percent = float()?;
            if !(97.0..=100.0).contains(&percent) || ((percent - 97.0) * 2.0) % 1.0 != 0.0 {
                return Err(invalid(key));
            }
            repository.set_next_episode_threshold_percent(percent);
        }
        "nextEpisodeThresholdMinutesBeforeEnd" => {
            let minutes = float()?;
            if !(0.0..=3.5).contains(&minutes) || (minutes * 2.0) % 1.0 != 0.0 {
                return Err(invalid(key));
            }
            repository.set_next_episode_threshold_minutes_before_end(minutes);
        }
        "preloadNextEpisodeSources" => repository.set_preload_next_episode_sources(flag()?),
        "useLibass" => repository.set_use_libass(flag()?),
        "externalPlayerEnabled" => repository.set_external_player_enabled(flag()?),
        "externalPlayerForwardSubtitles" => repository.set_external_player_forward_subtitles(flag()?),
        "externalPlayerId" => {
            let id = text()?;
            if !ExternalPlayerPlatform::available_players().iter().any(|p| p.id == id) {
                return Err(invalid(key));
            }
            repository.set_external_player_id(Some(id));
        }
        _ => return Err(error("UNKNOWN_SETTING", format!("Unknown playback setting: {key}"))),
    }
    // Without this marker an edit made offline is overwritten by the older cloud copy.
    if repository.ui_state.value() != before {
        app.account.profile_settings_sync.mark_integration_preferences_changed();
    }
    Ok(snapshot(app))
}

async fn save_skip_credential(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    let value = required_string(params, "value")?.trim().to_string();
    match required_string(params, "key")?.as_str() {
        "animeSkipClientId" => repository.set_anime_skip_client_id(value),
        "introDbApiKey" => {
            let previous = repository.ui_state.value().intro_db_api_key;
            if !value.is_empty()
                && value != previous
                && !app.player_runtime.skip_intro_repository.verify_intro_db_api_key(&value).await
            {
                return Err(error("INVALID_API_KEY", "Invalid API Key or connection failed"));
            }
            repository.set_intro_db_api_key(value);
        }
        _ => return Err(argument("Unknown skip credential")),
    }
    Ok(snapshot(app))
}

async fn choose_external_player(app: &Arc<App>) -> BridgeResult {
    app.player_settings.player_settings_repository.ensure_loaded();
    // The file picker blocks until it is closed.
    let chosen = tokio::task::spawn_blocking(|| ExternalPlayerPlatform::choose_custom_player("Choose a video player"))
        .await
        .map_err(|e| BridgeError::failed(e.to_string()))?
        .map_err(BridgeError::failed)?;
    if let Some(player) = chosen {
        app.player_settings.player_settings_repository.set_external_player_id(Some(player.id));
    }
    Ok(snapshot(app))
}

fn speech_model(app: &Arc<App>, action: &str) -> BridgeResult {
    app.audiosync.ensure_audio_sync_initialized();
    let actions = app.audiosync.subtitle_sync_status.model_actions().ok_or_else(|| {
        error("CAPABILITY_UNAVAILABLE", "The speech model is unavailable on this computer")
    })?;
    match action {
        "download" => actions.download(),
        "cancel" => actions.cancel(),
        "delete" => actions.delete(),
        _ => return Err(argument("Unknown speech model action")),
    }
    Ok(snapshot(app))
}

async fn dispatch_p2p(app: &Arc<App>, method: &str, params: &Params) -> BridgeResult {
    let repository = &app.debrid.p2p_settings_repository;
    if !repository.is_visible() {
        return Err(error("CAPABILITY_UNAVAILABLE", "Peer-to-peer playback is unavailable in this app build"));
    }
    match method {
        "p2p.setEnabled" => {
            let enabled = required_bool(params, "enabled")?;
            if enabled && params.0.get("consentAccepted").and_then(boolean) != Some(true) {
                return Err(error(
                    "P2P_CONSENT_REQUIRED",
                    "Accept the peer-to-peer sharing notice before enabling torrent playback",
                ));
            }
            repository.set_p2p_enabled(enabled);
        }
        "p2p.setUploadEnabled" => repository.set_enable_upload(required_bool(params, "enabled")?),
        "p2p.setHideStats" => repository.set_hide_torrent_stats(required_bool(params, "enabled")?),
        "p2p.setTorrentProfile" => {
            use P2pTorrentProfile::*;
            let entries = [("SOFT", SOFT), ("BALANCED", BALANCED), ("FAST", FAST)];
            let profile = required_string(params, "profile")?;
            repository.set_torrent_profile(enum_value("P2pTorrentProfile", &profile, &entries)?);
        }
        "p2p.setCacheSize" => {
            use P2pCacheSize::*;
            let entries =
                [("MEMORY_ONLY", MEMORY_ONLY), ("NONE", NONE), ("GB_2", GB_2), ("GB_5", GB_5), ("GB_10", GB_10)];
            let size = required_string(params, "size")?;
            repository.set_cache_size(enum_value("P2pCacheSize", &size, &entries)?);
        }
        "p2p.clearCache" => {
            app.debrid
                .p2p_streaming_engine
                .clear_cache()
                .await
                .map_err(|e| error("P2P_CACHE_CLEAR_FAILED", e.to_string()))?;
        }
        _ => {}
    }
    Ok(p2p_snapshot(app))
}

/// Kotlin `PlaybackSettingsBridge.dispatch(method, params)`; `None` = not this bridge's method.
pub async fn dispatch(app: &Arc<App>, method: &str, params: Params) -> Option<BridgeResult> {
    Some(match method {
        "playbackSettings.snapshot" => {
            ExternalPlayerPlatform::rescan();
            Ok(snapshot(app))
        }
        "playbackSettings.set" => set(app, &params),
        CHOOSE_EXTERNAL_PLAYER => choose_external_player(app).await,
        "playbackSettings.setAutoSkipType" => (|| {
            let name = required_string(&params, "type")?;
            let entries = AutoSkipSegmentType::ENTRIES.map(|t| (segment_type_name(t), t));
            let segment = enum_value("AutoSkipSegmentType", &name, &entries)?;
            let enabled = required_bool(&params, "enabled")?;
            app.player_settings.player_settings_repository.set_auto_skip_segment_type_enabled(segment, enabled);
            Ok(snapshot(app))
        })(),
        "playbackSettings.saveSkipCredential" => save_skip_credential(app, &params).await,
        "playbackSettings.speechModel" => {
            required_string(&params, "action").and_then(|action| speech_model(app, &action))
        }
        _ if P2P_METHODS.contains(&method) => dispatch_p2p(app, method, &params).await,
        _ => return None,
    })
}

fn register_method(app: &Arc<App>, bridge: &Bridge, method: &'static str, options: MethodOptions) {
    let app = app.clone();
    bridge.register(method, options, move |params, _context| {
        let app = app.clone();
        async move {
            dispatch(&app, method, params)
                .await
                .unwrap_or_else(|| Err(BridgeError::failed(format!("Unknown method: {method}"))))
        }
    });
}

/// Re-sends the playback settings whenever `flow` changes.
macro_rules! observe {
    ($app:expr, $bridge:expr, $flow:expr) => {{
        let mut changes = $flow.subscribe();
        let app = $app.clone();
        let bridge = $bridge.clone();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                bridge.emit(TOPIC, snapshot(&app));
            }
        });
    }};
}

/// Registers the methods, the snapshots and the observers.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in METHODS {
        register_method(app, bridge, method, MethodOptions::SERIAL);
    }
    register_method(app, bridge, CHOOSE_EXTERNAL_PLAYER, MethodOptions::CONCURRENT);
    if !bridge.has_method("p2p.snapshot") {
        for method in P2P_METHODS {
            register_method(app, bridge, method, MethodOptions::SERIAL);
        }
        let p2p_app = app.clone();
        bridge.register_snapshot(P2P_TOPIC, move || {
            let app = p2p_app.clone();
            async move { Some(p2p_snapshot(&app)) }
        });
    }
    let snapshot_app = app.clone();
    bridge.register_snapshot(TOPIC, move || {
        let app = snapshot_app.clone();
        async move { Some(snapshot(&app)) }
    });

    observe!(app, bridge, app.player_settings.player_settings_repository.ui_state);
    let auto_sync = &app.subsync_load.auto_sync_preferences_repository;
    observe!(app, bridge, auto_sync.preferred_subtitle_auto_sync_on_start);
    observe!(app, bridge, auto_sync.aggressive_mode);
    observe!(app, bridge, auto_sync.sync_tolerance_ms);
    observe!(app, bridge, app.audiosync.audio_sync_settings.fallback_enabled);
    observe!(app, bridge, app.audiosync.audio_sync_settings.sampling_mode);
    // The model download reports often: only a visible change is sent.
    let mut model = app.audiosync.subtitle_sync_status.speech_model.subscribe();
    let (app, bridge) = (app.clone(), bridge.clone());
    tokio::spawn(async move {
        let visible = |m: &crate::audiosync::SpeechModelState| {
            (m.supported, m.size_mb, m.downloaded, m.downloading, (m.progress * 100.0) as i32, m.error.clone())
        };
        let mut last = visible(&model.borrow());
        while model.changed().await.is_ok() {
            let next = visible(&model.borrow_and_update());
            if next != last {
                last = next;
                bridge.emit(TOPIC, snapshot(&app));
            }
        }
    });
}
