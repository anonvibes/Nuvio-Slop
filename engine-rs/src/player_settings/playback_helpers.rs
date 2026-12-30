//! Port of ClearKeyLavfOptions.kt, MpvErrorLog.kt, PlaybackErrorExplanations.kt, PlaybackBufferSettings.kt,
//! VodCacheSizing.kt, SubtitleStylePanel.kt (swatches).

use super::subtitle_audio_models::Color;

pub fn clear_key_lavf_options(clear_keys: &str) -> String { let _ = clear_keys; todo!() }

/// MpvErrorLog.kt was already ported, working, in the native area (native/errors.rs); one copy, re-exported here.
pub use crate::native::errors::{mpv_http_status_code, remember_mpv_error_log, MpvErrorLog};
pub fn mpv_error_message(file_error: Option<&str>, log_line: Option<&str>) -> String { let _ = (file_error, log_line); todo!() }
/// English text of Kotlin `httpStatusExplanation`.
pub fn http_status_explanation(code: i32) -> Option<&'static str> { let _ = code; todo!() }

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackBufferSettings {
    pub enabled: bool,
    pub min_buffer_ms: i32,
    pub max_buffer_ms: i32,
    pub buffer_for_playback_ms: i32,
    pub buffer_for_playback_after_rebuffer_ms: i32,
    pub back_buffer_duration_ms: i32,
    pub target_buffer_size_mb: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum VodCacheSizeMode { Auto, Manual }

pub struct VodCacheSizing;

pub fn subtitle_outline_color_swatches() -> Vec<Color> { todo!() }
