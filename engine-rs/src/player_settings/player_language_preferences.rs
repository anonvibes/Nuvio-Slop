//! Port of PlayerLanguagePreferences(.desktop).kt.

use super::subtitle_audio_models::AudioTrack;

#[derive(Clone, Debug, PartialEq)]
pub struct LanguagePreferenceOption {
    pub code: String,
    /// English label (Kotlin `labelRes`).
    pub label: String,
}

pub struct AudioLanguageOption;
impl AudioLanguageOption {
    pub const DEFAULT: &'static str = "default";
    pub const DEVICE: &'static str = "device";
    pub const ORIGINAL: &'static str = "original";
}

pub struct SubtitleLanguageOption;
impl SubtitleLanguageOption {
    pub const NONE: &'static str = "none";
    pub const DEVICE: &'static str = "device";
    pub const FORCED: &'static str = "forced";
}

/// Kotlin `AvailableLanguageOptions`.
pub fn available_language_options() -> Vec<LanguagePreferenceOption> { todo!() }
pub fn normalize_language_code(language: Option<&str>) -> Option<String> { let _ = language; todo!() }
pub fn language_matches_preference(track_language: Option<&str>, target_language: &str) -> bool { let _ = (track_language, target_language); todo!() }
pub fn expand_audio_language_targets_for_mpv(targets: &[String]) -> Vec<String> { let _ = targets; todo!() }
pub fn language_label_for_code(code: Option<&str>) -> String { let _ = code; todo!() }
pub fn resolve_preferred_audio_language_targets(preferred_audio_language: &str, secondary_preferred_audio_language: Option<&str>, device_languages: &[String], content_original_language: Option<&str>) -> Vec<String> {
    let _ = (preferred_audio_language, secondary_preferred_audio_language, device_languages, content_original_language);
    todo!()
}
pub fn resolve_preferred_subtitle_language_targets(preferred_subtitle_language: &str, secondary_preferred_subtitle_language: Option<&str>, device_languages: &[String]) -> Vec<String> {
    let _ = (preferred_subtitle_language, secondary_preferred_subtitle_language, device_languages);
    todo!()
}
pub fn infer_forced_subtitle_track(label: Option<&str>, language: Option<&str>, track_id: Option<&str>, has_forced_selection_flag: bool) -> bool {
    let _ = (label, language, track_id, has_forced_selection_flag);
    todo!()
}
pub fn country_to_language_code(country: Option<&str>) -> Option<String> { let _ = country; todo!() }
pub fn resolve_content_language(language: Option<&str>, country: Option<&str>) -> Option<String> { let _ = (language, country); todo!() }

/// Kotlin `DeviceLanguagePreferences` (desktop actual).
pub struct DeviceLanguagePreferences;
impl DeviceLanguagePreferences {
    pub fn preferred_language_codes() -> Vec<String> { todo!() }
}

#[allow(dead_code)]
fn _uses(_: &AudioTrack) {}
