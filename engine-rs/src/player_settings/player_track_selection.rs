//! Port of PlayerTrackSelection.kt and SubtitleSelectionModel.kt.

use crate::content::AddonResource;

use super::player_settings_repository::PlayerSettingsUiState;
use super::player_track_preference_storage::PersistedPlayerTrackPreference;
use super::subtitle_audio_models::{AddonSubtitle, AudioTrack, SubtitleFormatBadge, SubtitleTrack};

pub const SUBTITLE_OFF_LANGUAGE_KEY: &str = "__off__";
pub const SUBTITLE_UNKNOWN_LANGUAGE_KEY: &str = "__unknown__";

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLanguageItem { pub key: String, pub count: i32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleOptionsRailEmptyContent { None, Loading, NoSubtitles }

#[derive(Clone, Debug, PartialEq)]
pub enum SubtitleSelectionOption { BuiltIn(SubtitleTrack), Addon(AddonSubtitle) }
impl SubtitleSelectionOption {
    pub fn id(&self) -> String { todo!() }
}

/// Kotlin `SubtitleAutoSelectionPlan` (fields completed in stage 2).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleAutoSelectionPlan {
    pub targets: Vec<String>,
    pub wait_for_addons: bool,
}

pub fn build_addon_subtitle_fetch_key(type_: &str, video_id: &str, extras_key: Option<&str>) -> String { let _ = (type_, video_id, extras_key); todo!() }
pub fn is_compatible_subtitle_resource(resource: &AddonResource, type_: &str, video_id: &str) -> bool { let _ = (resource, type_, video_id); todo!() }
pub fn find_preferred_subtitle_track_index(tracks: &[SubtitleTrack], targets: &[String]) -> i32 { let _ = (tracks, targets); todo!() }
pub fn find_best_forced_subtitle_track_index(tracks: &[SubtitleTrack], targets: &[String]) -> i32 { let _ = (tracks, targets); todo!() }
pub fn subtitle_track_matches_language(track: &SubtitleTrack, target: &str) -> bool { let _ = (track, target); todo!() }
pub fn audio_track_matches_language(track: &AudioTrack, target: &str) -> bool { let _ = (track, target); todo!() }
pub fn selected_audio_language_target(track: &AudioTrack) -> Option<String> { let _ = track; todo!() }
pub fn addon_subtitle_is_forced(subtitle: &AddonSubtitle) -> bool { let _ = subtitle; todo!() }
pub fn addon_subtitle_matches_language(subtitle: &AddonSubtitle, target: &str) -> bool { let _ = (subtitle, target); todo!() }
pub fn filter_addon_subtitles_for_settings(subtitles: &[AddonSubtitle], settings: &PlayerSettingsUiState) -> Vec<AddonSubtitle> { let _ = (subtitles, settings); todo!() }
pub fn preferred_subtitle_targets_for_settings(settings: &PlayerSettingsUiState) -> Vec<String> { let _ = settings; todo!() }
pub fn find_preferred_audio_track_index(tracks: &[AudioTrack], targets: &[String]) -> i32 { let _ = (tracks, targets); todo!() }
pub fn find_persisted_audio_track_index(tracks: &[AudioTrack], preference: &PersistedPlayerTrackPreference) -> i32 { let _ = (tracks, preference); todo!() }
pub fn find_persisted_addon_subtitle<'a>(subtitles: &'a [AddonSubtitle], preference: &PersistedPlayerTrackPreference) -> Option<&'a AddonSubtitle> { let _ = (subtitles, preference); todo!() }
pub fn find_persisted_subtitle_track_index(tracks: &[SubtitleTrack], preference: &PersistedPlayerTrackPreference) -> i32 { let _ = (tracks, preference); todo!() }

/// Kotlin `AddonSubtitle.selectionKey` / `.formatBadge` / `matchesSelection`.
pub fn addon_selection_key(subtitle: &AddonSubtitle) -> String { let _ = subtitle; todo!() }
pub fn addon_format_badge(subtitle: &AddonSubtitle) -> Option<SubtitleFormatBadge> { let _ = subtitle; todo!() }
pub fn addon_matches_selection(subtitle: &AddonSubtitle, selected_id: Option<&str>) -> bool { let _ = (subtitle, selected_id); todo!() }
pub fn subtitle_tracks_structure_key(tracks: &[SubtitleTrack]) -> String { let _ = tracks; todo!() }
pub fn addon_subtitles_structure_key(subtitles: &[AddonSubtitle]) -> String { let _ = subtitles; todo!() }
pub fn subtitle_language_key(language: Option<&str>) -> String { let _ = language; todo!() }
