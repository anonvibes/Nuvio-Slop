//! Port of DesktopAudioSyncFallback.kt.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;

use super::desktop_speech_recognizer::DesktopAudioSyncRecognizers;
use super::libmpv_spot_reader::LibmpvSpotReader;
use super::mpv_spot_audio_sync_fallback::{
    MpvSpotAudioSyncDependencies, MpvSpotAudioSyncFallback, MpvSpotAudioSyncHost,
};
use crate::app::App;
use crate::native::NativePlayerController;
use crate::subsync_auto::auto_sync_mpv_coordinator::AutoSyncMpvPlatform;
use crate::subsync_auto::AutoSyncMpvAudioFallback;

/// Kotlin `(String) -> Map<String, String>`.
pub type SubtitleHeadersFn = Arc<dyn Fn(&str) -> HashMap<String, String> + Send + Sync>;

static AUDIO_SYNC_URL: Lazy<Regex> = Lazy::new(|| Regex::new(r"https?://[^\s]+").expect("regex"));

struct Host {
    app: Arc<App>,
    controller: Arc<NativePlayerController>,
}

#[async_trait]
impl MpvSpotAudioSyncHost for Host {
    fn position_ms(&self) -> i64 {
        self.controller.snapshot().position_ms
    }

    fn duration_ms(&self) -> i64 {
        self.controller.snapshot().duration_ms
    }

    fn is_playing(&self) -> bool {
        self.controller.snapshot().is_playing
    }

    fn selected_audio_language(&self) -> Option<String> {
        self.controller
            .audio_tracks()
            .into_iter()
            .find(|t| t.is_selected)
            .and_then(|t| t.language)
            .filter(|l| !l.trim().is_empty())
    }

    fn replace_subtitle(&self, _replaced_url: &str, path: &str) {
        let request = self.controller.begin_subtitle_request();
        self.controller.apply_external_subtitle(request, path);
    }

    fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        self.controller.set_subtitle_delay_ms(delay_ms);
    }

    async fn write_subtitle_file(&self, file_name: &str, stale_prefix: &str, content: &str) -> Option<String> {
        self.app.subsync_auto.desktop_auto_sync_mpv_platform.write_subtitle_file(file_name, stale_prefix, content).await
    }
}

/// Kotlin `createDesktopAudioSyncFallback(scope, controller, ...)`; the Kotlin `scope` is the tokio runtime.
/// Returns None while the fallback is switched off in the settings.
pub fn create_desktop_audio_sync_fallback(
    controller: Arc<NativePlayerController>,
    source_url: &str,
    source_headers: HashMap<String, String>,
    get_subtitle_headers: SubtitleHeadersFn,
) -> Option<Arc<dyn AutoSyncMpvAudioFallback>> {
    super::ensure_audio_sync_initialized();
    let app = super::current_app()?;
    if !app.audiosync.audio_sync_settings.fallback_enabled.value() {
        return None;
    }
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    let core = app.core.clone();
    let fallback: Arc<dyn AutoSyncMpvAudioFallback> = MpvSpotAudioSyncFallback::new(MpvSpotAudioSyncDependencies {
        host: Arc::new(Host { app: app.clone(), controller }),
        reader: Arc::new(LibmpvSpotReader::new(core.clone(), runtime.clone())),
        recognizers: Some(Arc::new(DesktopAudioSyncRecognizers::new(core))),
        source_url: source_url.to_string(),
        source_headers,
        get_subtitle_headers,
        log: Arc::new(|message| {
            crate::core::log::line("NuvioAudioSync", &AUDIO_SYNC_URL.replace_all(message, "<url>"));
        }),
        app,
        runtime,
    });
    Some(fallback)
}
