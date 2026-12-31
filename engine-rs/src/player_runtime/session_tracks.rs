//! Audio and subtitle track selection of the headless player runtime: PlayerScreenRuntimeTrackActions.kt,
//! PlayerScreenRuntimeAudioPreferences.kt, the automatic parts of PlayerScreenRuntimeServerTracks.kt, the track
//! effects of PlayerScreenRuntimeEffects.kt and the track cases of `handlePlayerControlsAction`.
//! Audio delay and night mode have no desktop player method (Kotlin's defaults do nothing).

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::task::JoinHandle;

use crate::app::App;
use crate::native::PlayerEngineController;
use crate::player_settings as ps;
use crate::player_settings::{
    AddonSubtitle, AudioTrack, PersistedPlayerTrackPreference, PersistedSubtitleSelectionType, SubtitleStyleState,
    SubtitleTrack,
};
use crate::subsync_auto::AutoSyncPlayerController;

use super::session::PlaybackSession;

type Matching = ps::SubtitleLanguageMatching;

/// What playback waits for, paused, before it first starts (`startupAudioSelectionRequired` and
/// `startupSubtitleSelectionRequired` in PlayerScreenRuntimeUi.kt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StartupHold {
    pub(super) audio: bool,
    pub(super) subtitle: bool,
}

/// After loading, a choice that has not landed is no longer waited for (Kotlin: 10 tries, 300 ms apart).
const STARTUP_SELECTION_BUDGET: Duration = Duration::from_secs(3);
/// And nothing is waited for longer than this, whatever the player reports.
const STARTUP_HOLD_LIMIT: Duration = Duration::from_secs(30);

/// Per-source track state (the track fields of PlayerScreenRuntimeState.kt).
pub struct TrackState {
    audio_tracks: Vec<AudioTrack>,
    subtitle_tracks: Vec<SubtitleTrack>,
    selected_audio_index: i32,
    pub(super) selected_subtitle_index: i32,
    pub(super) selected_addon_id: Option<String>,
    pub(super) use_custom_subtitles: bool,
    preference_restore_applied: bool,
    preferred_audio_applied: bool,
    applied_audio_preferences: Option<(Vec<String>, Vec<AudioTrack>)>,
    user_explicit_audio: bool,
    preferred_subtitle_applied: bool,
    pub(super) user_explicit_subtitle: bool,
    has_scanned_text_tracks: bool,
    pub(super) applied_style: Option<SubtitleStyleState>,
    pub(super) fetched_subtitle_key: Option<String>,
    /// Subtitle cues for manual syncing (session_style.rs).
    pub(super) cues: super::session_style::CueState,
    pub(super) font_import_failed: bool,
    server_audio_preference_key: Option<String>,
    server_switch_job: Option<JoinHandle<()>>,
}

impl Default for TrackState {
    fn default() -> Self {
        Self {
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            selected_audio_index: -1,
            selected_subtitle_index: -1,
            selected_addon_id: None,
            use_custom_subtitles: false,
            preference_restore_applied: false,
            preferred_audio_applied: false,
            applied_audio_preferences: None,
            user_explicit_audio: false,
            preferred_subtitle_applied: false,
            user_explicit_subtitle: false,
            has_scanned_text_tracks: false,
            applied_style: None,
            fetched_subtitle_key: None,
            cues: Default::default(),
            font_import_failed: false,
            server_audio_preference_key: None,
            server_switch_job: None,
        }
    }
}

impl TrackState {
    /// The user turned subtitles off, so a stale "selected" flag of the player must not bring one back.
    fn explicitly_off(&self) -> bool {
        self.user_explicit_subtitle
            && self.selected_subtitle_index < 0
            && self.selected_addon_id.is_none()
            && !self.use_custom_subtitles
    }

    fn select_addon(&mut self, selection_key: String) {
        self.selected_addon_id = Some(selection_key);
        self.selected_subtitle_index = -1;
        self.use_custom_subtitles = true;
    }

    fn clear_selection(&mut self) {
        self.selected_subtitle_index = -1;
        self.selected_addon_id = None;
        self.use_custom_subtitles = false;
    }

    fn settled(&self) -> bool {
        self.preference_restore_applied && self.preferred_audio_applied && self.preferred_subtitle_applied
    }
}

impl PlaybackSession {
    /// Starts playback once the choices it was held for are made, or are not coming. Only once per source: a
    /// later re-selection never pauses again.
    fn release_startup_hold(&self, generation: u64, loaded_for: Option<Duration>, waited: Duration) {
        let Some(hold) = self.startup_hold() else { return };
        let chosen = {
            let t = self.tracks.lock();
            (!hold.audio || t.preferred_audio_applied) && (!hold.subtitle || t.preferred_subtitle_applied)
        };
        let given_up = loaded_for.is_some_and(|d| d >= STARTUP_SELECTION_BUDGET) || waited >= STARTUP_HOLD_LIMIT;
        if !(chosen || given_up) || self.generation() != generation {
            return;
        }
        self.end_startup_hold();
        // Not if something paused it in the meantime.
        if self.should_play_now() {
            if let Some(player) = self.player() {
                player.play();
            }
        }
    }

    /// `resetTrackSelectionState`
    pub(super) fn reset_track_state(&self) {
        let mut tracks = self.tracks.lock();
        let previous = std::mem::take(&mut *tracks);
        tracks.server_audio_preference_key = previous.server_audio_preference_key;
        tracks.server_switch_job = previous.server_switch_job;
    }

    /// The saved subtitle delay of this video (the player may still hold the previous one).
    pub(super) fn apply_startup_track_settings(&self) {
        let Some(app) = self.app() else { return };
        let video_id = self.playback_session().video_id;
        let saved = app.player_settings.player_track_preference_storage.load_subtitle_delay_ms(&video_id);
        let delay = saved.unwrap_or(0).clamp(ps::SUBTITLE_DELAY_MIN_MS, ps::SUBTITLE_DELAY_MAX_MS);
        self.set_control_scalar("subtitleDelayMs", json!(delay as i64));
        if let Some(player) = self.player() {
            player.set_subtitle_delay_ms(delay);
        }
        self.publish_subtitle_fonts();
        self.publish_subtitle_cues();
    }

    /// The effects that scan the tracks while a source starts, and keep the panel up to date afterwards.
    pub(super) fn start_track_selection(self: &Arc<Self>, generation: u64) {
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            let mut loaded_at: Option<Instant> = None;
            let mut last_scan = Instant::now();
            let mut forced_settled = false;
            let mut last_subtitles: (Vec<AddonSubtitle>, bool) = (Vec::new(), false);
            let mut last_language_key: Option<String> = None;
            let mut last_sync_state = None;
            let started = Instant::now();
            let mut ready_at: Option<Instant> = None;
            loop {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let Some(me) = weak.upgrade() else { return };
                if me.generation() != generation {
                    return;
                }
                let Some(app) = me.app() else { return };
                if !me.snapshot().is_loading {
                    ready_at.get_or_insert_with(Instant::now);
                }
                me.release_startup_hold(generation, ready_at.map(|at| at.elapsed()), started.elapsed());
                me.maybe_fetch_addon_subtitles(&app);

                let subtitles = (
                    me.addon_subtitles_merged(),
                    app.player_settings.subtitle_repository.is_loading.value(),
                );
                let subtitles_changed = subtitles != last_subtitles;
                if subtitles_changed {
                    last_subtitles = subtitles.clone();
                    me.publish_auto_sync_candidates();
                    // Add-ons can finish after the first scan settled on no subtitle: the automatic pick is
                    // tried again for auto sync while nothing is selected.
                    if !subtitles.1 && !subtitles.0.is_empty() && !me.snapshot().is_loading
                        && app.subsync_load.auto_sync_preferences_repository.preferred_subtitle_auto_sync_on_start.value()
                    {
                        let mut t = me.tracks.lock();
                        if !t.user_explicit_subtitle && t.selected_subtitle_index < 0 && t.selected_addon_id.is_none() {
                            t.preferred_subtitle_applied = false;
                        }
                    }
                }
                let sync_state = app.subsync_load.auto_sync_synced_subtitle.status.value();
                let sync_changed = sync_state != last_sync_state;
                last_sync_state = sync_state;

                let settings = app.player_settings.player_settings_repository.ui_state.value();
                let language_key = format!(
                    "{}|{}|{}",
                    settings.preferred_subtitle_language,
                    settings.secondary_preferred_subtitle_language.clone().unwrap_or_default(),
                    settings.subtitle_style.use_forced_subtitles
                );
                let language_changed = last_language_key.as_ref().is_some_and(|k| *k != language_key);
                last_language_key = Some(language_key);

                if me.snapshot().is_loading || me.snapshot().duration_ms <= 0 && loaded_at.is_none() {
                    if subtitles_changed || sync_changed {
                        me.refresh_subtitle_panel();
                    }
                    continue;
                }
                let since_load = loaded_at.get_or_insert_with(Instant::now).elapsed();
                if language_changed {
                    me.tracks.lock().preferred_subtitle_applied = false;
                }
                let (settled, explicit_subtitle) = {
                    let t = me.tracks.lock();
                    (t.settled(), t.user_explicit_subtitle)
                };
                // Embedded tracks may only show up after playback started.
                let discovery = since_load < Duration::from_secs(10)
                    && !explicit_subtitle
                    && last_scan.elapsed() >= Duration::from_millis(500);
                let retry = !forced_settled && !settled;
                let results_arrived = subtitles_changed && !subtitles.1 && !subtitles.0.is_empty() && !explicit_subtitle;
                if retry || discovery || results_arrived || language_changed || me.audio_tracks_need_refresh() {
                    last_scan = Instant::now();
                    me.refresh_tracks();
                } else if subtitles_changed || sync_changed {
                    me.apply_subtitle_style_to_player(false);
                    me.refresh_subtitle_panel();
                }
                // Past the retry budget a selection that may never land stops being waited for.
                if !forced_settled && since_load >= Duration::from_secs(3) {
                    forced_settled = true;
                    let mut t = me.tracks.lock();
                    t.preferred_audio_applied = true;
                    t.preferred_subtitle_applied = true;
                }
                me.refresh_server_tracks(&app);
                me.apply_preferred_server_audio_track(&app);
                me.release_startup_hold(generation, ready_at.map(|at| at.elapsed()), started.elapsed());
            }
        });
    }

    /// The selected audio track, built-in subtitle track and add-on subtitle (for the Stream info panel).
    pub(super) fn selected_track_summary(&self) -> (Option<AudioTrack>, Option<SubtitleTrack>, Option<AddonSubtitle>) {
        let (audio, subtitle, addon_key) = {
            let t = self.tracks.lock();
            let audio = t.audio_tracks.iter().find(|a| a.index == t.selected_audio_index).cloned();
            let subtitle = t
                .subtitle_tracks
                .iter()
                .find(|s| !t.use_custom_subtitles && s.index == t.selected_subtitle_index)
                .cloned();
            (audio, subtitle, t.selected_addon_id.clone().filter(|_| t.use_custom_subtitles))
        };
        let addon = addon_key.and_then(|key| {
            self.addon_subtitles_merged().into_iter().find(|s| ps::addon_matches_selection(s, Some(key.as_str())))
        });
        (audio, subtitle, addon)
    }

    /// `refreshAudioTracksIfChanged`: an audio preference still to land, or new tracks.
    fn audio_tracks_need_refresh(&self) -> bool {
        let applied = self.tracks.lock().preferred_audio_applied;
        !applied || self.tracks_changed()
    }

    fn tracks_changed(&self) -> bool {
        let Some(engine) = self.engine() else { return false };
        let audio = engine.get_audio_tracks();
        let subtitles = engine.get_subtitle_tracks();
        let t = self.tracks.lock();
        audio != t.audio_tracks
            || ps::subtitle_tracks_structure_key(&subtitles) != ps::subtitle_tracks_structure_key(&t.subtitle_tracks)
            || (!t.use_custom_subtitles && subtitles != t.subtitle_tracks)
    }

    /// `refreshTracks`
    pub(super) fn refresh_tracks(self: &Arc<Self>) {
        let Some(engine) = self.engine() else { return };
        let Some(app) = self.app() else { return };
        let audio = engine.get_audio_tracks();
        let subtitles = engine.get_subtitle_tracks();
        let loading = self.snapshot().is_loading;
        {
            let mut t = self.tracks.lock();
            let previous_audio = t.selected_audio_index;
            if let Some(track) = audio.iter().find(|a| a.is_selected) {
                t.selected_audio_index = track.index;
            }
            let explicitly_off = t.explicitly_off();
            if let Some(track) = subtitles.iter().find(|s| s.is_selected) {
                if !t.use_custom_subtitles && !explicitly_off {
                    t.selected_subtitle_index = track.index;
                }
            }
            t.audio_tracks = audio;
            t.subtitle_tracks = subtitles;
            if !loading {
                t.has_scanned_text_tracks = true;
            }
            if t.selected_audio_index != previous_audio && !t.user_explicit_subtitle {
                t.preferred_subtitle_applied = false;
            }
        }
        let preference_ready = self.restore_persisted_track_preference(&app);
        let targets = self.preferred_audio_targets(&app);
        self.apply_preferred_audio_track(&targets);
        let audio_ready = {
            let t = self.tracks.lock();
            t.preferred_audio_applied || t.audio_tracks.is_empty()
        };
        if preference_ready && audio_ready {
            self.auto_select_preferred_subtitle(&app, &targets);
        }
        self.apply_subtitle_style_to_player(false);
        self.refresh_subtitle_panel();
    }

    /// `applyPreferredAudioTrack`
    fn apply_preferred_audio_track(&self, targets: &[String]) {
        let Some(engine) = self.engine() else { return };
        let preferences = {
            let t = self.tracks.lock();
            if t.user_explicit_audio {
                return;
            }
            let tracks: Vec<AudioTrack> =
                t.audio_tracks.iter().map(|a| AudioTrack { is_selected: false, ..a.clone() }).collect();
            (targets.to_vec(), tracks)
        };
        let changed = self.tracks.lock().applied_audio_preferences.as_ref() != Some(&preferences);
        if changed {
            engine.apply_audio_language_preferences(targets);
        }
        let mut t = self.tracks.lock();
        t.preferred_audio_applied = !changed;
        t.applied_audio_preferences = Some(preferences);
    }

    /// The preference item of a saved add-on subtitle choice.
    fn subtitle_preference_item_id(&self) -> String {
        let session = self.playback_session();
        format!(
            "{}|{}|{}",
            session.video_id,
            session.season_number.unwrap_or(-1),
            session.episode_number.unwrap_or(-1)
        )
    }

    /// `restorePersistedTrackPreferenceIfNeeded`; false while it must still wait.
    fn restore_persisted_track_preference(self: &Arc<Self>, app: &Arc<App>) -> bool {
        let Some(engine) = self.engine() else { return false };
        let (applied, audio, subtitles) = {
            let t = self.tracks.lock();
            (t.preference_restore_applied, t.audio_tracks.clone(), t.subtitle_tracks.clone())
        };
        if applied {
            return true;
        }
        let storage = &app.player_settings.player_track_preference_storage;
        let Some(preference) = storage.load(&self.args.parent_meta_id) else {
            self.tracks.lock().preference_restore_applied = true;
            return true;
        };

        // restorePersistedAudioPreference
        if !audio.is_empty() {
            let index = ps::find_persisted_audio_track_index(&audio, &preference);
            if index >= 0 {
                engine.select_audio_track(index);
                let mut t = self.tracks.lock();
                t.selected_audio_index = index;
                t.user_explicit_audio = true;
                t.preferred_audio_applied = true;
            }
        }

        match preference.subtitle_type.as_deref() {
            Some(PersistedSubtitleSelectionType::DISABLED) => {
                engine.select_subtitle_track(-1);
                let mut t = self.tracks.lock();
                t.clear_selection();
                t.preferred_subtitle_applied = true;
                t.user_explicit_subtitle = true;
            }
            Some(PersistedSubtitleSelectionType::INTERNAL) => {
                if !subtitles.is_empty() {
                    let index = ps::find_persisted_subtitle_track_index(&subtitles, &preference);
                    if index >= 0 {
                        let custom = self.tracks.lock().use_custom_subtitles;
                        if custom {
                            engine.clear_external_subtitle_and_select(index);
                        } else {
                            engine.select_subtitle_track(index);
                        }
                        let mut t = self.tracks.lock();
                        t.selected_subtitle_index = index;
                        t.selected_addon_id = None;
                        t.use_custom_subtitles = false;
                        t.preferred_subtitle_applied = true;
                        t.user_explicit_subtitle = true;
                    }
                }
            }
            Some(PersistedSubtitleSelectionType::ADDON) => {
                if !self.tracks.lock().user_explicit_subtitle {
                    let item_id = self.subtitle_preference_item_id();
                    let stored = preference.addon_subtitle_item_id.as_deref().map(str::trim).unwrap_or_default();
                    let belongs = stored.is_empty() || stored == item_id;
                    let url = ps::persisted_addon_subtitle_url_for_item(&preference, &item_id);
                    match url {
                        Some(url) if belongs => {
                            {
                                let mut t = self.tracks.lock();
                                t.select_addon(preference.addon_subtitle_id.clone().unwrap_or_else(|| url.clone()));
                                t.preferred_subtitle_applied = true;
                                t.user_explicit_subtitle = true;
                            }
                            if !self.maybe_auto_sync_restored_subtitle(&url) {
                                engine.set_subtitle_uri(&url);
                            }
                        }
                        None if belongs => {
                            let active = self.active();
                            let local = active.url.starts_with("file:") && !active.external_subtitles.is_empty();
                            let fetch_key = self.addon_subtitle_fetch_key(app).filter(|_| !local);
                            if fetch_key.is_some() && self.tracks.lock().fetched_subtitle_key != fetch_key {
                                return false;
                            }
                            let merged = self.addon_subtitles_merged();
                            let subtitle = ps::find_persisted_addon_subtitle(&merged, &preference);
                            let can_restore_while_loading = subtitle.is_some_and(|s| {
                                Some(s.url.as_str()) == preference.addon_subtitle_url.as_deref()
                                    || preference.addon_subtitle_addon_name.as_deref().map_or(true, |name| {
                                        name.trim().is_empty()
                                            || s.addon_name.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name))
                                    })
                            });
                            if app.player_settings.subtitle_repository.is_loading.value() && !can_restore_while_loading {
                                return false;
                            }
                            match subtitle {
                                Some(subtitle) => {
                                    {
                                        let mut t = self.tracks.lock();
                                        t.select_addon(ps::addon_selection_key(subtitle));
                                        t.preferred_subtitle_applied = true;
                                        t.user_explicit_subtitle = true;
                                    }
                                    engine.set_subtitle_uri(&subtitle.url);
                                }
                                None => self.tracks.lock().clear_selection(),
                            }
                        }
                        _ => self.tracks.lock().clear_selection(),
                    }
                }
            }
            _ => {}
        }

        let blank = |v: &Option<String>| v.as_deref().map_or(true, |s| s.trim().is_empty());
        self.tracks.lock().preference_restore_applied = !audio.is_empty()
            || (blank(&preference.audio_track_id) && blank(&preference.audio_language) && blank(&preference.audio_name));
        true
    }

    fn disable_automatic_subtitle_selection(&self) {
        let Some(engine) = self.engine() else { return };
        let selected = {
            let t = self.tracks.lock();
            t.selected_subtitle_index != -1 || t.subtitle_tracks.iter().any(|s| s.is_selected)
        };
        if selected {
            engine.select_subtitle_track(-1);
        }
        self.tracks.lock().clear_selection();
    }

    /// Takes an add-on subtitle as the automatic pick, synced first when that applies.
    fn use_preferred_addon_subtitle(self: &Arc<Self>, subtitle: &AddonSubtitle) {
        {
            let mut t = self.tracks.lock();
            t.preferred_subtitle_applied = true;
            t.select_addon(ps::addon_selection_key(subtitle));
        }
        if !self.maybe_auto_sync_preferred_subtitle(&subtitle.url) {
            if let Some(engine) = self.engine() {
                engine.set_subtitle_uri(&subtitle.url);
            }
        }
    }

    /// `tryAutoSelectPreferredSubtitleFromAvailableTracks`
    fn auto_select_preferred_subtitle(self: &Arc<Self>, app: &Arc<App>, preferred_audio_targets: &[String]) {
        let Some(engine) = self.engine() else { return };
        if self.tracks.lock().user_explicit_subtitle {
            return;
        }
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let preferred_language = ps::normalize_language_code(Some(settings.preferred_subtitle_language.as_str()));
        let none_or_forced = preferred_language.as_deref().is_some_and(|l| {
            l == ps::SubtitleLanguageOption::NONE || l == ps::SubtitleLanguageOption::FORCED
        });
        let preferred_targets = if none_or_forced {
            Vec::new()
        } else {
            ps::resolve_preferred_subtitle_language_targets(
                &settings.preferred_subtitle_language,
                settings.secondary_preferred_subtitle_language.as_deref(),
                &ps::DeviceLanguagePreferences::preferred_language_codes(),
            )
        };
        let primary = preferred_targets.first().cloned();
        let addons = self.addon_subtitles_merged();
        let loading_addons = app.player_settings.subtitle_repository.is_loading.value();
        let use_forced = settings.subtitle_style.use_forced_subtitles;

        let (tracks, selected_index, selected_addon_id, applied, scanned, audio) = {
            let t = self.tracks.lock();
            let audio = t
                .audio_tracks
                .iter()
                .find(|a| a.index == t.selected_audio_index)
                .or_else(|| t.audio_tracks.iter().find(|a| a.is_selected))
                .cloned();
            (
                t.subtitle_tracks.clone(),
                t.selected_subtitle_index,
                t.selected_addon_id.clone(),
                t.preferred_subtitle_applied,
                t.has_scanned_text_tracks,
                audio,
            )
        };
        let selected_addon = ps::find_selected_addon(&addons, selected_addon_id.as_deref());

        if applied {
            let current_language = match selected_addon {
                Some(addon) => Some(addon.language.clone()),
                None if selected_index >= 0 => {
                    tracks.iter().find(|s| s.index == selected_index).and_then(|s| s.language.clone())
                }
                None => None,
            };
            let satisfied = primary.as_deref().is_some_and(|target| {
                current_language.as_deref().is_some_and(|l| Matching::matches_language_code(Some(l), target))
            });
            let better = !satisfied
                && primary.as_deref().is_some_and(|target| {
                    tracks.iter().any(|s| ps::subtitle_track_matches_language(s, target))
                        || addons.iter().any(|a| Matching::matches_language_code(Some(&a.language), target))
                });
            if !better {
                return;
            }
        }

        let Some(plan) = ps::resolve_subtitle_auto_selection_plan(
            audio.as_ref(),
            preferred_audio_targets,
            &preferred_targets,
            use_forced,
        ) else {
            self.disable_automatic_subtitle_selection();
            return;
        };
        let Some(first_target) = plan.targets.first().cloned() else {
            self.disable_automatic_subtitle_selection();
            self.tracks.lock().preferred_subtitle_applied = true;
            return;
        };

        let internal = ps::find_preferred_subtitle_track_index(&tracks, &plan.targets, plan.mode, audio.as_ref());
        if internal >= 0 && scanned {
            let Some(matched) = tracks.get(internal as usize) else { return };
            let variant = Matching::detect_track_language_variant(
                matched.language.as_deref(),
                Some(&matched.label),
                Some(&matched.id),
            );
            let position = plan.targets.iter().position(|target| {
                variant == Matching::normalize_language_code(target)
                    || Matching::matches_language_code(Some(&variant), target)
            });
            if position.is_some_and(|p| p > 0) {
                if loading_addons {
                    return;
                }
                let primary_addon =
                    addons.iter().find(|a| Matching::matches_language_code(Some(&a.language), &first_target));
                if let Some(addon) = primary_addon {
                    self.use_preferred_addon_subtitle(addon);
                    return;
                }
            }
            self.tracks.lock().preferred_subtitle_applied = true;
            if selected_index != internal || selected_addon_id.is_some() {
                let custom = self.tracks.lock().use_custom_subtitles;
                if custom {
                    engine.clear_external_subtitle_and_select(internal);
                } else {
                    engine.select_subtitle_track(internal);
                }
                let mut t = self.tracks.lock();
                t.selected_subtitle_index = internal;
                t.selected_addon_id = None;
                t.use_custom_subtitles = false;
            }
            return;
        }

        if plan.mode == ps::SubtitleAutoSelectionMode::ForcedOnly {
            if !scanned {
                return;
            }
            if loading_addons {
                // The player may auto-select another language's forced track; keep only the wanted one.
                if let Some(current) = tracks.iter().find(|s| s.index == selected_index) {
                    if !(current.is_forced && ps::subtitle_track_matches_language(current, &first_target)) {
                        self.disable_automatic_subtitle_selection();
                    }
                }
                return;
            }
            let forced = audio.as_ref().and_then(|audio| {
                addons.iter().find(|a| {
                    ps::addon_subtitle_is_forced(a)
                        && ps::addon_subtitle_matches_language(a, &first_target)
                        && ps::addon_subtitle_matches_selected_audio_language(a, audio)
                })
            });
            self.tracks.lock().preferred_subtitle_applied = true;
            match forced {
                Some(addon) => {
                    self.tracks.lock().select_addon(ps::addon_selection_key(addon));
                    engine.set_subtitle_uri(&addon.url);
                }
                None => self.disable_automatic_subtitle_selection(),
            }
            return;
        }

        if let Some(addon) = selected_addon {
            if (!use_forced || !ps::addon_subtitle_is_forced(addon))
                && Matching::matches_language_code(Some(&addon.language), &first_target)
            {
                self.tracks.lock().preferred_subtitle_applied = true;
                self.maybe_auto_sync_preferred_subtitle(&addon.url);
                return;
            }
        }

        if !scanned || self.snapshot().is_loading {
            return;
        }
        let matched = if loading_addons {
            None
        } else {
            plan.targets.iter().find_map(|target| {
                addons.iter().find(|a| {
                    (!use_forced || !ps::addon_subtitle_is_forced(a))
                        && Matching::matches_language_code(Some(&a.language), target)
                })
            })
        };
        match matched {
            Some(addon) => self.use_preferred_addon_subtitle(addon),
            None if !self.tracks.lock().preferred_subtitle_applied => {
                self.disable_automatic_subtitle_selection();
                // Slower add-ons may still return a match, so only finish once loading is done.
                self.tracks.lock().preferred_subtitle_applied = !loading_addons;
            }
            None => {}
        }
    }

    /// `isAssSubtitleStyleActive`
    pub(super) fn is_ass_subtitle_style_active(&self) -> bool {
        if !self.engine().is_some_and(|e| e.renders_ass_natively()) {
            return false;
        }
        let (custom, index, addon_id, badge) = {
            let t = self.tracks.lock();
            let badge = t
                .subtitle_tracks
                .iter()
                .find(|s| s.index == t.selected_subtitle_index)
                .and_then(|s| s.format_badge);
            (t.use_custom_subtitles, t.selected_subtitle_index, t.selected_addon_id.clone(), badge)
        };
        if custom {
            let addons = self.addon_subtitles_merged();
            return ps::find_selected_addon(&addons, addon_id.as_deref()).and_then(ps::addon_format_badge)
                == Some(ps::SubtitleFormatBadge::Ass);
        }
        index >= 0 && badge == Some(ps::SubtitleFormatBadge::Ass)
    }

    /// Returns true when `kind` was a track or subtitle event.
    pub(super) fn handle_track_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "selectAudioTrack" => self.select_audio_track_from_controls(value as i32),
            "selectBuiltInSubtitleTrack" => self.select_built_in_subtitle_track(value as i32),
            "selectAddonSubtitle" => self.select_addon_subtitle_from_controls(value as i64),
            "subtitleVisibility" => {
                if let Some(engine) = self.engine() {
                    engine.set_subtitle_visible(value != 0.0);
                }
            }
            "subtitleDelayDelta" => {
                let current = self.subtitle_delay_ms();
                self.set_subtitle_delay(current.saturating_add(value as i32));
            }
            "subtitleDelayReset" => self.set_subtitle_delay(0),
            "audioDelayDelta" | "audioDelayReset" | "nightMode" => {}
            _ => return self.handle_subtitle_style_control(kind, value),
        }
        true
    }

    /// "selectAudioTrack": the page sends the track id; map it back to the logical index.
    fn select_audio_track_from_controls(&self, requested_id: i32) {
        let Some(engine) = self.engine() else { return };
        let tracks = engine.get_audio_tracks();
        let requested = requested_id.to_string();
        let index = tracks
            .iter()
            .find(|t| t.id == requested)
            .or_else(|| tracks.iter().find(|t| t.index == requested_id))
            .map(|t| t.index)
            .unwrap_or(requested_id);
        {
            let mut t = self.tracks.lock();
            t.selected_audio_index = index;
            t.user_explicit_audio = true;
            t.preferred_audio_applied = true;
        }
        self.persist_audio_preference(tracks.iter().find(|t| t.index == index));
        engine.select_audio_track(index);
        self.push_controls_now();
    }

    /// "selectBuiltInSubtitleTrack": a negative index turns subtitles off.
    fn select_built_in_subtitle_track(self: &Arc<Self>, index: i32) {
        let Some(engine) = self.engine() else { return };
        let tracks = engine.get_subtitle_tracks();
        let was_custom = {
            let mut t = self.tracks.lock();
            let was_custom = t.use_custom_subtitles;
            t.user_explicit_subtitle = true;
            t.preferred_subtitle_applied = true;
            if !tracks.is_empty() {
                t.subtitle_tracks = tracks.clone();
            }
            t.selected_subtitle_index = index;
            t.selected_addon_id = None;
            t.use_custom_subtitles = false;
            was_custom
        };
        self.persist_internal_subtitle_preference(tracks.iter().find(|t| t.index == index));
        if was_custom {
            engine.clear_external_subtitle_and_select(index);
        } else {
            engine.select_subtitle_track(index);
        }
        self.on_subtitle_selection_changed();
    }

    /// "selectAddonSubtitle": the row of the visible add-on subtitle list.
    fn select_addon_subtitle_from_controls(self: &Arc<Self>, index: i64) {
        let Some(engine) = self.engine() else { return };
        let visible = self.visible_addon_subtitles();
        let Some(addon) = usize::try_from(index).ok().and_then(|i| visible.get(i)) else { return };
        {
            let mut t = self.tracks.lock();
            t.user_explicit_subtitle = true;
            t.preferred_subtitle_applied = true;
            t.select_addon(ps::addon_selection_key(addon));
        }
        self.persist_addon_subtitle_preference(addon);
        engine.set_subtitle_uri_with_selected_auto_sync(&addon.url);
        self.on_subtitle_selection_changed();
    }

    /// The effects keyed on the selected subtitle: the manual sync lines and the style.
    fn on_subtitle_selection_changed(self: &Arc<Self>) {
        self.tracks.lock().cues = Default::default();
        self.publish_subtitle_cues();
        self.apply_subtitle_style_to_player(false);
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
    fn persist_audio_preference(&self, track: Option<&AudioTrack>) {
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
    fn persist_internal_subtitle_preference(&self, track: Option<&SubtitleTrack>) {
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

    /// `persistAddonSubtitlePreference`
    pub(super) fn persist_addon_subtitle_preference(&self, subtitle: &AddonSubtitle) {
        let item_id = self.subtitle_preference_item_id();
        self.update_track_preference(move |current| PersistedPlayerTrackPreference {
            subtitle_type: Some(PersistedSubtitleSelectionType::ADDON.to_string()),
            subtitle_language: Some(subtitle.language.clone()),
            subtitle_name: Some(subtitle.display.clone()),
            subtitle_track_id: None,
            addon_subtitle_id: Some(subtitle.id.clone()),
            addon_subtitle_url: Some(subtitle.url.clone()),
            addon_subtitle_item_id: Some(item_id),
            addon_subtitle_addon_name: subtitle.addon_name.clone(),
            subtitle_is_forced: None,
            ..current
        });
    }

    fn subtitle_delay_ms(&self) -> i32 {
        self.control_scalar("subtitleDelayMs").and_then(|v| v.as_i64()).unwrap_or(0) as i32
    }

    /// `setSubtitleDelay`
    pub(super) fn set_subtitle_delay(&self, delay_ms: i32) {
        let engine = self.engine();
        if let Some(engine) = &engine {
            engine.cancel_for_manual_subtitle_delay();
        }
        let clamped = delay_ms.clamp(ps::SUBTITLE_DELAY_MIN_MS, ps::SUBTITLE_DELAY_MAX_MS);
        self.set_control_scalar("subtitleDelayMs", json!(clamped as i64));
        if let Some(app) = self.app() {
            let video_id = self.playback_session().video_id;
            app.player_settings.player_track_preference_storage.save_subtitle_delay_ms(&video_id, clamped);
        }
        if let Some(engine) = &engine {
            engine.set_subtitle_delay_ms(clamped);
        }
        self.push_controls_now();
    }

    /// `buildPlayerControlSubtitleSelection`
    pub(super) fn refresh_subtitle_panel(&self) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let addons = self.addon_subtitles_merged();
        let visible = self.visible_addon_subtitles();
        let (tracks, selected_index, selected_addon_id, explicitly_off) = {
            let t = self.tracks.lock();
            (t.subtitle_tracks.clone(), t.selected_subtitle_index, t.selected_addon_id.clone(), t.explicitly_off())
        };
        let selected_addon = ps::find_selected_addon(&addons, selected_addon_id.as_deref());
        let sync_state = app
            .subsync_load
            .auto_sync_synced_subtitle
            .status
            .value()
            .filter(|s| selected_addon.is_some_and(|a| a.url == s.url))
            .map(|s| s.state);
        let selected_language_key =
            ps::effective_subtitle_language_key(&tracks, selected_index, selected_addon, explicitly_off);
        let selected_option_id =
            ps::effective_subtitle_option_id(&tracks, selected_index, selected_addon, explicitly_off).unwrap_or_default();
        let preferred = ps::preferred_subtitle_targets_for_settings(&settings);
        let show_only_preferred = settings.subtitle_style.show_only_preferred_languages && !preferred.is_empty();
        let items =
            ps::build_subtitle_language_items(&tracks, &visible, &preferred, show_only_preferred, &selected_language_key);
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
            let language_options = ps::build_subtitle_selection_options(&language.key, &tracks, &visible);
            // Rows show only the language and the source; identical-looking rows are numbered.
            let ordinals = ps::subtitle_option_ordinals(&language_options);
            for option in &language_options {
                let id = option.id();
                let numbered = |label: String| match ordinals.get(&id) {
                    Some(n) => format!("{label} {n}"),
                    None => label,
                };
                let is_selected = id == selected_option_id;
                options.push(match option {
                    ps::SubtitleSelectionOption::BuiltIn(track) => {
                        let title = if ps::language_label_res_for_code(track.language.as_deref()).is_some() {
                            ps::language_label_for_code(track.language.as_deref())
                        } else {
                            ps::localized_track_display_name(Some(track.label.as_str()), track.language.as_deref(), track.index)
                        };
                        let format = track
                            .format_badge
                            .or_else(|| ps::subtitle_format_badge_from_name(&[Some(track.label.as_str())]));
                        json!({
                            "id": id,
                            "languageKey": language.key,
                            "kind": "builtIn",
                            "index": track.index,
                            "sourceLabel": "Built-in",
                            "title": numbered(title),
                            "metadata": if track.is_forced { "Forced" } else { "" },
                            "formatBadge": track.format_badge.map(|b| b.label()).unwrap_or_default(),
                            "isSelected": is_selected,
                            "isAutoSynced": false,
                            "formatLabel": format.map(|b| b.label()).unwrap_or_default(),
                        })
                    }
                    ps::SubtitleSelectionOption::Addon(subtitle) => {
                        let badge = ps::addon_format_badge(subtitle);
                        let format = badge.or_else(|| {
                            ps::subtitle_format_badge_from_name(&[
                                subtitle.title.as_deref(),
                                subtitle.label.as_deref(),
                                Some(subtitle.display.as_str()),
                            ])
                        });
                        json!({
                            "id": id,
                            "languageKey": language.key,
                            "kind": "addon",
                            "index": visible.iter().position(|s| s == subtitle).unwrap_or(0),
                            "sourceLabel": subtitle.addon_name.clone().unwrap_or_else(|| "Add-on".to_string()),
                            "title": numbered(ps::language_label_for_code(Some(subtitle.language.as_str()))),
                            "metadata": "",
                            "formatBadge": badge.map(|b| b.label()).unwrap_or_default(),
                            "isSelected": is_selected,
                            "isAutoSynced": is_selected
                                && sync_state == Some(crate::subsync_load::AutoSyncState::Synced),
                            "formatLabel": format.map(|b| b.label()).unwrap_or_default(),
                        })
                    }
                });
            }
        }
        use crate::subsync_load::AutoSyncState as S;
        let (state_name, state_label) = match sync_state {
            None => ("", ""),
            Some(S::InProgress) => ("in_progress", "In progress"),
            Some(S::Synced) => ("synced", "Synced"),
            Some(S::NotNeeded) => ("not_needed", "Not needed"),
            Some(S::NoFit) => ("no_fit", "May not match"),
            Some(S::NoReference) => ("no_reference", "No embedded subtitles"),
            Some(S::NoAudio) => ("no_audio", "Can't use this video's audio"),
            Some(S::Failed) => ("failed", "Failed"),
        };
        self.set_control_array("subtitleLanguageItems", json!(languages));
        self.set_control_array("subtitleOptionItems", json!(options));
        self.set_control_scalar("selectedSubtitleLanguageKey", json!(selected_language_key));
        self.set_control_scalar("selectedSubtitleOptionId", json!(selected_option_id));
        self.set_control_scalar("subtitleSyncState", json!(state_name));
        self.set_control_scalar("subtitleSyncStateLabel", json!(state_label));
        self.set_control_scalar("hasSelectedAddonSubtitle", json!(selected_addon.is_some()));
        self.set_control_scalar(
            "isLoadingAddonSubtitles",
            json!(app.player_settings.subtitle_repository.is_loading.value()),
        );
        self.push_controls_now();
    }

    /// `refreshServerTracks`: a burned-in server subtitle counts as the user's choice.
    fn refresh_server_tracks(&self, app: &Arc<App>) {
        let url = self.active_url();
        if app.servers.server_playback.burn_in_subtitles(Some(url.as_str())).iter().any(|t| t.selected) {
            let mut t = self.tracks.lock();
            t.user_explicit_subtitle = true;
            t.preferred_subtitle_applied = true;
        }
    }

    /// `applyPreferredServerAudioTrack`: a transcoding server sends one audio track, so the preferred one is
    /// asked for once per source.
    fn apply_preferred_server_audio_track(self: &Arc<Self>, app: &Arc<App>) {
        let url = self.active_url();
        let server_tracks = app.servers.server_playback.audio_tracks(Some(url.as_str()));
        if server_tracks.is_empty() {
            return;
        }
        let active = self.active();
        let key = format!("{}:{}", active.identity_key.clone().unwrap_or_default(), active.video_id);
        {
            let mut t = self.tracks.lock();
            if t.user_explicit_audio || t.server_audio_preference_key.as_deref() == Some(key.as_str()) {
                return;
            }
            t.server_audio_preference_key = Some(key);
        }
        let tracks: Vec<AudioTrack> = server_tracks
            .iter()
            .map(|t| AudioTrack {
                index: t.index,
                id: t.index.to_string(),
                label: t.label.clone(),
                language: t.language.clone(),
                is_selected: t.selected,
            })
            .collect();
        let preference = app.player_settings.player_track_preference_storage.load(&self.args.parent_meta_id);
        let targets = self.preferred_audio_targets(app);
        let Some(index) = preferred_server_audio_index(&tracks, preference.as_ref(), &targets) else { return };
        if tracks.iter().any(|t| t.is_selected && t.index == index) {
            return;
        }
        self.restart_server_stream(app, index);
    }

    /// `restartServerStream` for another audio track.
    fn restart_server_stream(self: &Arc<Self>, app: &Arc<App>, audio_index: i32) {
        if self.tracks.lock().server_switch_job.as_ref().is_some_and(|j| !j.is_finished()) {
            return;
        }
        let url = self.active_url();
        let position_ms = if self.initial_seek_applied() {
            self.snapshot().position_ms.max(0)
        } else {
            self.active().initial_position_ms
        };
        let app = app.clone();
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let playback = app.servers.server_playback.switch_audio(&url, audio_index).await;
            let Some(me) = weak.upgrade() else { return };
            let Some(playback) = playback else {
                me.notify("Couldn't switch the audio track.");
                return;
            };
            if me.active_url() != url {
                app.servers.server_playback.stop(Some(playback.url.as_str()));
                return;
            }
            {
                let mut active = me.active.lock();
                active.external_subtitles = playback.subtitles.clone();
                active.url = playback.url.clone();
                active.headers = playback.headers.clone().into_iter().collect();
                active.initial_position_ms = position_ms;
                active.initial_progress_fraction = None;
            }
            me.restart_player(&url);
        });
        self.tracks.lock().server_switch_job = Some(job);
    }
}

/// Kotlin `preferredServerAudioIndex`: the track remembered for the title, else the first preferred language.
/// None keeps the server's own choice.
fn preferred_server_audio_index(
    tracks: &[AudioTrack],
    preference: Option<&PersistedPlayerTrackPreference>,
    targets: &[String],
) -> Option<i32> {
    preference
        .map(|preference| ps::find_persisted_audio_track_index(tracks, preference))
        .filter(|index| *index >= 0)
        .or_else(|| {
            targets
                .iter()
                .find_map(|target| tracks.iter().find(|t| ps::audio_track_matches_language(t, target)).map(|t| t.index))
        })
}

#[cfg(test)]
mod tests {
    //! PlayerServerAudioTest.kt
    use super::*;

    fn tracks() -> Vec<AudioTrack> {
        let track = |index: i32, label: &str, language: &str, is_selected: bool| AudioTrack {
            index,
            id: index.to_string(),
            label: label.to_string(),
            language: Some(language.to_string()),
            is_selected,
        };
        vec![
            track(1, "English - AC3 - 5.1 - Default", "eng", true),
            track(2, "Japanese - AAC - Stereo", "jpn", false),
        ]
    }

    fn languages(values: &[&str]) -> Vec<String> {
        values.iter().map(|it| it.to_string()).collect()
    }

    #[test]
    fn the_title_preference_wins_over_language_settings() {
        let preference = PersistedPlayerTrackPreference {
            audio_language: Some("jpn".to_string()),
            audio_name: Some("Japanese - AAC - Stereo".to_string()),
            ..Default::default()
        };
        assert_eq!(preferred_server_audio_index(&tracks(), Some(&preference), &languages(&["en"])), Some(2));
    }

    #[test]
    fn falls_back_to_the_preferred_languages() {
        assert_eq!(preferred_server_audio_index(&tracks(), None, &languages(&["fr", "ja", "en"])), Some(2));
    }

    #[test]
    fn keeps_the_server_default_without_a_match() {
        assert_eq!(preferred_server_audio_index(&tracks(), None, &languages(&["fr"])), None);
    }
}

#[cfg(test)]
mod built_in_subtitle_selection_tests {
    //! PlayerBuiltInSubtitleSelectionTest.kt, with a recording controller behind the real auto sync wrapper.
    use std::collections::HashMap;
    use std::sync::Arc;

    use parking_lot::Mutex;

    use crate::app::App;
    use crate::native::PlayerEngineController;
    use crate::player_runtime::session::{PlaybackArgs, PlaybackSession};
    use crate::player_runtime::session_engine::SourceEngine;
    use crate::player_runtime::PlayerPlaybackSnapshot;
    use crate::player_settings::{addon_selection_key, AddonSubtitle, AudioTrack, SubtitleTrack};
    use crate::subsync_auto::{AutoSyncMpvCoordinator, AutoSyncMpvPlatform};

    #[derive(Default)]
    struct RecordingController {
        subtitles: Mutex<Vec<SubtitleTrack>>,
        selections: Mutex<Vec<i32>>,
        urls: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl PlayerEngineController for RecordingController {
        fn play(&self) {}
        fn pause(&self) {}
        fn seek_to(&self, _position_ms: i64) {}
        fn seek_by(&self, _offset_ms: i64) {}
        fn retry(&self) {}
        fn set_playback_speed(&self, _speed: f32) {}
        fn get_audio_tracks(&self) -> Vec<AudioTrack> {
            Vec::new()
        }
        fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack> {
            self.subtitles.lock().clone()
        }
        fn apply_audio_language_preferences(&self, _languages: &[String]) {}
        fn select_audio_track(&self, _index: i32) {}
        fn select_subtitle_track(&self, index: i32) {
            self.selections.lock().push(index);
            for track in self.subtitles.lock().iter_mut() {
                track.is_selected = track.index == index;
            }
        }
        fn set_subtitle_uri(&self, url: &str) {
            self.urls.lock().push(url.to_string());
        }
        fn clear_external_subtitle(&self) {}
        fn clear_external_subtitle_and_select(&self, _track_index: i32) {}
    }

    fn track(index: i32, language: &str, is_selected: bool) -> SubtitleTrack {
        SubtitleTrack {
            index,
            id: language.to_string(),
            label: language.to_string(),
            language: Some(language.to_string()),
            is_selected,
            ..Default::default()
        }
    }

    fn addon(language: &str) -> AddonSubtitle {
        AddonSubtitle {
            id: format!("addon-{language}"),
            url: format!("https://example.com/episode-1-{language}.srt"),
            language: language.to_string(),
            display: language.to_string(),
            addon_name: Some("Test".to_string()),
            ..Default::default()
        }
    }

    fn setup(
        tracks: Vec<SubtitleTrack>,
        addons: Vec<AddonSubtitle>,
    ) -> (Arc<App>, Arc<PlaybackSession>, Arc<RecordingController>) {
        let app = crate::testing::test_app(None);
        let repository = &app.player_settings.player_settings_repository;
        // Normal-language selection; forced-only needs an audio track.
        repository.set_preferred_subtitle_language("en".to_string());
        let mut style = repository.ui_state.value().subtitle_style.clone();
        style.use_forced_subtitles = false;
        repository.set_subtitle_style(style);
        app.player_settings.subtitle_repository.addon_subtitles.set(addons);

        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Series".to_string(),
                source_url: "https://example.com/episode-1.mp4".to_string(),
                provider_name: Some("Test".to_string()),
                provider_addon_id: Some("test".to_string()),
                stream_title: Some("Episode 1".to_string()),
                season_number: Some(1),
                episode_number: Some(1),
                content_type: "series".to_string(),
                video_id: "tt2026:1:1".to_string(),
                parent_meta_id: "tt2026".to_string(),
                parent_meta_type: "series".to_string(),
                ..Default::default()
            },
        );
        session.set_snapshot_for_test(PlayerPlaybackSnapshot { is_loading: false, ..Default::default() });

        let recorder = Arc::new(RecordingController::default());
        *recorder.subtitles.lock() = tracks;
        let platform: Arc<dyn AutoSyncMpvPlatform> = app.subsync_auto.desktop_auto_sync_mpv_platform.clone();
        // A file source: auto sync attaches the original and stops there.
        let coordinator = AutoSyncMpvCoordinator::new(
            "file:///episode-1.mp4".to_string(),
            HashMap::new(),
            Arc::new(|_: &str| HashMap::new()),
            Arc::new(|| None),
            platform,
            None,
        );
        let raw: Arc<dyn PlayerEngineController> = recorder.clone();
        let controller = coordinator.wrap_auto_sync(raw, Arc::new(|_: &str, _: &str| {}));
        *session.engine.lock() = Some(SourceEngine { controller, coordinator });
        (app, session, recorder)
    }

    fn settle(session: &PlaybackSession) {
        let mut tracks = session.tracks.lock();
        tracks.preference_restore_applied = true;
        tracks.preferred_subtitle_applied = true;
    }

    #[tokio::test]
    async fn a_built_in_subtitle_picked_from_the_controls_survives_the_next_track_refresh() {
        let (_app, session, recorder) =
            setup(vec![track(0, "en", true), track(1, "es", false)], vec![addon("en")]);
        settle(&session);
        session.tracks.lock().has_scanned_text_tracks = true;

        assert!(session.handle_track_control("selectBuiltInSubtitleTrack", 1.0));
        session.refresh_tracks();

        assert_eq!(session.tracks.lock().selected_subtitle_index, 1);
        assert!(session.tracks.lock().user_explicit_subtitle);
        assert_eq!(*recorder.selections.lock(), vec![1]);
        assert!(recorder.urls.lock().is_empty());
    }

    #[tokio::test]
    async fn an_addon_subtitle_picked_from_the_controls_survives_the_next_refresh() {
        let french = addon("fr");
        let (_app, session, recorder) = setup(Vec::new(), vec![addon("en"), french.clone()]);
        settle(&session);
        session.tracks.lock().has_scanned_text_tracks = true;

        let index = session.visible_addon_subtitles().iter().position(|s| s.url == french.url).expect("french");
        assert!(session.handle_track_control("selectAddonSubtitle", index as f64));
        session.refresh_tracks();

        assert_eq!(session.tracks.lock().selected_addon_id, Some(addon_selection_key(&french)));
        assert!(session.tracks.lock().user_explicit_subtitle);
        assert_eq!(*recorder.urls.lock(), vec![french.url.clone()]);
    }

    #[tokio::test]
    async fn a_late_english_track_replaces_an_automatic_german_selection() {
        let (_app, session, recorder) = setup(vec![track(0, "de", true), track(1, "en", false)], Vec::new());
        settle(&session);
        session.tracks.lock().selected_subtitle_index = 0;

        session.refresh_tracks();

        assert_eq!(session.tracks.lock().selected_subtitle_index, 1);
        assert_eq!(*recorder.selections.lock(), vec![1]);
    }

    #[tokio::test]
    async fn a_late_english_addon_replaces_an_automatic_none() {
        let english = addon("en");
        let (_app, session, recorder) = setup(Vec::new(), vec![english.clone()]);
        settle(&session);

        session.refresh_tracks();

        assert_eq!(session.tracks.lock().selected_addon_id, Some(addon_selection_key(&english)));
        assert_eq!(*recorder.urls.lock(), vec![english.url.clone()]);
    }
}

#[cfg(test)]
#[path = "session_tracks_audio_tests.rs"]
mod original_audio_tests;
