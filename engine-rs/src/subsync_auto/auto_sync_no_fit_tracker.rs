//! Kotlin `AutoSyncNoFitTracker.kt`.

use std::sync::Arc;

use super::{AutoSyncReferenceConsistency, AutoSyncTimelineRetimeResult, PreparedActivity};

const STOP_AFTER_SOURCES: usize = 3;
// Rejected pairs this ambiguous have no competing alignment worth refining.
const NO_FIT_MAX_ACTIVITY_MARGIN: f64 = 0.01;

/// Early stop for one candidate subtitle: after `STOP_AFTER_SOURCES` independent reference
/// sources all found no fit, the subtitle itself is the problem.
#[derive(Default)]
pub struct AutoSyncNoFitTracker {
    no_fit_references: Vec<Arc<PreparedActivity>>,
}

impl AutoSyncNoFitTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a no-fit result against `reference`; true once the candidate should be abandoned.
    pub fn record_no_fit(&mut self, reference: &Arc<PreparedActivity>) -> bool {
        if !self.no_fit_references.iter().any(|it| AutoSyncReferenceConsistency::is_same_source(it, reference)) {
            self.no_fit_references.push(reference.clone());
        }
        self.no_fit_references.len() >= STOP_AFTER_SOURCES
    }

    pub fn is_no_fit(result: Option<&AutoSyncTimelineRetimeResult>) -> bool {
        match result {
            None => true,
            Some(r) => !r.confident && r.activity_margin < NO_FIT_MAX_ACTIVITY_MARGIN,
        }
    }

    /// Whether one pair is evidence that the subtitle is out of sync with the video.
    pub fn confirms_no_fit(result: Option<&AutoSyncTimelineRetimeResult>, sampled_reference: bool) -> bool {
        result.is_some() && !sampled_reference && Self::is_no_fit(result)
    }

    /// Whether a subtitle is confirmed out of sync.
    pub fn is_confirmed_no_fit(evaluated_pairs: i32, no_fit_pairs: i32, ranked_references: i32, abandoned: bool) -> bool {
        evaluated_pairs > 0 && no_fit_pairs == evaluated_pairs && (abandoned || evaluated_pairs >= ranked_references)
    }
}

#[cfg(test)]
mod tests {
    //! Ported from `AutoSyncNoFitTrackerTest.kt`. The two cases that need a real
    //! `AutoSyncTimelineRetimer.retime` result use a hand-made result until `retime` is ported.
    use super::*;
    use crate::player_settings::SubtitleSyncCue;
    use crate::subsync_auto::AutoSyncTimelineRetimer;

    /// Deterministic stand-in for `kotlin.random.Random(seed)` (only "same seed = same timeline" matters).
    struct Lcg(u64);
    impl Lcg {
        fn next_int(&mut self, bound: i64) -> i64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) % bound as u64) as i64
        }
    }

    pub(crate) fn timeline(seed: u64) -> Vec<SubtitleSyncCue> {
        let mut random = Lcg(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03);
        let mut start = 30_000i64;
        (0..300)
            .map(|index| {
                if index > 0 {
                    start += 1_200 + random.next_int(6_000);
                }
                SubtitleSyncCue { start_time_ms: start, end_time_ms: start + 900 + random.next_int(2_000), text: format!("cue {index}") }
            })
            .collect()
    }

    fn activity(seed: u64) -> Arc<PreparedActivity> {
        Arc::new(AutoSyncTimelineRetimer::prepare_unit_activity(&timeline(seed)).expect("activity"))
    }

    #[test]
    fn abandons_only_after_three_independent_sources_found_no_fit() {
        let mut tracker = AutoSyncNoFitTracker::new();
        assert!(!tracker.record_no_fit(&activity(1)));
        assert!(!tracker.record_no_fit(&activity(1))); // variant of the same source
        assert!(!tracker.record_no_fit(&activity(2)));
        assert!(tracker.record_no_fit(&activity(3)));
    }

    fn fit() -> AutoSyncTimelineRetimeResult {
        let mut r = AutoSyncTimelineRetimer::build_delay_only_timeline(
            &timeline(1),
            &crate::subsync_auto::AutoSyncDelayOnlyAlignment { offset_ms: 0.0, score: 1.0, margin: 0.5, segments_passed: 3, stable_segment_margin_override: false },
        );
        r.confident = true;
        r
    }

    #[test]
    fn only_ambiguous_rejections_count_as_no_fit() {
        let fit = fit();
        assert!(AutoSyncNoFitTracker::is_no_fit(None));
        assert!(!AutoSyncNoFitTracker::is_no_fit(Some(&fit)));
        assert!(AutoSyncNoFitTracker::is_no_fit(Some(&AutoSyncTimelineRetimeResult { confident: false, activity_margin: 0.004, ..fit.clone() })));
        assert!(!AutoSyncNoFitTracker::is_no_fit(Some(&AutoSyncTimelineRetimeResult { confident: false, activity_margin: 0.015, ..fit })));
    }

    #[test]
    fn only_a_real_ambiguous_result_against_a_full_reference_confirms_a_no_fit() {
        let fit = fit();
        let ambiguous = AutoSyncTimelineRetimeResult { confident: false, activity_margin: 0.004, ..fit.clone() };
        assert!(AutoSyncNoFitTracker::confirms_no_fit(Some(&ambiguous), false));
        assert!(!AutoSyncNoFitTracker::confirms_no_fit(None, false));
        assert!(!AutoSyncNoFitTracker::confirms_no_fit(Some(&ambiguous), true));
        assert!(!AutoSyncNoFitTracker::confirms_no_fit(Some(&fit), false));
        assert!(!AutoSyncNoFitTracker::confirms_no_fit(
            Some(&AutoSyncTimelineRetimeResult { confident: false, activity_margin: 0.015, ..fit }),
            false
        ));
    }

    #[test]
    fn a_no_fit_is_confirmed_only_when_every_tried_reference_agreed() {
        assert!(AutoSyncNoFitTracker::is_confirmed_no_fit(3, 3, 3, false));
        assert!(AutoSyncNoFitTracker::is_confirmed_no_fit(3, 3, 5, true));
        assert!(!AutoSyncNoFitTracker::is_confirmed_no_fit(2, 2, 3, false));
        assert!(!AutoSyncNoFitTracker::is_confirmed_no_fit(3, 2, 3, false));
        assert!(!AutoSyncNoFitTracker::is_confirmed_no_fit(0, 0, 0, false));
    }

    /// Not a Kotlin test: checks the delay-only port finds a constant shift and rejects an unrelated timeline.
    #[test]
    fn delay_only_alignment_finds_a_constant_shift() {
        let reference = timeline(7);
        for shift in [-32_500i64, -500, 0, 500, 31_500] {
            let target: Vec<_> = reference
                .iter()
                .map(|c| SubtitleSyncCue { start_time_ms: c.start_time_ms - shift, end_time_ms: c.end_time_ms - shift, text: c.text.clone() })
                .collect();
            let r = AutoSyncTimelineRetimer::prepare_unit_activity(&reference).unwrap();
            let t = AutoSyncTimelineRetimer::prepare_unit_activity(&target).unwrap();
            let a = AutoSyncTimelineRetimer::find_delay_only_alignment_prepared(&r, &t, target.len() as i32, false, None, false, f64::INFINITY, None)
                .unwrap()
                .unwrap_or_else(|| panic!("no alignment for shift {shift}"));
            assert!((a.offset_ms - shift as f64).abs() <= 200.0, "shift {shift} got {}", a.offset_ms);
        }
        let r = AutoSyncTimelineRetimer::prepare_unit_activity(&timeline(7)).unwrap();
        let other = AutoSyncTimelineRetimer::prepare_unit_activity(&timeline(8)).unwrap();
        let unrelated = AutoSyncTimelineRetimer::find_delay_only_alignment_prepared(&r, &other, 300, false, None, false, f64::INFINITY, None).unwrap();
        assert!(unrelated.is_none());
    }
}
