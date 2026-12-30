//! Headless port of the player screen runtime (PlayerScreen.kt, PlayerScreenRuntime*.kt) as the desktop
//! engine runs it: one `PlaybackSession` per playback, driven by the native player's events
//! (`crate::native::PlayerSession`) instead of Compose effects.
//!
//! Ported here:
//! - the attach effect of `PlatformPlayerSurface` (PlayerEngine.desktop.kt) with the startup language
//!   hints of PlayerScreenRuntimeUi.kt (`preferredStartupAudioLanguages`, `preferredStartupSubtitleLanguages`,
//!   `startupSubtitlesDisabled`) and the lavf options;
//! - the snapshot poll (100 ms until the first frame, then 250 ms) and `updatePlaybackSnapshot`;
//! - the progress effect of BindPlayerUiVisibilityEffects (ServerPlayback.onPlaybackSnapshot, flush on end /
//!   pause, the 60 s persist tick), `flushWatchProgress`, `scheduleProgressSyncAfterSeek`,
//!   `persistPlaybackProgressTick`;
//! - `handlePlayerControlsAction` for back / play-pause / seek (non-party path: the native fallback the
//!   Kotlin controller applied when the runtime answered `false`), scrub finish, playback speed;
//! - `requestBack` + `releaseRetainedPlayerBeforeNavigation` and the dispose effects (flush, ServerPlayback.stop,
//!   P2P shutdown, PlayerStreamsRepository.clearAll).
//!
//! Split out: track actions and the built-in subtitle panel (session_tracks.rs), chapters and the dispatch
//! of the remaining control events (session_extras.rs), the sleep timer (session_sleep.rs), skip intro / recap /
//! outro with auto skip (session_skip.rs).
//!
//! Not ported yet (logged no-ops): tracking scrobbles and addon player events, source fallback, sources and
//! episodes panels, next episode, still watching, party, add-on subtitles, audio delay,
//! night mode, stream info polling, picture-in-picture.

use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use serde_json::json;
use tokio::task::JoinHandle;

use crate::app::App;
use crate::native::{AttachRequest, PlayerEvent, PlayerEventSink, PlayerSession};
use crate::player_runtime::PlayerPlaybackSnapshot;
use crate::watch::WatchProgressPlaybackSession;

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
    pub torrent_info_hash: Option<String>,
    pub torrent_file_idx: Option<i32>,
    pub torrent_filename: Option<String>,
    pub torrent_trackers: Vec<String>,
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
    disposed: bool,
}

/// PlayerScreenRuntime for one playback.
pub struct PlaybackSession {
    app: Weak<App>,
    pub args: PlaybackArgs,
    playback_session: WatchProgressPlaybackSession,
    state: Mutex<RuntimeState>,
    player: Mutex<Option<PlayerSession>>,
    on_back: Mutex<Option<OnBack>>,
    presented: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    release_started: std::sync::atomic::AtomicBool,
    controls: Mutex<ControlsState>,
    /// SleepTimerRuntime.kt state (session_sleep.rs).
    pub(super) sleep_timer: Mutex<super::sleep_timer::SleepTimerState>,
    /// Skip intro / recap / outro state (session_skip.rs).
    pub(super) skip: Mutex<super::session_skip::SkipState>,
    /// Sources panel state (session_sources.rs).
    pub(super) sources: Mutex<super::session_sources::SourcesState>,
    /// Add-on subtitle state (session_addon_subtitles.rs).
    pub(super) addon_subtitles: Mutex<super::session_addon_subtitles::AddonSubtitleState>,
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
        // PlayerScreenRuntimeState.kt: playbackSession.
        let playback_session = WatchProgressPlaybackSession {
            profile_id: args.profile_id,
            content_type: args.content_type.clone(),
            parent_meta_id: args.parent_meta_id.clone(),
            parent_meta_type: args.parent_meta_type.clone(),
            video_id: args.video_id.clone(),
            title: args.title.clone(),
            logo: args.logo.clone(),
            poster: args.poster.clone(),
            background: args.background.clone(),
            season_number: args.season_number,
            episode_number: args.episode_number,
            episode_title: args.episode_title.clone(),
            episode_thumbnail: args.episode_thumbnail.clone(),
            provider_name: args.provider_name.clone(),
            provider_addon_id: args.provider_addon_id.clone(),
            last_stream_title: args.stream_title.clone(),
            last_stream_subtitle: args.stream_subtitle.clone(),
            pause_description: Some(args.pause_description.clone()).filter(|d| !d.is_empty()),
            last_source_url: Some(args.source_url.clone()),
        };
        Arc::new(Self {
            app: Arc::downgrade(app),
            args,
            playback_session,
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
                disposed: false,
            }),
            player: Mutex::new(None),
            on_back: Mutex::new(None),
            presented: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
            release_started: std::sync::atomic::AtomicBool::new(false),
            controls: Mutex::new(ControlsState {
                scalars: super::session_controls::controls_defaults(),
                arrays: super::session_controls::controls_default_arrays(),
                party: Default::default(),
                last_sent_key: None,
            }),
            sleep_timer: Mutex::new(Default::default()),
            skip: Mutex::new(Default::default()),
            sources: Mutex::new(Default::default()),
            addon_subtitles: Mutex::new(Default::default()),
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

    pub(super) fn push_controls_now(&self) {
        self.push_controls();
    }

    /// Runs a task for this playback; it is aborted when the session is disposed.
    pub(super) fn spawn_session_task(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        if self.state.lock().disposed {
            return;
        }
        let handle = tokio::spawn(task);
        self.tasks.lock().push(handle);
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

    pub(super) fn schedule_progress_sync_after_seek_now(self: &Arc<Self>) {
        self.schedule_progress_sync_after_seek();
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
        let a = &self.args;
        let episode_text = match (a.season_number, a.episode_number, a.episode_title.as_deref()) {
            (Some(s), Some(e), Some(t)) if !t.trim().is_empty() => format!("S{s} E{e} • {t}"),
            _ => String::new(),
        };
        let provider = a.provider_name.clone().unwrap_or_default();
        let episode_info = match (a.season_number, a.episode_number) {
            (Some(s), Some(e)) => format!("S{s} E{e}"),
            _ => provider.clone(),
        };
        let description = if a.pause_description.is_empty() { a.stream_subtitle.clone().unwrap_or_default() } else { a.pause_description.clone() };
        let mut controls = self.controls.lock();
        let m = &mut controls.scalars;
        m.insert("title".into(), json!(a.title));
        m.insert("episodeText".into(), json!(episode_text));
        m.insert("streamTitle".into(), json!(a.stream_title.clone().unwrap_or_default()));
        m.insert("providerName".into(), json!(provider));
        m.insert("pauseOverlayEnabled".into(), json!(settings.pause_overlay_enabled));
        m.insert("pauseOverlayLogo".into(), json!(a.logo.clone().unwrap_or_default()));
        m.insert("pauseOverlayEpisodeInfo".into(), json!(episode_info));
        m.insert("pauseOverlayEpisodeTitle".into(), json!(a.episode_title.clone().unwrap_or_default()));
        m.insert("pauseOverlayDescription".into(), json!(description));
        m.insert("holdToSpeedEnabled".into(), json!(settings.hold_to_speed_enabled));
        m.insert("holdToSpeedValue".into(), super::session_controls::float_field("holdToSpeedValue", Some(settings.hold_to_speed_value)));
        m.insert("subtitleStyle".into(), super::session_controls::subtitle_style_json(&settings.subtitle_style));
        m.insert("openingArtwork".into(), json!(a.background.clone().or_else(|| a.poster.clone()).unwrap_or_default()));
        m.insert("openingLogo".into(), json!(a.logo.clone().unwrap_or_default()));
        if m.contains_key("openingTitle") {
            m.insert("openingTitle".into(), json!(a.title));
        }
        if m.contains_key("showEpisodes") {
            m.insert("showEpisodes".into(), json!(a.content_type == "series" || a.season_number.is_some()));
        }
    }

    /// NativePlayerController.updateControls: sends the payload when anything but the playback position changed.
    fn push_controls(&self) {
        let Some(player) = self.player() else { return };
        let app = self.app();
        let snapshot = self.snapshot();
        let (should_play, error) = {
            let state = self.state.lock();
            (state.should_play, state.error_message.clone())
        };
        let displayed_position = self.state.lock().scrubbing_position_ms.unwrap_or(snapshot.position_ms);
        let is_fullscreen = app.as_ref().map(|a| a.native.is_fullscreen()).unwrap_or(false);
        let mut controls = self.controls.lock();
        {
            let m = &mut controls.scalars;
            m.insert("playbackSpeedLabel".into(), json!(super::session_controls::format_playback_speed_label(snapshot.playback_speed)));
            m.insert("playbackErrorMessage".into(), json!(error.unwrap_or_default()));
            m.insert("volumeLevel".into(), super::session_controls::float_field("volumeLevel", Some(player.volume())));
            m.insert("isFullscreen".into(), json!(is_fullscreen));
            // Structure key: the playback fields are zeroed (nativeControlsStructureKey).
            m.insert("isPlaying".into(), json!(false));
            m.insert("isLoading".into(), json!(false));
            m.insert("durationMs".into(), json!(0));
            m.insert("positionMs".into(), json!(0));
            m.insert("bufferedPositionMs".into(), json!(0));
        }
        let key = super::session_controls::to_controls_json(&controls.scalars, &controls.arrays, &controls.party);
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

    /// PlayerScreenRuntimeUi.kt startup language hints + PlayerEngine.desktop.kt attach request.
    pub fn attach_request(&self, app: &Arc<App>) -> AttachRequest {
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let persisted = app.player_settings.player_track_preference_storage.load(&self.args.parent_meta_id);
        let persisted_audio = persisted
            .as_ref()
            .and_then(|p| p.audio_language.clone())
            .filter(|l| !l.trim().is_empty());
        let device_languages = crate::player_settings::DeviceLanguagePreferences::preferred_language_codes();
        let audio_targets = match persisted_audio {
            Some(language) => vec![language],
            None => {
                let cached_meta = app
                    .content
                    .meta_details_repository
                    .peek(&self.args.parent_meta_type, &self.args.parent_meta_id);
                let content_language = crate::player_settings::resolve_content_language(
                    cached_meta.as_ref().and_then(|m| m.language.as_deref()),
                    cached_meta.as_ref().and_then(|m| m.country.as_deref()),
                )
                .or_else(|| self.args.content_language.clone());
                crate::player_settings::resolve_preferred_audio_language_targets(
                    &settings.preferred_audio_language,
                    settings.secondary_preferred_audio_language.as_deref(),
                    &device_languages,
                    content_language.as_deref(),
                )
            }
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
        // lavfOptions = listOfNotNull(clearKeyLavfOptions, TrailerExtractionPlatform.slimMasterLavfOptions).joinToString(",")
        // The slim-master option belongs to the trailer area and is not ported in Rust yet.
        let lavf_options = [self.args.clear_keys.as_deref().map(crate::player_settings::clear_key_lavf_options)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(",");
        AttachRequest {
            source_url: self.args.source_url.clone(),
            headers: self.args.source_headers.clone(),
            lavf_options,
            preferred_audio_languages,
            preferred_subtitle_languages,
            subtitles_disabled_at_startup,
            play_when_ready: self.state.lock().should_play,
            initial_position_ms: self.args.initial_position_ms.max(0),
            decoder_priority: settings.decoder_priority,
            // This fork has no NVIDIA settings. A value synced from another app must not switch them on.
            nvidia_rtx_super_resolution_enabled: false,
            nvidia_rtx_hdr_enabled: false,
            local_seek_thumbnails: false,
        }
    }

    /// Creates the native player (blocking part on a blocking thread) and starts the event and snapshot loops.
    pub async fn attach(self: &Arc<Self>, app: &Arc<App>, cancelled: Arc<std::sync::atomic::AtomicBool>) -> anyhow::Result<PlayerSession> {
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
        let native = app.native.clone();
        let title = self.args.title.clone();
        let attached = tokio::task::spawn_blocking(move || {
            let session = native.attach(&title, request, sink)?;
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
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
        self.apply_startup_track_settings();
        self.on_session_attached();
        self.push_controls();
        let me = self.clone();
        let poll = tokio::spawn(async move { me.poll_snapshots().await });
        self.tasks.lock().push(poll);
        Ok(attached)
    }

    async fn poll_snapshots(self: Arc<Self>) {
        let mut first_frame_reported = false;
        loop {
            let Some(player) = self.player() else { break };
            if player.is_released() || self.release_started.load(std::sync::atomic::Ordering::Acquire) {
                break;
            }
            let snapshot: PlayerPlaybackSnapshot = match tokio::task::spawn_blocking(move || player.snapshot()).await {
                Ok(s) => s.into(),
                Err(_) => break,
            };
            self.update_playback_snapshot(snapshot.clone());
            if !first_frame_reported && !snapshot.is_loading && !snapshot.is_ended {
                first_frame_reported = true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(if first_frame_reported { 250 } else { 100 })).await;
        }
    }

    /// PlayerScreenRuntimePlaybackActions.kt `updatePlaybackSnapshot` (party nudge not ported) followed by the
    /// progress effect, which reruns only when its signals change.
    fn update_playback_snapshot(self: &Arc<Self>, reported: PlayerPlaybackSnapshot) {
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
        if changed {
            self.on_snapshot_signals_changed();
        }
        self.on_still_watching_playback_changed(reported.is_playing);
        self.tick_sleep_timer();
        self.tick_skip_intervals();
        let skip_intervals = self.current_skip_intervals();
        self.on_next_episode_threshold_changed(&skip_intervals);
        self.push_controls();
    }

    /// BindPlayerUiVisibilityEffects' progress LaunchedEffect.
    fn on_snapshot_signals_changed(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let snapshot = self.snapshot();
        app.servers.server_playback.on_playback_snapshot(
            Some(self.args.source_url.as_str()),
            snapshot.position_ms,
            snapshot.is_playing,
            snapshot.is_loading,
            snapshot.is_ended,
        );
        if snapshot.is_ended {
            self.flush_watch_progress(&app);
            self.state.lock().previous_is_playing = false;
            return;
        }
        let previous_is_playing = self.state.lock().previous_is_playing;
        if previous_is_playing && !snapshot.is_playing && !snapshot.is_loading {
            self.flush_watch_progress(&app);
        }
        if !snapshot.is_loading {
            self.state.lock().previous_is_playing = snapshot.is_playing;
        }
        if snapshot.is_playing {
            self.persist_playback_progress_tick(&app);
        }
    }

    /// `flushWatchProgress` (scrobble and addon player events are not ported).
    pub fn flush_watch_progress(&self, app: &Arc<App>) {
        let snapshot = self.snapshot();
        app.watch.watch_progress_repository.flush_playback_progress(&self.playback_session, &snapshot, true);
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
        app.watch.watch_progress_repository.upsert_playback_progress(&self.playback_session, &snapshot, false);
    }

    /// `scheduleProgressSyncAfterSeek` (the tracking scrobble part is not ported).
    fn schedule_progress_sync_after_seek(self: &Arc<Self>) {
        let me = self.clone();
        let job = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(PLAYER_SEEK_PROGRESS_SYNC_DEBOUNCE_MS)).await;
            let snapshot = me.snapshot();
            if is_short_placeholder_duration(snapshot.duration_ms) {
                return;
            }
            if let Some(app) = me.app() {
                app.watch.watch_progress_repository.upsert_playback_progress(&me.playback_session, &snapshot, true);
            }
        });
        if let Some(previous) = self.state.lock().seek_progress_sync_job.replace(job) {
            previous.abort();
        }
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
                let mut state = self.state.lock();
                state.is_scrubbing_timeline = true;
                state.scrubbing_position_ms = Some(position_ms);
            }
            PlayerEvent::ScrubFinish(position_ms) => {
                // finishTimelineSeek (non-party): seek, keep the target until the player reaches it.
                if let Some(player) = self.player() {
                    player.seek_to(position_ms);
                }
                {
                    let mut state = self.state.lock();
                    state.is_scrubbing_timeline = false;
                    state.scrubbing_position_ms = Some(position_ms);
                }
                self.schedule_progress_sync_after_seek();
            }
            PlayerEvent::SetPlaybackSpeed(speed) => {
                if let Some(player) = self.player() {
                    player.set_playback_speed(speed);
                }
            }
            PlayerEvent::Error(message) => {
                crate::core::log::line("PlayerRuntime", "playback error reported by the native player");
                self.state.lock().error_message = Some(message);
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
            PlayerEvent::ToggleFullscreen | PlayerEvent::ControlsReady => self.push_controls(),
            PlayerEvent::Attached
            | PlayerEvent::CursorActivity
            | PlayerEvent::VolumeChanged { .. }
            | PlayerEvent::RetryingWithOtherUserAgent => {}
        }
    }

    /// `handlePlayerControlsAction` for the actions the engine can act on without the screen state.
    fn handle_control(self: &Arc<Self>, kind: &str) {
        use crate::native::PlayerControlsAction as A;
        let Some(action) = A::from_event(kind) else { return };
        match action {
            A::Back => self.request_back(),
            A::TogglePlayback | A::KeyboardTogglePlayback => self.toggle_playback(),
            A::SeekBack | A::KeyboardSeekBack => self.seek_by(-10_000),
            A::SeekForward | A::KeyboardSeekForward => self.seek_by(10_000),
            _ => {}
        }
    }

    /// `togglePlayback` (non-party).
    fn toggle_playback(&self) {
        let snapshot = self.snapshot();
        let Some(player) = self.player() else { return };
        if snapshot.is_playing {
            self.state.lock().should_play = false;
            player.pause();
        } else {
            if snapshot.is_ended {
                player.seek_to(0);
            }
            self.state.lock().should_play = true;
            player.play();
        }
    }

    /// `seekBy` (non-party): the player seeks relative to its own position.
    fn seek_by(self: &Arc<Self>, offset_ms: i64) {
        if let Some(player) = self.player() {
            player.seek_by(offset_ms);
        }
        self.schedule_progress_sync_after_seek();
    }

    /// `requestBack`: save progress, release the native player, then let the host navigate.
    pub fn request_back(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        self.flush_watch_progress(&app);
        let on_back = self.on_back.lock().clone();
        let me = self.clone();
        let release: ReleaseFn = Box::new(move |after_release: Box<dyn FnOnce() + Send>, release_failed: Box<dyn FnOnce(String) + Send>| {
            if me.release_started.swap(true, std::sync::atomic::Ordering::AcqRel) {
                // A release is already running; this attempt waits for the host's own timeout.
                let _ = release_failed;
                return;
            }
            let native = me.app().map(|a| a.native.clone());
            tokio::spawn(async move {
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
        self.drop_still_watching_state();
        self.drop_next_episode_state();
        if let Some(app) = self.app() {
            app.servers.server_playback.stop(Some(self.args.source_url.as_str()));
            app.debrid.p2p_streaming_engine.shutdown();
            app.player_runtime.player_streams_repository.clear_all();
        }
    }
}

use crate::watch::is_short_placeholder_duration;
