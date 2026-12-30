//! Port of AudioSyncTracker.kt (public model types; the tracker body comes in stage 2).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubtitleSyncSegment {
    pub from_media_ms: i64,
    pub scale: f64,
    pub shift_ms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleSyncModel {
    pub segments: Vec<SubtitleSyncSegment>,
}

impl SubtitleSyncModel {
    /// Kotlin requires `segments` non-empty.
    pub fn new(_segments: Vec<SubtitleSyncSegment>) -> Self {
        todo!()
    }

    pub fn segment_at(&self, _position_ms: i64) -> SubtitleSyncSegment {
        todo!()
    }

    pub fn delay_us_at(&self, _position_us: i64) -> i64 {
        todo!()
    }

    pub fn media_time_us(&self, _subtitle_us: i64) -> Option<i64> {
        todo!()
    }
}

/// Kotlin `class AudioSyncTracker` (stage 2).
pub struct AudioSyncTracker {}
