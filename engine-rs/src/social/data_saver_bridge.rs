//! Kotlin desktop-bridge features/DataSaverBridge.kt.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::library::{DataUsePreset, DownloadFilterConfig, StreamResolutionTier, StreamSourceType, SETTING_TIERS};

use super::data_saver::DataSaverPlaybackConfig;

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message.into())
}

fn content(params: &Params, key: &str) -> Option<String> {
    match params.0.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn str_param(params: &Params, key: &str) -> Result<String, BridgeError> {
    content(params, key).ok_or_else(|| invalid(format!("{key} is required")))
}

fn bool_param(params: &Params, key: &str) -> Result<bool, BridgeError> {
    match content(params, key) {
        Some(v) if v.eq_ignore_ascii_case("true") => Ok(true),
        Some(v) if v.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(invalid(format!("{key} must be a boolean"))),
    }
}

fn long_param(params: &Params, key: &str) -> Result<i64, BridgeError> {
    content(params, key).and_then(|v| v.parse().ok()).ok_or_else(|| invalid(format!("{key} must be a number")))
}

fn lower(value: impl std::fmt::Debug) -> String {
    format!("{value:?}").to_lowercase()
}

pub fn preset(value: &str) -> Result<DataUsePreset, BridgeError> {
    use DataUsePreset::*;
    [LOW, BALANCED, HIGH, CUSTOM]
        .into_iter()
        .find(|p| format!("{p:?}").eq_ignore_ascii_case(value))
        .ok_or_else(|| invalid("Unknown data use level"))
}

pub fn setting_tier(value: &str) -> Result<StreamResolutionTier, BridgeError> {
    SETTING_TIERS
        .into_iter()
        .find(|t| format!("{t:?}").eq_ignore_ascii_case(value))
        .ok_or_else(|| invalid("Unsupported resolution"))
}

pub fn positive_kbps(kbps: i64) -> Result<i32, BridgeError> {
    if kbps <= 0 {
        return Err(invalid("kbps must be positive"));
    }
    Ok(kbps.min(i32::MAX as i64) as i32)
}

fn source_type(value: &str) -> Result<StreamSourceType, BridgeError> {
    use StreamSourceType::*;
    [REMUX, BLURAY, WEBDL, WEBRIP, HDTV, DVD, CAM, UNKNOWN]
        .into_iter()
        .find(|t| format!("{t:?}").eq_ignore_ascii_case(value))
        .ok_or_else(|| invalid("Unknown source type"))
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in [
        "dataSaver.snapshot",
        "dataSaver.setEnabled",
        "dataSaver.setDataUse",
        "dataSaver.setTargetKbps",
        "dataSaver.setMaxResolution",
        "dataSaver.setSourceAllowed",
        "dataSaver.setMaxSizeBytes",
        "dataSaver.setShowUnknownSize",
        "dataSaver.reset",
    ] {
        let a = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx| {
            let app = a.clone();
            async move { dispatch(&app, method, &params) }
        });
    }
}

fn dispatch(app: &Arc<App>, method: &str, params: &Params) -> BridgeResult {
    let playback = &app.social.data_saver_playback_repository;
    let rules = &app.social.data_saver_settings_repository;
    match method {
        "dataSaver.snapshot" => {}
        "dataSaver.setEnabled" => playback.set_enabled(bool_param(params, "enabled")?),
        "dataSaver.setDataUse" => playback.set_data_use(preset(&str_param(params, "preset")?)?),
        "dataSaver.setTargetKbps" => playback.set_target_kbps(
            setting_tier(&str_param(params, "tier")?)?,
            positive_kbps(long_param(params, "kbps")?)?,
        ),
        "dataSaver.setMaxResolution" => rules.set_max_resolution(setting_tier(&str_param(params, "tier")?)?),
        "dataSaver.setSourceAllowed" => {
            rules.set_source_allowed(source_type(&str_param(params, "source")?)?, bool_param(params, "allowed")?)
        }
        "dataSaver.setMaxSizeBytes" => {
            let bytes = long_param(params, "bytes")?;
            if bytes <= 0 {
                return Err(invalid("bytes must be positive"));
            }
            rules.set_max_size_bytes(bytes);
        }
        "dataSaver.setShowUnknownSize" => rules.set_show_unknown_size_streams(bool_param(params, "enabled")?),
        "dataSaver.reset" => {
            rules.reset_to_defaults();
            playback.reset_targets();
        }
        _ => return Err(BridgeError::failed("Unknown method")),
    }
    Ok(snapshot(app))
}

pub fn snapshot(app: &Arc<App>) -> Value {
    let access = &app.social.data_saver_desktop_access;
    app.social.data_saver_playback_repository.ensure_loaded();
    app.social.data_saver_settings_repository.ensure_loaded();
    let playback = app.social.data_saver_playback_repository.snapshot();
    let rules = app.social.data_saver_settings_repository.snapshot();
    let tiers = access.setting_resolutions();
    let mut targets = Map::new();
    let mut choices = Map::new();
    for tier in tiers {
        targets.insert(lower(tier), json!(playback.target_for(*tier)));
        choices.insert(lower(tier), json!(access.bitrate_choices(*tier)));
    }
    let mut levels = Map::new();
    for level in DataUsePreset::LEVELS {
        levels.insert(
            lower(level),
            json!(level.scale(DataSaverPlaybackConfig::balanced_target_for(rules.max_resolution))),
        );
    }
    let mut sources: Vec<String> = rules.allowed_sources.iter().map(|s| lower(s)).collect();
    sources.sort();
    json!({
        "enabled": playback.enabled,
        "dataUse": lower(playback.data_use_preset()),
        "maxResolution": lower(rules.max_resolution),
        "resolutions": tiers.iter().map(|t| lower(t)).collect::<Vec<_>>(),
        "targetsKbps": targets,
        "levelKbps": levels,
        "choicesKbps": choices,
        "allowedSources": sources,
        "maxSizeBytes": rules.max_size_bytes,
        "minMaxSizeBytes": app.social.data_saver_settings_repository.min_max_size_bytes,
        "maxMaxSizeBytes": DownloadFilterConfig::MAX_MAX_SIZE_BYTES,
        "showUnknownSizeStreams": rules.show_unknown_size_streams,
    })
}

#[cfg(test)]
#[path = "data_saver_bridge_tests.rs"]
mod tests;
