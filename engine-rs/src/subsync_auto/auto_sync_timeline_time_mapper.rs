//! Kotlin `AutoSyncTimelineTimeMapper.kt`.

use super::AutoSyncTimelineRetimeResult;

pub trait SubtitleTimeMapping: Send + Sync {
    fn map_start_ms(&self, original_ms: i64) -> i64;
    fn map_end_ms(&self, original_ms: i64) -> i64;
}

pub struct AutoSyncTimelineTimeMapper {
    #[allow(dead_code)]
    timeline: AutoSyncTimelineRetimeResult,
}

impl AutoSyncTimelineTimeMapper {
    pub const EXACT_BOUNDARY_TOLERANCE_MS: i64 = 20;
    pub const BOUNDARY_TOLERANCE_MS: i64 = 500;

    pub fn new(timeline: AutoSyncTimelineRetimeResult) -> Self {
        let _ = timeline;
        todo!()
    }
}

impl SubtitleTimeMapping for AutoSyncTimelineTimeMapper {
    fn map_start_ms(&self, original_ms: i64) -> i64 {
        let _ = original_ms;
        todo!()
    }
    fn map_end_ms(&self, original_ms: i64) -> i64 {
        let _ = original_ms;
        todo!()
    }
}
