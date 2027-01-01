//! One playback on the native player: the behaviour of NativePlayerController.kt (attach, the
//! User-Agent retry, event routing, volume, tracks, subtitles, resize mode, PiP, seek-bar thumbnails)
//! without the Compose/AWT parts. The controls JSON itself (PlayerControlsState.toControlsJson) is built
//! by the player runtime and passed to `update_controls`.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;

use super::errors::{self, MpvErrorLog};
use super::player::{self, CreateOptions, MpvSubtitleStyle, NativePlayer, RawPlayerEvent, ResizeMode};
use super::seekr::{SeekrFirstSource, SeekrLookup, SeekrSession};
use super::thumbnails::{self, SeekPreviewThumbnailer};
use super::user_agent::{self, Headers};
use super::{Library, NativeError};

pub const SUBTITLE_DELAY_MIN_MS: i32 = -60_000;
pub const SUBTITLE_DELAY_MAX_MS: i32 = 60_000;
pub const MAX_VOLUME_LEVEL: f32 = 2.0;

pub fn coerce_volume(level: f32) -> f32 {
    if level.is_nan() {
        return 0.0;
    }
    level.clamp(0.0, MAX_VOLUME_LEVEL)
}

/// sleepTimerFadeOutputLevel: scales the level heard now; a mute stays silent.
pub fn sleep_timer_fade_output_level(audible_level: f32, fraction: f32) -> f32 {
    coerce_volume(audible_level * fraction.clamp(0.0, 1.0))
}

/// What the player runtime asks to open (NativePlayerController.attach).
#[derive(Debug, Clone, Default)]
pub struct AttachRequest {
    pub source_url: String,
    pub headers: Headers,
    pub lavf_options: String,
    pub preferred_audio_languages: Vec<String>,
    pub preferred_subtitle_languages: Vec<String>,
    pub subtitles_disabled_at_startup: bool,
    pub play_when_ready: bool,
    pub initial_position_ms: i64,
    pub decoder_priority: i32,
    pub nvidia_rtx_super_resolution_enabled: bool,
    pub nvidia_rtx_hdr_enabled: bool,
    /// A second decoder may open this source for seek-bar thumbnails (controlsState.seekPreview.localDecoder).
    /// Whether they are wanted at all is `SeekPreview::thumbnails`.
    pub local_seek_thumbnails: bool,
}

/// controlsState.seekPreview: what the player runtime wants of the seek bar, and can change while playing.
#[derive(Clone, Default)]
pub struct SeekPreview {
    /// The "seek previews" setting.
    pub thumbnails: bool,
    /// Present when the user has a Seekr key and Seekr can identify the title.
    pub seekr: Option<SeekrLookup>,
}

/// What the local decoder may open, if anything. Sources with demuxer options (ClearKey) get no thumbnails:
/// the second decoder is not given them.
fn local_seek_preview_allowed(request: &AttachRequest) -> bool {
    request.local_seek_thumbnails
        && request.lavf_options.trim().is_empty()
        && thumbnails::seek_preview_source_allowed(&request.source_url)
}

/// seekPreviewThumbnailsAvailable, with the setting: what the controls page is told.
pub fn seek_preview_available(preview: &SeekPreview, request: Option<&AttachRequest>) -> bool {
    preview.thumbnails && (preview.seekr.is_some() || request.is_some_and(local_seek_preview_allowed))
}

/// The running player's thumbnailer (HandleThumbnailer).
struct HandleThumbnailer {
    handle: i64,
    seekr_query: Option<String>,
    thumbnailer: SeekPreviewThumbnailer,
    seekr: Option<Arc<SeekrSession>>,
}

impl HandleThumbnailer {
    fn dispose(self) {
        if let Some(seekr) = &self.seekr {
            seekr.close();
        }
        self.thumbnailer.dispose();
    }
}

#[cfg(test)]
mod seek_preview_tests {
    use super::*;

    fn request(url: &str) -> AttachRequest {
        AttachRequest { source_url: url.to_string(), local_seek_thumbnails: true, ..Default::default() }
    }

    #[test]
    fn previews_are_offered_only_where_something_can_make_them() {
        let on = SeekPreview { thumbnails: true, seekr: None };
        assert!(seek_preview_available(&on, Some(&request("https://cdn.example/video.mkv"))));
        assert!(!seek_preview_available(&on, Some(&request("http://127.0.0.1:9/video.mkv"))));
        let keyed = AttachRequest { lavf_options: "decryption_key=1".into(), ..request("https://cdn.example/a.mpd") };
        assert!(!seek_preview_available(&on, Some(&keyed)));
        assert!(!seek_preview_available(&on, None));
        let off = SeekPreview::default();
        assert!(!seek_preview_available(&off, Some(&request("https://cdn.example/video.mkv"))));
    }
}

/// What the session tells the player runtime. Delivered on the session's own event thread, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// The native player exists and plays into the host.
    Attached,
    /// The controls page is showing (EmbeddedTauriPlayerHost.playerPresented).
    Presented,
    /// The controls page could not be shown.
    PresentationFailed,
    ControlsReady,
    CursorActivity,
    ScrubChange(i64),
    ScrubFinish(i64),
    /// The video moved into or out of its small window.
    PictureInPictureChanged,
    /// F11, double click or the controls' fullscreen button. Already applied when the session owns the window.
    ToggleFullscreen,
    /// The controls' volume slider moved; the session already applied it. `remember` false = temporary.
    VolumeChanged { level: f32, remember: bool },
    SetPlaybackSpeed(f32),
    /// Any other control event, by its controls-page name ("back", "playPause", "nextEpisode", ...),
    /// with its value. "back" is passed once per playback.
    Control { kind: String, value: f64 },
    /// Playback failed; the text for the error screen.
    Error(String),
    /// Retrying with another User-Agent after an HTTP rejection.
    RetryingWithOtherUserAgent,
    /// The session's own host window was closed by the user.
    HostCloseRequested,
}

pub type PlayerEventSink = Arc<dyn Fn(PlayerEvent) + Send + Sync>;

/// PlayerPlaybackSnapshot.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub is_loading: bool,
    pub is_playing: bool,
    pub is_ended: bool,
    pub duration_ms: i64,
    pub position_ms: i64,
    pub buffered_position_ms: i64,
    pub playback_speed: f32,
    pub video_width: i32,
    pub video_height: i32,
}

impl From<PlaybackSnapshot> for crate::player_runtime::PlayerPlaybackSnapshot {
    fn from(s: PlaybackSnapshot) -> Self {
        Self {
            is_loading: s.is_loading,
            // Kotlin default: isOpening = isLoading.
            is_opening: s.is_loading,
            is_playing: s.is_playing,
            is_ended: s.is_ended,
            duration_ms: s.duration_ms,
            position_ms: s.position_ms,
            buffered_position_ms: s.buffered_position_ms,
            playback_speed: s.playback_speed,
            video_width: s.video_width,
            video_height: s.video_height,
        }
    }
}

/// AudioTrack / SubtitleTrack as the player screens use them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub index: i32,
    pub id: String,
    pub label: String,
    pub language: Option<String>,
    pub is_selected: bool,
    pub is_forced: bool,
    pub codec: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub start_ms: i64,
    pub title: Option<String>,
}

#[derive(Clone)]
struct Source {
    request: AttachRequest,
    header_lines: Vec<String>,
    requested_headers: Headers,
    fallback_from_host_cache: bool,
    user_agent_retried: bool,
    initial_position_ms: i64,
}

enum Work {
    Raw { generation: u64, event: RawPlayerEvent },
    Emit(PlayerEvent),
    Stop,
}

struct Inner {
    library: Arc<Library>,
    host_hwnd: isize,
    controls_page_url: String,
    sink: PlayerEventSink,
    player: Mutex<Option<Arc<NativePlayer>>>,
    source: Mutex<Option<Source>>,
    generation: AtomicI64,
    error_log: Mutex<Arc<MpvErrorLog>>,
    released: AtomicBool,
    close_dispatched: AtomicBool,
    volume: Mutex<VolumeState>,
    resize_mode: Mutex<(ResizeMode, bool)>,
    /// Title and shape of the small window.
    pip_window: Mutex<(String, f32)>,
    subtitle_delay_ms: Mutex<Option<i32>>,
    subtitle_style: Mutex<Option<MpvSubtitleStyle>>,
    subtitle_request: AtomicI64,
    thumbnailer: Mutex<Option<HandleThumbnailer>>,
    seek_preview: Mutex<SeekPreview>,
    /// The last play or pause asked for since the source was set, so a recreated player keeps it.
    play_intent: Mutex<Option<bool>>,
    remember_fallback_host: Mutex<Option<String>>,
    fullscreen_handler: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    on_volume_saved: Box<dyn Fn(f32) + Send + Sync>,
    work: Mutex<Option<mpsc::Sender<Work>>>,
}

struct VolumeState {
    remembered: f32,
    current: f32,
}

/// A running playback. Cheap to clone; `release` ends it.
#[derive(Clone)]
pub struct PlayerSession {
    inner: Arc<Inner>,
}

impl PlayerSession {
    /// Creates the native player under `host_hwnd` (blocking: run it off any thread that pumps that
    /// window's messages). `remembered_volume` comes from DesktopPlayerVolumeStorage; `on_volume_saved`
    /// persists a new level.
    pub(crate) fn start(
        library: Arc<Library>,
        host_hwnd: isize,
        controls_page_url: String,
        request: AttachRequest,
        remembered_volume: f32,
        resize_mode: ResizeMode,
        sink: PlayerEventSink,
        on_volume_saved: Box<dyn Fn(f32) + Send + Sync>,
    ) -> Result<Self, NativeError> {
        let requested_headers = user_agent::with_default_user_agent(&request.headers);
        let fallback_from_host_cache = user_agent::uses_fallback_for_host(&request.source_url, &requested_headers);
        let sent = if fallback_from_host_cache {
            user_agent::with_fallback_user_agent(&requested_headers)
        } else {
            requested_headers.clone()
        };
        let source = Source {
            header_lines: user_agent::to_header_lines(&sent),
            requested_headers,
            fallback_from_host_cache,
            user_agent_retried: false,
            initial_position_ms: request.initial_position_ms.max(0),
            request,
        };
        let (sender, receiver) = mpsc::channel::<Work>();
        let level = coerce_volume(remembered_volume);
        let inner = Arc::new(Inner {
            library,
            host_hwnd,
            controls_page_url,
            sink,
            player: Mutex::new(None),
            source: Mutex::new(None),
            generation: AtomicI64::new(0),
            error_log: Mutex::new(Arc::new(MpvErrorLog::default())),
            released: AtomicBool::new(false),
            close_dispatched: AtomicBool::new(false),
            volume: Mutex::new(VolumeState { remembered: level, current: level }),
            resize_mode: Mutex::new((resize_mode, false)),
            pip_window: Mutex::new((String::new(), 16.0 / 9.0)),
            subtitle_delay_ms: Mutex::new(None),
            subtitle_style: Mutex::new(None),
            subtitle_request: AtomicI64::new(0),
            thumbnailer: Mutex::new(None),
            seek_preview: Mutex::new(SeekPreview::default()),
            play_intent: Mutex::new(None),
            remember_fallback_host: Mutex::new(None),
            fullscreen_handler: Mutex::new(None),
            on_volume_saved,
            work: Mutex::new(Some(sender)),
        });
        let session = Self { inner };
        let worker = session.clone();
        std::thread::Builder::new()
            .name("nuvio-player-events".into())
            .spawn(move || {
                while let Ok(work) = receiver.recv() {
                    match work {
                        Work::Raw { generation, event } => worker.handle_raw(generation, event),
                        Work::Emit(event) => (worker.inner.sink)(event),
                        Work::Stop => break,
                    }
                }
            })
            .map_err(|error| NativeError::CreateFailed(error.to_string()))?;
        if let Err(error) = session.create_player(source) {
            session.release();
            return Err(error);
        }
        Ok(session)
    }

    /// Hands an event to the runtime on the session event thread (in order with the player events).
    pub fn post_event(&self, event: PlayerEvent) {
        let sender = self.inner.work.lock().clone();
        match sender {
            Some(sender) => {
                let _ = sender.send(Work::Emit(event));
            }
            None => (self.inner.sink)(event),
        }
    }

    /// The handler the session calls for ToggleFullscreen before reporting it (window mode / shell).
    pub fn set_fullscreen_handler(&self, handler: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.inner.fullscreen_handler.lock() = handler;
    }

    fn create_player(&self, source: Source) -> Result<(), NativeError> {
        let generation = self.inner.generation.fetch_add(1, Ordering::AcqRel) as u64 + 1;
        let error_log = Arc::new(MpvErrorLog::default());
        *self.inner.error_log.lock() = error_log.clone();
        self.inner.close_dispatched.store(false, Ordering::Release);
        self.dispose_thumbnailer();
        let sender = self.inner.work.lock().clone();
        let sink: player::RawEventSink = Arc::new(move |event: RawPlayerEvent| {
            if let RawPlayerEvent::Log { prefix, level, text } = &event {
                if let Some(line) = errors::mpv_diagnostic_log_line(prefix, *level, text) {
                    crate::core::log::line("NativePlayer", &format!("{line}"));
                }
                error_log.on_log(prefix, *level, text);
                return;
            }
            if let Some(sender) = &sender {
                let _ = sender.send(Work::Raw { generation, event });
            }
        });
        let options = CreateOptions {
            // A warmed final address when the start prepared one.
            source_url: super::stream_startup_warmup::source_for_player(&resolve_file_url(&source.request.source_url)),
            header_lines: source.header_lines.clone(),
            lavf_options: source.request.lavf_options.clone(),
            preferred_audio_languages: source.request.preferred_audio_languages.clone(),
            preferred_subtitle_languages: source.request.preferred_subtitle_languages.clone(),
            subtitles_disabled_at_startup: source.request.subtitles_disabled_at_startup,
            play_when_ready: self.inner.play_intent.lock().unwrap_or(source.request.play_when_ready),
            initial_position_ms: source.initial_position_ms,
            controls_page_url: self.inner.controls_page_url.clone(),
            decoder_priority: source.request.decoder_priority,
            nvidia_rtx_super_resolution_enabled: source.request.nvidia_rtx_super_resolution_enabled,
            nvidia_rtx_hdr_enabled: source.request.nvidia_rtx_hdr_enabled,
        };
        *self.inner.source.lock() = Some(source);
        let created = NativePlayer::create(self.inner.library.clone(), self.inner.host_hwnd, &options, sink)?;
        if self.inner.released.load(Ordering::Acquire) {
            created.dispose();
            return Err(NativeError::Released);
        }
        let created = Arc::new(created);
        *self.inner.player.lock() = Some(created.clone());
        // Play or pause may have been asked for while the player was being built.
        if let Some(play) = *self.inner.play_intent.lock() {
            created.set_paused(!play);
        }
        // Same order as the Kotlin create callback.
        self.apply_remembered_volume();
        self.apply_resize_mode();
        self.apply_pending_subtitle_settings();
        self.reenter_picture_in_picture(&created);
        (self.inner.sink)(PlayerEvent::Attached);
        Ok(())
    }

    fn player(&self) -> Option<Arc<NativePlayer>> {
        self.inner.player.lock().clone()
    }

    pub fn handle(&self) -> i64 {
        self.player().map(|p| p.handle()).unwrap_or(0)
    }

    pub fn is_released(&self) -> bool {
        self.inner.released.load(Ordering::Acquire)
    }

    fn handle_raw(&self, generation: u64, event: RawPlayerEvent) {
        if generation as i64 != self.inner.generation.load(Ordering::Acquire) || self.is_released() {
            return;
        }
        let RawPlayerEvent::Event { kind, value } = event else { return };
        let sink = &self.inner.sink;
        match kind.as_str() {
            "mpvEndFileError" => {
                let log_line = self.inner.error_log.lock().log_line();
                let message = errors::mpv_end_file_error_message(value as i32, log_line.as_deref());
                crate::core::log::line("NativePlayer", &format!("mpv_error code={} message={}", value as i32, message.replace('\n', " ")));
                if !self.retry_with_other_user_agent(errors::mpv_http_status_code(log_line.as_deref())) {
                    sink(PlayerEvent::Error(message));
                }
            }
            k if k.starts_with("bridgeControls") => {}
            "nativeControlsFailed" => sink(PlayerEvent::PresentationFailed),
            "nativeControlsPresented" => {
                sink(PlayerEvent::Presented);
                self.refresh_layout();
            }
            "nativeControlsReady" => sink(PlayerEvent::ControlsReady),
            "cursorActivity" => sink(PlayerEvent::CursorActivity),
            "seekPreviewRequest" => self.request_seek_preview(value as i64),
            "seekPreviewEnd" => {
                if let Some(entry) = self.inner.thumbnailer.lock().as_ref() {
                    entry.thumbnailer.cancel_request();
                }
            }
            "scrubChange" => sink(PlayerEvent::ScrubChange(value as i64)),
            "scrubFinish" => sink(PlayerEvent::ScrubFinish(value as i64)),
            // In the small window the fullscreen key brings the video back, like Kotlin.
            "toggleFullscreen" if self.is_picture_in_picture_active() => self.close_picture_in_picture(),
            "toggleFullscreen" => {
                let handler = self.inner.fullscreen_handler.lock().clone();
                if let Some(handler) = handler {
                    handler();
                }
                sink(PlayerEvent::ToggleFullscreen);
            }
            "volumeChange" => {
                self.set_volume(value as f32, true);
                sink(PlayerEvent::VolumeChanged { level: self.volume(), remember: true });
            }
            "volumeChangeTemporary" => {
                self.set_volume(value as f32, false);
                sink(PlayerEvent::VolumeChanged { level: self.volume(), remember: false });
            }
            "setPlaybackSpeed" => sink(PlayerEvent::SetPlaybackSpeed(value as f32)),
            _ => {
                if kind == "back" && self.inner.close_dispatched.swap(true, Ordering::AcqRel) {
                    return;
                }
                sink(PlayerEvent::Control { kind, value });
            }
        }
    }

    /// Replaces the playing file with another source in the same window (sources / episodes panels:
    /// PlayerScreenRuntime.switchToSource sets activeSourceUrl and the player reloads). Builds the source as
    /// `start` does, then recreates the native player the way the user-agent retry does.
    pub fn replace_source(&self, request: AttachRequest) {
        if self.is_released() {
            return;
        }
        let requested_headers = user_agent::with_default_user_agent(&request.headers);
        let fallback_from_host_cache = user_agent::uses_fallback_for_host(&request.source_url, &requested_headers);
        let sent = if fallback_from_host_cache {
            user_agent::with_fallback_user_agent(&requested_headers)
        } else {
            requested_headers.clone()
        };
        let next = Source {
            header_lines: user_agent::to_header_lines(&sent),
            requested_headers,
            fallback_from_host_cache,
            user_agent_retried: false,
            initial_position_ms: request.initial_position_ms.max(0),
            request,
        };
        // A new request says itself whether it starts playing.
        *self.inner.play_intent.lock() = None;
        let session = self.clone();
        let _ = std::thread::Builder::new().name("nuvio-player-create".into()).spawn(move || {
            let old = session.inner.player.lock().take();
            if let Some(old) = old {
                old.dispose();
            }
            if let Err(error) = session.create_player(next) {
                if !session.is_released() {
                    (session.inner.sink)(PlayerEvent::Error(error.to_string()));
                }
            }
        });
    }

    fn retry_with_other_user_agent(&self, http_status: Option<i32>) -> bool {
        let Some(source) = self.inner.source.lock().clone() else { return false };
        let Some(retry) = user_agent::retry_headers(
            http_status,
            &user_agent::from_header_lines(&source.header_lines),
            &source.requested_headers,
            source.fallback_from_host_cache,
            source.user_agent_retried,
        ) else {
            return false;
        };
        if source.fallback_from_host_cache {
            user_agent::forget_fallback_user_agent_host(&source.request.source_url);
        }
        let position = self.player().map(|p| p.position_ms()).filter(|&p| p > 0).unwrap_or(source.initial_position_ms);
        *self.inner.remember_fallback_host.lock() =
            (!source.fallback_from_host_cache).then(|| source.request.source_url.clone());
        let next = Source {
            header_lines: user_agent::to_header_lines(&retry),
            fallback_from_host_cache: false,
            user_agent_retried: true,
            initial_position_ms: position,
            ..source
        };
        (self.inner.sink)(PlayerEvent::RetryingWithOtherUserAgent);
        let session = self.clone();
        let _ = std::thread::Builder::new().name("nuvio-player-create".into()).spawn(move || {
            let old = session.inner.player.lock().take();
            if let Some(old) = old {
                old.dispose();
            }
            if let Err(error) = session.create_player(next) {
                if !session.is_released() {
                    (session.inner.sink)(PlayerEvent::Error(error.to_string()));
                }
            }
        });
        true
    }

    // ---- controls page ----

    /// Sends the controls payload (PlayerControlsState.toControlsJson, built by the player runtime).
    /// NativePlayerController.retry: opens the current source again.
    pub fn retry(&self) {
        let request = self.inner.source.lock().as_ref().map(|s| s.request.clone());
        if let Some(mut request) = request {
            request.play_when_ready = self.inner.play_intent.lock().unwrap_or(request.play_when_ready);
            self.replace_source(request);
        }
    }

    pub fn update_controls(&self, controls_json: &str) {
        if let Some(p) = self.player() {
            p.update_controls(controls_json);
        }
    }

    /// onDesktopFullscreenChanged: only the flag, then a layout refresh and focus.
    pub fn notify_fullscreen_changed(&self, is_fullscreen: bool) {
        self.update_controls(&format!("{{\"isFullscreen\":{is_fullscreen}}}"));
        self.refresh_layout();
        self.request_focus();
    }

    pub fn evaluate_controls_script(&self, script: &str) {
        if let Some(p) = self.player() {
            p.evaluate_controls_script(script);
        }
    }

    pub fn refresh_layout(&self) {
        if let Some(p) = self.player() {
            p.refresh_layout();
        }
    }

    pub fn request_focus(&self) {
        if let Some(p) = self.player() {
            p.request_focus();
        }
    }

    // ---- transport ----

    pub fn play(&self) {
        *self.inner.play_intent.lock() = Some(true);
        if let Some(p) = self.player() {
            p.set_paused(false);
        }
    }

    pub fn pause(&self) {
        *self.inner.play_intent.lock() = Some(false);
        if let Some(p) = self.player() {
            p.set_paused(true);
        }
    }

    pub fn seek_to(&self, position_ms: i64) {
        if let Some(p) = self.player() {
            p.seek_to(position_ms.max(0));
        }
    }

    pub fn seek_by(&self, offset_ms: i64) {
        if let Some(p) = self.player() {
            p.seek_by(offset_ms);
        }
    }

    pub fn set_playback_speed(&self, speed: f32) {
        if let Some(p) = self.player() {
            p.set_speed(speed);
        }
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let Some(p) = self.player() else { return PlaybackSnapshot { is_loading: true, ..Default::default() } };
        let is_loading = p.is_loading();
        let is_ended = p.is_ended();
        let (video_width, video_height) = player::mpv_video_size(|name| p.string_property(name));
        self.fit_picture_in_picture(&p, video_width, video_height);
        if !is_loading && video_width > 0 {
            if let Some(url) = self.inner.remember_fallback_host.lock().take() {
                user_agent::remember_fallback_user_agent_host(&url);
            }
        }
        PlaybackSnapshot {
            is_loading,
            is_playing: !p.is_paused() && !is_loading && !is_ended,
            is_ended,
            duration_ms: p.duration_ms(),
            position_ms: p.position_ms(),
            buffered_position_ms: p.buffered_position_ms(),
            playback_speed: p.speed(),
            video_width,
            video_height,
        }
    }

    /// Any mpv property as text ("" when unset); used for media info and live stats.
    pub fn string_property(&self, name: &str) -> String {
        self.player().map(|p| p.string_property(name)).unwrap_or_default()
    }

    /// getChapters (the caller checks the chapters setting).
    pub fn chapters(&self) -> Vec<Chapter> {
        let count: i32 = self.string_property("chapter-list/count").parse().unwrap_or(0);
        (0..count)
            .filter_map(|index| {
                let seconds: f64 = self.string_property(&format!("chapter-list/{index}/time")).parse().ok()?;
                let title = self.string_property(&format!("chapter-list/{index}/title"));
                Some(Chapter { start_ms: (seconds * 1000.0) as i64, title: (!title.trim().is_empty()).then_some(title) })
            })
            .collect()
    }

    // ---- volume ----

    pub fn volume(&self) -> f32 {
        self.inner.volume.lock().current
    }

    /// setFallbackVolume. `remember` also saves it as the level for the next playback.
    pub fn set_volume(&self, level: f32, remember: bool) {
        let Some(p) = self.player() else { return };
        let next = coerce_volume(level);
        {
            let mut volume = self.inner.volume.lock();
            if remember {
                volume.remembered = next;
            }
            volume.current = next;
        }
        if remember {
            (self.inner.on_volume_saved)(next);
        }
        p.set_volume(next);
    }

    pub fn adjust_volume_by(&self, delta_fraction: f32) {
        self.set_volume(self.volume() + delta_fraction, true);
    }

    /// setVolumeFade: sleep-timer fade; the slider and saved level stay.
    pub fn set_volume_fade(&self, fraction: f32) {
        if let Some(p) = self.player() {
            p.set_volume(sleep_timer_fade_output_level(self.volume(), fraction));
        }
    }

    fn apply_remembered_volume(&self) {
        let Some(p) = self.player() else { return };
        let level = {
            let mut volume = self.inner.volume.lock();
            volume.current = coerce_volume(volume.remembered);
            volume.current
        };
        p.set_volume(level);
    }

    // ---- resize / PiP ----

    pub fn set_resize_mode(&self, mode: ResizeMode) {
        self.inner.resize_mode.lock().0 = mode;
        self.apply_resize_mode();
    }

    pub fn resize_mode(&self) -> ResizeMode {
        self.inner.resize_mode.lock().0
    }

    /// Whether the video is in picture-in-picture (native PiP window or a reparented surface).
    pub fn is_picture_in_picture_active(&self) -> bool {
        self.inner.resize_mode.lock().1
    }

    fn set_picture_in_picture_active(&self, active: bool) {
        self.inner.resize_mode.lock().1 = active;
        self.apply_resize_mode();
        (self.inner.sink)(PlayerEvent::PictureInPictureChanged);
    }

    fn apply_resize_mode(&self) {
        let (mode, pip) = *self.inner.resize_mode.lock();
        if let Some(p) = self.player() {
            p.set_resize_mode(mode.effective(pip));
        }
    }

    /// Windows native PiP: the player moves into its own small always-on-top window.
    pub fn enter_picture_in_picture(&self, title: &str, aspect_ratio: f32) -> bool {
        let entered = self.player().map(|p| p.enter_picture_in_picture(title, aspect_ratio)).unwrap_or(false);
        if entered {
            *self.inner.pip_window.lock() = (title.to_string(), aspect_ratio);
            self.set_picture_in_picture_active(true);
        }
        entered
    }

    /// A new source gets a new native player, and disposing the old one closed the small window
    /// (DesktopPlayerPictureInPicture.onPlayerCreated).
    fn reenter_picture_in_picture(&self, player: &NativePlayer) {
        if !self.is_picture_in_picture_active() {
            return;
        }
        let (title, aspect_ratio) = self.inner.pip_window.lock().clone();
        if !player.enter_picture_in_picture(&title, aspect_ratio) {
            self.set_picture_in_picture_active(false);
        }
    }

    /// Gives the small window the video's shape once it is known, or when the next video has another one.
    fn fit_picture_in_picture(&self, player: &NativePlayer, video_width: i32, video_height: i32) {
        if video_width <= 0 || video_height <= 0 || !self.is_picture_in_picture_active() {
            return;
        }
        let aspect_ratio = video_width as f32 / video_height as f32;
        let mut window = self.inner.pip_window.lock();
        if window.1 != aspect_ratio {
            window.1 = aspect_ratio;
            player.update_picture_in_picture(&window.0, aspect_ratio);
        }
    }

    /// Back to the main window. The video has to move first: the player keeps a small window that still
    /// holds the video. When the move fails, the video stays where it is.
    pub fn close_picture_in_picture(&self) {
        if !self.is_picture_in_picture_active() {
            return;
        }
        if let Some(p) = self.player() {
            if !p.reparent_surface(self.inner.host_hwnd) {
                crate::core::log::line("NativePlayer", "picture-in-picture could not be closed");
                return;
            }
            p.close_picture_in_picture();
        }
        self.set_picture_in_picture_active(false);
    }

    pub fn host_hwnd(&self) -> isize {
        self.inner.host_hwnd
    }

    pub fn set_now_playing_metadata(&self, title: &str, subtitle: &str, artwork_url: &str) {
        if let Some(p) = self.player() {
            p.set_now_playing_metadata(title, subtitle, artwork_url);
        }
    }

    // ---- tracks ----

    pub fn audio_tracks(&self) -> Vec<Track> {
        let Some(p) = self.player() else { return Vec::new() };
        p.audio_tracks()
            .into_iter()
            .map(|t| Track {
                index: t.index,
                language: (!t.language.trim().is_empty()).then(|| t.language.clone()),
                id: t.id,
                label: t.label,
                is_selected: t.selected,
                is_forced: t.forced,
                codec: t.codec,
            })
            .collect()
    }

    /// Embedded subtitle tracks (external ones added by URL are left out, as in getSubtitleTracks).
    /// `is_forced` is mpv's flag; the runtime adds its label-based guess (inferForcedSubtitleTrack).
    pub fn subtitle_tracks(&self) -> Vec<Track> {
        let Some(p) = self.player() else { return Vec::new() };
        let external = self.external_subtitle_track_ids();
        p.subtitle_tracks()
            .into_iter()
            .filter(|t| !external.contains(&t.id))
            .map(|t| Track {
                index: t.index,
                label: if t.label.eq_ignore_ascii_case(&t.language) { String::new() } else { t.label.clone() },
                language: (!t.language.trim().is_empty()).then(|| t.language.clone()),
                id: t.id,
                is_selected: t.selected,
                is_forced: t.forced,
                codec: t.codec,
            })
            .collect()
    }

    fn external_subtitle_track_ids(&self) -> std::collections::HashSet<String> {
        let count: i32 = self.string_property("track-list/count").parse().unwrap_or(0);
        (0..count)
            .filter(|i| {
                self.string_property(&format!("track-list/{i}/type")) == "sub"
                    && self.string_property(&format!("track-list/{i}/external")) == "yes"
            })
            .map(|i| self.string_property(&format!("track-list/{i}/id")))
            .collect()
    }

    pub fn apply_audio_language_preferences(&self, languages: &[String]) {
        if let Some(p) = self.player() {
            p.set_audio_languages(languages);
        }
    }

    pub fn select_audio_track(&self, index: i32) {
        let Some(p) = self.player() else { return };
        match player::resolve_track_id(index, &p.audio_tracks()) {
            Some(id) => p.select_audio_track(id),
            None => crate::core::log::line("NativePlayer", &format!("selectAudioTrack missing track index={index}")),
        }
    }

    /// A negative index turns subtitles off.
    pub fn select_subtitle_track(&self, index: i32) {
        let Some(p) = self.player() else { return };
        if index < 0 {
            p.select_subtitle_track(-1);
            return;
        }
        match player::resolve_track_id(index, &p.subtitle_tracks()) {
            Some(id) => {
                p.select_subtitle_track(id);
                self.apply_pending_subtitle_settings();
            }
            None => crate::core::log::line("NativePlayer", &format!("selectSubtitleTrack missing track index={index}")),
        }
    }

    /// setSubtitleUri for a path or URL that is already local (the runtime downloads remote ones first, as
    /// DesktopSubtitleFileCache did). Returns a request id; `apply_external_subtitle` with an older id is dropped.
    pub fn begin_subtitle_request(&self) -> i64 {
        self.inner.subtitle_request.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn apply_external_subtitle(&self, request_id: i64, path_or_url: &str) {
        if self.inner.subtitle_request.load(Ordering::Acquire) != request_id {
            return;
        }
        if let Some(p) = self.player() {
            p.clear_external_subtitles();
            p.add_subtitle_url(path_or_url);
        }
    }

    pub fn clear_external_subtitle(&self) {
        self.inner.subtitle_request.fetch_add(1, Ordering::AcqRel);
        if let Some(p) = self.player() {
            p.clear_external_subtitles();
        }
    }

    pub fn clear_external_subtitle_and_select(&self, track_index: i32) {
        self.inner.subtitle_request.fetch_add(1, Ordering::AcqRel);
        let Some(p) = self.player() else { return };
        let id = if track_index < 0 {
            -1
        } else {
            match player::resolve_track_id(track_index, &p.subtitle_tracks()) {
                Some(id) => id,
                None => return,
            }
        };
        p.clear_external_subtitles_and_select(id);
        self.apply_pending_subtitle_settings();
    }

    pub fn set_subtitle_visible(&self, visible: bool) {
        if let Some(p) = self.player() {
            p.set_subtitle_visible(visible);
        }
    }

    pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        let clamped = delay_ms.clamp(SUBTITLE_DELAY_MIN_MS, SUBTITLE_DELAY_MAX_MS);
        *self.inner.subtitle_delay_ms.lock() = Some(clamped);
        if let Some(p) = self.player() {
            p.set_subtitle_delay_ms(clamped);
        }
    }

    /// The style already converted to mpv values (see `subtitle_style`); kept and re-applied after track changes.
    pub fn apply_subtitle_style(&self, style: MpvSubtitleStyle) {
        if let Some(p) = self.player() {
            p.apply_subtitle_style(&style);
        }
        *self.inner.subtitle_style.lock() = Some(style);
    }

    fn apply_pending_subtitle_settings(&self) {
        let Some(p) = self.player() else { return };
        if let Some(delay) = *self.inner.subtitle_delay_ms.lock() {
            p.set_subtitle_delay_ms(delay);
        }
        if let Some(style) = self.inner.subtitle_style.lock().clone() {
            p.apply_subtitle_style(&style);
        }
    }

    // ---- seek-bar thumbnails ----

    /// Turning the setting off releases the thumbnail connection right away.
    pub fn set_seek_preview(&self, preview: SeekPreview) {
        let off = !preview.thumbnails;
        *self.inner.seek_preview.lock() = preview;
        if off {
            self.dispose_thumbnailer();
        }
    }

    /// Whether the controls page should ask for pictures on the running source.
    pub fn seek_preview_available(&self) -> bool {
        let preview = self.inner.seek_preview.lock().clone();
        let source = self.inner.source.lock();
        seek_preview_available(&preview, source.as_ref().map(|s| &s.request))
    }

    fn request_seek_preview(&self, position_ms: i64) {
        let Some(p) = self.player() else { return };
        let handle = p.handle();
        let preview = self.inner.seek_preview.lock().clone();
        let Some(source) = self.inner.source.lock().clone() else { return };
        if !seek_preview_available(&preview, Some(&source.request)) {
            return;
        }
        let query = preview.seekr.as_ref().map(|s| s.query().to_string());
        let mut slot = self.inner.thumbnailer.lock();
        if slot.as_ref().is_some_and(|entry| entry.handle != handle || entry.seekr_query != query) {
            if let Some(old) = slot.take() {
                old.dispose();
            }
        }
        let entry = slot.get_or_insert_with(|| {
            let seekr = preview.seekr.as_ref().map(|lookup| Arc::new(SeekrSession::new(lookup.clone())));
            let local = local_seek_preview_allowed(&source.request).then(|| {
                let library = self.inner.library.clone();
                let url = resolve_file_url(&source.request.source_url);
                let headers = source.header_lines.clone();
                Arc::new(move || open_native_frame_source(&library, &url, &headers))
            });
            // Without a local decoder, one miss means there is nothing to show.
            let max_failures = if local.is_none() { 1 } else { 3 };
            let shared_seekr = seekr.clone();
            let open: thumbnails::OpenSource = Box::new(move || {
                let open_local: Option<thumbnails::OpenSource> = local.clone().map(|open| {
                    Box::new(move || open()) as thumbnails::OpenSource
                });
                Some(Arc::new(SeekrFirstSource::new(shared_seekr.clone(), open_local)) as Arc<dyn thumbnails::FrameSource>)
            });
            let deliver = self.clone();
            let unavailable = self.clone();
            let thumbnailer = SeekPreviewThumbnailer::new(
                open,
                Box::new(move |thumbnail| deliver.deliver_seek_preview_script(handle, &thumbnail.controls_script())),
                Box::new(move || unavailable.deliver_seek_preview_script(handle, thumbnails::UNAVAILABLE_SCRIPT)),
                max_failures,
            );
            HandleThumbnailer { handle, seekr_query: query, thumbnailer, seekr }
        });
        entry.thumbnailer.request(position_ms);
    }

    fn deliver_seek_preview_script(&self, owner_handle: i64, script: &str) {
        if self.is_released() || self.handle() != owner_handle {
            return;
        }
        self.evaluate_controls_script(script);
    }

    fn dispose_thumbnailer(&self) {
        let thumbnailer = self.inner.thumbnailer.lock().take();
        if let Some(entry) = thumbnailer {
            entry.dispose();
        }
    }

    // ---- end ----

    /// Stops playback and destroys the native player. Blocks up to a few seconds (run off async threads).
    pub fn release(&self) {
        if self.inner.released.swap(true, Ordering::AcqRel) {
            return;
        }
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        // The handler may hold a clone of this session.
        *self.inner.fullscreen_handler.lock() = None;
        self.dispose_thumbnailer();
        let player = self.inner.player.lock().take();
        if let Some(p) = player {
            p.dispose();
        }
        if let Some(sender) = self.inner.work.lock().take() {
            let _ = sender.send(Work::Stop);
        }
    }
}

#[cfg(windows)]
fn open_native_frame_source(library: &Arc<Library>, url: &str, headers: &[String]) -> Option<Arc<dyn thumbnails::FrameSource>> {
    thumbnails::NativeFrameSource::open(library.clone(), url, headers).map(|s| Arc::new(s) as Arc<dyn thumbnails::FrameSource>)
}

#[cfg(not(windows))]
fn open_native_frame_source(_: &Arc<Library>, _: &str, _: &[String]) -> Option<Arc<dyn thumbnails::FrameSource>> {
    None
}

/// file: URLs become plain paths for mpv (createPlayer's resolvedSource).
pub fn resolve_file_url(source: &str) -> String {
    if !source.to_lowercase().starts_with("file:") {
        return source.to_string();
    }
    if let Ok(path) = url::Url::parse(source).map_err(|_| ()).and_then(|u| u.to_file_path()) {
        return path.to_string_lossy().into_owned();
    }
    let stripped = regex::Regex::new(r"(?i)^file:/{1,3}").unwrap().replace(source, "").into_owned();
    percent_encoding::percent_decode_str(&stripped).decode_utf8().map(|s| s.into_owned()).unwrap_or(stripped)
}

/// Subtitle style conversion (toMpvSubtitleShadow / toMpvSubtitleFontSize / toMpvSubtitlePosition).
pub mod subtitle_style {
    const OUTLINED_SHADOW_OPACITY_SCALE: f32 = 0.47;

    pub struct Shadow {
        pub color: String,
        pub offset: f32,
        pub blur: f32,
        pub outline_color: String,
        pub outline_size: f32,
    }

    /// `background_alpha` 0..1; `shadow_opacity` 0..100.
    pub fn shadow(
        outline_enabled: bool,
        outline_width: i32,
        outline_color_hex: &str,
        shadow_enabled: bool,
        background_alpha: f32,
        shadow_opacity: i32,
        shadow_size: i32,
    ) -> Shadow {
        let outline_size = if outline_enabled { outline_width as f32 } else { 0.0 };
        if !shadow_enabled {
            return Shadow {
                color: "#00000000".into(),
                offset: 0.0,
                blur: 0.0,
                outline_color: outline_color_hex.into(),
                outline_size,
            };
        }
        let softened = background_alpha == 0.0;
        let needs_glyph_guard = softened && outline_size == 0.0;
        let scale = if softened && !needs_glyph_guard { OUTLINED_SHADOW_OPACITY_SCALE } else { 1.0 };
        let alpha = ((shadow_opacity * 255 / 100) as f32 * scale).round().clamp(0.0, 255.0) as u8;
        Shadow {
            color: format!("#{alpha:02X}000000"),
            offset: shadow_size as f32,
            blur: if softened { (shadow_size as f32 * 0.5 + 1.0).clamp(1.5, 4.0) } else { 0.0 },
            outline_color: if needs_glyph_guard { "#00000000".into() } else { outline_color_hex.into() },
            outline_size: if needs_glyph_guard { 1.0 } else { outline_size },
        }
    }

    pub fn font_size(font_size_sp: f32) -> f32 {
        (font_size_sp * 3.0).clamp(18.0, 120.0)
    }

    pub fn position(bottom_offset: i32) -> i32 {
        (100 - bottom_offset / 2).clamp(0, 150)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(resolve_file_url("https://a/b"), "https://a/b");
        let resolved = resolve_file_url("file:///C:/Videos/My%20Film.mkv");
        assert!(resolved.ends_with("My Film.mkv"), "{resolved}");
    }

    #[test]
    fn volume_and_fade() {
        assert_eq!(coerce_volume(3.0), 2.0);
        assert_eq!(sleep_timer_fade_output_level(0.0, 0.5), 0.0);
        assert_eq!(sleep_timer_fade_output_level(1.0, 0.5), 0.5);
        assert_eq!(sleep_timer_fade_output_level(0.4, 0.5), 0.2);
        assert_eq!(sleep_timer_fade_output_level(0.4, 1.0), 0.4);
        assert_eq!(sleep_timer_fade_output_level(1.5, 0.5), 0.75);
        assert_eq!(coerce_volume(-0.1), 0.0);
        assert_eq!(coerce_volume(1.5), 1.5);
    }
}

/// PlayerControlsAction (toPlayerControlsAction): the controls-page event names that are actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerControlsAction {
    ToggleChrome,
    Back,
    TogglePlayback,
    KeyboardTogglePlayback,
    SeekBack,
    KeyboardSeekBack,
    SeekForward,
    KeyboardSeekForward,
    KeyboardVolumeDown,
    KeyboardVolumeUp,
    PictureInPicture,
    ResizeMode,
    Speed,
    Subtitles,
    Audio,
    Sources,
    Episodes,
    SubmitIntro,
    VideoSettings,
}

impl PlayerControlsAction {
    pub fn from_event(kind: &str) -> Option<Self> {
        use PlayerControlsAction::*;
        Some(match kind {
            "toggleChrome" => ToggleChrome,
            "back" => Back,
            "toggle" => TogglePlayback,
            "keyboardToggle" => KeyboardTogglePlayback,
            "seekBack" => SeekBack,
            "keyboardSeekBack" => KeyboardSeekBack,
            "seekForward" => SeekForward,
            "keyboardSeekForward" => KeyboardSeekForward,
            "keyboardVolumeDown" => KeyboardVolumeDown,
            "keyboardVolumeUp" => KeyboardVolumeUp,
            "pictureInPicture" | "pip" => PictureInPicture,
            "resize" => ResizeMode,
            "speed" => Speed,
            "subtitles" => Subtitles,
            "audio" => Audio,
            "sources" => Sources,
            "episodes" => Episodes,
            "submitIntro" => SubmitIntro,
            "videoSettings" => VideoSettings,
            _ => return None,
        })
    }
}
