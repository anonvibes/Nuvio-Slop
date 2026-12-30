//! Port of DesktopAudioSyncFallback.kt.

use std::collections::HashMap;
use std::sync::Arc;

use crate::native::NativePlayerController;
use crate::subsync_auto::AutoSyncMpvAudioFallback;

/// Kotlin `(String) -> Map<String, String>`.
pub type SubtitleHeadersFn = Arc<dyn Fn(&str) -> HashMap<String, String> + Send + Sync>;

/// Kotlin `createDesktopAudioSyncFallback(scope, controller, ...)`; the Kotlin `scope` is the tokio runtime.
/// Returns None while the fallback is switched off in the settings.
pub fn create_desktop_audio_sync_fallback(
    _controller: Arc<NativePlayerController>,
    _source_url: &str,
    _source_headers: HashMap<String, String>,
    _get_subtitle_headers: SubtitleHeadersFn,
) -> Option<Arc<dyn AutoSyncMpvAudioFallback>> {
    todo!()
}
