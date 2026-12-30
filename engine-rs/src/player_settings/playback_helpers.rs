//! Port of ClearKeyLavfOptions.kt, MpvErrorLog.kt, PlaybackErrorExplanations.kt, PlaybackBufferSettings.kt,
//! VodCacheSizing.kt, SubtitleStylePanel.kt (swatches).

use super::subtitle_audio_models::Color;

/// `clear_keys` is comma-separated "kid:key" pairs.
pub fn clear_key_lavf_options(clear_keys: &str) -> String {
    let pairs: Vec<&str> = clear_keys.split(',').collect();
    let keys = pairs.iter().map(|pair| pair.replace(':', "=")).collect::<Vec<_>>().join(":");
    let segment = format!("decryption_keys={}", keys.replace('=', "\\=").replace(':', "\\:"));
    let quoted = |value: &str| format!("%{}%{value}", value.len());
    let single = match pairs.as_slice() {
        [pair] => {
            let key = pair.split_once(':').map_or(*pair, |(_, key)| key);
            format!(",cenc_decryption_key={key},decryption_key={key}")
        }
        _ => String::new(),
    };
    format!(
        "cenc_decryption_keys={},decryption_keys={},seg_format_options={}{single}",
        quoted(&keys),
        quoted(&keys),
        quoted(&segment),
    )
}

/// MpvErrorLog.kt was already ported, working, in the native area (native/errors.rs); one copy, re-exported here.
pub use crate::native::errors::{mpv_http_status_code, remember_mpv_error_log, MpvErrorLog};
/// Kotlin `mpvNonHttpExplanationText` (English).
pub fn mpv_error_message(file_error: Option<&str>, log_line: Option<&str>) -> String {
    let file = file_error.map(|f| f.trim().to_lowercase()).unwrap_or_default();
    let log = log_line.map(str::to_lowercase).unwrap_or_default();
    let text = if file == "unrecognized file format"
        || file == "no audio or video data played"
        || log.contains("unrecognized file format")
    {
        "Source error: The stream source returned invalid or unplayable content. The link may have expired or the server returned an error page instead of video.\n\nTry a different source."
    } else if file == "audio output initialization failed"
        || file == "video output initialization failed"
        || file == "not supported"
        || log.contains("codec")
        || log.contains("decoder")
        || log.contains("hwdec")
    {
        "This stream uses a format your device may not support. Try a different source."
    } else {
        STREAM_UNAVAILABLE
    };
    text.to_string()
}

const STREAM_UNAVAILABLE: &str = "The stream server is currently unavailable. Try a different source.";
/// English text of Kotlin `httpStatusExplanation`.
pub fn http_status_explanation(code: i32) -> Option<&'static str> {
    match code {
        401 | 410 => Some("The stream link has expired. Try a different source."),
        404 => Some("The stream link has expired or been removed. Try a different source."),
        429 => Some("Too many requests to the stream source. Wait a moment and try again."),
        500..=599 => Some(STREAM_UNAVAILABLE),
        400..=499 => Some("The stream source is blocked or restricted. Try a different source."),
        _ => None,
    }
}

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

impl Default for PlaybackBufferSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            min_buffer_ms: 15_000,
            max_buffer_ms: 45_000,
            buffer_for_playback_ms: 5_000,
            buffer_for_playback_after_rebuffer_ms: 3_000,
            back_buffer_duration_ms: 10_000,
            target_buffer_size_mb: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum VodCacheSizeMode { Auto, Manual }

pub struct VodCacheSizing;

impl VodCacheSizing {
    pub const MIN_SIZE_MB: i32 = 100;
    pub const MAX_SIZE_MB: i32 = 65_536;
    pub const DEFAULT_SIZE_MB: i32 = 500;
}

pub fn subtitle_outline_color_swatches() -> Vec<Color> {
    vec![Color(0xFF00_0000), Color(0xFFFF_FFFF), Color(0xFF00_E5FF), Color(0xFFFF_5C5C)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_clear_key_also_sets_the_single_key_options() {
        assert_eq!(
            clear_key_lavf_options("ab:cd"),
            "cenc_decryption_keys=%5%ab=cd,decryption_keys=%5%ab=cd,seg_format_options=%22%decryption_keys=ab\\=cd,cenc_decryption_key=cd,decryption_key=cd"
        );
    }

    #[test]
    fn http_errors_are_explained() {
        assert!(http_status_explanation(403).is_some_and(|t| t.contains("blocked")));
        assert!(http_status_explanation(200).is_none());
    }
}
