//! Kotlin `AutoSyncMpvCoordinator.kt` + `AutoSyncMpvPlatform.desktop.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use crate::core::Core;
use crate::native::PlayerEngineController;

use super::{AppliedListener, AutoSyncCandidateScope, AutoSyncSubtitleCandidate};

pub const LIBMPV_AUTOSYNC_FILE_PREFIX: &str = "autosync_";

#[async_trait]
pub trait AutoSyncMpvPlatform: Send + Sync {
    /// Writes `content` to the subtitle cache as `file_name`, deletes other files starting with
    /// `stale_prefix`, returns the written path or None.
    async fn write_subtitle_file(&self, file_name: &str, stale_prefix: &str, content: &str) -> Option<String>;
}

/// Kotlin `object DesktopAutoSyncMpvPlatform`: writes to `<cache_dir>/subtitles`.
pub struct DesktopAutoSyncMpvPlatform {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DesktopAutoSyncMpvPlatform {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
}

#[async_trait]
impl AutoSyncMpvPlatform for DesktopAutoSyncMpvPlatform {
    async fn write_subtitle_file(&self, file_name: &str, stale_prefix: &str, content: &str) -> Option<String> {
        let _ = (file_name, stale_prefix, content);
        todo!()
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
    #[allow(dead_code)]
    source_url: String,
    #[allow(dead_code)]
    source_headers: HashMap<String, String>,
    #[allow(dead_code)]
    get_subtitle_headers: SubtitleHeadersProvider,
    #[allow(dead_code)]
    get_preferred_language: PreferredLanguageProvider,
    #[allow(dead_code)]
    platform: Arc<dyn AutoSyncMpvPlatform>,
    #[allow(dead_code)]
    audio_fallback_factory: Option<AudioFallbackFactory>,
    #[allow(dead_code)]
    state: Mutex<CoordinatorState>,
}

impl AutoSyncMpvCoordinator {
    pub fn new(
        source_url: String,
        source_headers: HashMap<String, String>,
        get_subtitle_headers: SubtitleHeadersProvider,
        get_preferred_language: PreferredLanguageProvider,
        platform: Arc<dyn AutoSyncMpvPlatform>,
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

    /// Wraps `controller` so subtitle calls go through auto sync (Kotlin `AutoSyncMpvEngineController`).
    pub fn wrap(
        self: &Arc<Self>,
        controller: Arc<dyn PlayerEngineController>,
        replace_external_subtitle: ReplaceExternalSubtitle,
    ) -> Arc<dyn PlayerEngineController> {
        let _ = (controller, replace_external_subtitle);
        todo!()
    }

    pub fn set_content(&self, content_type: Option<&str>, video_id: Option<&str>) {
        let _ = (content_type, video_id);
        todo!()
    }

    pub fn set_candidates(&self, value: Vec<AutoSyncSubtitleCandidate>) {
        let _ = value;
        todo!()
    }

    pub fn set_applied_listener(&self, listener: Option<AppliedListener>) {
        let _ = listener;
        todo!()
    }

    /// Kotlin default `restore_audio_sync_original = false`.
    pub fn cancel(&self, restore_audio_sync_original: bool) {
        let _ = restore_audio_sync_original;
        todo!()
    }

    pub fn dispose(&self) {
        todo!()
    }

    pub fn start(
        self: &Arc<Self>,
        url: &str,
        candidate_scope: AutoSyncCandidateScope,
        base: Arc<dyn PlayerEngineController>,
        replace_external_subtitle: ReplaceExternalSubtitle,
    ) {
        let _ = (url, candidate_scope, base, replace_external_subtitle);
        todo!()
    }
}

/// File extension for a retimed subtitle text ("ass", "vtt" or "srt", as Kotlin decides).
pub fn retimed_subtitle_extension(text: &str) -> String {
    let _ = text;
    todo!()
}
