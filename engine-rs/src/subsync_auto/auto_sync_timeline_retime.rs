//! Kotlin `AutoSyncTimelineRetime.kt` (`object AutoSyncTimelineRetimer`, stateless, plus its result types).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;

use super::CancellationCheck;
use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncTimelineRetimer;

#[derive(Clone, Debug, PartialEq)]
pub struct ActivityTimeline {
    pub bin_count: i32,
    pub packed: Vec<i64>,
    pub word_prefix: Vec<i32>,
    pub active_count: i32,
    pub first_active: i32,
    pub last_active: i32,
}

impl ActivityTimeline {
    pub fn last_index(&self) -> i32 { self.bin_count - 1 }
    pub fn prefix_count(&self, exclusive_bin: i32) -> i32 {
        let _ = exclusive_bin;
        todo!()
    }
}

pub struct PreparedActivity {
    pub coarse: Arc<ActivityTimeline>,
    pub fine: Arc<ActivityTimeline>,
    /// Sorted cue start times.
    pub starts: Vec<i64>,
    /// Keyed by `scale.to_bits()`.
    #[allow(dead_code)]
    scaled_coarse_cache: Mutex<HashMap<u64, Option<Arc<ActivityTimeline>>>>,
}

impl std::fmt::Debug for PreparedActivity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedActivity").field("starts", &self.starts.len()).finish()
    }
}

impl PreparedActivity {
    pub fn new(coarse: ActivityTimeline, fine: ActivityTimeline, starts: Vec<i64>) -> Self {
        Self { coarse: Arc::new(coarse), fine: Arc::new(fine), starts, scaled_coarse_cache: Mutex::new(HashMap::new()) }
    }
    pub fn scaled_coarse(&self, scale: f64, cues: &[SubtitleSyncCue]) -> Option<Arc<ActivityTimeline>> {
        let _ = (scale, cues);
        todo!()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityCandidate {
    pub scale: f64,
    pub intercept_ms: i64,
    pub score: f64,
}

#[derive(Debug)]
pub struct DelayOnlySearchSeed {
    pub coarse: ActivityCandidate,
    pub margin: f64,
    /// Kotlin `@Volatile var fine`.
    pub fine: Mutex<Option<ActivityCandidate>>,
    pub tie_start_ms: i64,
    pub tie_end_ms: i64,
}

#[derive(Clone, Debug)]
pub struct DelayOnlySearchEvidence {
    /// Coarse score per offset, index 0 = `first_offset_bins`; NaN when unscorable.
    pub coarse_scores: Vec<f64>,
    pub first_offset_bins: i32,
    pub seed: Arc<DelayOnlySearchSeed>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncRetimePhaseTimings {
    pub path: String,
    pub prepare_activity_ms: i64,
    pub delay_validation_ms: i64,
    pub activity_search_ms: i64,
    pub dp_ms: i64,
    pub validation_ms: i64,
    pub total_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncCueGroup {
    pub reference_start_index: i32,
    pub reference_count: i32,
    pub target_start_index: i32,
    pub target_count: i32,
    pub cost: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoSyncRetimedCue {
    pub original_start_time_ms: i64,
    pub original_end_time_ms: i64,
    pub start_time_ms: i64,
    pub end_time_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncDelayOnlyAlignment {
    pub offset_ms: f64,
    pub score: f64,
    pub margin: f64,
    pub segments_passed: i32,
    /// Kotlin default false.
    pub stable_segment_margin_override: bool,
}

/// Kotlin defaults: alignment_source "provided", alignment_scale 1.0, the rest 0 / false / None.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncTimelineRetimeResult {
    pub cues: Vec<AutoSyncRetimedCue>,
    pub groups: Vec<AutoSyncCueGroup>,
    pub target_coverage: f64,
    pub reference_coverage: f64,
    pub skipped_target_cues: i32,
    pub skipped_reference_cues: i32,
    pub longest_target_skip_run: i32,
    pub average_group_cost: f64,
    pub one_to_one_groups: i32,
    pub one_to_two_groups: i32,
    pub two_to_one_groups: i32,
    pub one_to_three_groups: i32,
    pub three_to_one_groups: i32,
    pub two_to_two_groups: i32,
    pub confident: bool,
    pub alignment_source: String,
    pub alignment_scale: f64,
    pub alignment_intercept_ms: f64,
    pub activity_score: f64,
    pub activity_margin: f64,
    pub coverage_segments_passed: i32,
    pub simple_group_ratio: f64,
    pub localized_mismatch_ignored: bool,
    pub median_group_residual_ms: f64,
    pub reject_reason: Option<String>,
}

impl AutoSyncTimelineRetimeResult {
    pub fn max_alignment_shift_ms(&self) -> f64 {
        todo!()
    }
}

/// `Some(true)` = prefer `candidate`, `Some(false)` = keep `current`, `None` = no opinion.
pub fn prefer_tighter_fit_on_disagreement(
    candidate: &AutoSyncTimelineRetimeResult,
    current: &AutoSyncTimelineRetimeResult,
) -> Option<bool> {
    let _ = (candidate, current);
    todo!()
}

impl AutoSyncTimelineRetimer {
    pub const DELAY_ONLY_FAST_PATH_MIN_SCORE: f64 = 0.90;
    pub const DELAY_ONLY_FAST_PATH_MIN_MARGIN: f64 = 0.04;
    pub const DELAY_ONLY_FAST_PATH_REQUIRED_SEGMENTS: i32 = 3;

    pub fn normalize_external_timeline(cues: Vec<SubtitleSyncCue>) -> Vec<SubtitleSyncCue> {
        let _ = cues;
        todo!()
    }

    pub fn should_relax_delay_only_margin(sdh_reference: bool, reference_size: i32, target_size: i32) -> bool {
        let _ = (sdh_reference, reference_size, target_size);
        todo!()
    }

    pub fn prepare_unit_activity(cues: &[SubtitleSyncCue]) -> Option<PreparedActivity> {
        let _ = cues;
        todo!()
    }

    /// Kotlin defaults: discover_alignment false, allow_ambiguous_delay_only_margin false,
    /// allow_precomputed_delay_fast_path true, the rest empty / None.
    #[allow(clippy::too_many_arguments)]
    pub fn retime(
        reference: &[SubtitleSyncCue],
        target: &[SubtitleSyncCue],
        coarse_scale: f64,
        coarse_intercept_ms: f64,
        discover_alignment: bool,
        allow_ambiguous_delay_only_margin: bool,
        reference_estimated_end_starts_ms: &HashSet<i64>,
        prepared_reference_activity: Option<&PreparedActivity>,
        prepared_target_activity: Option<&PreparedActivity>,
        precomputed_delay_only: Option<&AutoSyncDelayOnlyAlignment>,
        precomputed_delay_only_evidence: Option<&DelayOnlySearchEvidence>,
        allow_precomputed_delay_fast_path: bool,
        cancellation_check: CancellationCheck<'_>,
        timing_observer: Option<&(dyn Fn(AutoSyncRetimePhaseTimings) + Send + Sync)>,
    ) -> anyhow::Result<Option<AutoSyncTimelineRetimeResult>> {
        let _ = (reference, target, coarse_scale, coarse_intercept_ms, discover_alignment,
            allow_ambiguous_delay_only_margin, reference_estimated_end_starts_ms, prepared_reference_activity,
            prepared_target_activity, precomputed_delay_only, precomputed_delay_only_evidence,
            allow_precomputed_delay_fast_path, cancellation_check, timing_observer);
        todo!()
    }

    pub fn prepare_delay_only_search_evidence(
        reference_activity: &PreparedActivity,
        target_activity: &PreparedActivity,
        cancellation_check: CancellationCheck<'_>,
    ) -> anyhow::Result<Option<DelayOnlySearchEvidence>> {
        let _ = (reference_activity, target_activity, cancellation_check);
        todo!()
    }

    /// Kotlin defaults: allow_ambiguous_margin false, seed None, allow_stable_segment_margin_override false,
    /// max_abs_offset_ms f64::INFINITY.
    #[allow(clippy::too_many_arguments)]
    pub fn find_delay_only_alignment_prepared(
        reference_activity: &PreparedActivity,
        target_activity: &PreparedActivity,
        target_size: i32,
        allow_ambiguous_margin: bool,
        seed: Option<&DelayOnlySearchSeed>,
        allow_stable_segment_margin_override: bool,
        max_abs_offset_ms: f64,
        cancellation_check: CancellationCheck<'_>,
    ) -> anyhow::Result<Option<AutoSyncDelayOnlyAlignment>> {
        let _ = (reference_activity, target_activity, target_size, allow_ambiguous_margin, seed,
            allow_stable_segment_margin_override, max_abs_offset_ms, cancellation_check);
        todo!()
    }

    pub fn build_delay_only_timeline(target: &[SubtitleSyncCue], alignment: &AutoSyncDelayOnlyAlignment) -> AutoSyncTimelineRetimeResult {
        let _ = (target, alignment);
        todo!()
    }
}
