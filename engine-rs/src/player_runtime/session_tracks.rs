//! Track actions of the headless player runtime: PlayerScreenRuntimeUi.kt `handlePlayerControlsAction`
//! cases for audio and built-in subtitle choice, subtitle visibility and delay, with the preference writes of
//! PlayerScreenRuntimeTrackActions.kt (`updateTrackPreference`, `persistAudioPreference`,
//! `persistInternalSubtitlePreference`) and PlayerScreenRuntimeSubtitleActions.kt (`setSubtitleDelay`), plus the
//! saved subtitle delay restored when the player attaches.
//!
//! Not ported yet: add-on subtitles (`selectAddonSubtitle`, the subtitle language/option lists), subtitle
//! auto sync, subtitle style edits from the panel, audio delay, night mode and server-side tracks. Those
//! control events are logged and ignored.

use serde_json::json;

use crate::native::Track;
use crate::player_settings::{PersistedPlayerTrackPreference, PersistedSubtitleSelectionType};

use super::session::PlaybackSession;

/// Control events this file knows but does not act on yet.
const NOT_PORTED_TRACK_EVENTS: &[&str] = &[
    "selectAddonSubtitle",
    "subtitleAutoSyncCapture",
    "subtitleAutoSyncReload",
    "subtitleAutoSyncCue",
    "subtitleCustomStyleToggle",
    "subtitleFontSizeDelta",
    "subtitleOutlineToggle",
    "subtitleBoldToggle",
    "subtitleBottomOffsetDelta",
    "subtitleTextColor",
    "subtitleOutlineColor",
    "subtitleBackgroundColor",
    "subtitleBackgroundOpacity",
    "subtitleFontImport",
    "subtitleFontRemove",
    "audioDelayDelta",
    "audioDelayReset",
    "nightMode",
];

impl PlaybackSession {
    /// Returns true when `kind` was a track event (handled or deliberately ignored).
    pub(super) fn handle_track_control(&self, kind: &str, value: f64) -> bool {
        match kind {
            "selectAudioTrack" => self.select_audio_track_from_controls(value as i32),
            "selectBuiltInSubtitleTrack" => self.select_built_in_subtitle_track(value as i32),
            "subtitleVisibility" => {
                if let Some(player) = self.player() {
                    player.set_subtitle_visible(value != 0.0);
                }
            }
            "subtitleDelayDelta" => {
                let current = self.subtitle_delay_ms();
                self.set_subtitle_delay(current.saturating_add(value as i32));
            }
            "subtitleDelayReset" => self.set_subtitle_delay(0),
            _ if NOT_PORTED_TRACK_EVENTS.contains(&kind) => {
                crate::core::log::line("PlayerRuntime", &format!("control '{kind}' is not ported yet; ignored"));
            }
            _ => return false,
        }
        true
    }

    /// "selectAudioTrack": the page sends the track id; map it back to the logical index.
    fn select_audio_track_from_controls(&self, requested_id: i32) {
        let Some(player) = self.player() else { return };
        let tracks = player.audio_tracks();
        let requested = requested_id.to_string();
        let index = tracks
            .iter()
            .find(|t| t.id == requested)
            .or_else(|| tracks.iter().find(|t| t.index == requested_id))
            .map(|t| t.index)
            .unwrap_or(requested_id);
        self.persist_audio_preference(tracks.iter().find(|t| t.index == index));
        player.select_audio_track(index);
        self.push_controls_now();
    }

    /// "selectBuiltInSubtitleTrack": a negative index turns subtitles off.
    fn select_built_in_subtitle_track(&self, index: i32) {
        let Some(player) = self.player() else { return };
        let tracks = player.subtitle_tracks();
        self.persist_internal_subtitle_preference(tracks.iter().find(|t| t.index == index));
        // An add-on subtitle can only be active through paths not ported yet; clearing the external one is
        // harmless when none is loaded and matches the Kotlin `wasCustom` branch otherwise.
        player.clear_external_subtitle_and_select(index);
        self.refresh_subtitle_panel();
    }

    /// `updateTrackPreference`
    fn update_track_preference(&self, update: impl FnOnce(PersistedPlayerTrackPreference) -> PersistedPlayerTrackPreference) {
        let parent_meta_id = self.args.parent_meta_id.as_str();
        if parent_meta_id.trim().is_empty() {
            return;
        }
        let Some(app) = self.app() else { return };
        let storage = &app.player_settings.player_track_preference_storage;
        let current = storage.load(parent_meta_id).unwrap_or_default();
        storage.save(parent_meta_id, &update(current));
    }

    /// `persistAudioPreference`
    fn persist_audio_preference(&self, track: Option<&Track>) {
        let language = track.and_then(|t| t.language.clone());
        let name = track.map(|t| t.label.clone());
        let id = track.map(|t| t.id.clone());
        self.update_track_preference(move |current| PersistedPlayerTrackPreference {
            audio_language: language,
            audio_name: name,
            audio_track_id: id,
            ..current
        });
    }

    /// `persistInternalSubtitlePreference`
    fn persist_internal_subtitle_preference(&self, track: Option<&Track>) {
        let subtitle_type = if track.is_none() {
            PersistedSubtitleSelectionType::DISABLED
        } else {
            PersistedSubtitleSelectionType::INTERNAL
        };
        let language = track.and_then(|t| t.language.clone());
        let name = track.map(|t| t.label.clone());
        let id = track.map(|t| t.id.clone());
        let forced = track.map(|t| t.is_forced);
        self.update_track_preference(move |current| PersistedPlayerTrackPreference {
            subtitle_type: Some(subtitle_type.to_string()),
            subtitle_language: language,
            subtitle_name: name,
            subtitle_track_id: id,
            subtitle_is_forced: forced,
            addon_subtitle_id: None,
            addon_subtitle_url: None,
            addon_subtitle_item_id: None,
            addon_subtitle_addon_name: None,
            ..current
        });
    }

    fn subtitle_delay_ms(&self) -> i32 {
        self.control_scalar("subtitleDelayMs").and_then(|v| v.as_i64()).unwrap_or(0) as i32
    }

    /// `setSubtitleDelay` (the auto-sync cancel hook is not ported).
    fn set_subtitle_delay(&self, delay_ms: i32) {
        let clamped = delay_ms.clamp(crate::player_settings::SUBTITLE_DELAY_MIN_MS, crate::player_settings::SUBTITLE_DELAY_MAX_MS);
        self.set_control_scalar("subtitleDelayMs", json!(clamped as i64));
        if let Some(app) = self.app() {
            app.player_settings.player_track_preference_storage.save_subtitle_delay_ms(&self.args.video_id, clamped);
        }
        if let Some(player) = self.player() {
            player.set_subtitle_delay_ms(clamped);
        }
        self.push_controls_now();
    }

    /// `buildPlayerControlSubtitleSelection` for built-in tracks only (add-on subtitles and the auto-sync
    /// status are not ported; format badges are left empty).
    pub(super) fn refresh_subtitle_panel(&self) {
        use crate::player_settings as ps;
        let Some(player) = self.player() else { return };
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let tracks: Vec<ps::SubtitleTrack> = player
            .subtitle_tracks()
            .into_iter()
            .map(|t| ps::SubtitleTrack {
                index: t.index,
                id: t.id,
                label: t.label,
                language: t.language,
                is_selected: t.is_selected,
                is_forced: t.is_forced,
                format_badge: None,
            })
            .collect();
        let selected_index = tracks.iter().find(|t| t.is_selected).map(|t| t.index).unwrap_or(-1);
        let selected_language_key = ps::effective_subtitle_language_key(&tracks, selected_index, None, false);
        let selected_option_id = ps::effective_subtitle_option_id(&tracks, selected_index, None, false).unwrap_or_default();
        let preferred = ps::preferred_subtitle_targets_for_settings(&settings);
        let show_only_preferred = settings.subtitle_style.show_only_preferred_languages && !preferred.is_empty();
        let items = ps::build_subtitle_language_items(&tracks, &[], &preferred, show_only_preferred, &selected_language_key);
        let languages: Vec<serde_json::Value> = items
            .iter()
            .map(|item| {
                let label = if item.key == ps::SUBTITLE_OFF_LANGUAGE_KEY {
                    "None".to_string()
                } else if item.key == ps::SUBTITLE_UNKNOWN_LANGUAGE_KEY {
                    "Unknown".to_string()
                } else {
                    ps::language_label_for_code(Some(item.key.as_str()))
                };
                json!({ "key": item.key, "label": label, "count": item.count, "isSelected": item.key == selected_language_key })
            })
            .collect();
        let mut options: Vec<serde_json::Value> = Vec::new();
        for language in &items {
            let language_options = ps::build_subtitle_selection_options(&language.key, &tracks, &[]);
            let ordinals = ps::subtitle_option_ordinals(&language_options);
            for option in &language_options {
                let ps::SubtitleSelectionOption::BuiltIn(track) = option else { continue };
                let id = option.id();
                let base_title = match track.language.as_deref().filter(|l| !l.trim().is_empty()) {
                    Some(code) => ps::language_label_for_code(Some(code)),
                    None => ps::localized_track_display_name(Some(track.label.as_str()), None, track.index),
                };
                let title = match ordinals.get(&id) {
                    Some(n) => format!("{base_title} {n}"),
                    None => base_title,
                };
                options.push(json!({
                    "id": id,
                    "languageKey": language.key,
                    "kind": "builtIn",
                    "index": track.index,
                    "sourceLabel": "Built-in",
                    "title": title,
                    "metadata": if track.is_forced { "Forced" } else { "" },
                    "formatBadge": "",
                    "isSelected": id == selected_option_id,
                    "isAutoSynced": false,
                    "formatLabel": "",
                }));
            }
        }
        self.set_control_array("subtitleLanguageItems", json!(languages));
        self.set_control_array("subtitleOptionItems", json!(options));
        self.set_control_scalar("selectedSubtitleLanguageKey", json!(selected_language_key));
        self.set_control_scalar("selectedSubtitleOptionId", json!(selected_option_id));
        self.push_controls_now();
    }

    /// The saved subtitle delay for this video, applied once the player exists (PlayerScreenRuntimeState.kt
    /// initial `subtitleDelayMs` + the controller effect that applies it).
    pub(super) fn apply_startup_track_settings(&self) {
        let Some(app) = self.app() else { return };
        let saved = app.player_settings.player_track_preference_storage.load_subtitle_delay_ms(&self.args.video_id);
        let Some(delay) = saved.filter(|d| *d != 0) else { return };
        let clamped = delay.clamp(crate::player_settings::SUBTITLE_DELAY_MIN_MS, crate::player_settings::SUBTITLE_DELAY_MAX_MS);
        self.set_control_scalar("subtitleDelayMs", json!(clamped as i64));
        if let Some(player) = self.player() {
            player.set_subtitle_delay_ms(clamped);
        }
    }
}
