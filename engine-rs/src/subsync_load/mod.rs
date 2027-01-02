//! Area `subsync_load`. See engine-rs/PORTING.md before adding code here.
//! Kotlin package `features/autosync` (shared with `subsync_auto`): loading, parsing, charset and
//! retiming of subtitles, the container subtitle index, the AutoSync preferences and the synced status.

use std::sync::Arc;

use crate::core::Core;

pub mod auto_sync_platform;
pub mod auto_sync_preferences_repository;
pub use nuvio_subtitle_sync::auto_sync_subtitle_cue_parser;
pub mod auto_sync_subtitle_http;
pub mod auto_sync_subtitle_text_retimer;
pub mod auto_sync_synced_label;
pub mod embedded_subtitle_timeline_loader;
pub mod mp4_subtitle_sample_tables;
pub mod subtitle_charset_detector;

pub use auto_sync_platform::*;
pub use auto_sync_preferences_repository::*;
pub use auto_sync_subtitle_cue_parser::*;
pub use auto_sync_subtitle_http::*;
pub use auto_sync_subtitle_text_retimer::*;
pub use auto_sync_synced_label::*;
pub use embedded_subtitle_timeline_loader::*;
pub use mp4_subtitle_sample_tables::*;
pub use subtitle_charset_detector::*;

pub struct Service {
    /// Kotlin `object AutoSyncPreferencesRepository` (persistence = `AutoSyncPreferencesDesktop`).
    pub auto_sync_preferences_repository: AutoSyncPreferencesRepository,
    pub auto_sync_synced_subtitle: AutoSyncSyncedSubtitle,
    pub embedded_subtitle_timeline_loader: EmbeddedSubtitleTimelineLoader,
    pub auto_sync_subtitle_http: AutoSyncSubtitleHttp,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            auto_sync_preferences_repository: AutoSyncPreferencesRepository::new(core.clone()),
            auto_sync_synced_subtitle: AutoSyncSyncedSubtitle::new(),
            embedded_subtitle_timeline_loader: EmbeddedSubtitleTimelineLoader::new(core.clone()),
            auto_sync_subtitle_http: AutoSyncSubtitleHttp::new(),
        }
    }
}
