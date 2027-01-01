//! Kotlin `AutoSyncMpvCoordinator.kt` + `AutoSyncMpvPlatform.desktop.kt`.
//!
//! AutoSync for one mpv source. Only the container's own subtitle index serves as the reference.
//! The original subtitle shows right away; a confident result replaces it with a retimed copy.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use crate::core::network::supabase_endpoint::starts_with_ignore_case;
use crate::core::Core;
use crate::debrid::debrid_api_clients::java_string_hash;
use crate::native::PlayerEngineController;
use crate::player_settings::{AudioTrack,PlayerLiveStats, PlayerMediaInfo, SubtitleStyleState, SubtitleTrack};
use crate::subsync_load::{to_failure_state, AutoSyncState, AutoSyncSubtitleTextRetimer};

use super::{
    AppliedListener, AutoSyncAnalysisOutcome, AutoSyncCandidateScope, AutoSyncResolvedTimeline,
    AutoSyncSubtitleCandidate,
};

pub const LIBMPV_AUTOSYNC_FILE_PREFIX: &str = "autosync_";

/// Kotlin `object DesktopAutoSyncMpvPlatform`: writes to `<cache_dir>/subtitles`.
pub struct DesktopAutoSyncMpvPlatform {
    core: Arc<Core>,
}

impl DesktopAutoSyncMpvPlatform {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// Writes `content` to the subtitle cache as `file_name`, deletes other files starting with
    /// `stale_prefix`, returns the written path or None.
    pub async fn write_subtitle_file(&self, file_name: &str, stale_prefix: &str, content: &str) -> Option<String> {
        let cache_dir = self.core.storage.cache_dir().join("subtitles");
        let file_name = file_name.to_string();
        let stale_prefix = stale_prefix.to_string();
        let content = content.to_string();
        // Kotlin withContext(Dispatchers.IO); an exception propagates to the caller's catch.
        tokio::task::spawn_blocking(move || -> std::io::Result<String> {
            let _ = std::fs::create_dir_all(&cache_dir);
            let file = cache_dir.join(&file_name);
            if let Ok(entries) = std::fs::read_dir(&cache_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&stale_prefix) && entry.path() != file {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            std::fs::write(&file, content.as_bytes())?;
            let abs = std::path::absolute(&file).unwrap_or(file);
            Ok(abs.to_string_lossy().to_string())
        })
        .await
        .ok()
        .and_then(|r| r.ok())
    }
}

pub trait AutoSyncMpvAudioFallback: Send + Sync {
    fn set_content(&self, _content_type: Option<&str>, _video_id: Option<&str>) {}
    fn set_candidates(&self, _candidates: Vec<AutoSyncSubtitleCandidate>) {}
    fn set_applied_listener(&self, _listener: Option<AppliedListener>) {}
    fn arm(&self);
    fn disarm(&self);
    fn take_over(&self, url: &str) -> bool;
    /// Kotlin default `restore_original_on_mpv = false`.
    fn stop(&self, restore_original_on_mpv: bool);
    fn release(&self);
}

pub type SubtitleHeadersProvider = Arc<dyn Fn(&str) -> HashMap<String, String> + Send + Sync>;
pub type PreferredLanguageProvider = Arc<dyn Fn() -> Option<String> + Send + Sync>;
pub type AudioFallbackFactory = Arc<dyn Fn() -> Option<Arc<dyn AutoSyncMpvAudioFallback>> + Send + Sync>;
/// `(replaced_url, path)`: load a local file in place of the external track loaded from a URL.
pub type ReplaceExternalSubtitle = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Default)]
struct CoordinatorState {
    job: Option<tokio::task::JoinHandle<()>>,
    operation_token: i64,
    candidates: Vec<AutoSyncSubtitleCandidate>,
    content_type: Option<String>,
    video_id: Option<String>,
    applied_listener: Option<AppliedListener>,
    audio_fallback: Option<Arc<dyn AutoSyncMpvAudioFallback>>,
}

/// Kotlin `class AutoSyncMpvCoordinator(scope, ...)`; the scope is the tokio runtime.
pub struct AutoSyncMpvCoordinator {
    source_url: String,
    source_headers: HashMap<String, String>,
    get_subtitle_headers: SubtitleHeadersProvider,
    get_preferred_language: PreferredLanguageProvider,
    platform: Arc<DesktopAutoSyncMpvPlatform>,
    audio_fallback_factory: Option<AudioFallbackFactory>,
    state: Mutex<CoordinatorState>,
}

impl AutoSyncMpvCoordinator {
    pub fn new(
        source_url: String,
        source_headers: HashMap<String, String>,
        get_subtitle_headers: SubtitleHeadersProvider,
        get_preferred_language: PreferredLanguageProvider,
        platform: Arc<DesktopAutoSyncMpvPlatform>,
        audio_fallback_factory: Option<AudioFallbackFactory>,
    ) -> Arc<Self> {
        Arc::new(Self {
            source_url,
            source_headers,
            get_subtitle_headers,
            get_preferred_language,
            platform,
            audio_fallback_factory,
            state: Mutex::new(CoordinatorState::default()),
        })
    }

    fn app(&self) -> Arc<crate::app::App> {
        self.platform.core.app()
    }

    fn clear_synced_subtitle(&self) {
        self.app().subsync_load.auto_sync_synced_subtitle.clear();
    }

    /// Wraps `controller` so subtitle calls go through auto sync (Kotlin `AutoSyncMpvEngineController`).
    pub fn wrap_auto_sync(
        self: &Arc<Self>,
        controller: Arc<dyn PlayerEngineController>,
        replace_external_subtitle: ReplaceExternalSubtitle,
    ) -> Arc<AutoSyncMpvEngineController> {
        Arc::new(AutoSyncMpvEngineController { base: controller, coordinator: self.clone(), replace_external_subtitle })
    }

    pub fn set_content(&self, content_type: Option<&str>, video_id: Option<&str>) {
        let fallback = {
            let mut s = self.state.lock();
            s.content_type = content_type.map(str::to_string);
            s.video_id = video_id.map(str::to_string);
            s.audio_fallback.clone()
        };
        if let Some(f) = fallback {
            f.set_content(content_type, video_id);
        }
    }

    pub fn set_candidates(&self, value: Vec<AutoSyncSubtitleCandidate>) {
        let mut seen = HashSet::new();
        let distinct: Vec<AutoSyncSubtitleCandidate> = value.into_iter().filter(|c| seen.insert(c.url.clone())).collect();
        let fallback = {
            let mut s = self.state.lock();
            s.candidates = distinct.clone();
            s.audio_fallback.clone()
        };
        if let Some(f) = fallback {
            f.set_candidates(distinct);
        }
    }

    pub fn set_applied_listener(&self, listener: Option<AppliedListener>) {
        let fallback = {
            let mut s = self.state.lock();
            s.applied_listener = listener.clone();
            s.audio_fallback.clone()
        };
        if let Some(f) = fallback {
            f.set_applied_listener(listener);
        }
    }

    /// Kotlin default `restore_audio_sync_original = false`.
    pub fn cancel(&self, restore_audio_sync_original: bool) {
        let (job, fallback) = {
            let mut s = self.state.lock();
            s.operation_token += 1;
            (s.job.take(), s.audio_fallback.clone())
        };
        if let Some(job) = job {
            job.abort();
        }
        if let Some(f) = fallback {
            f.stop(restore_audio_sync_original);
        }
    }

    pub fn dispose(&self) {
        self.cancel(false);
        let fallback = {
            let mut s = self.state.lock();
            s.applied_listener = None;
            s.audio_fallback.take()
        };
        if let Some(f) = fallback {
            f.release();
        }
        self.clear_synced_subtitle();
    }

    fn ensure_audio_fallback(&self) -> Option<Arc<dyn AutoSyncMpvAudioFallback>> {
        let (existing, content_type, video_id, candidates, listener) = {
            let s = self.state.lock();
            (s.audio_fallback.clone(), s.content_type.clone(), s.video_id.clone(), s.candidates.clone(), s.applied_listener.clone())
        };
        if existing.is_some() {
            return existing;
        }
        let fallback = (self.audio_fallback_factory.as_ref()?)()?;
        fallback.set_content(content_type.as_deref(), video_id.as_deref());
        fallback.set_candidates(candidates);
        fallback.set_applied_listener(listener);
        self.state.lock().audio_fallback = Some(fallback.clone());
        Some(fallback)
    }

    fn current_token(&self) -> i64 {
        self.state.lock().operation_token
    }

    pub fn start(
        self: &Arc<Self>,
        url: &str,
        candidate_scope: AutoSyncCandidateScope,
        base: Arc<dyn PlayerEngineController>,
        replace_external_subtitle: ReplaceExternalSubtitle,
    ) {
        self.cancel(false);
        let token = self.current_token();
        self.clear_synced_subtitle();
        base.set_subtitle_uri(url);
        let app = self.app();
        let prefs = &app.subsync_load.auto_sync_preferences_repository;
        prefs.ensure_loaded();
        if !prefs.preferred_subtitle_auto_sync_on_start.value()
            || !(starts_with_ignore_case(&self.source_url, "https://") || starts_with_ignore_case(&self.source_url, "http://"))
        {
            return;
        }

        let subtitle_headers = (self.get_subtitle_headers)(url);
        let candidates_now = self.state.lock().candidates.clone();
        let subtitle_language = candidates_now
            .iter()
            .find(|c| c.url == url)
            .map(|c| c.language.clone())
            .filter(|l| !l.trim().is_empty())
            .or_else(|| (self.get_preferred_language)());
        app.subsync_load.embedded_subtitle_timeline_loader.prefetch(&self.source_url, &self.source_headers);

        let fallback = self.ensure_audio_fallback();
        if let Some(f) = &fallback {
            f.arm();
        }
        let status_run = app.subsync_load.auto_sync_synced_subtitle.start(url);

        let this = self.clone();
        let url = url.to_string();
        let job = tokio::spawn(async move {
            // Kotlin invokeOnCompletion: runs on normal end, failure and cancel (abort drops the future).
            struct EndGuard {
                app: Arc<crate::app::App>,
                run: crate::subsync_load::Status,
            }
            impl Drop for EndGuard {
                fn drop(&mut self) {
                    self.app.subsync_load.auto_sync_synced_subtitle.end(Some(&self.run));
                }
            }
            let _end = EndGuard { app: app.clone(), run: status_run };
            let synced = &app.subsync_load.auto_sync_synced_subtitle;

            let mut audio_took_over = false;
            let body = async {
                let outcome: Arc<Mutex<Option<AutoSyncAnalysisOutcome>>> = Arc::new(Mutex::new(None));
                let search = |search_scope: AutoSyncCandidateScope| {
                    let this = this.clone();
                    let app = app.clone();
                    let outcome = outcome.clone();
                    let url = url.clone();
                    let subtitle_headers = subtitle_headers.clone();
                    let subtitle_language = subtitle_language.clone();
                    async move {
                        let candidates = this.state.lock().candidates.clone();
                        let provider: Option<super::automatic_subtitle_sync::AlternativeSubtitlesProvider> =
                            if search_scope.uses_alternative_provider() {
                                let t = this.clone();
                                Some(Arc::new(move || t.state.lock().candidates.clone()))
                            } else {
                                None
                            };
                        let o = outcome.clone();
                        app.subsync_auto
                            .automatic_subtitle_sync
                            .find_timeline_retime(
                                &this.source_url,
                                &url,
                                &subtitle_headers,
                                subtitle_language.as_deref(),
                                search_scope.alternative_candidates(&candidates),
                                provider,
                                Some(Arc::new(move |it| *o.lock() = Some(it))),
                                &this.source_headers,
                            )
                            .await
                    }
                };
                let mut resolved = search(candidate_scope).await;
                // The restored subtitle does not fit: look for another one that does.
                if resolved.is_none()
                    && token == this.current_token()
                    && candidate_scope.search_after_selected_failed(*outcome.lock())
                {
                    resolved = search(AutoSyncCandidateScope::StartupSearch).await;
                }
                if token != this.current_token() {
                    return Ok::<(), anyhow::Error>(());
                }
                let outcome_now = *outcome.lock();
                let Some(resolved) = resolved else {
                    audio_took_over = outcome_now != Some(AutoSyncAnalysisOutcome::SubtitleUnavailable)
                        && fallback.as_ref().map(|f| f.take_over(&url)).unwrap_or(false);
                    if !audio_took_over {
                        synced.mark(&url, to_failure_state(outcome_now));
                    }
                    return Ok(());
                };

                let chosen_url = resolved.subtitle_url.clone();
                let tolerance = app.subsync_load.auto_sync_preferences_repository.sync_tolerance_ms.value();
                let within_tolerance =
                    tolerance > 0 && chosen_url == url && resolved.timeline.max_alignment_shift_ms() <= tolerance as f64;
                if !within_tolerance {
                    let path = this.write_retimed_subtitle(&chosen_url, &resolved).await?;
                    if token != this.current_token() {
                        return Ok(());
                    }
                    let Some(path) = path else {
                        synced.mark(&url, AutoSyncState::Failed);
                        return Ok(());
                    };
                    replace_external_subtitle(&url, &path);
                }
                base.set_subtitle_delay_ms(0);
                let listener = this.state.lock().applied_listener.clone();
                if let Some(l) = listener {
                    l(&chosen_url, 0);
                }
                synced.mark(&chosen_url, if within_tolerance { AutoSyncState::NotNeeded } else { AutoSyncState::Synced });
                Ok(())
            };
            let result = body.await;
            if result.is_err() && token == this.current_token() {
                synced.mark(&url, AutoSyncState::Failed);
            }
            // Kotlin finally: only while still active (an aborted task never gets here).
            if !audio_took_over {
                if let Some(f) = &fallback {
                    f.disarm();
                }
            }
        });
        let mut s = self.state.lock();
        if s.operation_token == token {
            s.job = Some(job);
        } else {
            job.abort();
        }
    }

    /// Writes the subtitle with the timeline applied; its path, or None when it cannot be retimed.
    async fn write_retimed_subtitle(
        &self,
        subtitle_url: &str,
        resolved: &AutoSyncResolvedTimeline,
    ) -> anyhow::Result<Option<String>> {
        let body = resolved.subtitle_body.clone();
        let timeline = resolved.timeline.clone();
        let retimed = tokio::task::spawn_blocking(move || AutoSyncSubtitleTextRetimer::retime_timeline(&body, &timeline)).await?;
        let Some(retimed) = retimed else { return Ok(None) };
        let prefix = format!("{}{:x}_", LIBMPV_AUTOSYNC_FILE_PREFIX, java_string_hash(subtitle_url));
        let extension = retimed_subtitle_extension(&retimed);
        Ok(self
            .platform
            .write_subtitle_file(&format!("{}{:x}.{}", prefix, java_string_hash(&retimed), extension), &prefix, &retimed)
            .await)
    }
}

/// Kotlin `AutoSyncMpvEngineController`: forwards every call to `base`; subtitle changes first stop
/// any AutoSync run that still targets the old subtitle.
pub struct AutoSyncMpvEngineController {
    base: Arc<dyn PlayerEngineController>,
    coordinator: Arc<AutoSyncMpvCoordinator>,
    replace_external_subtitle: ReplaceExternalSubtitle,
}

#[async_trait]
impl PlayerEngineController for AutoSyncMpvEngineController {
    fn get_audio_tracks(&self) -> Vec<AudioTrack> { self.base.get_audio_tracks() }
    fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack> { self.base.get_subtitle_tracks() }
    fn apply_audio_language_preferences(&self, languages: &[String]) { self.base.apply_audio_language_preferences(languages) }
    fn select_audio_track(&self, index: i32) { self.base.select_audio_track(index) }
    fn select_subtitle_track(&self, index: i32) {
        self.coordinator.cancel(false);
        self.coordinator.clear_synced_subtitle();
        self.base.select_subtitle_track(index)
    }
    fn set_subtitle_uri(&self, url: &str) {
        self.coordinator.cancel(false);
        self.coordinator.clear_synced_subtitle();
        self.base.set_subtitle_uri(url)
    }
    fn clear_external_subtitle_and_select(&self, track_index: i32) {
        self.coordinator.cancel(false);
        self.coordinator.clear_synced_subtitle();
        self.base.clear_external_subtitle_and_select(track_index)
    }
    fn apply_subtitle_style(&self, style: &SubtitleStyleState) { self.base.apply_subtitle_style(style) }
    fn set_subtitle_visible(&self, visible: bool) { self.base.set_subtitle_visible(visible) }
    fn set_subtitle_delay_ms(&self, delay_ms: i32) { self.base.set_subtitle_delay_ms(delay_ms) }
    fn supports_ass_style_customization(&self) -> bool { self.base.supports_ass_style_customization() }
    fn renders_ass_natively(&self) -> bool { self.base.renders_ass_natively() }
    async fn get_media_info(&self) -> PlayerMediaInfo { self.base.get_media_info().await }
    async fn get_live_stats(&self) -> Option<PlayerLiveStats> { self.base.get_live_stats().await }
}

impl AutoSyncMpvEngineController {
    pub fn cancel_for_manual_subtitle_delay(&self) {
        // The same subtitle stays on with the user's delay, so the audio-synced copy gives way to the original.
        self.coordinator.cancel(true);
        self.coordinator.clear_synced_subtitle();
    }
    pub fn set_auto_sync_content(&self, content_type: Option<&str>, video_id: Option<&str>) {
        self.coordinator.set_content(content_type, video_id)
    }
    pub fn set_auto_sync_subtitle_candidates(&self, candidates: Vec<AutoSyncSubtitleCandidate>) {
        self.coordinator.set_candidates(candidates)
    }
    pub fn set_subtitle_uri_with_auto_sync(&self, url: &str) {
        self.coordinator.start(url, AutoSyncCandidateScope::StartupSearch, self.base.clone(), self.replace_external_subtitle.clone())
    }
    pub fn set_subtitle_uri_with_selected_auto_sync(&self, url: &str) {
        self.coordinator.start(url, AutoSyncCandidateScope::SelectedOnly, self.base.clone(), self.replace_external_subtitle.clone())
    }
    /// A selection restored from an earlier episode: keep it if it fits, else search others.
    pub fn set_subtitle_uri_with_restored_auto_sync(&self, url: &str) {
        self.coordinator.start(url, AutoSyncCandidateScope::SelectedThenSearch, self.base.clone(), self.replace_external_subtitle.clone())
    }
    pub fn set_auto_sync_applied_listener(&self, listener: Option<AppliedListener>) {
        self.coordinator.set_applied_listener(listener)
    }
}

/// File extension for a retimed subtitle text ("ass", "vtt" or "srt", as Kotlin decides).
pub fn retimed_subtitle_extension(text: &str) -> String {
    if text.trim_start().starts_with("WEBVTT") {
        "vtt".into()
    } else if text.to_lowercase().contains("[events]") {
        "ass".into()
    } else {
        "srt".into()
    }
}
