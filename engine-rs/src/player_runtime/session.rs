//! Headless port of the player screen runtime (PlayerScreen.kt, PlayerScreenRuntime*.kt) as the desktop
//! engine runs it: one `PlaybackSession` per playback, driven by the native player's events
//! (`crate::native::PlayerSession`) instead of Compose effects. A source or episode switch happens in
//! place: the active source changes and the per-source work restarts (`start_source`).
//!
//! Here: the attach effect of `PlatformPlayerSurface` (PlayerEngine.desktop.kt) with the startup language
//! hints, the snapshot poll and `updatePlaybackSnapshot`, the progress effect of
//! BindPlayerUiVisibilityEffects, the identity reset, the basic control actions, `requestBack` and dispose.
//!
//! Split out: the active source (session_state.rs), in-place switching (session_switch.rs), the sources and
//! episodes panels (session_sources.rs, session_episodes.rs), next episode and still watching, source
//! fallback (session_fallback.rs), tracks and subtitles (session_tracks.rs, session_addon_subtitles.rs,
//! session_style.rs, session_engine.rs), scrobbling and add-on player events (session_events.rs), intro
//! submission, parental guide and stream info (session_info.rs), watch party (session_party.rs), presence,
//! picture-in-picture and display sleep (session_presence.rs), skip intervals and the sleep timer.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::app::App;
use crate::native::seekr::{http_fetch, seekr_query, SeekrLookup};
use crate::native::{AttachRequest, PlayerEvent, PlayerEventSink, PlayerSession, SeekPreview};
use crate::player_runtime::PlayerPlaybackSnapshot;
use crate::tracking::TrackingScrobbleAction;
use crate::watch::is_short_placeholder_duration;

use super::session_state::ActiveSource;

/// PlayerScreenSupport.kt
pub const PLAYBACK_PROGRESS_PERSIST_INTERVAL_MS: i64 = 60_000;
/// PlayerScreenSupport.kt
pub const PLAYER_SEEK_PROGRESS_SYNC_DEBOUNCE_MS: u64 = 700;

/// The PlayerScreen parameters NativePlayback.kt passes (PlayerScreenArgs.kt subset the engine uses).
#[derive(Clone, Debug, Default)]
pub struct PlaybackArgs {
    pub profile_id: i32,
    pub title: String,
    pub source_url: String,
    pub source_headers: Vec<(String, String)>,
    pub source_response_headers: Vec<(String, String)>,
    pub clear_keys: Option<String>,
    pub external_subtitles: Vec<crate::streams::StreamSubtitle>,
    pub stream_type: Option<String>,
    pub provider_name: Option<String>,
    pub provider_addon_id: Option<String>,
    pub stream_title: Option<String>,
    pub stream_subtitle: Option<String>,
    pub initial_binge_group: Option<String>,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub content_type: String,
    pub video_id: String,
    pub logo: Option<String>,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub pause_description: String,
    pub initial_position_ms: i64,
    pub initial_progress_fraction: Option<f32>,
    pub content_language: Option<String>,
    pub source_from_link_cache: bool,
    pub source_auto_selected: bool,
    /// The picked stream (Kotlin `activeStream`).
    pub stream: Option<crate::streams::StreamItem>,
}

/// `onBack(release)` of NativePlayback: the host gives the runtime its "after release" and "release failed"
/// callbacks.
pub type ReleaseFn = Box<dyn FnOnce(Box<dyn FnOnce() + Send>, Box<dyn FnOnce(String) + Send>) + Send>;
pub type OnBack = Arc<dyn Fn(ReleaseFn) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SnapshotSignals {
    is_playing: bool,
    is_loading: bool,
    is_ended: bool,
    duration_ms: i64,
    position_seconds: i64,
}

impl SnapshotSignals {
    fn of(snapshot: &PlayerPlaybackSnapshot) -> Self {
        Self {
            is_playing: snapshot.is_playing,
            is_loading: snapshot.is_loading,
            is_ended: snapshot.is_ended,
            duration_ms: snapshot.duration_ms,
            position_seconds: snapshot.position_ms / 1000,
        }
    }
}

struct RuntimeState {
    snapshot: PlayerPlaybackSnapshot,
    signals: Option<SnapshotSignals>,
    previous_is_playing: bool,
    last_progress_persist_epoch_ms: i64,
    should_play: bool,
    error_message: Option<String>,
    scrubbing_position_ms: Option<i64>,
    is_scrubbing_timeline: bool,
    seek_progress_sync_job: Option<JoinHandle<()>>,
    initial_load_completed: bool,
    initial_seek_applied: bool,
    controls_visible: bool,
    disposed: bool,
    /// Set while playback waits, paused, for the first audio / subtitle choice (session_tracks.rs).
    startup_hold: Option<super::session_tracks::StartupHold>,
}

/// PlayerScreenRuntime for one playback.
pub struct PlaybackSession {
    app: Weak<App>,
    pub args: PlaybackArgs,
    /// What is playing now (session_state.rs).
    pub(super) active: Mutex<ActiveSource>,
    state: Mutex<RuntimeState>,
    player: Mutex<Option<PlayerSession>>,
    /// The controller of the active source (session_engine.rs).
    pub(super) engine: Mutex<Option<super::session_engine::SourceEngine>>,
    on_back: Mutex<Option<OnBack>>,
    presented: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
    /// Tasks that live as long as the playback.
    tasks: Mutex<Vec<JoinHandle<()>>>,
    /// Tasks of the active source; restarted by every switch.
    item_tasks: Mutex<Vec<JoinHandle<()>>>,
    generation: AtomicU64,
    release_started: AtomicBool,
    controls: Mutex<ControlsState>,
    /// SleepTimerRuntime.kt state (session_sleep.rs).
    pub(super) sleep_timer: Mutex<super::sleep_timer::SleepTimerState>,
    /// The episode the sleep timer last saw.
    pub(super) sleep_timer_episode: Mutex<Option<String>>,
    /// Skip intro / recap / outro state (session_skip.rs).
    pub(super) skip: Mutex<super::session_skip::SkipState>,
    /// Sources panel state (session_sources.rs).
    pub(super) sources: Mutex<super::session_sources::SourcesState>,
    /// Episodes panel state (session_episodes.rs).
    pub(super) episodes: Mutex<super::session_episodes::EpisodesState>,
    /// Track and subtitle selection (session_tracks.rs).
    pub(super) tracks: Mutex<super::session_tracks::TrackState>,
    pub(super) next_episode: Mutex<super::session_next_episode::NextEpisodeState>,
    pub(super) still_watching: Mutex<super::session_still_watching::StillWatchingState>,
    pub(super) fallback: Mutex<super::session_fallback::FallbackState>,
    pub(super) events: Mutex<super::session_events::ScrobbleState>,
    pub(super) info: Mutex<super::session_info::InfoState>,
    pub(super) party_player: Mutex<super::session_party::PartyPlayerState>,
    /// PlayerScreen `onOpenPartyMedia` (session_party.rs).
    on_open_party: Mutex<Option<Arc<dyn Fn(serde_json::Value) + Send + Sync>>>,
}

/// The controls payload the runtime keeps (PlayerControlsState) and the last structure key sent
/// (NativePlayerController.updateControls skips a send when only the playback position changed).
struct ControlsState {
    scalars: serde_json::Map<String, serde_json::Value>,
    arrays: serde_json::Map<String, serde_json::Value>,
    party: super::session_controls::PlayerControlPartyState,
    last_sent_key: Option<String>,
}

impl PlaybackSession {
    pub fn new(app: &Arc<App>, args: PlaybackArgs) -> Arc<Self> {
        let active = ActiveSource::from_args(&args);
        let fallback = super::session_fallback::FallbackState::new(&args);
        let initial_seek_applied =
            args.initial_position_ms <= 0 && !args.initial_progress_fraction.is_some_and(|f| f > 0.0);
        Arc::new(Self {
            app: Arc::downgrade(app),
            args,
            active: Mutex::new(active),
            state: Mutex::new(RuntimeState {
                snapshot: PlayerPlaybackSnapshot::default(),
                signals: None,
                previous_is_playing: false,
                last_progress_persist_epoch_ms: 0,
                should_play: true,
                error_message: None,
                scrubbing_position_ms: None,
                is_scrubbing_timeline: false,
                seek_progress_sync_job: None,
                initial_load_completed: false,
                initial_seek_applied,
                controls_visible: false,
                disposed: false,
                startup_hold: None,
            }),
            player: Mutex::new(None),
            engine: Mutex::new(None),
            on_back: Mutex::new(None),
            presented: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
            item_tasks: Mutex::new(Vec::new()),
            generation: AtomicU64::new(0),
            release_started: AtomicBool::new(false),
            controls: Mutex::new(ControlsState {
                scalars: super::session_controls::controls_defaults(),
                arrays: super::session_controls::controls_default_arrays(),
                party: Default::default(),
                last_sent_key: None,
            }),
            sleep_timer: Mutex::new(Default::default()),
            sleep_timer_episode: Mutex::new(None),
            skip: Mutex::new(Default::default()),
            sources: Mutex::new(Default::default()),
            episodes: Mutex::new(Default::default()),
            tracks: Mutex::new(Default::default()),
            next_episode: Mutex::new(Default::default()),
            still_watching: Mutex::new(Default::default()),
            fallback: Mutex::new(fallback),
            events: Mutex::new(Default::default()),
            info: Mutex::new(Default::default()),
            party_player: Mutex::new(Default::default()),
            on_open_party: Mutex::new(None),
        })
    }

    pub(super) fn app(&self) -> Option<Arc<App>> {
        self.app.upgrade()
    }

    /// One field of the controls payload (for the session_* files).
    pub(super) fn control_scalar(&self, key: &str) -> Option<serde_json::Value> {
        self.controls.lock().scalars.get(key).cloned()
    }

    pub(super) fn set_control_scalar(&self, key: &str, value: serde_json::Value) {
        self.controls.lock().scalars.insert(key.to_string(), value);
    }

    pub(super) fn control_array(&self, key: &str) -> Option<Vec<serde_json::Value>> {
        self.controls.lock().arrays.get(key).and_then(|v| v.as_array().cloned())
    }

    pub(super) fn set_control_array(&self, key: &str, value: serde_json::Value) {
        self.controls.lock().arrays.insert(key.to_string(), value);
    }

    pub(super) fn set_party_controls(&self, party: super::session_controls::PlayerControlPartyState) {
        self.controls.lock().party = party;
    }

    /// Adds one to a token the overlay watches for changes.
    pub(super) fn bump_token(&self, key: &str) {
        let mut controls = self.controls.lock();
        let next = controls.scalars.get(key).and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        controls.scalars.insert(key.to_string(), json!(next));
    }

    /// The player's own toast (`playerNotificationMessage`).
    pub(super) fn notify(&self, message: &str) {
        self.set_control_scalar("notificationMessage", json!(message));
        self.bump_token("notificationToken");
        self.push_controls_now();
    }

    pub(super) fn push_controls_now(&self) {
        self.push_controls();
    }

    /// Runs a task for this playback; it is aborted when the session is disposed.
    pub(super) fn spawn_session_task(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        if self.state.lock().disposed {
            return;
        }
        let handle = tokio::spawn(task);
        let mut tasks = self.tasks.lock();
        tasks.retain(|t| !t.is_finished());
        tasks.push(handle);
    }

    /// Runs a task for the active source; the next switch aborts it.
    pub(super) fn spawn_item_task(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        if self.state.lock().disposed {
            return;
        }
        let handle = tokio::spawn(task);
        self.item_tasks.lock().push(handle);
    }

    /// Changes with every switch; a task holding an old number is stale.
    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(super) fn bump_generation(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn is_disposed(&self) -> bool {
        self.state.lock().disposed
    }

    pub(super) fn is_scrubbing_timeline(&self) -> bool {
        self.state.lock().is_scrubbing_timeline
    }

    pub(super) fn should_play_now(&self) -> bool {
        self.state.lock().should_play
    }

    pub(super) fn set_should_play(&self, should_play: bool) {
        self.state.lock().should_play = should_play;
    }

    pub(super) fn startup_hold(&self) -> Option<super::session_tracks::StartupHold> {
        self.state.lock().startup_hold
    }

    pub(super) fn end_startup_hold(&self) {
        self.state.lock().startup_hold = None;
    }

    pub(super) fn set_controls_visible(&self, visible: bool) {
        let changed = std::mem::replace(&mut self.state.lock().controls_visible, visible) != visible;
        if changed {
            self.push_controls();
        }
    }

    pub(super) fn controls_visible(&self) -> bool {
        self.state.lock().controls_visible
    }

    pub(super) fn initial_load_completed(&self) -> bool {
        self.state.lock().initial_load_completed
    }

    pub(super) fn set_initial_load_completed(&self, completed: bool) {
        self.state.lock().initial_load_completed = completed;
    }

    pub(super) fn initial_seek_applied(&self) -> bool {
        self.state.lock().initial_seek_applied
    }

    pub(super) fn set_error(&self, message: Option<String>) {
        let mut state = self.state.lock();
        if message.is_some() {
            state.scrubbing_position_ms = None;
            state.is_scrubbing_timeline = false;
            state.controls_visible = true;
        }
        state.error_message = message;
    }

    pub(super) fn schedule_progress_sync_after_seek_now(self: &Arc<Self>) {
        self.schedule_progress_sync_after_seek();
    }

    pub fn set_on_open_party(&self, open: Arc<dyn Fn(serde_json::Value) + Send + Sync>) {
        *self.on_open_party.lock() = Some(open);
    }

    /// Closes the player and asks the screens to open the party's title.
    pub(super) fn open_party_media(self: &Arc<Self>, media: serde_json::Value) {
        let open = self.on_open_party.lock().clone();
        self.request_back();
        if let Some(open) = open {
            open(media);
        }
    }

    pub(super) fn clear_scrubbing(&self) {
        let mut state = self.state.lock();
        state.is_scrubbing_timeline = false;
        state.scrubbing_position_ms = None;
    }

    pub fn set_on_back(&self, on_back: OnBack) {
        *self.on_back.lock() = Some(on_back);
    }

    /// Resolves when the controls page is showing (Ok) or could not be shown (Err with the Kotlin text).
    pub fn presentation(&self) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        *self.presented.lock() = Some(tx);
        rx
    }

    pub fn snapshot(&self) -> PlayerPlaybackSnapshot {
        self.state.lock().snapshot.clone()
    }

    pub fn error_message(&self) -> Option<String> {
        self.state.lock().error_message.clone()
    }

    /// Lets the tests of the other session modules put the player somewhere in a file.
    #[cfg(test)]
    pub(super) fn set_snapshot_for_test(&self, snapshot: PlayerPlaybackSnapshot) {
        self.state.lock().snapshot = snapshot;
    }

    /// Kotlin `DesktopPlayerPictureInPicture.isEnabled` for the player of this session.
    pub fn is_in_picture_in_picture(&self) -> bool {
        self.player.lock().as_ref().is_some_and(|p| p.is_picture_in_picture_active())
    }

    pub fn player(&self) -> Option<PlayerSession> {
        self.player.lock().clone()
    }

    /// The DisposableEffect(Unit) entry of BindPlayerRuntimeEffects, and the controls fields
    /// PlayerScreenRuntimeUi.kt fills from the launch and the player settings.
    pub fn enter(self: &Arc<Self>, app: &Arc<App>) {
        app.player_runtime.player_streams_repository.pause_search_for_playback();
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        self.set_control_scalar("holdToSpeedEnabled", json!(settings.hold_to_speed_enabled));
        self.set_control_scalar(
            "holdToSpeedValue",
            super::session_controls::float_field("holdToSpeedValue", Some(settings.hold_to_speed_value)),
        );
        self.set_control_scalar("subtitleStyle", super::session_controls::subtitle_style_json(&settings.subtitle_style));
        self.publish_resize_label(settings.resize_mode);
        self.publish_theme(app);
        self.publish_metadata();
    }

    /// The player takes the app's theme colours.
    fn publish_theme(&self, app: &Arc<App>) {
        let repository = &app.account.theme_settings_repository;
        repository.ensure_loaded();
        let (scalars, gradient) = super::session_controls::theme_controls(
            repository.selected_theme.value(),
            &repository.custom_theme_colors.value(),
        );
        for (key, value) in scalars {
            self.set_control_scalar(key, json!(value));
        }
        self.set_control_array("themeAccentGradientColors", json!(gradient));
    }

    /// The controls fields that describe what is playing (they change with a switch).
    pub(super) fn publish_metadata(&self) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let a = self.active();
        let args = &self.args;
        let episode_text = match (a.season, a.episode, a.episode_title.as_deref()) {
            (Some(s), Some(e), Some(t)) if !t.trim().is_empty() => format!("S{s} E{e} • {t}"),
            _ => String::new(),
        };
        let provider = a.provider_name.clone().unwrap_or_default();
        let episode_info = match (a.season, a.episode) {
            (Some(s), Some(e)) => format!("S{s} E{e}"),
            _ => provider.clone(),
        };
        let description = if a.pause_description.is_empty() {
            a.stream_subtitle.clone().unwrap_or_default()
        } else {
            a.pause_description.clone()
        };
        // A picture stored by a Plex server needs the account token added.
        let artwork = |link: Option<String>| -> String {
            let Some(link) = link else { return String::new() };
            if crate::servers::PlexArtwork::needs_token(&link) {
                crate::servers::PlexArtwork::signed_url(&app.core, &link).unwrap_or(link)
            } else {
                link
            }
        };
        let opening_artwork = artwork(args.background.clone().or_else(|| args.poster.clone()));
        let logo = artwork(args.logo.clone());
        let mut controls = self.controls.lock();
        let m = &mut controls.scalars;
        m.insert("title".into(), json!(args.title));
        m.insert("episodeText".into(), json!(episode_text));
        m.insert("streamTitle".into(), json!(a.stream_title.clone().unwrap_or_default()));
        m.insert("providerName".into(), json!(provider));
        m.insert("pauseOverlayEnabled".into(), json!(settings.pause_overlay_enabled));
        m.insert("pauseOverlayLogo".into(), json!(logo));
        m.insert("pauseOverlayEpisodeInfo".into(), json!(episode_info));
        m.insert("pauseOverlayEpisodeTitle".into(), json!(a.episode_title.clone().unwrap_or_default()));
        m.insert("pauseOverlayDescription".into(), json!(description));
        m.insert("openingArtwork".into(), json!(opening_artwork));
        m.insert("openingLogo".into(), json!(logo));
        m.insert("openingTitle".into(), json!(args.title));
        m.insert("showSources".into(), json!(!a.video_id.trim().is_empty()));
        m.insert("showEpisodes".into(), json!(self.is_series()));
    }

    /// NativePlayerController.updateControls: sends the payload when anything but the playback position changed.
    fn push_controls(&self) {
        let Some(player) = self.player() else { return };
        let app = self.app();
        let settings = app.as_ref().map(|a| a.player_settings.player_settings_repository.ui_state.value());
        let snapshot = self.snapshot();
        let seek_previews = match app.as_ref() {
            Some(app) => {
                // The setting can change on the settings screen while this plays.
                self.sync_resize_mode(app);
                player.set_seek_preview(self.seek_preview_config(app));
                player.seek_preview_available()
            }
            None => false,
        };
        let (should_play, error, controls_visible, load_completed, scrubbing) = {
            let state = self.state.lock();
            (
                state.should_play,
                state.error_message.clone(),
                state.controls_visible,
                state.initial_load_completed,
                state.scrubbing_position_ms,
            )
        };
        let displayed_position = scrubbing.unwrap_or(snapshot.position_ms);
        let is_fullscreen = app.as_ref().map(|a| a.native.is_fullscreen()).unwrap_or(false);
        let show_opening =
            settings.as_ref().is_some_and(|s| s.show_loading_overlay) && !load_completed && error.is_none();
        let opening_message = crate::player_runtime::player_loading_status_message(
            settings.as_ref().is_some_and(|s| s.show_player_loading_status),
            true,
            &snapshot,
        )
        .unwrap_or_default();
        let mut controls = self.controls.lock();
        {
            let m = &mut controls.scalars;
            m.insert("playbackSpeedLabel".into(), json!(super::session_controls::format_playback_speed_label(snapshot.playback_speed)));
            m.insert("playbackErrorMessage".into(), json!(error.unwrap_or_default()));
            m.insert("volumeLevel".into(), super::session_controls::float_field("volumeLevel", Some(player.volume())));
            m.insert("isFullscreen".into(), json!(is_fullscreen));
            m.insert("isInPip".into(), json!(player.is_picture_in_picture_active()));
            m.insert("seekPreviewThumbnails".into(), json!(seek_previews));
            m.insert("controlsVisible".into(), json!(controls_visible));
            m.insert("showOpeningOverlay".into(), json!(show_opening));
            m.insert("openingMessage".into(), json!(opening_message));
            // Structure key: the playback fields are zeroed (nativeControlsStructureKey).
            m.insert("isPlaying".into(), json!(false));
            m.insert("isLoading".into(), json!(false));
            m.insert("durationMs".into(), json!(0));
            m.insert("positionMs".into(), json!(0));
            m.insert("bufferedPositionMs".into(), json!(0));
        }
        let mut key = super::session_controls::to_controls_json(&controls.scalars, &controls.arrays, &controls.party);
        // Play state changes must reach the overlay even though the payload carries them zeroed in the key.
        key.push_str(if should_play { "|play" } else { "|pause" });
        key.push_str(if snapshot.is_loading { "|loading" } else { "" });
        key.push_str(&format!("|{}", snapshot.duration_ms));
        if controls.last_sent_key.as_deref() == Some(key.as_str()) {
            return;
        }
        controls.last_sent_key = Some(key);
        {
            let m = &mut controls.scalars;
            m.insert("isPlaying".into(), json!(should_play));
            m.insert("isLoading".into(), json!(snapshot.is_loading));
            m.insert("durationMs".into(), json!(snapshot.duration_ms));
            m.insert("positionMs".into(), json!(displayed_position));
            m.insert("bufferedPositionMs".into(), json!(snapshot.buffered_position_ms.max(0)));
        }
        let payload = super::session_controls::to_controls_json(&controls.scalars, &controls.arrays, &controls.party);
        drop(controls);
        player.update_controls(&payload);
    }

    /// PlayerScreenRuntimeUi.kt `seekPreview`, with the Seekr lookup of NativePlayerController.kt.
    pub(super) fn seek_preview_config(&self, app: &Arc<App>) -> SeekPreview {
        let thumbnails = app.player_settings.player_settings_repository.ui_state.value().seek_preview_enabled;
        let active = self.active();
        let content_type = Some(self.args.content_type.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(self.args.parent_meta_type.as_str());
        // The user's own key; without it Seekr is never contacted.
        let api_key = app.core.storage.store("nuvio_player_settings").get_string("seekr_api_key").unwrap_or_default();
        let seekr = (!api_key.is_empty())
            .then(|| seekr_query(&self.args.parent_meta_id, content_type, active.season, active.episode))
            .flatten()
            .and_then(|query| {
                let runtime = tokio::runtime::Handle::try_current().ok()?;
                let fetch = http_fetch(app.core.clone(), runtime);
                Some(SeekrLookup::new(api_key, query, self.snapshot().duration_ms, fetch))
            });
        SeekPreview { thumbnails, seekr }
    }

    /// The first guess of the title's languages for "original" (PlayerScreenRuntimeUi.kt): the title's
    /// language, then its country, then the launch language. `preferred_audio_targets`, used once playing,
    /// puts the launch language before the country, as Kotlin does.
    fn startup_audio_targets(&self, app: &Arc<App>) -> Vec<String> {
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let cached_meta = app
            .content
            .meta_details_repository
            .peek(&self.args.parent_meta_type, &self.args.parent_meta_id);
        let original = crate::player_settings::resolve_content_language(
            cached_meta.as_ref().and_then(|m| m.language.as_deref()),
            cached_meta.as_ref().and_then(|m| m.country.as_deref()),
        )
        .or_else(|| self.args.content_language.clone());
        crate::player_settings::resolve_preferred_audio_language_targets(
            &settings.preferred_audio_language,
            settings.secondary_preferred_audio_language.as_deref(),
            &crate::player_settings::DeviceLanguagePreferences::preferred_language_codes(),
            original.as_deref(),
        )
    }

    /// PlayerScreenRuntimeUi.kt startup language hints + PlayerEngine.desktop.kt attach request. Also decides
    /// whether this source starts held until its tracks are chosen.
    pub fn attach_request(&self, app: &Arc<App>) -> AttachRequest {
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let active = self.active();
        let persisted = app.player_settings.player_track_preference_storage.load(&self.args.parent_meta_id);
        // startupAudioSelectionRequired
        let present = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        let audio_required = persisted
            .as_ref()
            .is_some_and(|p| present(&p.audio_track_id) || present(&p.audio_language) || present(&p.audio_name))
            || crate::player_settings::normalize_language_code(Some(settings.preferred_audio_language.as_str()))
                .as_deref()
                != Some(crate::player_settings::AudioLanguageOption::DEFAULT)
            || present(&settings.secondary_preferred_audio_language);
        let persisted_audio = persisted
            .as_ref()
            .and_then(|p| p.audio_language.clone())
            .filter(|l| !l.trim().is_empty());
        let device_languages = crate::player_settings::DeviceLanguagePreferences::preferred_language_codes();
        let audio_targets = match persisted_audio {
            Some(language) => vec![language],
            None => self.startup_audio_targets(app),
        };
        let preferred_audio_languages = crate::player_settings::expand_audio_language_targets_for_mpv(&audio_targets);
        let persisted_type = persisted.as_ref().and_then(|p| p.subtitle_type.clone());
        let persisted_subtitle = persisted
            .as_ref()
            .and_then(|p| p.subtitle_language.clone())
            .filter(|l| !l.trim().is_empty());
        let subtitle_targets: Vec<String> = match (&persisted_type, persisted_subtitle) {
            (Some(t), Some(language)) if t == crate::player_settings::PersistedSubtitleSelectionType::INTERNAL => vec![language],
            (Some(_), _) => Vec::new(),
            (None, _) if settings.subtitle_style.use_forced_subtitles => Vec::new(),
            (None, _) => crate::player_settings::resolve_preferred_subtitle_language_targets(
                &settings.preferred_subtitle_language,
                settings.secondary_preferred_subtitle_language.as_deref(),
                &device_languages,
            ),
        };
        let preferred_subtitle_languages = crate::player_settings::expand_audio_language_targets_for_mpv(&subtitle_targets);
        let subtitles_disabled_at_startup =
            persisted_type.as_deref() == Some(crate::player_settings::PersistedSubtitleSelectionType::DISABLED);
        // lavfOptions = listOfNotNull(clearKeyLavfOptions, TrailerExtractionPlatform.slimMasterLavfOptions).
        let lavf_options = [
            active.clear_keys.as_deref().map(crate::player_settings::clear_key_lavf_options),
            crate::content::slim_master_lavf_options(&active.url),
        ]
        .into_iter()
        .flatten()
        .filter(|o| !o.is_empty())
        .collect::<Vec<_>>()
        .join(",");
        // startupSubtitleSelectionRequired
        let subtitle_required = persisted_type.is_some() || !preferred_subtitle_languages.is_empty();
        let play_when_ready = {
            let mut state = self.state.lock();
            state.startup_hold = (audio_required || subtitle_required).then_some(super::session_tracks::StartupHold {
                audio: audio_required,
                subtitle: subtitle_required,
            });
            state.should_play && state.startup_hold.is_none()
        };
        AttachRequest {
            source_url: active.url.clone(),
            headers: active.headers.clone(),
            lavf_options,
            preferred_audio_languages,
            preferred_subtitle_languages,
            subtitles_disabled_at_startup,
            play_when_ready,
            initial_position_ms: active.initial_position_ms.max(0),
            decoder_priority: settings.decoder_priority,
            // This fork has no NVIDIA settings. A value synced from another app must not switch them on.
            nvidia_rtx_super_resolution_enabled: false,
            nvidia_rtx_hdr_enabled: false,
            // Kotlin keeps the second decoder away from torrents only, and there are none here.
            local_seek_thumbnails: true,
        }
    }

    /// `preferredAudioLanguageTargets`: the settings, with the title's own language for "original".
    pub(super) fn preferred_audio_targets(&self, app: &Arc<App>) -> Vec<String> {
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let cached_meta = app
            .content
            .meta_details_repository
            .peek(&self.args.parent_meta_type, &self.args.parent_meta_id);
        // Kotlin `contentLanguage`: the title's language, then the launch language, then the country.
        let content_language = crate::player_settings::normalize_language_code(
            cached_meta.as_ref().and_then(|m| m.language.as_deref()),
        )
        .or_else(|| crate::player_settings::normalize_language_code(self.args.content_language.as_deref()))
        .or_else(|| {
            crate::player_settings::country_to_language_code(cached_meta.as_ref().and_then(|m| m.country.as_deref()))
        });
        crate::player_settings::resolve_preferred_audio_language_targets(
            &settings.preferred_audio_language,
            settings.secondary_preferred_audio_language.as_deref(),
            &crate::player_settings::DeviceLanguagePreferences::preferred_language_codes(),
            content_language.as_deref(),
        )
    }

    /// Creates the native player (blocking part on a blocking thread) and starts the event and snapshot loops.
    pub async fn attach(self: &Arc<Self>, app: &Arc<App>, cancelled: Arc<AtomicBool>) -> anyhow::Result<PlayerSession> {
        let request = self.attach_request(app);
        let (tx, mut rx) = mpsc::unbounded_channel::<PlayerEvent>();
        let sink: PlayerEventSink = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        // Events first, so Attached / Presented are never missed.
        let me = self.clone();
        let events = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                me.on_player_event(event).await;
            }
        });
        self.tasks.lock().push(events);
        // The new player starts with the saved picture size.
        self.sync_resize_mode(app);
        let native = app.native.clone();
        let title = self.args.title.clone();
        let attached = tokio::task::spawn_blocking(move || {
            let session = native.attach(&title, request, sink)?;
            if cancelled.load(Ordering::Acquire) {
                // The start was cancelled while the player was being built: nobody owns it.
                native.release();
                return Err(crate::native::NativeError::Released);
            }
            Ok(session)
        })
        .await
        .map_err(|error| anyhow::anyhow!("player attach failed: {error}"))?
        .map_err(|error| anyhow::anyhow!("{error}"))?;
        *self.player.lock() = Some(attached.clone());
        self.start_playback_tasks();
        self.start_source(&attached);
        self.push_controls();
        let me = self.clone();
        let poll = tokio::spawn(async move { me.poll_snapshots().await });
        self.tasks.lock().push(poll);
        Ok(attached)
    }

    /// Work that lives as long as the playback, whatever the source.
    fn start_playback_tasks(self: &Arc<Self>) {
        self.start_panel_watchers();
        self.start_meta_lookup();
        self.start_party_watch();
        self.start_toast_watch();
        self.start_network_watch();
    }

    /// Kotlin keys the skip interval and parental guide effects on the network condition, so both run
    /// again when the network returns.
    pub(super) fn start_network_watch(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let mut network = app.core.network_status.ui_state.subscribe();
        network.borrow_and_update();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            while network.changed().await.is_ok() {
                let condition = network.borrow_and_update().condition;
                if condition == crate::core::network::status::NetworkCondition::NoInternet {
                    continue;
                }
                let Some(me) = weak.upgrade() else { return };
                me.retry_skip_interval_lookup();
                me.start_parental_guide_lookup();
            }
        });
    }

    /// Kotlin collects `NuvioToastController.currentToast` on the player: pop-up messages raised
    /// elsewhere in the app. Only new ones.
    fn start_toast_watch(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let mut toasts = app.core.toasts.subscribe();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match toasts.recv().await {
                    Ok(message) => {
                        let Some(me) = weak.upgrade() else { return };
                        me.notify(&message);
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        });
    }

    /// Everything the Kotlin runtime restarts when the active source changes. The active source is already
    /// set and the player is already loading it.
    pub(super) fn start_source(self: &Arc<Self>, player: &PlayerSession) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        for task in std::mem::take(&mut *self.item_tasks.lock()) {
            task.abort();
        }
        self.rebuild_engine(player);
        self.reset_track_state();
        self.reset_skip_state();
        self.reset_next_episode_state();
        self.reset_info_state();
        self.reset_scrobble_state();
        self.remember_binge_group();
        self.note_sleep_timer_episode();
        self.publish_metadata();
        self.refresh_sources_panel();
        self.refresh_episodes_panel();
        self.apply_startup_track_settings();
        self.start_chapter_lookup();
        self.start_track_selection(generation);
        self.start_skip_interval_lookup();
        self.start_next_episode_lookup();
        self.start_addon_subtitle_fetch();
        self.start_parental_guide_lookup();
        self.start_startup_timeout(generation);
        self.apply_subtitle_style_to_player(true);
    }

    /// Keeps the release group of what is playing, so later episodes can be matched to it.
    fn remember_binge_group(&self) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        let Some(group) = active.binge_group.as_deref() else { return };
        if self.args.parent_meta_id.trim().is_empty() {
            return;
        }
        app.streams.binge_group_cache_repository.save(
            &self.args.parent_meta_id,
            group,
            active.filename.as_deref(),
            active.info_hash.as_deref(),
        );
    }

    /// Resets the per-source playback flags before the player is pointed at a new source.
    pub(super) fn reset_playback_flags(&self) {
        let active = self.active();
        let mut state = self.state.lock();
        if let Some(job) = state.seek_progress_sync_job.take() {
            job.abort();
        }
        state.snapshot = PlayerPlaybackSnapshot::default();
        state.signals = None;
        state.previous_is_playing = false;
        state.last_progress_persist_epoch_ms = 0;
        state.should_play = true;
        state.error_message = None;
        state.scrubbing_position_ms = None;
        state.is_scrubbing_timeline = false;
        state.initial_load_completed = false;
        state.initial_seek_applied =
            active.initial_position_ms <= 0 && !active.initial_progress_fraction.is_some_and(|f| f > 0.0);
    }

    async fn poll_snapshots(self: Arc<Self>) {
        let mut first_frame_reported = false;
        loop {
            let Some(player) = self.player() else { break };
            if player.is_released() || self.release_started.load(Ordering::Acquire) {
                break;
            }
            let generation = self.generation();
            let snapshot: PlayerPlaybackSnapshot = match tokio::task::spawn_blocking(move || player.snapshot()).await {
                Ok(s) => s.into(),
                Err(_) => break,
            };
            // A snapshot read before a switch belongs to the previous source.
            if generation == self.generation() {
                self.update_playback_snapshot(snapshot.clone());
            }
            if !first_frame_reported && !snapshot.is_loading && !snapshot.is_ended {
                first_frame_reported = true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(if first_frame_reported { 250 } else { 100 })).await;
        }
    }

    /// PlayerScreenRuntimePlaybackActions.kt `updatePlaybackSnapshot` followed by the effects keyed on it.
    fn update_playback_snapshot(self: &Arc<Self>, mut reported: PlayerPlaybackSnapshot) {
        reported.playback_speed = self.party_reported_speed(reported.playback_speed);
        let changed = {
            let mut state = self.state.lock();
            let snapshot = if reported.duration_ms <= 0 {
                PlayerPlaybackSnapshot { duration_ms: state.snapshot.duration_ms, ..reported.clone() }
            } else {
                reported.clone()
            };
            state.snapshot = snapshot.clone();
            if let Some(target) = state.scrubbing_position_ms {
                if !state.is_scrubbing_timeline
                    && (!reported.is_loading || reported.is_ended || (reported.position_ms - target).abs() <= 1_000)
                {
                    state.scrubbing_position_ms = None;
                }
            }
            let signals = SnapshotSignals::of(&snapshot);
            let changed = state.signals != Some(signals);
            state.signals = Some(signals);
            changed
        };
        if self.try_fallback_after_error_clip() {
            self.push_controls();
            return;
        }
        {
            let mut state = self.state.lock();
            if !reported.is_loading {
                state.initial_load_completed = true;
            }
            if reported.is_ended {
                state.should_play = false;
                state.controls_visible = true;
            }
        }
        self.apply_initial_seek();
        if changed {
            let snapshot = self.snapshot();
            // Desktop: a paused player keeps its controls up.
            if !snapshot.is_playing && !snapshot.is_loading {
                self.state.lock().controls_visible = true;
            }
            self.on_snapshot_signals_changed();
        }
        self.on_still_watching_playback_changed(reported.is_playing);
        self.tick_sleep_timer();
        self.tick_skip_intervals();
        let skip_intervals = self.current_skip_intervals();
        self.on_next_episode_threshold_changed(&skip_intervals);
        self.tick_info(reported.is_playing);
        self.tick_badges();
        self.tick_presence(reported.is_playing);
        self.push_controls();
    }

    /// The initial seek effect. A saved position in milliseconds is handled by the player itself on
    /// desktop; a saved percentage waits for the duration.
    fn apply_initial_seek(&self) {
        let active = self.active();
        // Inside a party the party's position wins over the saved one.
        let party_position = self.party_owns_position();
        let target = {
            let mut state = self.state.lock();
            if state.initial_seek_applied || state.snapshot.is_loading {
                return;
            }
            if party_position {
                state.initial_seek_applied = true;
                return;
            }
            let fraction = active.initial_progress_fraction.filter(|f| *f > 0.0).map(|f| f.clamp(0.0, 1.0));
            let target = if active.initial_position_ms > 0 {
                0
            } else {
                match fraction {
                    Some(fraction) if state.snapshot.duration_ms > 0 => {
                        (state.snapshot.duration_ms as f64 * fraction as f64) as i64
                    }
                    Some(_) => return,
                    None => 0,
                }
            };
            state.initial_seek_applied = true;
            target
        };
        if target > 0 {
            if let Some(player) = self.player() {
                player.seek_to(target);
            }
        }
    }

    /// BindPlayerUiVisibilityEffects' progress LaunchedEffect.
    fn on_snapshot_signals_changed(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let snapshot = self.snapshot();
        let url = self.active_url();
        app.servers.server_playback.on_playback_snapshot(
            Some(url.as_str()),
            snapshot.position_ms,
            snapshot.is_playing,
            snapshot.is_loading,
            snapshot.is_ended,
        );
        self.update_display_sleep(&app);
        if snapshot.is_ended {
            self.flush_watch_progress(&app, TrackingScrobbleAction::Stop);
            self.state.lock().previous_is_playing = false;
            self.set_pending_seek_scrobble(false);
            return;
        }
        let previous_is_playing = self.state.lock().previous_is_playing;
        if previous_is_playing && !snapshot.is_playing && !snapshot.is_loading {
            self.set_pending_seek_scrobble(false);
            self.flush_watch_progress(&app, TrackingScrobbleAction::Pause);
        }
        self.on_playing_changed(previous_is_playing, snapshot.is_playing);
        if !snapshot.is_loading {
            self.state.lock().previous_is_playing = snapshot.is_playing;
        }
        if snapshot.is_playing {
            self.persist_playback_progress_tick(&app);
        }
    }

    /// `flushWatchProgress`: the tracking scrobble, the add-on player event and the saved progress.
    pub(super) fn flush_watch_progress(&self, app: &Arc<App>, action: TrackingScrobbleAction) {
        self.emit_flush_events(app, action);
        let snapshot = self.snapshot();
        let session = self.playback_session();
        app.watch.watch_progress_repository.flush_playback_progress(&session, &snapshot, true);
    }

    /// `persistPlaybackProgressTick`
    fn persist_playback_progress_tick(&self, app: &Arc<App>) {
        let now = crate::core::time::now_millis();
        {
            let mut state = self.state.lock();
            if now - state.last_progress_persist_epoch_ms < PLAYBACK_PROGRESS_PERSIST_INTERVAL_MS {
                return;
            }
            state.last_progress_persist_epoch_ms = now;
        }
        let snapshot = self.snapshot();
        let session = self.playback_session();
        app.watch.watch_progress_repository.upsert_playback_progress(&session, &snapshot, false);
    }

    /// `scheduleProgressSyncAfterSeek`
    fn schedule_progress_sync_after_seek(self: &Arc<Self>) {
        let restart_scrobble = self.should_play_now() || self.snapshot().is_playing;
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(PLAYER_SEEK_PROGRESS_SYNC_DEBOUNCE_MS)).await;
            let Some(me) = weak.upgrade() else { return };
            let snapshot = me.snapshot();
            if is_short_placeholder_duration(snapshot.duration_ms) {
                return;
            }
            let Some(app) = me.app() else { return };
            let session = me.playback_session();
            app.watch.watch_progress_repository.upsert_playback_progress(&session, &snapshot, true);
            me.after_seek_events(restart_scrobble);
        });
        if let Some(previous) = self.state.lock().seek_progress_sync_job.replace(job) {
            previous.abort();
        }
    }

    /// `finishTimelineSeek`: a drag the party refuses is not recorded and moves nothing.
    fn finish_timeline_seek(self: &Arc<Self>, position_ms: i64) {
        let Some(target_ms) = self.party_seek_target(position_ms) else {
            self.push_controls();
            return;
        };
        self.finish_timeline_scrub(target_ms);
        if !self.party_seek_to(target_ms) {
            if let Some(player) = self.player() {
                player.seek_to(target_ms);
            }
        }
        self.schedule_progress_sync_after_seek();
    }

    /// `finishTimelineScrub`: the target stays on the timeline only while the player is still loading.
    fn finish_timeline_scrub(&self, target_ms: i64) {
        self.note_manual_skip_seek(target_ms);
        let mut state = self.state.lock();
        state.is_scrubbing_timeline = false;
        let is_loading = state.snapshot.is_loading;
        state.scrubbing_position_ms = Some(target_ms).filter(|_| is_loading);
    }

    async fn on_player_event(self: &Arc<Self>, event: PlayerEvent) {
        match event {
            PlayerEvent::Presented => {
                if let Some(tx) = self.presented.lock().take() {
                    let _ = tx.send(Ok(()));
                }
            }
            PlayerEvent::PresentationFailed => {
                if let Some(tx) = self.presented.lock().take() {
                    let _ = tx.send(Err(
                        "The native player controls could not be initialized. Please restart Nuvio and try again.".to_string(),
                    ));
                }
            }
            PlayerEvent::ScrubChange(position_ms) => {
                {
                    let mut state = self.state.lock();
                    state.is_scrubbing_timeline = true;
                    state.scrubbing_position_ms = Some(position_ms);
                }
                self.push_controls();
            }
            PlayerEvent::ScrubFinish(position_ms) => self.finish_timeline_seek(position_ms),
            PlayerEvent::SetPlaybackSpeed(speed) => self.select_playback_speed(speed),
            PlayerEvent::Error(message) => {
                crate::core::log::line("PlayerRuntime", "playback error reported by the native player");
                self.on_playback_error(message);
                self.push_controls();
            }
            PlayerEvent::HostCloseRequested => self.request_back(),
            PlayerEvent::Control { kind, value } => {
                if !self.handle_track_control(&kind, value)
                    && !self.handle_still_watching_control(&kind, value)
                    && !self.handle_next_episode_control(&kind, value)
                    && !self.handle_sleep_timer_control(&kind, value)
                    && !self.handle_session_control(&kind, value)
                {
                    self.handle_control(&kind);
                }
            }
            PlayerEvent::CursorActivity => self.set_controls_visible(true),
            PlayerEvent::PictureInPictureChanged => {
                self.push_controls_now();
                // The main window shows "playing in Picture-in-Picture" and a button to bring the video back.
                if let Some(app) = self.app() {
                    super::session_host::playback_host().publish_state(&app);
                }
            }
            PlayerEvent::ToggleFullscreen | PlayerEvent::ControlsReady | PlayerEvent::VolumeChanged { .. } => {
                self.push_controls()
            }
            PlayerEvent::Attached | PlayerEvent::RetryingWithOtherUserAgent => {}
        }
    }

    /// `handlePlayerControlsAction`
    fn handle_control(self: &Arc<Self>, kind: &str) {
        use crate::native::PlayerControlsAction as A;
        let Some(action) = A::from_event(kind) else { return };
        match action {
            A::ToggleChrome => {
                let visible = self.controls_visible();
                self.set_controls_visible(!visible);
            }
            A::Back => self.request_back(),
            A::TogglePlayback => self.toggle_playback(true),
            A::KeyboardTogglePlayback => self.toggle_playback(false),
            A::SeekBack => self.seek_by(-10_000, true),
            A::KeyboardSeekBack => self.seek_by(-10_000, false),
            A::SeekForward => self.seek_by(10_000, true),
            A::KeyboardSeekForward => self.seek_by(10_000, false),
            A::KeyboardVolumeDown | A::KeyboardVolumeUp => {
                // The player changes the volume itself; only the shown level follows.
                if let Some(player) = self.player() {
                    player.adjust_volume_by(if action == A::KeyboardVolumeUp { 0.05 } else { -0.05 });
                }
                self.push_controls();
            }
            A::ResizeMode => self.cycle_resize_mode(),
            A::Speed => self.cycle_playback_speed(),
            A::Subtitles | A::Audio => {
                self.refresh_tracks();
                self.push_controls();
            }
            A::Sources => self.open_sources_panel(false),
            A::Episodes => self.open_episodes_panel(),
            A::SubmitIntro => {
                self.set_control_scalar("submitIntroStatusMessage", json!(""));
                self.push_controls();
            }
            A::PictureInPicture => self.toggle_picture_in_picture(),
            A::VideoSettings => {}
        }
    }

    /// `togglePlayback`
    fn toggle_playback(self: &Arc<Self>, reveal_controls: bool) {
        let snapshot = self.snapshot();
        let Some(player) = self.player() else { return };
        if self.party_toggle(&snapshot) {
            // The party decides; nothing more here.
        } else if snapshot.is_playing {
            self.set_should_play(false);
            player.pause();
        } else {
            if snapshot.is_ended {
                player.seek_to(0);
            }
            self.set_should_play(true);
            self.end_startup_hold();
            player.play();
        }
        if reveal_controls {
            self.state.lock().controls_visible = true;
        }
        self.push_controls();
    }

    /// `applyNativePlaybackState`
    pub(super) fn apply_native_playback_state(self: &Arc<Self>, play: bool) {
        if self.party_set_playing(play) {
            return;
        }
        self.set_should_play(play);
        if play {
            self.end_startup_hold();
        }
        if let Some(player) = self.player() {
            if play {
                player.play();
            } else {
                player.pause();
            }
        }
    }

    /// `seekBy`: the player seeks relative to its own position; a party is given the position aimed at.
    /// A seek the party refuses is not recorded and changes nothing.
    fn seek_by(self: &Arc<Self>, offset_ms: i64, reveal_controls: bool) {
        let (from_ms, requested_ms) = self.manual_relative_seek_request(offset_ms);
        let Some(target_ms) = self.party_seek_target(requested_ms) else { return };
        self.record_manual_relative_seek(from_ms, target_ms);
        if !self.party_seek_to(target_ms) {
            if let Some(player) = self.player() {
                player.seek_by(offset_ms);
            }
        }
        if reveal_controls {
            self.set_controls_visible(true);
        }
        self.schedule_progress_sync_after_seek();
    }

    /// `selectPlaybackSpeed`
    pub(super) fn select_playback_speed(self: &Arc<Self>, speed: f32) {
        if self.party_blocks_control() {
            return;
        }
        if let Some(player) = self.player() {
            player.set_playback_speed(speed);
        }
        self.party_publish_rate(speed);
    }

    /// `cyclePlaybackSpeed`
    fn cycle_playback_speed(self: &Arc<Self>) {
        let current = self.snapshot().playback_speed;
        let speeds = [1.0_f32, 1.25, 1.5, 2.0];
        let next = speeds.iter().copied().find(|s| *s > current + 0.01).unwrap_or(speeds[0]);
        self.select_playback_speed(next);
        self.state.lock().controls_visible = true;
        self.notify(&super::session_controls::format_playback_speed_label(next));
    }

    fn publish_resize_label(&self, mode: crate::player_runtime::PlayerResizeMode) {
        use crate::player_runtime::PlayerResizeMode as M;
        let label = match supported_resize_mode(mode) {
            M::Fit => "Fit",
            M::Fill => "Fill",
            M::Zoom => "Zoom",
            M::Stretch => "Stretch",
        };
        self.set_control_scalar("resizeModeLabel", json!(label));
    }

    /// Gives the player the saved picture size (the resize effects of PlayerScreenContent.kt).
    fn sync_resize_mode(&self, app: &Arc<App>) {
        let mode = app.player_settings.player_settings_repository.ui_state.value().resize_mode;
        let wanted = native_resize_mode(mode);
        if app.native.resize_mode() != wanted {
            app.native.set_resize_mode(wanted);
        }
        self.publish_resize_label(mode);
    }

    /// `cycleResizeMode`
    fn cycle_resize_mode(&self) {
        use crate::player_runtime::PlayerResizeMode as M;
        let Some(app) = self.app() else { return };
        let settings = &app.player_settings.player_settings_repository;
        let next = match supported_resize_mode(settings.ui_state.value().resize_mode) {
            M::Fit => M::Zoom,
            M::Fill | M::Zoom => M::Stretch,
            M::Stretch => M::Fit,
        };
        settings.set_resize_mode(next);
        app.native.set_resize_mode(native_resize_mode(next));
        self.publish_resize_label(next);
        let label = self.control_scalar("resizeModeLabel").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        self.notify(&label);
    }

    /// `requestBack`: save progress, release the native player, then let the host navigate.
    pub fn request_back(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        self.flush_watch_progress(&app, TrackingScrobbleAction::Stop);
        let on_back = self.on_back.lock().clone();
        let me = self.clone();
        let release: ReleaseFn = Box::new(move |after_release: Box<dyn FnOnce() + Send>, release_failed: Box<dyn FnOnce(String) + Send>| {
            if me.release_started.swap(true, Ordering::AcqRel) {
                // A release is already running; this attempt waits for the host's own timeout.
                let _ = release_failed;
                return;
            }
            let native = me.app().map(|a| a.native.clone());
            tokio::spawn(async move {
                // The auto sync runs talk to the player, so they stop first.
                me.dispose_engine();
                let had_player = me.player.lock().take().is_some();
                let released = match (had_player, native) {
                    (true, Some(native)) => tokio::task::spawn_blocking(move || native.release()).await.map_err(|e| e.to_string()),
                    _ => Ok(()),
                };
                me.dispose();
                match released {
                    Ok(()) => after_release(),
                    Err(message) => release_failed(message),
                }
            });
        });
        match on_back {
            Some(on_back) => on_back(release),
            None => release(Box::new(|| {}), Box::new(|_| {})),
        }
    }

    /// The dispose effects of BindPlayerRuntimeEffects.
    fn dispose(&self) {
        let tasks = {
            let mut state = self.state.lock();
            if state.disposed {
                return;
            }
            state.disposed = true;
            if let Some(job) = state.seek_progress_sync_job.take() {
                job.abort();
            }
            std::mem::take(&mut *self.tasks.lock())
        };
        for task in tasks {
            task.abort();
        }
        for task in std::mem::take(&mut *self.item_tasks.lock()) {
            task.abort();
        }
        self.dispose_engine();
        self.cancel_still_watching_prompt();
        self.cancel_next_episode_auto_play();
        self.cancel_fallback_jobs();
        self.cancel_episode_pick();
        self.party_leave_playback();
        if let Some(app) = self.app() {
            self.clear_presence(&app);
            let url = self.active_url();
            app.servers.server_playback.stop(Some(url.as_str()));
            app.player_runtime.player_streams_repository.clear_all();
        }
    }
}

/// `supportedOnCurrentPlatform`: the desktop has no Fill; a saved one is Zoom.
fn supported_resize_mode(mode: crate::player_runtime::PlayerResizeMode) -> crate::player_runtime::PlayerResizeMode {
    use crate::player_runtime::PlayerResizeMode as M;
    match mode {
        M::Fill => M::Zoom,
        other => other,
    }
}

fn native_resize_mode(mode: crate::player_runtime::PlayerResizeMode) -> crate::native::ResizeMode {
    use crate::native::ResizeMode as N;
    use crate::player_runtime::PlayerResizeMode as M;
    match supported_resize_mode(mode) {
        M::Fit => N::Fit,
        M::Fill => N::Fill,
        M::Zoom => N::Zoom,
        M::Stretch => N::Stretch,
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    use crate::player_runtime::PlayerResizeMode;

    fn session(content_language: Option<&str>) -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Test movie".to_string(),
                source_url: "https://example.com/video.mkv".to_string(),
                video_id: "tt0000001".to_string(),
                parent_meta_id: "tt0000001".to_string(),
                parent_meta_type: "movie".to_string(),
                content_type: "movie".to_string(),
                content_language: content_language.map(str::to_string),
                ..Default::default()
            },
        );
        (app, session)
    }

    #[tokio::test]
    async fn the_saved_picture_size_reaches_the_player_before_it_starts() {
        let (app, session) = session(None);
        app.player_settings.player_settings_repository.set_resize_mode(PlayerResizeMode::Stretch);
        session.sync_resize_mode(&app);
        assert_eq!(app.native.resize_mode(), crate::native::ResizeMode::Stretch);
        // The desktop shows a saved Fill as Zoom.
        app.player_settings.player_settings_repository.set_resize_mode(PlayerResizeMode::Fill);
        session.sync_resize_mode(&app);
        assert_eq!(app.native.resize_mode(), crate::native::ResizeMode::Zoom);
        assert_eq!(session.control_scalar("resizeModeLabel"), Some(json!("Zoom")));
    }

    #[tokio::test]
    async fn the_first_original_language_guess_prefers_the_country_to_the_launch_language() {
        let (app, session) = session(Some("ko"));
        app.player_settings.player_settings_repository.set_preferred_audio_language("original".to_string());
        let meta = serde_json::from_value(json!({ "id": "tt0000001", "type": "movie", "name": "T", "country": "JP" }))
            .expect("meta");
        app.content.meta_details_repository.cache_for_test(meta);
        let first = session.attach_request(&app).preferred_audio_languages;
        assert_eq!(first.first().map(String::as_str), Some("ja"), "{first:?}");
        assert_eq!(session.preferred_audio_targets(&app).first().map(String::as_str), Some("ko"));
    }

    #[tokio::test]
    async fn seek_previews_follow_the_setting_and_seekr_needs_a_key() {
        let (app, session) = session(None);
        assert!(session.attach_request(&app).local_seek_thumbnails);
        let preview = session.seek_preview_config(&app);
        assert!(preview.thumbnails && preview.seekr.is_none());
        app.core.storage.store("nuvio_player_settings").put_string("seekr_api_key", Some("key"));
        let preview = session.seek_preview_config(&app);
        assert_eq!(preview.seekr.as_ref().map(|s| s.query()), Some("imdb_id=tt0000001"));
        app.player_settings.player_settings_repository.set_seek_preview_enabled(false);
        assert!(!session.seek_preview_config(&app).thumbnails);
    }
}

#[cfg(test)]
mod tests {
    //! The snapshot, scrub and seek cases of PlayerScreenRuntimeStateTest.kt.
    use super::*;

    fn session() -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        // No source URL: nothing here is about the source, and a short clip is then not an error video.
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Title".to_string(),
                parent_meta_id: "tt1234567".to_string(),
                parent_meta_type: "movie".to_string(),
                video_id: "tt1234567".to_string(),
                ..Default::default()
            },
        );
        (app, session)
    }

    fn buffering(position_ms: i64) -> PlayerPlaybackSnapshot {
        PlayerPlaybackSnapshot { position_ms, duration_ms: 120_000, ..Default::default() }
    }

    fn scrub_target(session: &PlaybackSession) -> Option<i64> {
        session.state.lock().scrubbing_position_ms
    }

    fn start_scrub(session: &PlaybackSession, position_ms: i64) {
        let mut state = session.state.lock();
        state.is_scrubbing_timeline = true;
        state.scrubbing_position_ms = Some(position_ms);
    }

    #[tokio::test]
    async fn a_pop_up_raised_elsewhere_reaches_the_player() {
        let (app, session) = session();
        session.start_toast_watch();
        let message = "Could not update watched state on the server.";
        let shown = Some(serde_json::json!(message));
        app.core.toasts.send(message.to_string()).expect("a listener");
        for _ in 0..100 {
            if session.control_scalar("notificationMessage") == shown {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(session.control_scalar("notificationMessage"), shown);
    }

    #[tokio::test]
    async fn controls_start_hidden() {
        let (_app, session) = session();
        assert!(!session.controls_visible());
    }

    #[tokio::test]
    async fn an_ended_snapshot_keeps_the_duration_only_for_the_same_playback() {
        let (_app, session) = session();
        let ended = PlayerPlaybackSnapshot { is_loading: false, is_ended: true, ..Default::default() };
        session.update_playback_snapshot(PlayerPlaybackSnapshot { duration_ms: 30_000, ..Default::default() });
        session.update_playback_snapshot(ended.clone());
        assert_eq!(session.snapshot().duration_ms, 30_000);
        session.reset_playback_flags();
        session.update_playback_snapshot(PlayerPlaybackSnapshot::default());
        assert_eq!(session.snapshot().duration_ms, 0);
    }

    #[tokio::test]
    async fn a_buffered_scrub_keeps_the_target_until_the_player_reaches_it() {
        let (_app, session) = session();
        session.set_snapshot_for_test(buffering(30_000));
        start_scrub(&session, 80_000);
        session.finish_timeline_scrub(80_000);
        assert!(!session.is_scrubbing_timeline());
        assert_eq!(scrub_target(&session), Some(80_000));
        session.update_playback_snapshot(buffering(30_000));
        session.update_playback_snapshot(buffering(30_250));
        assert_eq!(scrub_target(&session), Some(80_000));
        session.update_playback_snapshot(buffering(80_000));
        assert_eq!(scrub_target(&session), None);
        assert_eq!(session.snapshot().position_ms, 80_000);
    }

    #[tokio::test]
    async fn a_backward_scrub_also_keeps_the_target_while_buffering() {
        let (_app, session) = session();
        session.set_snapshot_for_test(buffering(90_000));
        session.finish_timeline_scrub(20_000);
        session.update_playback_snapshot(buffering(90_000));
        assert_eq!(scrub_target(&session), Some(20_000));
        session.update_playback_snapshot(buffering(20_100));
        assert_eq!(scrub_target(&session), None);
    }

    #[tokio::test]
    async fn the_end_of_buffering_releases_the_preview_on_any_keyframe() {
        let (_app, session) = session();
        session.set_snapshot_for_test(buffering(30_000));
        session.finish_timeline_scrub(80_000);
        session.update_playback_snapshot(PlayerPlaybackSnapshot { is_loading: false, ..buffering(78_000) });
        assert_eq!(scrub_target(&session), None);
        assert_eq!(session.snapshot().position_ms, 78_000);
    }

    #[tokio::test]
    async fn a_scrub_during_playback_releases_at_once() {
        let (_app, session) = session();
        session.set_snapshot_for_test(PlayerPlaybackSnapshot { is_loading: false, is_playing: true, ..buffering(30_000) });
        start_scrub(&session, 80_000);
        session.finish_timeline_scrub(80_000);
        assert!(!session.is_scrubbing_timeline());
        assert_eq!(scrub_target(&session), None);
        assert_eq!(session.manual_seek_record().0, Some((30_000, 80_000)));
    }

    #[tokio::test]
    async fn old_seek_updates_do_not_override_a_newer_scrub() {
        let (_app, session) = session();
        session.set_snapshot_for_test(buffering(30_000));
        session.finish_timeline_scrub(80_000);
        start_scrub(&session, 100_000);
        session.update_playback_snapshot(PlayerPlaybackSnapshot { is_loading: false, ..buffering(80_000) });
        assert!(session.is_scrubbing_timeline());
        assert_eq!(scrub_target(&session), Some(100_000));
    }

    #[tokio::test]
    async fn button_seeks_in_quick_succession_add_up() {
        let (_app, session) = session();
        session.set_snapshot_for_test(buffering(100_000));
        let press = |offset_ms: i64| {
            let (from_ms, target_ms) = session.manual_relative_seek_request(offset_ms);
            session.record_manual_relative_seek(from_ms, target_ms);
            target_ms
        };
        assert_eq!(press(10_000), 110_000);
        assert_eq!(press(10_000), 120_000);
        // Never past the end.
        assert_eq!(press(10_000), 120_000);
        assert_eq!(press(-200_000), 0);
    }

    /// A party for this title where only the host has control, paused at `position_ms`.
    fn join_as_locked_guest(app: &Arc<App>, position_ms: i64) {
        let media: crate::social::PartyMedia = serde_json::from_value(serde_json::json!({
            "type": "movie", "meta_id": "tt1234567", "meta_type": "movie", "title": "Title"
        }))
        .unwrap();
        let repository = &app.social.party_repository;
        repository.state.set(crate::social::PartyUiState {
            party: Some(crate::social::ActiveParty {
                id: "party".to_string(),
                code: "ABCDEF".to_string(),
                member_id: "guest".to_string(),
                host_member_id: Some("host".to_string()),
                members: Vec::new(),
                presence: Default::default(),
                media,
                max_members: 4,
                connected: true,
                host_only: true,
                sharing: false,
            }),
            busy: false,
        });
        repository.playback.set(Some(crate::social::PartyPlayback {
            seq: 1,
            member_id: Some("host".to_string()),
            paused: true,
            position_ms,
            rate: 1.0,
            at: 0,
            media_key: None,
            waiting: false,
        }));
    }

    #[tokio::test]
    async fn a_seek_or_drag_the_party_refuses_is_not_recorded() {
        let (app, session) = session();
        join_as_locked_guest(&app, 60_000);
        session.set_snapshot_for_test(buffering(60_000));
        session.seek_by(10_000, true);
        start_scrub(&session, 90_000);
        session.finish_timeline_seek(90_000);
        assert_eq!(session.manual_seek_record(), (None, None));
        assert!(!session.is_scrubbing_timeline());
        assert_eq!(scrub_target(&session), None);
        assert!(!session.controls_visible());
        // So going back counts from the real position, not from the refused one.
        session.seek_by(-10_000, false);
        assert_eq!(session.manual_seek_record(), (Some((60_000, 50_000)), Some(50_000)));
    }
}

#[cfg(test)]
mod exit_ordering_tests {
    //! PlayerExitOrderingTest.kt: the host may only leave the screen once the player is released.
    use std::sync::Arc;

    use parking_lot::Mutex;

    use super::{PlaybackArgs, PlaybackSession, ReleaseFn};

    #[tokio::test]
    async fn back_navigates_only_after_the_release() {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(&app, PlaybackArgs::default());
        let held: Arc<Mutex<Option<ReleaseFn>>> = Arc::new(Mutex::new(None));
        let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let keep = held.clone();
        let started = events.clone();
        session.set_on_back(Arc::new(move |release: ReleaseFn| {
            started.lock().push("release-started");
            *keep.lock() = Some(release);
        }));

        session.request_back();
        assert_eq!(*events.lock(), vec!["release-started"]);

        let release = held.lock().take().expect("release");
        let (done, navigated) = tokio::sync::oneshot::channel::<()>();
        let after = events.clone();
        release(
            Box::new(move || {
                after.lock().push("navigate");
                let _ = done.send(());
            }),
            Box::new(|_| {}),
        );
        navigated.await.expect("released");
        assert_eq!(*events.lock(), vec!["release-started", "navigate"]);
    }
}
