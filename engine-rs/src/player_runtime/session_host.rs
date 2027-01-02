//! Port of desktop-bridge NativePlayback.kt (the player host behind `playback.*`), PreparedPlaybackHost.kt
//! and the `playback.*` dispatch branches of DesktopBridgeRuntime.kt.
//!
//! Differences forced by the engine having no Compose window:
//! - `prepareWindow` / the offscreen ComposeWindow do not exist: `crate::native` creates the player directly
//!   under the Tauri window (or its own window). `withPreparedPlaybackHost` therefore reduces to
//!   "resolve, then attach; release whatever attached if the start does not finish" (see `StartGuard`).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, CallContext, MethodOptions, Params};
use crate::content::{MetaDetails, MetaVideo};
use crate::streams::StreamItem;
use crate::watch::PlaybackResumePrompt;

use super::session::{PlaybackArgs, PlaybackSession, ReleaseFn};

const PRESENTATION_TIMEOUT_MS: u64 = 20_000;
const CLOSE_TIMEOUT_MS: u64 = 15_000;

/// Kotlin `NativePlayback.Session`.
struct HostSession {
    resume_prompt: PlaybackResumePrompt,
    /// Kotlin `closed` (CompletableDeferred<Unit>): None = pending, Some(Err) = failed for good.
    closed: watch::Sender<Option<Result<(), String>>>,
    runtime: Arc<PlaybackSession>,
}

#[derive(Clone, Debug, PartialEq)]
struct Status {
    state: String,
    phase: String,
    error: Option<String>,
}

pub struct NativePlayback {
    lock: tokio::sync::Mutex<()>,
    /// Kotlin `startingJob`: the running start, so stop/shutdown can cancel it.
    starting: Mutex<Option<(u64, tokio::task::AbortHandle)>>,
    start_sequence: AtomicU64,
    session: Mutex<Option<Arc<HostSession>>>,
    status: Mutex<Status>,
}

static HOST: OnceLock<Arc<NativePlayback>> = OnceLock::new();

/// The one playback host of the process.
pub fn playback_host() -> Arc<NativePlayback> {
    HOST.get_or_init(|| Arc::new(NativePlayback::new())).clone()
}

/// For the runtime's `app.shutdown`.
pub async fn shutdown_playback(app: &Arc<App>) -> anyhow::Result<()> {
    playback_host().shutdown(app).await
}

impl Default for NativePlayback {
    fn default() -> Self {
        Self::new()
    }
}

impl NativePlayback {
    pub fn new() -> Self {
        Self {
            lock: tokio::sync::Mutex::new(()),
            starting: Mutex::new(None),
            start_sequence: AtomicU64::new(0),
            session: Mutex::new(None),
            status: Mutex::new(Status { state: "idle".into(), phase: "idle".into(), error: None }),
        }
    }

    pub fn snapshot(&self) -> Value {
        let status = self.status.lock().clone();
        let session = self.session.lock().clone();
        json!({
            "state": status.state,
            "phase": status.phase,
            "active": session.is_some(),
            // Kotlin `session != null && DesktopPlayerPictureInPicture.isEnabled`.
            "isInPip": session.is_some_and(|s| s.runtime.is_in_picture_in_picture()),
            "error": status.error,
        })
    }

    fn set_status(&self, state: Option<&str>, phase: Option<&str>) {
        let mut status = self.status.lock();
        if let Some(state) = state {
            status.state = state.to_string();
        }
        if let Some(phase) = phase {
            status.phase = phase.to_string();
        }
    }

    /// Kotlin `publishState()` = onPlaybackStateChanged(snapshot()) = emit("playback", ...).
    pub(super) fn publish_state(&self, app: &App) {
        app.core.bridge.emit("playback", self.snapshot());
    }

    fn publish_with(&self, app: &App, key: &str, value: Value) {
        let mut data = self.snapshot();
        data[key] = value;
        app.core.bridge.emit("playback", data);
    }

    /// Aborts the running start, if any. Its `StartGuard` reports and tears down what it began.
    /// The app window left the foreground.
    pub fn on_app_hidden(&self) {
        if let Some(session) = self.session.lock().clone() {
            session.runtime.on_app_hidden();
        }
    }

    pub fn cancel_pending_start(&self) {
        if let Some((_, running)) = self.starting.lock().take() {
            running.abort();
        }
    }

    /// Kotlin `start(...)`. Runs as its own task so `stop` can cancel it like the Kotlin job.
    pub async fn start(
        self: &Arc<Self>,
        app: &Arc<App>,
        stream: StreamItem,
        meta: Option<MetaDetails>,
        video_id: Option<String>,
        start_from_beginning: bool,
        native_host_window: Option<i64>,
        native_host_fullscreen: bool,
    ) -> anyhow::Result<Value> {
        let epoch = app.core.bridge.epoch();
        let me = self.clone();
        let app2 = app.clone();
        let id = self.start_sequence.fetch_add(1, Ordering::AcqRel) + 1;
        let task = tokio::spawn(async move {
            let _lock = me.lock.lock().await;
            let mut guard = StartGuard {
                host: me.clone(),
                app: app2.clone(),
                cancelled: Arc::new(AtomicBool::new(false)),
                finished: false,
                attached: None,
                server_url: None,
            };
            let result = me
                .start_locked(&app2, &mut guard, stream, meta, video_id, start_from_beginning, native_host_window, native_host_fullscreen)
                .await;
            guard.finished = true;
            if result.is_ok() {
                // The player owns the media server's session from here; it closes it when it ends.
                guard.server_url = None;
            }
            if let Err(error) = &result {
                // Kotlin catch: cancel the warm-up, record the failure.
                crate::native::stream_startup_warmup::cancel();
                let code = match error.downcast_ref::<BridgeError>() {
                    Some(e) if e.code != "operation_failed" => e.code.clone(),
                    _ => "PLAYBACK_FAILED".to_string(),
                };
                {
                    let mut status = me.status.lock();
                    status.state = "failed".into();
                    status.phase = "failed".into();
                    status.error = Some(code);
                }
                me.publish_state(&app2);
                if let Some(runtime) = guard.attached.take() {
                    me.discard(&app2, runtime).await;
                }
                guard.close_server_session();
            }
            result
        });
        if let Some((_, previous)) = self.starting.lock().replace((id, task.abort_handle())) {
            // Kotlin: requestJobs.put("playback", job)?.cancel() — a newer start replaces an older one.
            previous.abort();
        }
        // The account or profile may have changed before the start was there to be cancelled.
        if app.core.bridge.epoch() != epoch {
            self.cancel_pending_start();
        }
        let outcome = task.await;
        {
            let mut starting = self.starting.lock();
            if starting.as_ref().is_some_and(|(running, _)| *running == id) {
                *starting = None;
            }
        }
        match outcome {
            Ok(result) => result,
            Err(join) if join.is_cancelled() => {
                Err(BridgeError::new("CANCELLED", "Playback start was cancelled").into())
            }
            Err(join) => Err(anyhow::anyhow!("playback start failed: {join}")),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_locked(
        self: &Arc<Self>,
        app: &Arc<App>,
        guard: &mut StartGuard,
        stream: StreamItem,
        meta: Option<MetaDetails>,
        video_id: Option<String>,
        start_from_beginning: bool,
        native_host_window: Option<i64>,
        native_host_fullscreen: bool,
    ) -> anyhow::Result<Value> {
        let resolver = &app.debrid.direct_debrid_playback_resolver;
        {
            let mut status = self.status.lock();
            status.state = "starting".into();
            status.phase = if resolver.should_resolve_to_playable_stream(&stream) { "resolving" } else { "preparing" }.into();
            status.error = None;
        }
        self.publish_state(app);
        // Read before anything consumes auto-play: the player falls back from, and re-fetches, its own picks.
        let auto_selected = app.streams.streams_repository.ui_state.with(|s| s.auto_play_stream.as_ref() == Some(&stream));
        let from_link_cache = app.streams.streams_repository.is_reused_link(&stream);

        let meta = meta.ok_or_else(|| BridgeError::new("DETAILS_UNAVAILABLE", "Load matching title details before starting playback."))?;
        let youtube = youtube_stream_resolver(app);
        let selected_stream = youtube
            .resolve(&stream)
            .await
            .ok_or_else(|| BridgeError::new("UNAVAILABLE", "The YouTube stream could not be resolved."))?;
        if selected_stream.should_open_externally() {
            let raw = selected_stream.external_open_url().ok_or_else(|| BridgeError::failed("Required value was null."))?;
            let url = url::Url::parse(&raw).map_err(|_| BridgeError::failed("Unsupported external stream URL"))?;
            if !is_web_url(&url) {
                return Err(BridgeError::failed("Unsupported external stream URL").into());
            }
            let target = url.to_string();
            tokio::task::spawn_blocking(move || user_browser_open(&target)).await??;
            self.set_status(Some("external"), None);
            self.publish_state(app);
            return Ok(json!({ "started": true, "host": "external" }));
        }
        let episode: Option<MetaVideo> = video_id.as_ref().and_then(|id| meta.videos.iter().find(|v| &v.id == id).cloned());
        let season = episode.as_ref().and_then(|e| e.season);
        let episode_number = episode.as_ref().and_then(|e| e.episode);

        if self.opens_in_external_player(app, &selected_stream) {
            let playable = resolve_playable(app, &selected_stream, season, episode_number).await?;
            let settings = app.player_settings.player_settings_repository.ui_state.value();
            let request_headers: Option<HashMap<String, String>> = playable
                .behavior_hints
                .proxy_headers
                .as_ref()
                .and_then(|h| h.request.as_ref())
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
            // A source that needs headers the chosen player cannot send stays in the internal player.
            if playable.playable_direct_url().is_some() && settings.can_open_externally(request_headers.as_ref()) {
                self.stop_locked(app).await?;
                let playback_video_id = video_id.clone().or_else(|| meta.default_video_id.clone()).unwrap_or_else(|| meta.id.clone());
                self.open_in_external_player(app, &playable, &meta, &playback_video_id, episode.as_ref(), start_from_beginning)
                    .await?;
                self.set_status(Some("external"), Some("idle"));
                self.publish_state(app);
                return Ok(json!({ "started": true, "host": "external" }));
            }
        }

        let embedded_in_tauri = native_host_window.is_some();
        crate::core::log::line("DesktopDiagnostics", &format!("bridge_playback_start embedded={embedded_in_tauri}"));

        let playable = resolve_playable(app, &selected_stream, season, episode_number).await?;
        if selected_stream.needs_server_preparation() {
            guard.server_url = playable.playable_direct_url();
        }
        if self.status.lock().phase == "resolving" {
            self.set_status(None, Some("preparing"));
            self.publish_state(app);
        }

        // Warm the stream while the player is being prepared.
        if let Some(direct) = playable.playable_direct_url() {
            let resume_fraction = if start_from_beginning {
                None
            } else {
                let video = video_id.as_deref().or(meta.default_video_id.as_deref()).unwrap_or(&meta.id);
                app.watch
                    .watch_progress_repository
                    .progress_for_video(video, Some(meta.id.as_str()), season, episode_number)
                    .filter(|p| p.is_resumable())
                    .map(|p| p.progress_fraction() as f64)
            };
            let headers = sanitize_playback_headers(playable.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref()));
            crate::native::stream_startup_warmup::start(app.core.clone(), &direct, !headers.is_empty(), resume_fraction);
        }

        let direct_url = playable.playable_direct_url();
        let url = direct_url
            .clone()
            .ok_or_else(|| BridgeError::new("UNAVAILABLE", "The selected stream has no playable source."))?;
        self.stop_locked(app).await?;
        let playback_video_id = video_id.clone().or_else(|| meta.default_video_id.clone()).unwrap_or_else(|| meta.id.clone());
        let progress = app.watch.watch_progress_repository.progress_for_video(&playback_video_id, Some(meta.id.as_str()), season, episode_number);
        // A reused link keeps the time it was first saved.
        if !from_link_cache {
            cache_for_reuse_if_enabled(app, &playable, &meta, &playback_video_id, season, episode_number);
        }
        let resumable = progress.filter(|p| p.is_resumable());
        let request_headers = sanitize_playback_headers(playable.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref()));
        let response_headers =
            sanitize_playback_response_headers(playable.behavior_hints.proxy_headers.as_ref().and_then(|h| h.response.as_ref()));
        let is_series = meta.type_ == "series" || season.is_some() || episode_number.is_some();
        let args = PlaybackArgs {
            profile_id: app.account.profile_repository.active_profile_id(),
            title: meta.name.clone(),
            source_url: url.clone(),
            source_headers: request_headers.into_iter().collect(),
            source_response_headers: response_headers.into_iter().collect(),
            clear_keys: playable.behavior_hints.clear_keys.clone(),
            external_subtitles: playable.external_subtitles.clone(),
            stream: Some(playable.clone()),
            stream_type: playable.stream_type.clone(),
            provider_name: Some(playable.addon_name.clone()),
            provider_addon_id: Some(playable.addon_id.clone()),
            stream_title: Some(playable.stream_label()),
            stream_subtitle: playable.stream_subtitle(),
            initial_binge_group: playable.behavior_hints.binge_group.clone(),
            parent_meta_id: meta.id.clone(),
            parent_meta_type: meta.type_.clone(),
            content_type: meta.type_.clone(),
            video_id: playback_video_id.clone(),
            logo: meta.logo.clone(),
            poster: meta.poster.clone(),
            background: meta.background.clone(),
            season_number: season,
            episode_number,
            episode_title: episode.as_ref().map(|e| e.title.clone()),
            episode_thumbnail: episode.as_ref().and_then(|e| e.thumbnail.clone()),
            // Match details playback: movie synopsis or the selected episode's overview.
            pause_description: if is_series {
                episode.as_ref().and_then(|e| e.overview.clone())
            } else {
                meta.description.clone()
            }
            .unwrap_or_default(),
            initial_position_ms: if start_from_beginning { 0 } else { resumable.as_ref().map(|p| p.last_position_ms).unwrap_or(0) },
            initial_progress_fraction: if start_from_beginning { None } else { resumable.as_ref().map(|p| p.progress_fraction()) },
            content_language: meta.language.clone(),
            source_from_link_cache: from_link_cache,
            source_auto_selected: auto_selected,
        };
        let runtime = PlaybackSession::new(app, args);
        let (closed, _) = watch::channel(None);
        let current = Arc::new(HostSession { resume_prompt: PlaybackResumePrompt::default(), closed, runtime: runtime.clone() });
        *self.session.lock() = Some(current.clone());
        current.resume_prompt.enter(app, &playback_video_id);
        self.install_on_back(app, &current);
        if embedded_in_tauri {
            crate::core::log::line(
                "DesktopDiagnostics",
                &format!("bridge_playback_embedded_host fullscreen={native_host_fullscreen}"),
            );
            let host = self.clone();
            let toggle_app = Arc::downgrade(app);
            app.native.begin_embedded_host(
                native_host_window.map(|h| h as isize),
                native_host_fullscreen,
                Some(Arc::new(move || {
                    if let Some(app) = toggle_app.upgrade() {
                        host.publish_with(&app, "toggleHostFullscreen", Value::Bool(true));
                    }
                })),
            );
        } else {
            app.native.begin_embedded_host(None, false, None);
        }
        guard.attached = Some(runtime.clone());
        let presented = runtime.presentation();
        runtime.enter(app);
        runtime.attach(app, guard.cancelled.clone()).await?;
        // Preserve React's artwork until the native loading UI replaces it.
        crate::core::log::line("DesktopDiagnostics", &format!("bridge_playback_await_presentation embedded={embedded_in_tauri}"));
        if embedded_in_tauri {
            match tokio::time::timeout(std::time::Duration::from_millis(PRESENTATION_TIMEOUT_MS), presented).await {
                Ok(Ok(Ok(()))) => crate::core::log::line("DesktopDiagnostics", "bridge_playback_presented"),
                Ok(Ok(Err(message))) => return Err(BridgeError::failed(message).into()),
                Ok(Err(_)) => {
                    return Err(BridgeError::failed(
                        "The native player controls could not be initialized. Please restart Nuvio and try again.",
                    )
                    .into())
                }
                Err(_) => {
                    crate::core::log::line("DesktopDiagnostics", "player_present_timeout");
                    return Err(BridgeError::failed("The player did not finish loading in time. Please try again.").into());
                }
            }
        }
        guard.attached = None;
        crate::core::log::line("DesktopDiagnostics", "bridge_playback_handoff_ready");
        self.set_status(Some("playing"), Some("buffering"));
        self.publish_state(app);
        Ok(json!({ "started": true, "host": if embedded_in_tauri { "tauri-window" } else { "native-window" } }))
    }

    /// The PlayerScreen `onBack` and `onOpenPartyMedia` wiring of NativePlayback.start.
    fn install_on_back(self: &Arc<Self>, app: &Arc<App>, current: &Arc<HostSession>) {
        let host = self.clone();
        let weak_app = Arc::downgrade(app);
        let weak_current = Arc::downgrade(current);
        let party_host = self.clone();
        let party_app = Arc::downgrade(app);
        current.runtime.set_on_open_party(Arc::new(move |media: Value| {
            let Some(app) = party_app.upgrade() else { return };
            party_host.publish_with(&app, "openParty", media);
        }));
        current.runtime.set_on_back(Arc::new(move |release: ReleaseFn| {
            let (Some(app), Some(current)) = (weak_app.upgrade(), weak_current.upgrade()) else { return };
            current.resume_prompt.exit(&app);
            let host_after = host.clone();
            let app_after = app.clone();
            let current_after = current.clone();
            let current_failed = current.clone();
            release(
                Box::new(move || {
                    app_after.native.clear_embedded_host();
                    let mine = host_after.session.lock().as_ref().is_some_and(|s| Arc::ptr_eq(s, &current_after));
                    if mine {
                        *host_after.session.lock() = None;
                        host_after.set_status(Some("stopped"), Some("idle"));
                        host_after.publish_state(&app_after);
                    }
                    current_after.closed.send_replace(Some(Ok(())));
                }),
                Box::new(move |message| {
                    current_failed.closed.send_replace(Some(Err(message)));
                }),
            );
        }));
    }

    /// Kotlin `discard` of withPreparedPlaybackHost: a session that never finished starting is torn down.
    async fn discard(self: &Arc<Self>, app: &Arc<App>, runtime: Arc<PlaybackSession>) {
        let ours = self.session.lock().as_ref().is_some_and(|s| Arc::ptr_eq(&s.runtime, &runtime));
        if ours {
            let _ = self.stop_locked(app).await;
        } else {
            let native = app.native.clone();
            let _ = tokio::task::spawn_blocking(move || native.release()).await;
        }
    }

    /// Kotlin `opensInExternalPlayer`: torrents and media-server streams need the internal player's session handling.
    fn opens_in_external_player(&self, app: &Arc<App>, stream: &StreamItem) -> bool {
        let repository = &app.player_settings.player_settings_repository;
        repository.ensure_loaded();
        let settings = repository.ui_state.value();
        // AppFeaturePolicy.externalPlayerSupported is true on desktop.
        settings.external_player_enabled
            && stream.server_target.is_none()
            && stream.behavior_hints.clear_keys.is_none()
            && (stream.playable_direct_url().is_some()
                || app.debrid.direct_debrid_playback_resolver.should_resolve_to_playable_stream(stream))
    }

    /// Kotlin `openInExternalPlayer`: Continue Watching and scrobbling follow mpv and VLC through
    /// ExternalPlaybackTracker (native area).
    async fn open_in_external_player(
        &self,
        app: &Arc<App>,
        stream: &StreamItem,
        meta: &MetaDetails,
        video_id: &str,
        episode: Option<&MetaVideo>,
        start_from_beginning: bool,
    ) -> anyhow::Result<()> {
        let url = stream.playable_direct_url().ok_or_else(|| BridgeError::failed("Required value was null."))?;
        let season = episode.and_then(|e| e.season);
        let episode_number = episode.and_then(|e| e.episode);
        cache_for_reuse_if_enabled(app, stream, meta, video_id, season, episode_number);
        if let Some(group) = &stream.behavior_hints.binge_group {
            app.streams.binge_group_cache_repository.save(&meta.id, group, None, None);
        }
        let progress = app.watch.watch_progress_repository.progress_for_video(video_id, Some(meta.id.as_str()), season, episode_number);
        let launch = crate::player_runtime::PlayerLaunch {
            profile_id: app.account.profile_repository.active_profile_id(),
            title: meta.name.clone(),
            source_url: url,
            source_headers: sanitize_playback_headers(stream.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref()))
                .into_iter()
                .collect(),
            logo: meta.logo.clone(),
            poster: meta.poster.clone(),
            background: meta.background.clone(),
            season_number: season,
            episode_number,
            episode_title: episode.map(|e| e.title.clone()),
            episode_thumbnail: episode.and_then(|e| e.thumbnail.clone()),
            stream_title: stream.stream_label(),
            stream_subtitle: stream.stream_subtitle(),
            provider_name: stream.addon_name.clone(),
            provider_addon_id: Some(stream.addon_id.clone()),
            content_type: Some(meta.type_.clone()),
            video_id: Some(video_id.to_string()),
            parent_meta_id: meta.id.clone(),
            parent_meta_type: meta.type_.clone(),
            initial_position_ms: if start_from_beginning {
                0
            } else {
                progress.filter(|p| p.is_resumable()).map(|p| p.last_position_ms).unwrap_or(0)
            },
            ..Default::default()
        };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let mut request = crate::runtime::to_external_player_playback_request(&launch, app);
        // prepareExternalPlayerLaunch; skip segments are not sent from here (sendSkipSegments = false).
        let preferred = settings.preferred_subtitle_language.clone();
        if settings.external_player_forward_subtitles && !preferred.eq_ignore_ascii_case("none") {
            let extras = crate::player_settings::SubtitleRequestExtras::from(
                &stream.behavior_hints,
                Some(request.source_url.as_str()),
            );
            let secondary = settings.secondary_preferred_subtitle_language.clone();
            let source_url = request.source_url.clone();
            let forwarded =
                forwarded_subtitles(app, &meta.type_, video_id, &source_url, &preferred, secondary.as_deref(), extras).await;
            if forwarded.is_some() {
                request.subtitles = forwarded;
            }
        }
        let unavailable = "The external player could not be started. Choose a player in Settings > Playback.";
        let player_id = settings.external_player_id.clone();
        let opened = tokio::task::spawn_blocking(move || crate::player_settings::ExternalPlayerPlatform::open(&request, player_id.as_deref()))
            .await?;
        if !matches!(opened, crate::player_settings::ExternalPlayerOpenResult::Opened) {
            return Err(BridgeError::new("UNAVAILABLE", unavailable).into());
        }
        Ok(())
    }

    pub async fn stop(self: &Arc<Self>, app: &Arc<App>) -> anyhow::Result<()> {
        self.cancel_pending_start();
        let _lock = self.lock.lock().await;
        self.stop_locked(app).await
    }

    pub async fn shutdown(self: &Arc<Self>, app: &Arc<App>) -> anyhow::Result<()> {
        self.cancel_pending_start();
        let _lock = self.lock.lock().await;
        if let Some(session) = self.session.lock().clone() {
            session.resume_prompt.preserve_for_shutdown();
        }
        self.stop_locked(app).await
    }

    async fn stop_locked(self: &Arc<Self>, app: &Arc<App>) -> anyhow::Result<()> {
        let Some(current) = self.session.lock().clone() else { return Ok(()) };
        self.set_status(Some("stopping"), Some("stopping"));
        // A release that timed out fails `closed` for good; this attempt needs its own answer.
        if matches!(&*current.closed.borrow(), Some(Err(_))) {
            current.closed.send_replace(None);
        }
        let mut closed = current.closed.subscribe();
        current.runtime.request_back();
        let waited = tokio::time::timeout(
            std::time::Duration::from_millis(CLOSE_TIMEOUT_MS),
            closed.wait_for(|value| value.is_some()),
        )
        .await;
        let outcome: Option<Option<Result<(), String>>> = match waited {
            Err(_) => None,
            Ok(Err(_)) => Some(None),
            Ok(Ok(value)) => Some(value.clone()),
        };
        match outcome {
            None => {
                current.closed.send_replace(Some(Err("timeout".into())));
                return Err(anyhow::anyhow!("Timed out waiting for {CLOSE_TIMEOUT_MS} ms"));
            }
            Some(Some(Err(message))) => return Err(BridgeError::failed(message).into()),
            _ => {}
        }
        {
            let mut session = self.session.lock();
            if session.as_ref().is_some_and(|s| Arc::ptr_eq(s, &current)) {
                *session = None;
            }
        }
        self.set_status(Some("stopped"), Some("idle"));
        self.publish_state(app);
        Ok(())
    }
}

/// Tears down a start that did not finish (Kotlin catch + withPreparedPlaybackHost's finally when the job is
/// cancelled: a dropped tokio task runs no catch block).
struct StartGuard {
    host: Arc<NativePlayback>,
    app: Arc<App>,
    cancelled: Arc<AtomicBool>,
    finished: bool,
    attached: Option<Arc<PlaybackSession>>,
    /// The media server session opened for this start.
    server_url: Option<String>,
}

impl StartGuard {
    fn close_server_session(&mut self) {
        if let Some(url) = self.server_url.take() {
            self.app.servers.server_playback.stop(Some(url.as_str()));
        }
    }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.cancelled.store(true, Ordering::Release);
        crate::native::stream_startup_warmup::cancel();
        self.close_server_session();
        {
            let mut status = self.host.status.lock();
            status.state = "cancelled".into();
            status.phase = "failed".into();
            status.error = Some("CANCELLED".into());
        }
        self.host.publish_state(&self.app);
        if let Some(runtime) = self.attached.take() {
            let host = self.host.clone();
            let app = self.app.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _lock = host.lock.lock().await;
                    host.discard(&app, runtime).await;
                });
            }
        }
    }
}

/// The subtitle half of `prepareExternalPlayerLaunch`: a download's own files, else the add-ons', as local files.
async fn forwarded_subtitles(
    app: &Arc<App>,
    type_: &str,
    video_id: &str,
    source_url: &str,
    preferred: &str,
    secondary: Option<&str>,
    extras: Option<crate::player_settings::SubtitleRequestExtras>,
) -> Option<Vec<crate::player_settings::SubtitleInput>> {
    let downloaded = crate::library::download_subtitles::local_subtitles(source_url);
    let subtitles: Vec<crate::player_settings::SubtitleInput> = if downloaded.is_empty() {
        app.player_settings
            .subtitle_forwarder
            .fetch_for_external_player(type_, video_id, preferred, secondary, extras, 10_000)
            .await?
    } else {
        let targets = crate::player_settings::forwarded_subtitle_languages(preferred, secondary);
        let wanted: Vec<_> = downloaded
            .into_iter()
            .filter(|s| targets.iter().any(|t| crate::player_settings::language_matches_preference(Some(&s.language), t)))
            .map(|s| crate::player_settings::SubtitleInput {
                url: s.url,
                name: s.name.unwrap_or(s.language),
            })
            .collect();
        if wanted.is_empty() {
            return None;
        }
        wanted
    };
    // The original links if caching fails.
    let cached = app.player_settings.subtitle_cache_provider.cache_for_external_player(subtitles.clone()).await;
    Some(cached.unwrap_or(subtitles))
}

async fn resolve_playable(app: &Arc<App>, selected: &StreamItem, season: Option<i32>, episode: Option<i32>) -> anyhow::Result<StreamItem> {
    use crate::debrid::DirectDebridPlayableResult as R;
    if selected.needs_server_preparation() {
        return app.servers.server_playback.prepare(selected.clone()).await.map_err(|error| {
            BridgeError::failed(crate::servers::server_playback_message(&error)).into()
        });
    }
    let resolver = &app.debrid.direct_debrid_playback_resolver;
    if !resolver.should_resolve_to_playable_stream(selected) {
        return Ok(selected.clone());
    }
    match resolver.resolve_to_playable_stream(selected, season, episode, false).await {
        R::Success(stream) => Ok(stream),
        R::MissingApiKey => Err(BridgeError::failed("Connect the required debrid service before playback.").into()),
        R::NotCached => Err(BridgeError::failed("This stream is not cached by your debrid service.").into()),
        R::Stale => Err(BridgeError::failed("The selected stream expired. Refresh the stream list.").into()),
        _ => Err(BridgeError::failed("The selected stream could not be resolved.").into()),
    }
}

/// `YouTubeStreamResolver.Default`: in-app playback (desktop TrailerPlaybackMode.IN_APP) through the trailer resolver.
pub(super) fn youtube_stream_resolver(app: &Arc<App>) -> crate::streams::YouTubeStreamResolver {
    let weak = Arc::downgrade(app);
    crate::streams::YouTubeStreamResolver::new(
        true,
        Arc::new(move |url: String| {
            let weak = weak.clone();
            futures::FutureExt::boxed(async move {
                let app = weak.upgrade()?;
                app.content.trailer_playback_resolver.resolve_single_url_from_you_tube_url(&url).await
            })
        }),
    )
}

fn cache_for_reuse_if_enabled(app: &Arc<App>, stream: &StreamItem, meta: &MetaDetails, video_id: &str, season: Option<i32>, episode: Option<i32>) {
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    // A media server's link ends with its session.
    if !repository.ui_state.with(|s| s.stream_reuse_last_link_enabled) || stream.server_target.is_some() {
        return;
    }
    let direct_url = stream.playable_direct_url();
    let info_hash = stream.p2p_info_hash();
    if direct_url.is_none() && info_hash.is_none() {
        return;
    }
    let key = crate::streams::StreamLinkCacheRepository::content_key(&meta.type_, video_id, Some(meta.id.as_str()), season, episode);
    let entry = crate::streams::CachedStreamLink {
        video_hash: None,
        sources: stream.p2p_trackers(),
        addon_logo: None,
        stream_description: None,
        ..stream_link_entry(stream, direct_url.unwrap_or_default(), meta.language.clone())
    };
    app.streams.stream_link_cache_repository.save(&key, entry);
}

/// The link saved for reuse.
pub(super) fn stream_link_entry(stream: &StreamItem, url: String, content_language: Option<String>) -> crate::streams::CachedStreamLink {
    let hints = &stream.behavior_hints;
    crate::streams::CachedStreamLink {
        url,
        stream_name: stream.stream_label(),
        addon_name: stream.addon_name.clone(),
        addon_id: stream.addon_id.clone(),
        cached_at_ms: crate::core::time::now_millis(),
        request_headers: sanitize_playback_headers(hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref())),
        response_headers: sanitize_playback_response_headers(hints.proxy_headers.as_ref().and_then(|h| h.response.as_ref())),
        filename: hints.filename.clone(),
        video_hash: hints.video_hash.clone(),
        video_size: hints.video_size,
        info_hash: stream.p2p_info_hash(),
        file_idx: stream.p2p_file_idx(),
        sources: Vec::new(),
        binge_group: hints.binge_group.clone(),
        stream_type: stream.stream_type.clone(),
        content_language,
        addon_logo: stream.addon_logo.clone(),
        stream_description: stream.stream_subtitle(),
        clear_keys: hints.clear_keys.clone(),
    }
}

/// PlayerEngine.kt `sanitizePlaybackHeaders`.
pub fn sanitize_playback_headers(headers: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    let mut sanitized = sanitize_playback_response_headers(headers);
    sanitized.retain(|key, _| !key.eq_ignore_ascii_case("Range"));
    sanitized
}

/// PlayerEngine.kt `sanitizePlaybackResponseHeaders`.
pub fn sanitize_playback_response_headers(headers: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    let mut sanitized = BTreeMap::new();
    let Some(raw) = headers else { return sanitized };
    for (raw_key, raw_value) in raw {
        let key = raw_key.trim();
        let value = raw_value.trim();
        if key.is_empty() || value.is_empty() {
            continue;
        }
        sanitized.insert(key.to_string(), value.to_string());
    }
    sanitized
}

pub(crate) fn is_web_url(url: &url::Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none()
}

/// UserBrowser.kt `open`: restores the user's own APPDATA/LOCALAPPDATA when a launcher replaced them.
pub(crate) fn user_browser_open(url: &str) -> std::io::Result<()> {
    let roaming = std::env::var("NUVIO_USER_APPDATA").ok().filter(|v| !v.trim().is_empty());
    let local = std::env::var("NUVIO_USER_LOCALAPPDATA").ok().filter(|v| !v.trim().is_empty());
    // No shell: the address is one argument, so characters such as & stay part of it.
    let mut command = std::process::Command::new("rundll32.exe");
    command.arg("url.dll,FileProtocolHandler").arg(url);
    if let (Some(roaming), Some(local)) = (roaming, local) {
        command.env("APPDATA", roaming).env("LOCALAPPDATA", local);
    }
    command.spawn().map(|_| ())
}

/// NativePlayback `openExternalUrl`.
pub fn open_external_url(raw_url: &str) {
    let Ok(url) = url::Url::parse(raw_url) else { return };
    if !is_web_url(&url) {
        return;
    }
    let _ = user_browser_open(url.as_str());
}

async fn ask_about_rewatch(
    app: &Arc<App>,
    meta: Option<&crate::content::MetaDetails>,
    video_id: Option<&str>,
    from_beginning: bool,
) -> bool {
    let Some(meta) = meta else { return false };
    let video_id = video_id.unwrap_or(meta.id.as_str());
    let video = meta.videos.iter().find(|v| v.id == video_id);
    // Without the episode a series cannot be told apart from its other episodes.
    if video.is_none() && meta.videos.iter().any(|v| v.season.is_some() || v.episode.is_some()) {
        return false;
    }
    let repository = &app.watch.watch_progress_repository;
    repository.ensure_loaded();
    let progress = if from_beginning {
        0.0
    } else {
        repository
            .progress_for_video(video_id, Some(&meta.id), video.and_then(|v| v.season), video.and_then(|v| v.episode))
            .filter(|p| !p.is_completed)
            .map_or(0.0, |p| f64::from(p.progress_fraction()) * 100.0)
    };
    let profile_id = app.account.profile_repository.active_profile_id();
    app.tracking
        .tracking_scrobble_coordinator
        .prepare_playback(profile_id, &meta.rating_reference(video), progress)
        .await
}

/// Registers every `playback.*` method (DesktopBridgeRuntime.kt dispatch).
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    let a = app.clone();
    bridge.register("playback.start", MethodOptions::SERIAL, move |params: Params, ctx: CallContext| {
        let app = a.clone();
        async move {
            let stream_id = params.str("streamId")?;
            let record = app
                .runtime
                .desktop_bridge_runtime
                .stream(&stream_id)
                .ok_or_else(|| BridgeError::failed("Stream is no longer available"))?;
            // Kotlin `KidsBridge.requireMedia`: the same check "library.add" makes.
            crate::account::KidsBridge::authorize(
                &app,
                "library.add",
                &json!({ "type": record.kids_type(), "id": record.kids_id() }),
            )?;
            // Streams opened without the details page can be registered before the title's details were
            // available. Retry the lookup once at playback time.
            let meta = match record.meta.clone() {
                Some(meta) => Some(meta),
                None => match &record.authorized {
                    Some((type_, id)) => match app.content.meta_details_repository.peek(type_, id) {
                        Some(meta) => Some(meta),
                        None => app.content.meta_details_repository.fetch(type_, id, true).await,
                    },
                    None => None,
                },
            };
            // The details lookup can outlive the account or profile that asked.
            if app.core.bridge.epoch() != ctx.epoch {
                return Err(BridgeError::new("CANCELLED", "Playback start was cancelled"));
            }
            let from_beginning = params.opt_bool("startFromBeginning").unwrap_or(false);
            // A connected tracker may want the user asked about a rewatch first; the screen answers
            // and starts again.
            if ask_about_rewatch(&app, meta.as_ref(), record.video_id.as_deref(), from_beginning).await {
                return Ok(json!({ "started": false, "askRewatch": true }));
            }
            let result = playback_host()
                .start(
                    &app,
                    record.stream.clone(),
                    meta,
                    record.video_id.clone(),
                    from_beginning,
                    params.opt_i64("tauriHostWindow"),
                    params.opt_bool("tauriHostFullscreen").unwrap_or(false),
                )
                .await?;
            app.core.bridge.emit(
                "playback",
                json!({
                    "playing": true,
                    "active": true,
                    "state": "playing",
                    "streamId": stream_id,
                    "host": result.get("host").cloned().unwrap_or(Value::Null),
                    "result": result,
                }),
            );
            Ok(result)
        }
    });

    let a = app.clone();
    bridge.register(
        "playback.hostFullscreenChanged",
        MethodOptions::SERIAL.epoch_optional(),
        move |params: Params, _ctx: CallContext| {
            let app = a.clone();
            async move {
                let fullscreen = params.bool("fullscreen")?;
                app.native.update_embedded_fullscreen(fullscreen);
                Ok(json!({}))
            }
        },
    );

    let a = app.clone();
    bridge.register("playback.stop", MethodOptions::CONCURRENT, move |_params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            playback_host().stop(&app).await?;
            app.core.bridge.emit("playback", json!({ "playing": false, "active": false, "state": "stopped" }));
            Ok(json!({}))
        }
    });

    let a = app.clone();
    let consent = app.clone();
    bridge.register("playback.answerRewatch", MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = consent.clone();
        async move {
            let answer = match params.str("answer")?.as_str() {
                "yes" => crate::tracking::simkl::SimklRewatchAnswer::Yes,
                "no" => crate::tracking::simkl::SimklRewatchAnswer::No,
                _ => crate::tracking::simkl::SimklRewatchAnswer::Dismiss,
            };
            app.tracking.simkl_rewatch_consent.answer(answer);
            Ok(serde_json::json!({ "answered": true }))
        }
    });

    // The window is about to be hidden in the tray: nothing should keep playing out of sight.
    bridge.register("playback.pause", MethodOptions::SERIAL, move |_params: Params, _ctx: CallContext| {
        async move {
            let host = playback_host();
            let current = host.session.lock().clone();
            match current {
                Some(current) => current.runtime.apply_native_playback_state(false),
                None => host.cancel_pending_start(),
            }
            Ok(serde_json::json!({ "paused": true }))
        }
    });
    bridge.register("playback.restoreFromPip", MethodOptions::SERIAL, move |_params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            // DesktopPlayerPictureInPicture.clear()
            if let Some(session) = app.native.current() {
                session.close_picture_in_picture();
            }
            Ok(json!({}))
        }
    });

    // Kotlin sendInitialSnapshots: "playback" to {"playing": false}.
    bridge.register_snapshot("playback", || async { Some(json!({ "playing": false })) });
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    #[tokio::test]
    async fn a_media_server_failure_is_told_in_plain_words() {
        let app = crate::testing::test_app(None);
        let stream: StreamItem = serde_json::from_value(json!({
            "addonName": "Server", "addonId": "server",
            "serverTarget": { "item": { "connectionId": "gone", "itemId": "1" }, "mediaSourceId": null },
        }))
        .expect("stream");
        assert!(stream.needs_server_preparation());
        let error = resolve_playable(&app, &stream, None, None).await.unwrap_err();
        let shown = error.downcast_ref::<BridgeError>().map(|e| e.message.clone()).expect("a message for the screen");
        let raw = app.servers.server_playback.prepare(stream).await.unwrap_err();
        assert_eq!(shown, crate::servers::server_playback_message(&raw));
    }

    #[tokio::test]
    async fn an_account_change_cancels_the_start_still_running() {
        let host = NativePlayback::new();
        let task = tokio::spawn(std::future::pending::<()>());
        *host.starting.lock() = Some((1, task.abort_handle()));

        host.cancel_pending_start();

        assert!(task.await.is_err_and(|error| error.is_cancelled()));
        assert!(host.starting.lock().is_none());
    }
}
