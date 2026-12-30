//! Port of MpvSpotAudioSyncFallback.kt.

use std::sync::{Arc, Weak};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use parking_lot::Mutex;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use super::audio_sync_status::AudioSyncStatus;
use super::audio_sync_tracker::SubtitleSyncModel;
use super::spot_audio_sync_engine::{
    dialogue_of, AudioSyncRecognizers, AudioSyncReference, AudioSyncSpotReader, Downloader, Log,
    SpotAudioSyncDependencies, SpotAudioSyncEngine, OPEN_SUBTITLES_FALLBACK,
};
use super::subtitle_speech_track::Cue;
use super::AudioSamplingMode;
use crate::app::App;
use crate::subsync_auto::auto_sync_mpv_coordinator::{retimed_subtitle_extension, LIBMPV_AUTOSYNC_FILE_PREFIX};
use crate::subsync_auto::{AppliedListener, AutoSyncMpvAudioFallback, AutoSyncSubtitleCandidate, SubtitleTimeMapping};
use crate::subsync_load::{AutoSyncState, AutoSyncSubtitleTextRetimer, Status};

#[async_trait]
pub trait MpvSpotAudioSyncHost: Send + Sync {
    fn position_ms(&self) -> i64;
    fn duration_ms(&self) -> i64;
    fn is_playing(&self) -> bool;
    fn selected_audio_language(&self) -> Option<String>;
    fn replace_subtitle(&self, replaced_url: &str, path: &str);
    fn set_subtitle_delay_ms(&self, _delay_ms: i32) {}
    async fn write_subtitle_file(&self, file_name: &str, stale_prefix: &str, content: &str) -> Option<String>;
}

pub struct SyncModelTimeMapping {
    model: SubtitleSyncModel,
}

const CUT_LINE_MS: i64 = 0;

impl SyncModelTimeMapping {
    pub fn new(model: SubtitleSyncModel) -> Self {
        Self { model }
    }

    fn mapped_ms(&self, original_ms: i64) -> Option<i64> {
        self.model.media_time_us(original_ms * 1_000).map(|us| (us / 1_000).max(0))
    }
}

impl SubtitleTimeMapping for SyncModelTimeMapping {
    fn map_start_ms(&self, original_ms: i64) -> i64 {
        self.mapped_ms(original_ms).unwrap_or(CUT_LINE_MS)
    }
    fn map_end_ms(&self, original_ms: i64) -> i64 {
        self.mapped_ms(original_ms).unwrap_or(CUT_LINE_MS + 1)
    }
}

const TICK_MS: i64 = 250;
const UNMATCHED_REPORT_MS: i64 = 5 * 60_000;

struct Target {
    url: String,
    body: String,
    replaced_source: Mutex<String>,
    shown_path: Mutex<Option<String>>,
}

impl Target {
    fn new(url: &str, body: String, replaced_source: String) -> Arc<Self> {
        Arc::new(Self {
            url: url.to_string(),
            body,
            replaced_source: Mutex::new(replaced_source),
            shown_path: Mutex::new(None),
        })
    }

    fn shown(&self) -> Option<String> {
        self.shown_path.lock().clone()
    }
}

#[derive(Default)]
struct State {
    target: Option<Arc<Target>>,
    active_url: Option<String>,
    candidates: Vec<AutoSyncSubtitleCandidate>,
    content_type: Option<String>,
    video_id: Option<String>,
    applied_listener: Option<AppliedListener>,
    armed: bool,
    applied_model: Option<Arc<SubtitleSyncModel>>,
    ticker: Option<JoinHandle<()>>,
    take_over_job: Option<JoinHandle<()>>,
    switch_job: Option<JoinHandle<()>>,
    settings_job: Option<JoinHandle<()>>,
    pending_status: Option<AudioSyncStatus>,
    status_run: Option<Status>,
    unmatched_played_ms: i64,
    unmatched_reported: bool,
    lock_confirmed: bool,
}

/// The constructor arguments of the Kotlin class.
pub struct MpvSpotAudioSyncDependencies {
    pub app: Arc<App>,
    pub runtime: Handle,
    pub host: Arc<dyn MpvSpotAudioSyncHost>,
    pub reader: Arc<dyn AudioSyncSpotReader>,
    pub recognizers: Option<Arc<dyn AudioSyncRecognizers>>,
    pub source_url: String,
    pub source_headers: std::collections::HashMap<String, String>,
    pub get_subtitle_headers: super::desktop_audio_sync_fallback::SubtitleHeadersFn,
    pub log: Log,
}

/// Kotlin `class MpvSpotAudioSyncFallback`.
pub struct MpvSpotAudioSyncFallback {
    me: Weak<MpvSpotAudioSyncFallback>,
    app: Arc<App>,
    runtime: Handle,
    host: Arc<dyn MpvSpotAudioSyncHost>,
    get_subtitle_headers: super::desktop_audio_sync_fallback::SubtitleHeadersFn,
    log: Log,
    engine: Arc<SpotAudioSyncEngine>,
    state: Mutex<State>,
}

fn same_target(a: &Option<Arc<Target>>, b: &Arc<Target>) -> bool {
    a.as_ref().is_some_and(|a| Arc::ptr_eq(a, b))
}

fn same_model(a: &Option<Arc<SubtitleSyncModel>>, b: &Option<Arc<SubtitleSyncModel>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Java's `String.hashCode`, printed as an unsigned hex number.
fn hash_hex(text: &str) -> String {
    let hash = text.encode_utf16().fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(u32::from(unit)));
    format!("{hash:x}")
}

fn downloader(app: &Arc<App>) -> Downloader {
    let app = app.clone();
    Arc::new(move |reference: AudioSyncReference| {
        let app = app.clone();
        async move {
            app.subsync_auto
                .automatic_subtitle_sync
                .download_subtitle_body(&reference.url, &reference.headers, None)
                .await
        }
        .boxed()
    })
}

fn spot_sampling_mode(app: &App) -> AudioSamplingMode {
    let mode = app.audiosync.audio_sync_settings.sampling_mode.value();
    if mode != AudioSamplingMode::Off { mode } else { AudioSamplingMode::Low }
}

impl MpvSpotAudioSyncFallback {
    pub fn new(deps: MpvSpotAudioSyncDependencies) -> Arc<Self> {
        let fallback = Arc::new_cyclic(|me: &Weak<Self>| {
            let on_status = me.clone();
            let on_switch = me.clone();
            let engine = SpotAudioSyncEngine::new(SpotAudioSyncDependencies {
                reader: deps.reader,
                recognizers: deps.recognizers,
                log: deps.log.clone(),
                on_status: Arc::new(move |status| {
                    if let Some(me) = on_status.upgrade() {
                        me.on_status(status);
                    }
                }),
                request_switch: Arc::new(move |url| {
                    if let Some(me) = on_switch.upgrade() {
                        me.replace_subtitle(url);
                    }
                }),
                download_subtitle: downloader(&deps.app),
                download_listing: downloader(&deps.app),
                fallback_base_url: OPEN_SUBTITLES_FALLBACK.to_string(),
                runtime: deps.runtime.clone(),
            });
            Self {
                me: me.clone(),
                app: deps.app,
                runtime: deps.runtime,
                host: deps.host,
                get_subtitle_headers: deps.get_subtitle_headers,
                log: deps.log,
                engine,
                state: Mutex::default(),
            }
        });
        let engine = &fallback.engine;
        engine.set_enabled(fallback.fallback_enabled());
        engine.set_sampling_mode(spot_sampling_mode(&fallback.app));
        engine.set_audio_language(fallback.host.selected_audio_language());
        engine.set_source(&deps.source_url, deps.source_headers);
        let job = fallback.watch_settings();
        fallback.state.lock().settings_job = Some(job);
        fallback
    }

    fn watch_settings(&self) -> JoinHandle<()> {
        let mut audio = self.app.audiosync.audio_sync_settings.fallback_enabled.subscribe();
        let mut auto =
            self.app.subsync_load.auto_sync_preferences_repository.preferred_subtitle_auto_sync_on_start.subscribe();
        let me = self.me.clone();
        self.runtime.spawn(async move {
            loop {
                let enabled = *audio.borrow_and_update() && *auto.borrow_and_update();
                if !enabled {
                    let Some(me) = me.upgrade() else { return };
                    me.stop_with(true);
                    me.engine.set_enabled(false);
                }
                let changed = tokio::select! {
                    changed = audio.changed() => changed,
                    changed = auto.changed() => changed,
                };
                if changed.is_err() {
                    return;
                }
            }
        })
    }

    fn fallback_enabled(&self) -> bool {
        self.app.audiosync.audio_sync_settings.fallback_enabled.value()
    }

    fn synced(&self) -> &crate::subsync_load::AutoSyncSyncedSubtitle {
        &self.app.subsync_load.auto_sync_synced_subtitle
    }

    fn headers_for(&self, url: &str, own: Option<&std::collections::HashMap<String, String>>) -> std::collections::HashMap<String, String> {
        match own.filter(|h| !h.is_empty()) {
            Some(headers) => headers.clone(),
            None => (self.get_subtitle_headers)(url),
        }
    }

    fn references(&self, list: &[AutoSyncSubtitleCandidate]) -> Vec<AudioSyncReference> {
        let mut seen = std::collections::HashSet::new();
        list.iter()
            .filter(|s| seen.insert(s.url.clone()))
            .map(|s| AudioSyncReference {
                url: s.url.clone(),
                language: s.language.clone(),
                headers: self.headers_for(&s.url, Some(&s.headers)),
            })
            .collect()
    }

    async fn download_body(&self, url: &str, purpose: &str) -> Option<String> {
        let candidate = self.state.lock().candidates.iter().find(|c| c.url == url).cloned();
        let headers = self.headers_for(url, candidate.as_ref().map(|c| &c.headers));
        let result = self
            .app
            .subsync_auto
            .automatic_subtitle_sync
            .download_subtitle_body(url, &headers, candidate.as_ref().map(|c| c.language.as_str()))
            .await;
        match result {
            Ok(body) => Some(body),
            Err(error) => {
                (self.log)(&format!("could not download {url} for audio sync{purpose}: {error}"));
                None
            }
        }
    }

    fn is_active(&self, url: &str) -> bool {
        self.state.lock().active_url.as_deref() == Some(url)
    }

    fn is_target(&self, current: &Arc<Target>) -> bool {
        let state = self.state.lock();
        same_target(&state.target, current) && state.active_url.as_deref() == Some(current.url.as_str())
    }

    async fn dialogue(&self, body: &str, url: &str) -> Vec<Cue> {
        let (body, url) = (body.to_string(), url.to_string());
        match tokio::task::spawn_blocking(move || dialogue_of(&body, &url)).await {
            Ok(Ok(dialogue)) => dialogue,
            _ => Vec::new(),
        }
    }

    async fn take_over_subtitle(&self, url: String) {
        let body = self.download_body(&url, "").await;
        if !self.is_active(&url) {
            self.stop_with(false);
            return;
        }
        let dialogue = match body.as_deref() {
            Some(text) => self.dialogue(text, &url).await,
            None => Vec::new(),
        };
        let Some(body) = body.filter(|_| !dialogue.is_empty()) else {
            let run = self.state.lock().status_run.clone();
            self.synced().fail(run.as_ref());
            self.stop_with(false);
            return;
        };
        {
            let mut state = self.state.lock();
            state.target = Some(Target::new(&url, body, url.clone()));
            state.applied_model = None;
            state.unmatched_played_ms = 0;
            state.unmatched_reported = false;
            state.lock_confirmed = false;
        }
        self.start_ticker();
        (self.log)(&format!("AutoSync kept the original timing of {url}; syncing it to sampled audio"));
        self.engine.start_session(&url, dialogue);
    }

    fn start_ticker(&self) {
        let mut state = self.state.lock();
        if state.ticker.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let me = self.me.clone();
        state.ticker = Some(self.runtime.spawn(async move {
            loop {
                let Some(me) = me.upgrade() else { return };
                if !me.tick().await {
                    return;
                }
                drop(me);
                tokio::time::sleep(Duration::from_millis(TICK_MS as u64)).await;
            }
        }));
    }

    /// One turn of the Kotlin ticker loop; false ends it.
    async fn tick(&self) -> bool {
        let (current, orphaned) = {
            let state = self.state.lock();
            let current = state.target.clone();
            let orphaned = current.as_ref().is_some_and(|c| state.active_url.as_deref() != Some(c.url.as_str()));
            (current, orphaned)
        };
        if orphaned {
            self.stop_with(false);
            return false;
        }
        self.engine.set_audio_language(self.host.selected_audio_language());
        let position_ms = self.host.position_ms().max(0);
        let duration_ms = self.host.duration_ms().max(0);
        self.engine.on_playback_position(position_ms, duration_ms);
        let model = self.engine.current_model();
        if let Some(current) = current.as_ref() {
            let changed = {
                let mut state = self.state.lock();
                let changed = !same_model(&model, &state.applied_model);
                if changed {
                    state.applied_model = model.clone();
                }
                changed
            };
            if changed {
                self.apply(current, model).await;
            }
        }
        let status = self.state.lock().pending_status.take();
        let Some(current) = current else { return true };
        if let Some(status) = status {
            if same_target(&self.state.lock().target, &current) {
                self.handle_status(&current, status);
            }
        }
        let confirmed = self.engine.is_model_confirmed();
        let playing = self.host.is_playing();
        let report = {
            let mut state = self.state.lock();
            if same_target(&state.target, &current) && !state.unmatched_reported && !confirmed {
                if playing {
                    state.unmatched_played_ms += TICK_MS;
                }
                if state.unmatched_played_ms >= UNMATCHED_REPORT_MS {
                    state.unmatched_reported = true;
                    Some((state.unmatched_played_ms, state.status_run.clone()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((played_ms, run)) = report {
            (self.log)(&format!("no audio match after {}s of playback; still searching", played_ms / 1_000));
            self.synced().fail(run.as_ref());
        }
        true
    }

    fn handle_status(&self, current: &Arc<Target>, status: AudioSyncStatus) {
        let model = self.engine.current_model();
        let mut state = self.state.lock();
        match status {
            AudioSyncStatus::Synced { .. } | AudioSyncStatus::Adjusted { .. } => {
                if state.applied_model.is_some() && same_model(&state.applied_model, &model) {
                    state.lock_confirmed = true;
                    self.synced().mark(&current.url, AutoSyncState::Synced);
                } else if model.is_some() {
                    state.pending_status = Some(status);
                }
            }
            AudioSyncStatus::Withdrawn => {
                if model.is_none() && state.lock_confirmed {
                    state.lock_confirmed = false;
                    state.status_run = Some(self.synced().start(&current.url));
                    state.unmatched_played_ms = 0;
                    state.unmatched_reported = false;
                }
            }
            AudioSyncStatus::Failed => {
                if model.is_none() {
                    self.synced().mark(&current.url, AutoSyncState::Failed);
                }
            }
            AudioSyncStatus::Unavailable => {
                if model.is_none() {
                    state.unmatched_reported = true;
                    self.synced().mark(&current.url, AutoSyncState::NoAudio);
                }
            }
            _ => {}
        }
    }

    async fn apply(&self, current: &Arc<Target>, model: Option<Arc<SubtitleSyncModel>>) {
        let Some(model) = model else {
            if current.shown().is_some() {
                self.show_original(current).await;
            }
            return;
        };
        let body = current.body.clone();
        let retimed = tokio::task::spawn_blocking(move || {
            AutoSyncSubtitleTextRetimer::retime(&body, &SyncModelTimeMapping::new((*model).clone()))
        })
        .await
        .ok()
        .flatten();
        let Some(retimed) = retimed else {
            (self.log)("this subtitle format cannot be retimed for mpv");
            self.stop_with(false);
            return;
        };
        let path = self.write_copy(&current.url, &retimed, false).await;
        if !self.is_target(current) {
            return;
        }
        let Some(path) = path else {
            (self.log)("could not write the synced subtitle copy");
            self.stop_with(false);
            return;
        };
        self.show(current, path);
    }

    fn show(&self, current: &Arc<Target>, path: String) {
        let replaced = current.replaced_source.lock().clone();
        self.host.replace_subtitle(&replaced, &path);
        *current.replaced_source.lock() = path.clone();
        *current.shown_path.lock() = Some(path);
    }

    async fn show_original(&self, current: &Arc<Target>) {
        let Some(shown) = current.shown() else { return };
        let Some(path) = self.write_copy(&current.url, &current.body, true).await else { return };
        if !self.is_active(&current.url) {
            return;
        }
        self.host.replace_subtitle(&shown, &path);
        *current.replaced_source.lock() = path.clone();
        *current.shown_path.lock() = Some(path);
    }

    fn replace_subtitle(&self, url: &str) {
        let Some(me) = self.me.upgrade() else { return };
        let url = url.to_string();
        let mut state = self.state.lock();
        if let Some(job) = state.switch_job.take() {
            job.abort();
        }
        state.switch_job = Some(self.runtime.spawn(async move {
            let Some(current) = me.state.lock().target.clone() else { return };
            let body = me.download_body(&url, " switch").await;
            let Some(body) = body.filter(|_| me.is_target(&current)) else { return };
            let dialogue = me.dialogue(&body, &url).await;
            if dialogue.is_empty() || !me.is_target(&current) {
                return;
            }
            let listener = {
                let run = me.synced().start(&url);
                let mut state = me.state.lock();
                state.status_run = Some(run);
                state.active_url = Some(url.clone());
                let replaced = current.shown().unwrap_or_else(|| current.url.clone());
                state.target = Some(Target::new(&url, body, replaced));
                state.applied_model = None;
                state.unmatched_played_ms = 0;
                state.unmatched_reported = false;
                state.lock_confirmed = false;
                state.applied_listener.clone()
            };
            me.host.set_subtitle_delay_ms(0);
            if let Some(listener) = listener {
                listener(&url, 0);
            }
            me.engine.start_session(&url, dialogue);
        }));
    }

    async fn write_copy(&self, url: &str, text: &str, original: bool) -> Option<String> {
        let prefix = format!("{LIBMPV_AUTOSYNC_FILE_PREFIX}audio_{}_", hash_hex(url));
        let extension = retimed_subtitle_extension(text);
        let name = if original { "orig".to_string() } else { hash_hex(text) };
        self.host.write_subtitle_file(&format!("{prefix}{name}.{extension}"), &prefix, text).await
    }

    fn on_status(&self, status: AudioSyncStatus) {
        if matches!(status, AudioSyncStatus::Listening | AudioSyncStatus::Estimated { .. }) {
            return;
        }
        let Some(current) = self.state.lock().target.clone() else { return };
        let me = self.me.clone();
        self.runtime.spawn(async move {
            let Some(me) = me.upgrade() else { return };
            let mut state = me.state.lock();
            if same_target(&state.target, &current) {
                state.pending_status = Some(status);
            }
        });
    }

    fn stop_with(&self, restore_original_on_mpv: bool) {
        let (run, previous, previous_url) = {
            let mut state = self.state.lock();
            for job in [state.take_over_job.take(), state.switch_job.take()].into_iter().flatten() {
                job.abort();
            }
            let run = state.status_run.take();
            if let Some(ticker) = state.ticker.take() {
                ticker.abort();
            }
            let previous_url = state.active_url.clone();
            if !restore_original_on_mpv {
                state.active_url = None;
            }
            let previous = state.target.take();
            state.applied_model = None;
            state.pending_status = None;
            state.lock_confirmed = false;
            (run, previous, previous_url)
        };
        self.synced().end(run.as_ref());
        if let Some(previous) = previous {
            self.synced().clear();
            if restore_original_on_mpv
                && previous_url.as_deref() == Some(previous.url.as_str())
                && previous.shown().is_some()
            {
                if let Some(me) = self.me.upgrade() {
                    self.runtime.spawn(async move { me.show_original(&previous).await });
                }
            }
        }
        self.engine.stop_session();
    }
}

impl AutoSyncMpvAudioFallback for MpvSpotAudioSyncFallback {
    fn set_content(&self, content_type: Option<&str>, video_id: Option<&str>) {
        let armed = {
            let mut state = self.state.lock();
            state.content_type = content_type.map(str::to_string);
            state.video_id = video_id.map(str::to_string);
            state.armed
        };
        if armed {
            self.engine.set_content(content_type, video_id);
        }
    }

    fn set_candidates(&self, candidates: Vec<AutoSyncSubtitleCandidate>) {
        let armed = {
            let mut state = self.state.lock();
            state.candidates = candidates.clone();
            state.armed
        };
        if armed {
            self.engine.set_reference_subtitles(self.references(&candidates));
        }
    }

    fn set_applied_listener(&self, listener: Option<AppliedListener>) {
        self.state.lock().applied_listener = listener;
    }

    fn arm(&self) {
        self.stop_with(false);
        if !self.fallback_enabled() {
            return;
        }
        self.engine.set_enabled(true);
        self.engine.set_sampling_mode(spot_sampling_mode(&self.app));
        self.engine.prepare_recognizer();
        let (first, content_type, video_id, candidates) = {
            let mut state = self.state.lock();
            let first = !state.armed;
            state.armed = true;
            (first, state.content_type.clone(), state.video_id.clone(), state.candidates.clone())
        };
        if first {
            self.engine.set_content(content_type.as_deref(), video_id.as_deref());
        }
        self.engine.set_reference_subtitles(self.references(&candidates));
        self.start_ticker();
    }

    fn disarm(&self) {
        self.stop_with(false);
    }

    fn take_over(&self, url: &str) -> bool {
        if !self.fallback_enabled() || !self.engine.enabled() {
            self.stop_with(false);
            return false;
        }
        let Some(me) = self.me.upgrade() else { return false };
        {
            let mut state = self.state.lock();
            for job in [state.take_over_job.take(), state.switch_job.take()].into_iter().flatten() {
                job.abort();
            }
        }
        let run = self.synced().start(url);
        let url = url.to_string();
        let mut state = self.state.lock();
        state.status_run = Some(run);
        state.active_url = Some(url.clone());
        state.take_over_job = Some(self.runtime.spawn(async move { me.take_over_subtitle(url).await }));
        true
    }

    fn stop(&self, restore_original_on_mpv: bool) {
        self.stop_with(restore_original_on_mpv);
    }

    fn release(&self) {
        self.stop_with(false);
        if let Some(job) = self.state.lock().settings_job.take() {
            job.abort();
        }
        self.engine.release();
    }
}
