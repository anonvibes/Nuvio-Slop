//! Kotlin `AutoSyncTimelineTimeMapper.kt`.

use super::AutoSyncTimelineRetimeResult;

pub trait SubtitleTimeMapping: Send + Sync {
    fn map_start_ms(&self, original_ms: i64) -> i64;
    fn map_end_ms(&self, original_ms: i64) -> i64;
}

/// Maps original subtitle times onto a retimed timeline: the nearest retimed cue boundary when one
/// is close enough, otherwise the timeline's whole-film transform.
pub struct AutoSyncTimelineTimeMapper {
    timeline: AutoSyncTimelineRetimeResult,
    start_original: Vec<i64>,
    start_retimed: Vec<i64>,
    end_original: Vec<i64>,
    end_retimed: Vec<i64>,
}

/// Kotlin `Double.roundToLong()` (half up, saturating).
pub(crate) fn round_to_long(v: f64) -> i64 {
    if v.is_nan() {
        return 0; // Kotlin throws; never panic on data here
    }
    (v + 0.5).floor() as i64
}

impl AutoSyncTimelineTimeMapper {
    pub const EXACT_BOUNDARY_TOLERANCE_MS: i64 = 20;
    pub const BOUNDARY_TOLERANCE_MS: i64 = 500;

    pub fn new(timeline: AutoSyncTimelineRetimeResult) -> Self {
        let mut by_start = timeline.cues.clone();
        by_start.sort_by_key(|c| c.original_start_time_ms);
        let mut by_end = timeline.cues.clone();
        by_end.sort_by_key(|c| c.original_end_time_ms);
        Self {
            start_original: by_start.iter().map(|c| c.original_start_time_ms).collect(),
            start_retimed: by_start.iter().map(|c| c.start_time_ms).collect(),
            end_original: by_end.iter().map(|c| c.original_end_time_ms).collect(),
            end_retimed: by_end.iter().map(|c| c.end_time_ms).collect(),
            timeline,
        }
    }

    fn map_time(&self, original_ms: i64, originals: &[i64], retimed: &[i64]) -> i64 {
        let n = originals.len();
        if n > 0 {
            let mut low = 0usize;
            let mut high = n;
            while low < high {
                let mid = (low + high) / 2;
                if originals[mid] < original_ms {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            let first = low.saturating_sub(2);
            let last = (low + 2).min(n - 1);
            let mut best_idx: Option<usize> = None;
            let mut best_error = i64::MAX;
            for index in first..=last {
                let error = (originals[index] - original_ms).abs();
                if error < best_error {
                    best_idx = Some(index);
                    best_error = error;
                }
            }
            if let Some(bi) = best_idx {
                if best_error <= Self::BOUNDARY_TOLERANCE_MS {
                    if best_error <= Self::EXACT_BOUNDARY_TOLERANCE_MS {
                        return retimed[bi].max(0);
                    }
                    // Preserve relative timing for filtered events near a dialogue boundary.
                    let delta_ms = round_to_long((original_ms - originals[bi]) as f64 * self.timeline.alignment_scale);
                    return (retimed[bi] + delta_ms).max(0);
                }
            }
        }
        round_to_long(original_ms as f64 * self.timeline.alignment_scale + self.timeline.alignment_intercept_ms).max(0)
    }
}

impl SubtitleTimeMapping for AutoSyncTimelineTimeMapper {
    fn map_start_ms(&self, original_ms: i64) -> i64 {
        self.map_time(original_ms, &self.start_original, &self.start_retimed)
    }
    fn map_end_ms(&self, original_ms: i64) -> i64 {
        self.map_time(original_ms, &self.end_original, &self.end_retimed)
    }
}
