//! Port of MpvSpotAudioSyncFallback.kt.

use async_trait::async_trait;

use super::audio_sync_tracker::SubtitleSyncModel;
use crate::subsync_auto::{AppliedListener, AutoSyncMpvAudioFallback, AutoSyncSubtitleCandidate, SubtitleTimeMapping};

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
    #[allow(dead_code)]
    model: SubtitleSyncModel,
}

impl SyncModelTimeMapping {
    pub fn new(model: SubtitleSyncModel) -> Self {
        Self { model }
    }
}

impl SubtitleTimeMapping for SyncModelTimeMapping {
    fn map_start_ms(&self, _original_ms: i64) -> i64 {
        todo!()
    }
    fn map_end_ms(&self, _original_ms: i64) -> i64 {
        todo!()
    }
}

/// Kotlin `class MpvSpotAudioSyncFallback` (fields and constructor come in stage 2).
pub struct MpvSpotAudioSyncFallback {}

impl AutoSyncMpvAudioFallback for MpvSpotAudioSyncFallback {
    fn set_content(&self, _content_type: Option<&str>, _video_id: Option<&str>) {
        todo!()
    }
    fn set_candidates(&self, _candidates: Vec<AutoSyncSubtitleCandidate>) {
        todo!()
    }
    fn set_applied_listener(&self, _listener: Option<AppliedListener>) {
        todo!()
    }
    fn arm(&self) {
        todo!()
    }
    fn disarm(&self) {
        todo!()
    }
    fn take_over(&self, _url: &str) -> bool {
        todo!()
    }
    fn stop(&self, _restore_original_on_mpv: bool) {
        todo!()
    }
    fn release(&self) {
        todo!()
    }
}
