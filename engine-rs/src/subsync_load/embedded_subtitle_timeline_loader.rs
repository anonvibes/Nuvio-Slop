//! EmbeddedSubtitleTimelineLoader.kt: reads subtitle cue timings from the video container index
//! (Matroska cues / MP4 moov) via HTTP range requests.

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::Core;
use crate::subsync_auto::ReferenceTrack;

#[derive(Clone, Debug, PartialEq)]
pub struct IndexedEmbeddedTimeline {
    pub tracks: Vec<ReferenceTrack>,
    pub source: String,
    pub skip_live_fallback_wait: bool,
    pub no_subtitle_tracks: bool,
}

pub struct EmbeddedSubtitleTimelineLoader {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl EmbeddedSubtitleTimelineLoader {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// Starts loading the index in the background so a later `load` finds it cached or joins it.
    /// (Kotlin's `scope` parameter becomes `tokio::spawn`.)
    pub fn prefetch(&self, _source_url: &str, _source_headers: &HashMap<String, String>) {
        todo!()
    }

    pub async fn load(
        &self,
        _source_url: &str,
        _source_headers: &HashMap<String, String>,
    ) -> Option<IndexedEmbeddedTimeline> {
        todo!()
    }

    pub fn is_matroska_ass_codec(_codec_id: Option<&str>) -> bool {
        todo!()
    }
}
