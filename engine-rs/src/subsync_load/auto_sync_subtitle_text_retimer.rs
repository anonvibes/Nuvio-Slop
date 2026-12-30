//! AutoSyncSubtitleTextRetimer.kt: rewrites cue timestamps in the subtitle text.

use crate::subsync_auto::{AutoSyncTimelineRetimeResult, SubtitleTimeMapping};

pub struct AutoSyncSubtitleTextRetimer;

impl AutoSyncSubtitleTextRetimer {
    /// Kotlin `retime(body, timeline)`.
    pub fn retime_timeline(_body: &str, _timeline: &AutoSyncTimelineRetimeResult) -> Option<String> {
        todo!()
    }

    /// Kotlin `retime(body, mapper)`.
    pub fn retime(_body: &str, _mapper: &dyn SubtitleTimeMapping) -> Option<String> {
        todo!()
    }
}
