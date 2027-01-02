//! OriginalAudioPreferenceTest.kt and ForcedSubtitleAutoSelectionTest.kt, with a recording controller behind
//! the real auto sync wrapper.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;

use super::*;
use crate::app::App;
use crate::content::{MetaDetails, MetaDetailsUiState};
use crate::native::PlayerEngineController;
use crate::player_runtime::session::{PlaybackArgs, PlaybackSession};
use crate::player_runtime::session_engine::SourceEngine;
use crate::player_runtime::PlayerPlaybackSnapshot;
use crate::player_settings::{AudioTrack, DeviceLanguagePreferences, SubtitleTrack};
use crate::subsync_auto::AutoSyncMpvCoordinator;

const ID: &str = "tt-original-audio-test";

#[derive(Default)]
pub(super) struct Recorder {
    audio: Mutex<Vec<AudioTrack>>,
    pub(super) subtitles: Mutex<Vec<SubtitleTrack>>,
    preferences: Mutex<Vec<Vec<String>>>,
    audio_selections: Mutex<Vec<i32>>,
    pub(super) subtitle_selections: Mutex<Vec<i32>>,
    pub(super) urls: Mutex<Vec<String>>,
}

impl Recorder {
    fn report_audio_selection(&self, index: i32) {
        for track in self.audio.lock().iter_mut() {
            track.is_selected = track.index == index;
        }
    }
}

#[async_trait::async_trait]
impl PlayerEngineController for Recorder {
    fn get_audio_tracks(&self) -> Vec<AudioTrack> {
        self.audio.lock().clone()
    }
    fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack> {
        self.subtitles.lock().clone()
    }
    fn apply_audio_language_preferences(&self, languages: &[String]) {
        self.preferences.lock().push(languages.to_vec());
    }
    fn select_audio_track(&self, index: i32) {
        self.audio_selections.lock().push(index);
        self.report_audio_selection(index);
    }
    fn select_subtitle_track(&self, index: i32) {
        self.subtitle_selections.lock().push(index);
        for track in self.subtitles.lock().iter_mut() {
            track.is_selected = track.index == index;
        }
    }
    fn set_subtitle_uri(&self, url: &str) {
        self.urls.lock().push(url.to_string());
    }
    fn clear_external_subtitle_and_select(&self, track_index: i32) {
        self.select_subtitle_track(track_index);
    }
}

fn device_language() -> String {
    DeviceLanguagePreferences::preferred_language_codes().remove(0)
}

fn original_language() -> String {
    if device_language().split('-').next() == Some("ja") { "ko".to_string() } else { "ja".to_string() }
}

fn audio(index: i32, label: &str, language: Option<&str>, is_selected: bool) -> AudioTrack {
    AudioTrack {
        index,
        id: (index + 1).to_string(),
        label: label.to_string(),
        language: language.map(str::to_string),
        is_selected,
    }
}

fn audio_tracks() -> Vec<AudioTrack> {
    vec![
        audio(0, "Dub", Some(&device_language()), true),
        audio(1, "Original", Some(&original_language()), false),
    ]
}

pub(super) fn attach(app: &App, session: &PlaybackSession, player: Arc<Recorder>, file_url: &str) {
    let platform = app.subsync_auto.desktop_auto_sync_mpv_platform.clone();
    let coordinator = AutoSyncMpvCoordinator::new(
        file_url.to_string(),
        HashMap::new(),
        Arc::new(|_: &str| HashMap::new()),
        Arc::new(|| None),
        platform,
        None,
    );
    let raw: Arc<dyn PlayerEngineController> = player;
    let controller = coordinator.wrap_auto_sync(raw, Arc::new(|_: &str, _: &str| {}));
    *session.engine.lock() = Some(SourceEngine { controller, coordinator });
}

struct Runtime {
    app: Arc<App>,
    session: Arc<PlaybackSession>,
    player: Arc<Recorder>,
}

impl Runtime {
    fn new(tracks: Vec<AudioTrack>, content_language: Option<String>) -> Self {
        Self::with_parent(tracks, content_language, ID)
    }

    fn with_parent(tracks: Vec<AudioTrack>, content_language: Option<String>, parent: &str) -> Self {
        let app = crate::testing::test_app(None);
        let repository = &app.player_settings.player_settings_repository;
        repository.set_preferred_audio_language("original".to_string());
        repository.set_preferred_subtitle_language("none".to_string());
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Test movie".to_string(),
                source_url: "https://example.com/video.mkv".to_string(),
                provider_name: Some("Test provider".to_string()),
                stream_title: Some("Dual audio".to_string()),
                video_id: ID.to_string(),
                parent_meta_id: parent.to_string(),
                parent_meta_type: "movie".to_string(),
                content_type: "movie".to_string(),
                content_language,
                ..Default::default()
            },
        );
        session.set_snapshot_for_test(PlayerPlaybackSnapshot {
            is_loading: false,
            is_playing: true,
            ..Default::default()
        });
        let player = Arc::new(Recorder::default());
        *player.audio.lock() = tracks;
        let runtime = Self { app, session, player };
        runtime.attach(runtime.player.clone());
        runtime.with_tracks(|t| {
            t.preference_restore_applied = true;
            t.preferred_subtitle_applied = true;
        });
        runtime
    }

    fn attach(&self, player: Arc<Recorder>) {
        attach(&self.app, &self.session, player, "file:///video.mkv");
    }

    fn with_tracks<T>(&self, change: impl FnOnce(&mut TrackState) -> T) -> T {
        change(&mut self.session.tracks.lock())
    }

    fn refresh(&self) {
        self.session.refresh_tracks();
    }

    /// `refreshAudioTracksIfChanged`
    fn poll(&self) {
        if self.session.audio_tracks_need_refresh() {
            self.session.refresh_tracks();
        }
    }

    fn selected_audio(&self) -> i32 {
        self.with_tracks(|t| t.selected_audio_index)
    }

    fn preferences(&self) -> Vec<Vec<String>> {
        self.player.preferences.lock().clone()
    }

    fn selections(&self) -> Vec<i32> {
        self.player.audio_selections.lock().clone()
    }

    fn publish_meta(&self, id: &str, language: Option<&str>, country: Option<&str>) {
        let meta: MetaDetails = serde_json::from_value(json!({
            "id": id, "type": "movie", "name": "Test movie", "language": language, "country": country,
        }))
        .expect("meta");
        self.app
            .content
            .meta_details_repository
            .ui_state
            .set(MetaDetailsUiState { meta: Some(meta), ..Default::default() });
    }

    fn publish_original_meta(&self) {
        self.publish_meta(ID, Some(&original_language()), Some("US"));
    }

    fn report_requested_original_selection(&self) {
        assert_eq!(self.preferences().last().and_then(|l| l.first().cloned()), Some(original_language()));
        assert!(self.selections().is_empty());
        self.player.report_audio_selection(1);
        self.poll();
    }

    fn expect_original(&self) {
        self.report_requested_original_selection();
        assert_eq!(self.selected_audio(), 1);
        assert!(self.selections().is_empty());
    }

    fn save_preference(&self, preference: PersistedPlayerTrackPreference) {
        self.app.player_settings.player_track_preference_storage.save(ID, &preference);
        self.with_tracks(|t| t.preference_restore_applied = false);
    }
}

#[tokio::test]
async fn details_available_before_playback_select_original_audio() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.publish_original_meta();
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn launch_language_selects_original_audio_without_details_state() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn fetched_player_metadata_supplies_the_original_language() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.publish_meta("another-title", Some(&device_language()), Some("US"));
    let fetched: MetaDetails = serde_json::from_value(json!({
        "id": ID, "type": "movie", "name": "Test movie", "language": original_language(), "country": "US",
    }))
    .expect("meta");
    runtime.app.content.meta_details_repository.cache_for_test(fetched);
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn original_language_arriving_after_tracks_replaces_device_audio() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.refresh();
    assert_eq!(runtime.selected_audio(), 0);
    runtime.publish_original_meta();
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn original_track_arriving_after_the_initial_scan_is_selected() {
    let runtime = Runtime::new(audio_tracks()[..1].to_vec(), None);
    runtime.publish_original_meta();
    runtime.refresh();
    assert_eq!(runtime.selected_audio(), 0);
    *runtime.player.audio.lock() = audio_tracks();
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn unrelated_details_do_not_override_the_playing_title_language() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.publish_meta("tt-unrelated-title", Some(&device_language()), None);
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn three_letter_tracks_receive_the_canonical_preference() {
    let tracks = vec![audio(0, "English dub", Some("eng"), true), audio(1, "Japanese", Some("jpn"), false)];
    let runtime = Runtime::new(tracks, Some("ja".to_string()));
    runtime.refresh();
    assert_eq!(runtime.preferences(), vec![vec!["ja".to_string()]]);
    assert!(runtime.selections().is_empty());
}

#[tokio::test]
async fn country_inference_does_not_override_an_explicit_launch_language() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.publish_meta(ID, None, Some("US"));
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn a_corrected_original_language_replaces_an_earlier_automatic_match() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.publish_meta(ID, Some(&device_language()), Some("US"));
    runtime.refresh();
    assert_eq!(runtime.selected_audio(), 0);
    runtime.publish_original_meta();
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn a_pending_track_refresh_upgrades_secondary_audio_when_the_original_appears() {
    let runtime = Runtime::new(audio_tracks()[..1].to_vec(), None);
    runtime
        .app
        .player_settings
        .player_settings_repository
        .set_secondary_preferred_audio_language(Some(device_language()));
    runtime.publish_original_meta();
    runtime.refresh();
    for _ in 0..12 {
        runtime.poll();
    }
    assert_eq!(runtime.selected_audio(), 0);
    *runtime.player.audio.lock() = audio_tracks();
    runtime.poll();
    runtime.expect_original();
}

#[tokio::test]
async fn a_manual_audio_selection_survives_automatic_refresh() {
    let runtime = Runtime::with_parent(audio_tracks(), Some(original_language()), "");
    runtime.refresh();
    runtime.report_requested_original_selection();
    assert_eq!(runtime.selected_audio(), 1);

    // Track id "1" is the first track.
    assert!(runtime.session.handle_track_control("selectAudioTrack", 1.0));
    runtime.refresh();

    assert_eq!(runtime.selected_audio(), 0);
    assert_eq!(runtime.selections(), vec![0]);
}

#[tokio::test]
async fn a_saved_audio_choice_survives_original_metadata_arriving_later() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.save_preference(PersistedPlayerTrackPreference {
        audio_language: Some(device_language()),
        ..Default::default()
    });
    runtime.publish_original_meta();
    runtime.refresh();
    assert_eq!(runtime.selected_audio(), 0);
    assert_eq!(runtime.selections(), vec![0]);
    assert!(runtime.preferences().is_empty());
}

#[tokio::test]
async fn a_missing_saved_track_does_not_block_original_audio() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.save_preference(PersistedPlayerTrackPreference {
        audio_track_id: Some("missing-track".to_string()),
        ..Default::default()
    });
    runtime.publish_original_meta();
    runtime.refresh();
    runtime.expect_original();
}

#[tokio::test]
async fn an_explicit_language_preference_keeps_priority_over_original_metadata() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.app.player_settings.player_settings_repository.set_preferred_audio_language(device_language());
    runtime.publish_original_meta();
    runtime.refresh();
    assert_eq!(runtime.selected_audio(), 0);
    assert!(runtime.selections().is_empty());
}

#[tokio::test]
async fn a_same_language_track_chosen_by_the_engine_is_preserved() {
    let mut tracks = audio_tracks();
    for track in &mut tracks {
        track.is_selected = false;
    }
    tracks.push(audio(2, "Original surround default", Some(&original_language()), true));
    let runtime = Runtime::new(tracks, Some(original_language()));
    runtime.refresh();
    for _ in 0..12 {
        runtime.poll();
    }
    assert_eq!(runtime.preferences(), vec![vec![original_language()]]);
    assert_eq!(runtime.selected_audio(), 2);
    assert!(runtime.selections().is_empty());
}

#[tokio::test]
async fn an_unmatched_language_leaves_the_fallback_selection_to_the_engine() {
    let tracks = vec![audio(0, "First track", Some("fr"), false), audio(1, "Container default", Some("de"), true)];
    let runtime = Runtime::new(tracks, Some("ja".to_string()));
    runtime
        .app
        .player_settings
        .player_settings_repository
        .set_secondary_preferred_audio_language(Some("en".to_string()));
    runtime.refresh();
    runtime.poll();
    assert_eq!(runtime.preferences(), vec![vec!["ja".to_string(), "en".to_string()]]);
    assert_eq!(runtime.selected_audio(), 1);
    assert!(runtime.selections().is_empty());
}

#[tokio::test]
async fn the_default_preference_clears_previously_configured_languages() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.refresh();
    runtime.app.player_settings.player_settings_repository.set_preferred_audio_language("default".to_string());
    runtime.refresh();
    assert_eq!(runtime.preferences(), vec![vec![original_language()], Vec::new()]);
    assert!(runtime.selections().is_empty());
}

#[tokio::test]
async fn native_selection_updates_do_not_reapply_automatic_preferences() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.refresh();
    runtime.report_requested_original_selection();
    for _ in 0..12 {
        runtime.poll();
    }
    assert_eq!(runtime.preferences(), vec![vec![original_language()]]);
    assert!(runtime.with_tracks(|t| t.preferred_audio_applied));
}

#[tokio::test]
async fn language_updates_with_the_same_track_count_reapply_preferences() {
    let mut unnamed = audio_tracks();
    for track in &mut unnamed {
        track.language = None;
    }
    let runtime = Runtime::new(unnamed, Some(original_language()));
    runtime.refresh();
    *runtime.player.audio.lock() = audio_tracks();
    runtime.poll();
    assert_eq!(runtime.preferences(), vec![vec![original_language()], vec![original_language()]]);
}

#[tokio::test]
async fn a_replacement_player_receives_the_current_preferences() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    runtime.refresh();
    let replacement = Arc::new(Recorder::default());
    *replacement.audio.lock() = audio_tracks();
    // A new player only comes with a new source, which resets the track state.
    runtime.attach(replacement.clone());
    runtime.session.reset_track_state();
    runtime.with_tracks(|t| t.preference_restore_applied = true);
    runtime.refresh();
    assert_eq!(*replacement.preferences.lock(), vec![vec![original_language()]]);
}

#[tokio::test]
async fn an_empty_initial_track_list_does_not_consume_the_saved_audio_choice() {
    let runtime = Runtime::new(Vec::new(), None);
    runtime.save_preference(PersistedPlayerTrackPreference {
        audio_language: Some(device_language()),
        ..Default::default()
    });
    // Only the restore runs on the empty list, as in the Kotlin case.
    runtime.session.restore_persisted_track_preference(&runtime.app);
    assert!(!runtime.with_tracks(|t| t.user_explicit_audio));

    *runtime.player.audio.lock() = audio_tracks();
    runtime.publish_original_meta();
    runtime.refresh();

    assert!(runtime.with_tracks(|t| t.user_explicit_audio));
    assert_eq!(runtime.selected_audio(), 0);
    assert_eq!(runtime.selections(), vec![0]);
    assert!(runtime.preferences().is_empty());
}

#[tokio::test]
async fn a_manual_choice_survives_new_tracks_and_corrected_original_metadata() {
    let runtime = Runtime::with_parent(audio_tracks(), Some(original_language()), "");
    runtime.refresh();
    assert!(runtime.session.handle_track_control("selectAudioTrack", 1.0));
    runtime.player.audio.lock().push(audio(2, "Another original track", Some(&original_language()), false));
    runtime.publish_meta("", Some("fr"), None);

    runtime.poll();

    assert_eq!(runtime.preferences(), vec![vec![original_language()]]);
    assert_eq!(runtime.selected_audio(), 0);
}

#[tokio::test]
async fn an_asynchronous_audio_selection_reevaluates_forced_subtitles() {
    let runtime = Runtime::new(audio_tracks(), Some(original_language()));
    let subtitle = |index: i32, label: &str, is_forced: bool| SubtitleTrack {
        index,
        id: format!("s{}", index + 1),
        label: label.to_string(),
        language: Some(device_language()),
        is_forced,
        ..Default::default()
    };
    *runtime.player.subtitles.lock() = vec![subtitle(0, "Full subtitles", false), subtitle(1, "Forced subtitles", true)];
    let repository = &runtime.app.player_settings.player_settings_repository;
    repository.set_preferred_subtitle_language(device_language());
    let mut style = repository.ui_state.value().subtitle_style.clone();
    style.use_forced_subtitles = true;
    repository.set_subtitle_style(style);
    runtime.with_tracks(|t| t.preferred_subtitle_applied = false);

    runtime.refresh();
    runtime.poll();
    assert_eq!(runtime.with_tracks(|t| t.selected_subtitle_index), 1);

    runtime.report_requested_original_selection();

    assert_eq!(runtime.with_tracks(|t| t.selected_subtitle_index), 0);
    assert_eq!(*runtime.player.subtitle_selections.lock(), vec![1, 0]);
}

/// ForcedSubtitleAutoSelectionTest.kt: a forced track the player picked itself while add-on subtitles load.
fn forced(language: &str) -> Runtime {
    let runtime = Runtime::new(vec![audio(0, "English", Some("eng"), true)], None);
    let repository = &runtime.app.player_settings.player_settings_repository;
    repository.set_preferred_audio_language("en".to_string());
    repository.set_preferred_subtitle_language("en".to_string());
    let mut style = repository.ui_state.value().subtitle_style.clone();
    style.use_forced_subtitles = true;
    repository.set_subtitle_style(style);
    let track = |index: i32, language: &str, is_forced: bool, is_selected: bool| SubtitleTrack {
        index,
        id: format!("track-{index}"),
        label: format!("Track {index}"),
        language: Some(language.to_string()),
        is_forced,
        is_selected,
        ..Default::default()
    };
    *runtime.player.subtitles.lock() = vec![track(0, "eng", false, false), track(1, language, true, true)];
    runtime.app.player_settings.subtitle_repository.is_loading.set(true);
    runtime.with_tracks(|t| t.preferred_subtitle_applied = false);
    runtime.refresh();
    runtime.refresh();
    runtime
}

#[tokio::test]
async fn a_wrong_language_forced_track_is_turned_off_while_addon_subtitles_load() {
    let runtime = forced("rus");
    assert_eq!(*runtime.player.subtitle_selections.lock(), vec![-1]);
    assert_eq!(runtime.with_tracks(|t| t.selected_subtitle_index), -1);
}

#[tokio::test]
async fn a_matching_forced_track_is_kept_while_addon_subtitles_load() {
    let runtime = forced("eng");
    assert_eq!(runtime.with_tracks(|t| t.selected_subtitle_index), 1);
}

#[tokio::test]
async fn playback_starts_paused_until_the_track_choice_is_made() {
    let runtime = Runtime::new(audio_tracks(), None);
    runtime.publish_original_meta();
    let session = &runtime.session;
    let generation = session.generation();
    // "Original" audio is a choice to wait for; no subtitles are wanted.
    assert!(!session.attach_request(&runtime.app).play_when_ready);
    assert_eq!(session.startup_hold(), Some(StartupHold { audio: true, subtitle: false }));
    session.release_startup_hold(generation, None, Duration::ZERO);
    assert!(session.startup_hold().is_some());

    runtime.refresh();
    runtime.poll();
    session.release_startup_hold(generation, None, Duration::ZERO);
    assert_eq!(session.startup_hold(), None);
}

#[tokio::test]
async fn a_choice_that_never_lands_does_not_keep_playback_paused() {
    let runtime = Runtime::new(audio_tracks(), None);
    let session = &runtime.session;
    let generation = session.generation();
    for (loaded_for, waited) in [(Some(Duration::from_secs(3)), Duration::ZERO), (None, Duration::from_secs(30))] {
        session.attach_request(&runtime.app);
        assert!(session.startup_hold().is_some());
        session.release_startup_hold(generation, loaded_for, waited);
        assert_eq!(session.startup_hold(), None);
    }
}

/// Add-on subtitles usually arrive after the first selection pass, which then found nothing to turn on.
#[tokio::test]
async fn a_second_language_addon_subtitle_arriving_later_is_selected() {
    let runtime = Runtime::new(audio_tracks(), None);
    let repository = &runtime.app.player_settings.player_settings_repository;
    repository.set_preferred_audio_language("default".to_string());
    repository.set_preferred_subtitle_language("no".to_string());
    repository.set_secondary_preferred_subtitle_language(Some("es".to_string()));
    *runtime.player.subtitles.lock() = vec![SubtitleTrack {
        index: 0,
        id: "s1".to_string(),
        label: "Portuguese".to_string(),
        language: Some("por".to_string()),
        ..Default::default()
    }];
    let subtitles = &runtime.app.player_settings.subtitle_repository;
    subtitles.is_loading.set(true);
    runtime.with_tracks(|t| t.preferred_subtitle_applied = false);
    runtime.refresh();
    runtime.refresh();
    assert_eq!(runtime.with_tracks(|t| t.selected_addon_id.clone()), None);
    // The selection is given up on while add-ons are still loading.
    runtime.with_tracks(|t| t.preferred_subtitle_applied = true);

    let addon = |code: &str| {
        serde_json::from_value::<AddonSubtitle>(json!({
            "id": code, "url": format!("https://example.com/{code}.srt"), "language": code, "display": code,
        }))
        .expect("subtitle")
    };
    subtitles.addon_subtitles.set(vec![addon("ger"), addon("spa")]);
    subtitles.is_loading.set(false);
    runtime.refresh();
    let selected = runtime.with_tracks(|t| t.selected_addon_id.clone());
    assert!(selected.is_some_and(|key| key.contains("spa.srt")));
}
