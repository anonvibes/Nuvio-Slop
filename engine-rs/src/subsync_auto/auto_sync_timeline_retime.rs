//! Kotlin `AutoSyncTimelineRetime.kt` (`object AutoSyncTimelineRetimer`, stateless, plus its result types).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;

use super::auto_sync_timeline_time_mapper::round_to_long;
use super::CancellationCheck;
use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncTimelineRetimer;

const MIN_CUES: usize = 4;
const BAND_RADIUS_CUES: i64 = 28;
const DP_MAX_GAP_BRIDGE_CUES: i64 = 250;

const SKIP_REFERENCE_COST: f64 = 1.35;
const SKIP_TARGET_COST: f64 = 1.85;
const GROUP_COMPLEXITY_COST: f64 = 0.10;

const START_END_TOLERANCE_MS: f64 = 1_250.0;
const MIDPOINT_TOLERANCE_MS: f64 = 1_500.0;
const DURATION_TOLERANCE_MS: f64 = 2_000.0;
const INV_START_END_TOLERANCE_MS: f64 = 1.0 / START_END_TOLERANCE_MS;
const INV_MIDPOINT_TOLERANCE_MS: f64 = 1.0 / MIDPOINT_TOLERANCE_MS;
const INV_DURATION_TOLERANCE_MS: f64 = 1.0 / DURATION_TOLERANCE_MS;
const MAX_GROUP_COST: f64 = 8.0;

const MIN_TARGET_COVERAGE: f64 = 0.84;
const MIN_MATCHED_TARGET_CUES: i32 = 20;
const MAX_AVERAGE_GROUP_COST: f64 = 2.35;
const MAX_LONGEST_TARGET_SKIP_RUN: i32 = 12;

// A target spanning well under the reference (e.g. a CD2 subtitle) can sit anywhere inside it.
const PARTIAL_TARGET_SPAN_RATIO: f64 = 0.75;

// Neighbour-median guard for per-group anchoring.
const LOCAL_SHIFT_RADIUS_GROUPS: usize = 3;
const LOCAL_SHIFT_MAX_DEVIATION_MS: i64 = 250;

// Whole-timeline subtitle activity correlation.
const ACTIVITY_COARSE_BIN_MS: i64 = 500;
const ACTIVITY_FINE_BIN_MS: i64 = 100;
const ACTIVITY_MAX_OFFSET_MS: i64 = 180_000;
const ACTIVITY_WIDE_MAX_OFFSET_MS: i64 = 600_000;
const ACTIVITY_FINE_RADIUS_MS: i64 = 750;

// Scores this close count as a tie.
const ACTIVITY_TIE_SCORE_EPSILON: f64 = 0.002;
const ACTIVITY_TIE_MAX_SPREAD_MS: i64 = 3_000;
const START_AGREEMENT_TOLERANCE_MS: i64 = 200;
const ACTIVITY_MAX_CUE_DURATION_MS: i64 = 20_000;
const ACTIVITY_MAX_TIMELINE_MS: i64 = 8 * 60 * 60 * 1_000;
const ACTIVITY_MIN_SCORE: f64 = 0.55;
const ACTIVITY_MIN_MARGIN: f64 = 0.02;
const ACTIVITY_DISTINCT_TRANSFORM_MS: f64 = 3_000.0;
const ACTIVITY_MIN_SCALE: f64 = 0.94;
const ACTIVITY_MAX_SCALE: f64 = 1.06;
const ACTIVITY_SCALE_DEDUP: f64 = 0.00035;

// Delay-only fast path.
const DELAY_ONLY_SCALE_TOLERANCE: f64 = 0.0015;
const DELAY_ONLY_MAX_DRIFT_MS: f64 = 600.0;
const DELAY_ONLY_CLOSE_SCORE_MAX_DRIFT_MS: f64 = 1_000.0;
const DELAY_ONLY_CLOSE_SCORE_EPSILON: f64 = 0.015;
const DELAY_REFINEMENT_MIN_GROUPS: usize = 8;
const DELAY_REFINEMENT_MAX_DELTA_MS: f64 = 500.0;
const DELAY_ONLY_MIN_SCORE: f64 = 0.78;
const DELAY_ONLY_MIN_MARGIN: f64 = 0.02;
const DELAY_ONLY_STABLE_OVERRIDE_MIN_MARGIN: f64 = 0.01;
const DELAY_ONLY_MIN_SEGMENT_SCORE: f64 = 0.68;
const DELAY_ONLY_SEGMENT_SEARCH_RADIUS_MS: i64 = 1_000;
const DELAY_ONLY_MAX_SEGMENT_OFFSET_DELTA_MS: i64 = 500;
const DELAY_ONLY_DISTINCT_OFFSET_MS: i64 = 3_000;
const SMALL_SAMPLE_CUE_LIMIT: i32 = 8;
const SMALL_SAMPLE_ACTIVITY_MIN_SCORE: f64 = 0.72;
const SMALL_SAMPLE_ACTIVITY_MIN_MARGIN: f64 = 0.03;
const SMALL_SAMPLE_REQUIRED_COVERAGE_SEGMENTS: i32 = 2;

// Gates for a discovered alignment.
const DISCOVERED_MIN_TARGET_COVERAGE: f64 = 0.90;
const DISCOVERED_MAX_AVERAGE_GROUP_COST: f64 = 1.10;
const DISCOVERED_MIN_SIMPLE_GROUP_RATIO: f64 = 0.55;
const SEGMENTATION_IMBALANCE_RATIO: f64 = 1.60;
const SEGMENTATION_MIN_TIMELINE_COVERAGE: f64 = 0.80;
const COVERAGE_SEGMENT_MIN_COVERAGE: f64 = 0.72;
const COVERAGE_SEGMENT_MAX_AVERAGE_COST: f64 = 1.35;
const COVERAGE_SEGMENT_MIN_GROUPS: usize = 4;

const ASYMMETRIC_EXTRA_TARGET_MIN_CUES: usize = 20;
const ASYMMETRIC_EXTRA_TARGET_MIN_REF_COVERAGE: f64 = 0.90;
const ASYMMETRIC_EXTRA_TARGET_MIN_TARGET_COVERAGE: f64 = 0.65;
const ASYMMETRIC_EXTRA_TARGET_MAX_AVERAGE_GROUP_COST: f64 = 0.85;
const REF_COVERAGE_SEGMENT_MIN_COVERAGE: f64 = 0.78;
const REF_COVERAGE_SEGMENT_MAX_AVERAGE_COST: f64 = 1.15;

// Single-pass post-DP affine refinement.
const AFFINE_REFINE_MIN_GROUPS: usize = 30;
const AFFINE_REFINE_TRIGGER_RESIDUAL_MS: f64 = 250.0;
const AFFINE_REFINE_MIN_SCALE_DELTA: f64 = 0.00015;
const AFFINE_REFINE_MIN_INTERCEPT_DELTA_MS: f64 = 150.0;

// Sparse-target fallback.
const SPARSE_TARGET_MIN_CUES: usize = 8;
const SPARSE_TARGET_SMALL_LIMIT: usize = 15;
const SPARSE_TARGET_MIN_REF_RATIO: usize = 3;
const SPARSE_TARGET_BIN_MS: i64 = 250;
const SPARSE_TARGET_MATCH_TOLERANCE_MS: i64 = 450;
const SPARSE_TARGET_MIN_MATCH_RATIO: f64 = 0.78;
const SPARSE_TARGET_SMALL_MIN_MATCH_RATIO: f64 = 0.88;
const SPARSE_TARGET_MIN_ACTIVITY_COVERAGE: f64 = 0.68;
const SPARSE_TARGET_SMALL_MIN_ACTIVITY_COVERAGE: f64 = 0.76;
const SPARSE_TARGET_MIN_MARGIN: f64 = 0.15;
const SPARSE_TARGET_SMALL_MIN_MARGIN: f64 = 0.20;
const SPARSE_TARGET_DISTINCT_OFFSET_MS: i64 = 3_000;
const SPARSE_TARGET_MAX_MEDIAN_RESIDUAL_MS: f64 = 220.0;
const SPARSE_TARGET_SMALL_MAX_MEDIAN_RESIDUAL_MS: f64 = 160.0;
const SPARSE_TARGET_SEGMENT_MIN_MATCH_RATIO: f64 = 0.65;
const SPARSE_TARGET_SEGMENT_MAX_OFFSET_DELTA_MS: f64 = 400.0;
const SPARSE_TARGET_SCALES: [f64; 7] =
    [1.0, 25.0 / 23.976, 23.976 / 25.0, 25.0 / 24.0, 24.0 / 25.0, 24.0 / 23.976, 23.976 / 24.0];

// Post-confidence repair of a supported 2:2 reply boundary (output only).
const GROUPED_REPLY_MIN_REFERENCE_GAP_MS: i64 = 500;
const GROUPED_REPLY_MIN_EARLY_START_MS: i64 = 250;
const GROUPED_REPLY_MAX_START_ADJUSTMENT_MS: i64 = 1_250;
const GROUPED_REPLY_ENDPOINT_TOLERANCE_MS: i64 = 200;
const GROUPED_REPLY_CONTEXT_SHIFT_TOLERANCE_MS: i64 = 500;
const GROUPED_REPLY_MIN_RESULT_DURATION_MS: i64 = 800;
const GROUPED_REPLY_CONTEXT_GROUP_RADIUS: i64 = 2;
const GROUPED_REPLY_REFERENCE_NEIGHBOR_RADIUS: usize = 2;

const DP_CODE_START: u8 = 1;
const DP_CODE_SKIP_REF: u8 = 2;
const DP_CODE_SKIP_TGT: u8 = 3;
const DP_CODE_GROUP_1_1: u8 = 4;
const DP_CODE_GROUP_1_2: u8 = 5;
const DP_CODE_GROUP_2_1: u8 = 6;
const DP_CODE_GROUP_1_3: u8 = 7;
const DP_CODE_GROUP_3_1: u8 = 8;
const DP_CODE_GROUP_2_2: u8 = 9;
const TRANSFORM_DISAGREEMENT_MS: f64 = 300.0;

/// Kotlin `Double.roundToInt()` (half up).
fn round_to_int(v: f64) -> i32 {
    if v.is_nan() {
        return 0;
    }
    (v + 0.5).floor() as i32
}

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
        let word_index = ((exclusive_bin as u32) >> 6) as usize;
        let bit_index = exclusive_bin & 63;
        let base = self.word_prefix.get(word_index).copied().unwrap_or(self.active_count);
        if bit_index == 0 {
            return base;
        }
        let word = self.packed.get(word_index).copied().unwrap_or(0);
        base + (word & (1i64 << bit_index).wrapping_sub(1)).count_ones() as i32
    }
}

pub struct PreparedActivity {
    pub coarse: Arc<ActivityTimeline>,
    pub fine: Arc<ActivityTimeline>,
    /// Sorted cue start times.
    pub starts: Vec<i64>,
    /// Keyed by `scale.to_bits()`.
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
        if scale == 1.0 {
            return Some(self.coarse.clone());
        }
        let key = scale.to_bits();
        if let Some(hit) = self.scaled_coarse_cache.lock().get(&key) {
            return hit.clone();
        }
        let built = build_activity_timeline(cues, scale, ACTIVITY_COARSE_BIN_MS).map(Arc::new);
        self.scaled_coarse_cache.lock().insert(key, built.clone());
        built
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
    /// Largest correction the alignment transform applies anywhere in the subtitle's span.
    pub fn max_alignment_shift_ms(&self) -> f64 {
        let shift_at = |t: i64| ((self.alignment_scale - 1.0) * t as f64 + self.alignment_intercept_ms).abs();
        match (self.cues.first(), self.cues.last()) {
            (Some(first), Some(last)) => shift_at(first.original_start_time_ms).max(shift_at(last.original_start_time_ms)),
            _ => self.alignment_intercept_ms.abs(),
        }
    }
}

/// `Some(true)` = prefer `candidate`, `Some(false)` = keep `current`, `None` = no opinion.
pub fn prefer_tighter_fit_on_disagreement(
    candidate: &AutoSyncTimelineRetimeResult,
    current: &AutoSyncTimelineRetimeResult,
) -> Option<bool> {
    if !candidate.confident || !current.confident {
        return None;
    }
    let first_start_ms = candidate.cues.first()?.original_start_time_ms;
    let last_start_ms = candidate.cues.last()?.original_start_time_ms;
    let gap_at = |t: i64| {
        ((candidate.alignment_scale - current.alignment_scale) * t as f64 + candidate.alignment_intercept_ms
            - current.alignment_intercept_ms)
            .abs()
    };
    if gap_at(first_start_ms).max(gap_at(last_start_ms)) <= TRANSFORM_DISAGREEMENT_MS {
        return None;
    }
    if candidate.median_group_residual_ms == current.median_group_residual_ms {
        return None;
    }
    Some(candidate.median_group_residual_ms < current.median_group_residual_ms)
}

fn check(cancellation_check: CancellationCheck<'_>) -> anyhow::Result<()> {
    if let Some(c) = cancellation_check {
        c()?;
    }
    Ok(())
}

impl AutoSyncTimelineRetimer {
    pub const DELAY_ONLY_FAST_PATH_MIN_SCORE: f64 = 0.90;
    pub const DELAY_ONLY_FAST_PATH_MIN_MARGIN: f64 = 0.04;
    pub const DELAY_ONLY_FAST_PATH_REQUIRED_SEGMENTS: i32 = 3;

    pub fn normalize_external_timeline(cues: Vec<SubtitleSyncCue>) -> Vec<SubtitleSyncCue> {
        if cues.len() < 2 {
            return cues;
        }
        let mut sorted = cues;
        sorted.sort_by_key(|c| c.start_time_ms);
        let mut normalized: Vec<SubtitleSyncCue> = Vec::with_capacity(sorted.len());
        let mut group_start_idx = 0usize;
        let mut prev_start_ms = i64::MIN;
        for cue in sorted {
            if cue.start_time_ms != prev_start_ms {
                group_start_idx = normalized.len();
                prev_start_ms = cue.start_time_ms;
                normalized.push(cue);
            } else {
                let duplicate = normalized[group_start_idx..]
                    .iter()
                    .any(|e| e.end_time_ms == cue.end_time_ms && e.text == cue.text);
                if !duplicate {
                    normalized.push(cue);
                }
            }
        }
        normalized
    }

    /// SDH and over-segmented references (1.5x the target's cues or more) relax the margin gate.
    pub fn should_relax_delay_only_margin(sdh_reference: bool, reference_size: i32, target_size: i32) -> bool {
        sdh_reference || reference_size as i64 * 2 >= target_size as i64 * 3
    }

    pub fn prepare_unit_activity(cues: &[SubtitleSyncCue]) -> Option<PreparedActivity> {
        if cues.len() < MIN_CUES {
            return None;
        }
        let coarse = build_activity_timeline(cues, 1.0, ACTIVITY_COARSE_BIN_MS)?;
        let fine = build_activity_timeline(cues, 1.0, ACTIVITY_FINE_BIN_MS)?;
        let mut starts: Vec<i64> = cues.iter().map(|c| c.start_time_ms.max(0)).collect();
        starts.sort_unstable();
        Some(PreparedActivity::new(coarse, fine, starts))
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
        let timing_enabled = timing_observer.is_some();
        let total_mark = timing_enabled.then(Instant::now);
        let mut t = AutoSyncRetimePhaseTimings {
            path: String::new(),
            prepare_activity_ms: 0,
            delay_validation_ms: 0,
            activity_search_ms: 0,
            dp_ms: 0,
            validation_ms: 0,
            total_ms: 0,
        };
        let mark = || timing_enabled.then(Instant::now);
        let report = |path: &str, t: &AutoSyncRetimePhaseTimings| {
            if let Some(observer) = timing_observer {
                observer(AutoSyncRetimePhaseTimings { path: path.to_string(), total_ms: elapsed_ms(total_mark), ..t.clone() });
            }
        };

        if !discover_alignment {
            let dp_mark = mark();
            let Some(result) = retime_with_seed(
                reference, target, coarse_scale, coarse_intercept_ms, reference_estimated_end_starts_ms, false,
                cancellation_check,
            )?
            else {
                return Ok(None);
            };
            t.dp_ms += elapsed_ms(dp_mark);

            let validation_mark = mark();
            let coverage = coverage_segments_passed(&result, target.len());
            let simple = structural_group_ratio(&result, reference.len(), target.len());
            let mut finalized = AutoSyncTimelineRetimeResult {
                alignment_source: "provided".into(),
                alignment_scale: coarse_scale,
                alignment_intercept_ms: coarse_intercept_ms,
                coverage_segments_passed: coverage,
                simple_group_ratio: simple,
                ..result
            };
            if finalized.confident {
                finalized = refine_grouped_reply_timing(
                    reference, target, finalized, reference_estimated_end_starts_ms, cancellation_check,
                )?;
            }
            t.validation_ms += elapsed_ms(validation_mark);
            report("provided", &t);
            return Ok(Some(finalized));
        }

        if reference.is_empty() || target.is_empty() {
            return Ok(None);
        }
        let prepare_mark = mark();
        let owned_reference_activity;
        let reference_activity: &PreparedActivity = match prepared_reference_activity {
            Some(a) => a,
            None => match Self::prepare_unit_activity(reference) {
                Some(a) => {
                    owned_reference_activity = a;
                    &owned_reference_activity
                }
                None => return Ok(None),
            },
        };
        let owned_target_activity;
        let target_activity: &PreparedActivity = match prepared_target_activity {
            Some(a) => a,
            None => match Self::prepare_unit_activity(target) {
                Some(a) => {
                    owned_target_activity = a;
                    &owned_target_activity
                }
                None => return Ok(None),
            },
        };
        t.prepare_activity_ms += elapsed_ms(prepare_mark);

        // A precomputed delay can skip affine discovery only when the delay validator already proved a
        // strong, unambiguous, three-segment constant offset.
        let fast_delay_only = precomputed_delay_only.filter(|a| {
            allow_precomputed_delay_fast_path
                && !allow_ambiguous_delay_only_margin
                && a.score >= Self::DELAY_ONLY_FAST_PATH_MIN_SCORE
                && a.margin >= Self::DELAY_ONLY_FAST_PATH_MIN_MARGIN
                && a.segments_passed >= Self::DELAY_ONLY_FAST_PATH_REQUIRED_SEGMENTS
        });
        if let Some(fast) = fast_delay_only {
            let fast_dp_mark = mark();
            let fast_result = retime_with_seed(
                reference, target, 1.0, fast.offset_ms, reference_estimated_end_starts_ms, true, cancellation_check,
            )?;
            t.dp_ms += elapsed_ms(fast_dp_mark);
            if let Some(fast_result) = fast_result {
                let fast_validation_mark = mark();
                let validated = finalize_discovered_result(
                    fast_result, reference.len(), target.len(), 1.0, fast.offset_ms, fast.score, fast.margin, true,
                );
                t.validation_ms += elapsed_ms(fast_validation_mark);
                if validated.confident {
                    let refined_offset_ms =
                        refine_validated_delay_offset(reference, target, &validated.groups, fast.offset_ms);
                    report("fast-delay", &t);
                    return Ok(Some(with_validated_delay_only_cues(validated, reference, target, refined_offset_ms)));
                }
            }
        }

        // The full fallback stays authoritative whenever the proven-delay fast path is absent or fails.
        let target_span_ms = (target[target.len() - 1].start_time_ms - target[0].start_time_ms).max(0);

        let resolve_delay_only_for = |candidate: &ActivityAlignment,
                                      reusable: Option<&AutoSyncDelayOnlyAlignment>|
         -> anyhow::Result<Option<AutoSyncDelayOnlyAlignment>> {
            if (candidate.scale - 1.0).abs() > DELAY_ONLY_SCALE_TOLERANCE {
                return Ok(None);
            }
            let total_scale_drift_ms = (candidate.scale - 1.0).abs() * target_span_ms as f64;
            if candidate.scale != 1.0 && total_scale_drift_ms > DELAY_ONLY_CLOSE_SCORE_MAX_DRIFT_MS {
                return Ok(None);
            }
            let found = match reusable {
                Some(r) => Some(r.clone()),
                None => Self::find_delay_only_alignment_prepared(
                    reference_activity,
                    target_activity,
                    target.len() as i32,
                    allow_ambiguous_delay_only_margin,
                    candidate.delay_only_seed.as_deref(),
                    !allow_ambiguous_delay_only_margin,
                    f64::INFINITY,
                    cancellation_check,
                )?,
            };
            let Some(found) = found else { return Ok(None) };
            if candidate.scale != 1.0
                && total_scale_drift_ms > DELAY_ONLY_MAX_DRIFT_MS
                && found.score < candidate.score - DELAY_ONLY_CLOSE_SCORE_EPSILON
            {
                return Ok(None);
            }
            Ok(Some(found))
        };

        let try_sparse_fallback = |t: &mut AutoSyncRetimePhaseTimings,
                                   active_validation_mark: Option<Instant>|
         -> anyhow::Result<Option<AutoSyncTimelineRetimeResult>> {
            if !can_try_sparse_target(reference, target) {
                return Ok(None);
            }
            let Some(sparse) =
                find_sparse_target_alignment(reference, target, reference_activity, cancellation_check)?
            else {
                return Ok(None);
            };
            if active_validation_mark.is_some() {
                t.validation_ms += elapsed_ms(active_validation_mark);
            }
            report("sparse-target", t);
            Ok(Some(sparse))
        };

        let activity_mark = mark();
        let alignment = discover_activity_alignment(
            reference, target, reference_activity, target_activity, precomputed_delay_only_evidence,
            ACTIVITY_MAX_OFFSET_MS, cancellation_check,
        )?;
        t.activity_search_ms += elapsed_ms(activity_mark);
        let Some(alignment) = alignment else { return try_sparse_fallback(&mut t, None) };

        let delay_mark = mark();
        let mut delay_only = resolve_delay_only_for(&alignment, precomputed_delay_only)?;
        t.delay_validation_ms += elapsed_ms(delay_mark);

        let mut candidate_scale = if delay_only.is_some() { 1.0 } else { alignment.scale };
        let mut candidate_intercept_ms = delay_only.as_ref().map(|d| d.offset_ms).unwrap_or(alignment.intercept_ms);
        let mut candidate_activity_score = delay_only.as_ref().map(|d| d.score).unwrap_or(alignment.score);
        let mut candidate_activity_margin = delay_only.as_ref().map(|d| d.margin).unwrap_or(alignment.margin);

        let small_sample = (target.len() as i32) < SMALL_SAMPLE_CUE_LIMIT;
        let required_activity_score = if small_sample { SMALL_SAMPLE_ACTIVITY_MIN_SCORE } else { ACTIVITY_MIN_SCORE };
        let required_activity_margin =
            if small_sample { SMALL_SAMPLE_ACTIVITY_MIN_MARGIN } else { ACTIVITY_MIN_MARGIN };
        let mut activity_margin_accepted = candidate_activity_margin >= required_activity_margin
            || delay_only
                .as_ref()
                .is_some_and(|d| allow_ambiguous_delay_only_margin || d.stable_segment_margin_override);

        // Two-tier wide-offset fallback (+-180s -> +-600s) for long recaps or extended intros.
        if (candidate_activity_score < required_activity_score || !activity_margin_accepted)
            && can_try_wide_offset_fallback(&reference_activity.coarse, &target_activity.coarse)
            && has_wide_outer_wing_candidate(
                &reference_activity.coarse,
                target_activity,
                target,
                required_activity_score,
                candidate_activity_score,
                cancellation_check,
            )?
        {
            let wide_activity_mark = mark();
            let wide_alignment = discover_activity_alignment(
                reference, target, reference_activity, target_activity, None, ACTIVITY_WIDE_MAX_OFFSET_MS,
                cancellation_check,
            )?;
            t.activity_search_ms += elapsed_ms(wide_activity_mark);
            if let Some(wide) = wide_alignment {
                let wide_delay_mark = mark();
                let wide_delay_only = resolve_delay_only_for(&wide, None)?;
                t.delay_validation_ms += elapsed_ms(wide_delay_mark);
                let wide_score = wide_delay_only.as_ref().map(|d| d.score).unwrap_or(wide.score);
                let wide_margin = wide_delay_only.as_ref().map(|d| d.margin).unwrap_or(wide.margin);
                let wide_effective_ambiguous = allow_ambiguous_delay_only_margin
                    || wide_delay_only.as_ref().is_some_and(|d| d.stable_segment_margin_override);
                let wide_margin_accepted = wide_margin >= required_activity_margin
                    || (wide_delay_only.is_some() && wide_effective_ambiguous);
                let wide_passes_gate = wide_score >= required_activity_score && wide_margin_accepted;
                if wide_passes_gate || wide_score > candidate_activity_score {
                    candidate_scale = if wide_delay_only.is_some() { 1.0 } else { wide.scale };
                    candidate_intercept_ms =
                        wide_delay_only.as_ref().map(|d| d.offset_ms).unwrap_or(wide.intercept_ms);
                    delay_only = wide_delay_only;
                    candidate_activity_score = wide_score;
                    candidate_activity_margin = wide_margin;
                    activity_margin_accepted = wide_margin_accepted;
                }
            }
        }

        // If the activity gates cannot pass, skip the banded DP (trying sparse-target alignment first).
        if candidate_activity_score < required_activity_score || !activity_margin_accepted {
            if let Some(sparse) = try_sparse_fallback(&mut t, None)? {
                return Ok(Some(sparse));
            }
            let mut reject_reasons: Vec<String> = Vec::new();
            if candidate_activity_score < required_activity_score {
                reject_reasons.push(format!(
                    "activityScore={:?}<{:?}",
                    round3(candidate_activity_score),
                    required_activity_score
                ));
            }
            if !activity_margin_accepted {
                reject_reasons.push(format!(
                    "activityMargin={:?}<{:?}",
                    round3(candidate_activity_margin),
                    required_activity_margin
                ));
            }
            report(if delay_only.is_some() { "delay-only-rejected" } else { "activity-rejected" }, &t);
            return Ok(Some(AutoSyncTimelineRetimeResult {
                cues: Vec::new(),
                groups: Vec::new(),
                target_coverage: 0.0,
                reference_coverage: 0.0,
                skipped_target_cues: target.len() as i32,
                skipped_reference_cues: reference.len() as i32,
                longest_target_skip_run: target.len() as i32,
                average_group_cost: f64::INFINITY,
                one_to_one_groups: 0,
                one_to_two_groups: 0,
                two_to_one_groups: 0,
                one_to_three_groups: 0,
                three_to_one_groups: 0,
                two_to_two_groups: 0,
                confident: false,
                alignment_source: if delay_only.is_some() { "delay-only-validated" } else { "activity-correlation" }
                    .into(),
                alignment_scale: candidate_scale,
                alignment_intercept_ms: candidate_intercept_ms,
                activity_score: candidate_activity_score,
                activity_margin: candidate_activity_margin,
                coverage_segments_passed: 0,
                simple_group_ratio: 0.0,
                localized_mismatch_ignored: false,
                median_group_residual_ms: 0.0,
                reject_reason: Some(reject_reasons.join(",")),
            }));
        }

        let dp_mark = mark();
        let result = retime_with_seed(
            reference, target, candidate_scale, candidate_intercept_ms, reference_estimated_end_starts_ms,
            delay_only.is_some(), cancellation_check,
        )?;
        t.dp_ms += elapsed_ms(dp_mark);
        let Some(result) = result else { return try_sparse_fallback(&mut t, None) };

        let validation_mark = mark();
        let refine_groups = result.groups.clone();
        let mut finalized = finalize_discovered_result(
            result,
            reference.len(),
            target.len(),
            candidate_scale,
            candidate_intercept_ms,
            candidate_activity_score,
            candidate_activity_margin,
            delay_only.is_some(),
        );
        // Single-pass post-DP affine refinement when drift or intro/outro differences left residual error.
        if delay_only.is_none()
            && (!finalized.confident || finalized.median_group_residual_ms > AFFINE_REFINE_TRIGGER_RESIDUAL_MS)
            && refine_groups.len() >= AFFINE_REFINE_MIN_GROUPS
        {
            if let Some((scale, intercept)) = estimate_refined_affine_transform(reference, target, &refine_groups) {
                if (scale - candidate_scale).abs() >= AFFINE_REFINE_MIN_SCALE_DELTA
                    || (intercept - candidate_intercept_ms).abs() >= AFFINE_REFINE_MIN_INTERCEPT_DELTA_MS
                {
                    let refined_dp_mark = mark();
                    let refined_raw = retime_with_seed(
                        reference, target, scale, intercept, reference_estimated_end_starts_ms, false,
                        cancellation_check,
                    )?;
                    t.dp_ms += elapsed_ms(refined_dp_mark);
                    if let Some(refined_raw) = refined_raw {
                        let refined_finalized = finalize_discovered_result(
                            refined_raw,
                            reference.len(),
                            target.len(),
                            scale,
                            intercept,
                            candidate_activity_score,
                            candidate_activity_margin,
                            false,
                        );
                        let upgrades_confidence = refined_finalized.confident && !finalized.confident;
                        let improves_confident_fit = refined_finalized.confident
                            && finalized.confident
                            && (refined_finalized.average_group_cost < finalized.average_group_cost - 0.02
                                || refined_finalized.median_group_residual_ms
                                    < finalized.median_group_residual_ms - 20.0);
                        if upgrades_confidence || improves_confident_fit {
                            finalized = refined_finalized;
                        }
                    }
                }
            }
        }
        if !finalized.confident {
            if let Some(sparse) = try_sparse_fallback(&mut t, validation_mark)? {
                return Ok(Some(sparse));
            }
        }
        if finalized.confident && delay_only.is_none() {
            finalized = refine_grouped_reply_timing(
                reference, target, finalized, reference_estimated_end_starts_ms, cancellation_check,
            )?;
        }
        t.validation_ms += elapsed_ms(validation_mark);
        report(if delay_only.is_some() { "delay-only" } else { "activity" }, &t);
        Ok(Some(match delay_only {
            Some(delay) if finalized.confident => {
                let refined_offset_ms =
                    refine_validated_delay_offset(reference, target, &finalized.groups, delay.offset_ms);
                with_validated_delay_only_cues(finalized, reference, target, refined_offset_ms)
            }
            _ => finalized,
        }))
    }

    pub fn prepare_delay_only_search_evidence(
        reference_activity: &PreparedActivity,
        target_activity: &PreparedActivity,
        cancellation_check: CancellationCheck<'_>,
    ) -> anyhow::Result<Option<DelayOnlySearchEvidence>> {
        let (first_offset, last_offset) =
            coarse_offset_range(&reference_activity.coarse, &target_activity.coarse, ACTIVITY_MAX_OFFSET_MS);
        let count = (last_offset - first_offset + 1).max(0) as usize;
        let mut scores = vec![f64::NAN; count];
        let best_index = score_coarse_range_into(
            &reference_activity.coarse,
            &target_activity.coarse,
            first_offset,
            &mut scores,
            cancellation_check,
        )?;
        let Some(best_index) = best_index else { return Ok(None) };
        let best_score = scores[best_index];
        let seed = build_delay_only_search_seed_from_scores(&scores, first_offset, best_index, best_score);
        // Fine refinement is deferred until find_delay_only_alignment_prepared needs it.
        Ok(Some(DelayOnlySearchEvidence { coarse_scores: scores, first_offset_bins: first_offset, seed: Arc::new(seed) }))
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
        let owned_evidence;
        let coarse_seed: &DelayOnlySearchSeed = match seed {
            Some(s) => s,
            None => {
                owned_evidence =
                    Self::prepare_delay_only_search_evidence(reference_activity, target_activity, cancellation_check)?;
                match &owned_evidence {
                    Some(e) => &*e.seed,
                    None => return Ok(None),
                }
            }
        };

        let coarse = coarse_seed.coarse;
        if max_abs_offset_ms.is_finite()
            && (coarse.intercept_ms.abs() as f64) > max_abs_offset_ms + ACTIVITY_TIE_MAX_SPREAD_MS as f64
        {
            return Ok(None);
        }

        let margin = coarse_seed.margin;
        let margin_accepted = allow_ambiguous_margin || margin >= DELAY_ONLY_MIN_MARGIN;
        let can_use_stable_margin_override =
            allow_stable_segment_margin_override && !allow_ambiguous_margin && margin >= DELAY_ONLY_STABLE_OVERRIDE_MIN_MARGIN;
        if !margin_accepted && !can_use_stable_margin_override {
            return Ok(None);
        }

        let reference_fine = &reference_activity.fine;
        let target_fine = &target_activity.fine;
        let cached_fine = *coarse_seed.fine.lock();
        let best = match cached_fine {
            Some(f) => f,
            None => {
                let found = fine_activity_search(
                    reference_fine,
                    target_fine,
                    1.0,
                    coarse.intercept_ms,
                    coarse_seed.tie_start_ms,
                    coarse_seed.tie_end_ms,
                    &reference_activity.starts,
                    &target_activity.starts,
                    cancellation_check,
                )?;
                if let Some(f) = found {
                    *coarse_seed.fine.lock() = Some(f);
                }
                found.unwrap_or(coarse)
            }
        };

        if best.score < DELAY_ONLY_MIN_SCORE {
            return Ok(None);
        }
        if max_abs_offset_ms.is_finite() && (best.intercept_ms.abs() as f64) > max_abs_offset_ms {
            return Ok(None);
        }

        let global_offset_bins = round_to_int(best.intercept_ms as f64 / ACTIVITY_FINE_BIN_MS as f64);
        let local_radius_bins = (DELAY_ONLY_SEGMENT_SEARCH_RADIUS_MS / ACTIVITY_FINE_BIN_MS) as i32;
        let max_delta_bins = (DELAY_ONLY_MAX_SEGMENT_OFFSET_DELTA_MS / ACTIVITY_FINE_BIN_MS) as i32;

        let mut available_segments = 0;
        let mut passed_segments = 0;
        for segment in 0..=2 {
            check(cancellation_check)?;
            if allow_ambiguous_margin {
                let Some(target_coverage) =
                    score_or_coverage_activity_offset_segment(reference_fine, target_fine, global_offset_bins, segment, true)
                else {
                    continue;
                };
                available_segments += 1;
                if target_coverage >= DELAY_ONLY_MIN_SEGMENT_SCORE {
                    passed_segments += 1;
                }
                continue;
            }

            let mut segment_scores = vec![f64::NAN; (2 * local_radius_bins + 1) as usize];
            let mut segment_best_score = f64::NEG_INFINITY;
            for delta in -local_radius_bins..=local_radius_bins {
                let Some(score) = score_or_coverage_activity_offset_segment(
                    reference_fine,
                    target_fine,
                    global_offset_bins + delta,
                    segment,
                    false,
                ) else {
                    continue;
                };
                segment_scores[(delta + local_radius_bins) as usize] = score;
                if score > segment_best_score {
                    segment_best_score = score;
                }
            }
            if segment_best_score == f64::NEG_INFINITY {
                continue;
            }
            // Among delays that tie with this section's best, the one closest to the global delay decides.
            let mut segment_best_offset_bins = global_offset_bins;
            let mut closest_distance = i32::MAX;
            for delta in -local_radius_bins..=local_radius_bins {
                let score = segment_scores[(delta + local_radius_bins) as usize];
                if score.is_nan() || score < segment_best_score - ACTIVITY_TIE_SCORE_EPSILON {
                    continue;
                }
                if delta.abs() < closest_distance {
                    closest_distance = delta.abs();
                    segment_best_offset_bins = global_offset_bins + delta;
                }
            }
            available_segments += 1;
            if segment_best_score >= DELAY_ONLY_MIN_SEGMENT_SCORE
                && (segment_best_offset_bins - global_offset_bins).abs() <= max_delta_bins
            {
                passed_segments += 1;
            }
        }

        let required_segments = if target_size < SMALL_SAMPLE_CUE_LIMIT { 2 } else { 3 };
        if available_segments < required_segments || passed_segments < required_segments {
            return Ok(None);
        }
        Ok(Some(AutoSyncDelayOnlyAlignment {
            offset_ms: best.intercept_ms as f64,
            score: best.score,
            margin,
            segments_passed: passed_segments,
            stable_segment_margin_override: !margin_accepted && can_use_stable_margin_override,
        }))
    }

    pub fn build_delay_only_timeline(target: &[SubtitleSyncCue], alignment: &AutoSyncDelayOnlyAlignment) -> AutoSyncTimelineRetimeResult {
        let retimed = build_uniform_delay_cues(target, round_to_long(alignment.offset_ms));
        AutoSyncTimelineRetimeResult {
            cues: retimed,
            groups: Vec::new(),
            target_coverage: 1.0,
            reference_coverage: 0.0,
            skipped_target_cues: 0,
            skipped_reference_cues: 0,
            longest_target_skip_run: 0,
            average_group_cost: 0.0,
            one_to_one_groups: 0,
            one_to_two_groups: 0,
            two_to_one_groups: 0,
            one_to_three_groups: 0,
            three_to_one_groups: 0,
            two_to_two_groups: 0,
            confident: true,
            alignment_source: "delay-only".into(),
            alignment_scale: 1.0,
            alignment_intercept_ms: alignment.offset_ms,
            activity_score: alignment.score,
            activity_margin: alignment.margin,
            coverage_segments_passed: alignment.segments_passed,
            simple_group_ratio: 1.0,
            localized_mismatch_ignored: false,
            median_group_residual_ms: 0.0,
            reject_reason: None,
        }
    }
}

fn build_uniform_delay_cues(target: &[SubtitleSyncCue], offset_ms: i64) -> Vec<AutoSyncRetimedCue> {
    target
        .iter()
        .map(|cue| {
            let start = (cue.start_time_ms + offset_ms).max(0);
            let end = (cue.end_time_ms + offset_ms).max(start + 1);
            AutoSyncRetimedCue {
                original_start_time_ms: cue.start_time_ms,
                original_end_time_ms: cue.end_time_ms,
                start_time_ms: start,
                end_time_ms: end,
            }
        })
        .collect()
}

fn score_coarse_range_into(
    reference: &ActivityTimeline,
    target: &ActivityTimeline,
    first_offset: i32,
    scores: &mut [f64],
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<usize>> {
    let mut best_index: Option<usize> = None;
    let mut best_score = f64::NEG_INFINITY;
    for i in 0..scores.len() {
        if (i & 63) == 0 {
            check(cancellation_check)?;
        }
        let Some(score) = score_activity_offset(reference, target, first_offset + i as i32) else { continue };
        scores[i] = score;
        if score > best_score {
            best_score = score;
            best_index = Some(i);
        }
    }
    Ok(best_index)
}

fn find_coarse_tie_range_ms(scores: &[f64], first_offset_bins: i32, best_index: usize, best_score: f64) -> (i64, i64) {
    let max_spread_bins = (ACTIVITY_TIE_MAX_SPREAD_MS / ACTIVITY_COARSE_BIN_MS) as usize;
    let tie_threshold = best_score - ACTIVITY_TIE_SCORE_EPSILON;
    let mut start_idx = best_index;
    // NaN >= x is false, as in Kotlin.
    while start_idx > 0 && best_index - (start_idx - 1) <= max_spread_bins && scores[start_idx - 1] >= tie_threshold {
        start_idx -= 1;
    }
    let mut end_idx = best_index;
    while end_idx + 1 < scores.len() && (end_idx + 1) - best_index <= max_spread_bins && scores[end_idx + 1] >= tie_threshold {
        end_idx += 1;
    }
    (
        (first_offset_bins as i64 + start_idx as i64) * ACTIVITY_COARSE_BIN_MS,
        (first_offset_bins as i64 + end_idx as i64) * ACTIVITY_COARSE_BIN_MS,
    )
}

fn build_delay_only_search_seed_from_scores(
    scores: &[f64],
    first_offset_bins: i32,
    best_index: usize,
    best_score: f64,
) -> DelayOnlySearchSeed {
    let best_intercept_ms = (first_offset_bins as i64 + best_index as i64) * ACTIVITY_COARSE_BIN_MS;
    let distinct_bins = ((DELAY_ONLY_DISTINCT_OFFSET_MS + ACTIVITY_COARSE_BIN_MS - 1) / ACTIVITY_COARSE_BIN_MS) as i64;
    let mut second_score = 0.0;
    let mut has_second = false;
    for (i, &s) in scores.iter().enumerate() {
        if !s.is_nan() && (i as i64 - best_index as i64).abs() >= distinct_bins && (!has_second || s > second_score) {
            second_score = s;
            has_second = true;
        }
    }
    let (tie_start_ms, tie_end_ms) = find_coarse_tie_range_ms(scores, first_offset_bins, best_index, best_score);
    DelayOnlySearchSeed {
        coarse: ActivityCandidate { scale: 1.0, intercept_ms: best_intercept_ms, score: best_score },
        margin: best_score - if has_second { second_score } else { 0.0 },
        fine: Mutex::new(None),
        tie_start_ms,
        tie_end_ms,
    }
}

fn score_or_coverage_activity_offset_segment(
    reference: &ActivityTimeline,
    target: &ActivityTimeline,
    offset_bins: i32,
    segment: i32,
    coverage_only: bool,
) -> Option<f64> {
    let active_span = target.last_active - target.first_active + 1;
    let segment_start = target.first_active + active_span * segment / 3;
    let segment_end =
        if segment == 2 { target.last_active } else { target.first_active + active_span * (segment + 1) / 3 - 1 };
    if segment_end < segment_start {
        return None;
    }
    let visible_target = target.prefix_count(segment_end + 1) - target.prefix_count(segment_start);
    if visible_target <= 0 {
        return None;
    }
    let intersection = count_shifted_activity_intersection(reference, target, offset_bins, segment_start, segment_end);
    let precision = intersection as f64 / visible_target as f64;
    if coverage_only {
        return Some(precision);
    }
    let ref_win_start = (segment_start + offset_bins).max(0);
    let ref_win_end = reference.last_index().min(segment_end + offset_bins);
    if ref_win_end < ref_win_start {
        return None;
    }
    let ref_in_window = reference.prefix_count(ref_win_end + 1) - reference.prefix_count(ref_win_start);
    if ref_in_window <= 0 {
        return None;
    }
    Some(precision * 0.72 + (intersection as f64 / ref_in_window as f64) * 0.28)
}

#[allow(clippy::too_many_arguments)]
fn fine_activity_search(
    reference_fine: &ActivityTimeline,
    target_fine: &ActivityTimeline,
    scale: f64,
    coarse_intercept_ms: i64,
    tie_start_ms: i64,
    tie_end_ms: i64,
    reference_starts: &[i64],
    target_starts: &[i64],
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<ActivityCandidate>> {
    let from_ms = (tie_start_ms - ACTIVITY_FINE_RADIUS_MS).max(coarse_intercept_ms - ACTIVITY_TIE_MAX_SPREAD_MS);
    let to_ms = (tie_end_ms + ACTIVITY_FINE_RADIUS_MS).min(coarse_intercept_ms + ACTIVITY_TIE_MAX_SPREAD_MS);
    let mut scored: Vec<ActivityCandidate> = Vec::new();
    let mut offset_ms = from_ms;
    while offset_ms <= to_ms {
        check(cancellation_check)?;
        let offset_bins = round_to_int(offset_ms as f64 / ACTIVITY_FINE_BIN_MS as f64);
        if let Some(score) = score_activity_offset(reference_fine, target_fine, offset_bins) {
            scored.push(ActivityCandidate { scale, intercept_ms: offset_bins as i64 * ACTIVITY_FINE_BIN_MS, score });
        }
        offset_ms += ACTIVITY_FINE_BIN_MS;
    }
    // The first highest score wins, unless other delays tie with it.
    let mut best_idx: Option<usize> = None;
    for (i, c) in scored.iter().enumerate() {
        if best_idx.map(|b| c.score > scored[b].score).unwrap_or(true) {
            best_idx = Some(i);
        }
    }
    let Some(best_idx) = best_idx else { return Ok(None) };
    let best = scored[best_idx];
    let tied: Vec<usize> =
        (0..scored.len()).filter(|&i| scored[i].score >= best.score - ACTIVITY_TIE_SCORE_EPSILON).collect();
    if tied.len() < 2 {
        return Ok(Some(best));
    }
    let mut chosen = best;
    let mut chosen_agreement = start_agreement(reference_starts, target_starts, scale, best.intercept_ms);
    for i in tied {
        if i == best_idx {
            continue;
        }
        let agreement = start_agreement(reference_starts, target_starts, scale, scored[i].intercept_ms);
        if agreement > chosen_agreement {
            chosen = scored[i];
            chosen_agreement = agreement;
        }
    }
    Ok(Some(chosen))
}

/// How well `target_starts` land on reference starts (within START_AGREEMENT_TOLERANCE_MS).
fn start_agreement(reference_starts: &[i64], target_starts: &[i64], scale: f64, intercept_ms: i64) -> f64 {
    let mut agreement = 0.0;
    let mut low = 0usize;
    let ref_size = reference_starts.len();
    let inv_tolerance = 1.0 / (START_AGREEMENT_TOLERANCE_MS + 1) as f64;
    for &t in target_starts {
        let mapped = round_to_long(t as f64 * scale) + intercept_ms;
        while low < ref_size && reference_starts[low] < mapped {
            low += 1;
        }
        let mut nearest = i64::MAX;
        if low < ref_size {
            nearest = reference_starts[low] - mapped;
        }
        if low > 0 {
            let left_dist = mapped - reference_starts[low - 1];
            if left_dist < nearest {
                nearest = left_dist;
            }
        }
        if nearest <= START_AGREEMENT_TOLERANCE_MS {
            agreement += 1.0 - nearest as f64 * inv_tolerance;
        }
    }
    agreement / target_starts.len() as f64
}

fn build_activity_timeline(cues: &[SubtitleSyncCue], scale: f64, bin_ms: i64) -> Option<ActivityTimeline> {
    let span = |cue: &SubtitleSyncCue| -> (i64, i64) {
        let safe_start = cue.start_time_ms.max(0);
        let safe_end = cue.end_time_ms.max(safe_start + 1).min(safe_start + ACTIVITY_MAX_CUE_DURATION_MS);
        let start = round_to_long(safe_start as f64 * scale).max(0);
        let end = round_to_long(safe_end as f64 * scale).max(start + 1);
        (start, end)
    };
    let mut max_end_ms = 0i64;
    for cue in cues {
        let (_, end) = span(cue);
        if end > ACTIVITY_MAX_TIMELINE_MS {
            return None;
        }
        if end > max_end_ms {
            max_end_ms = end;
        }
    }
    let bin_count = 1i32.max(((max_end_ms + bin_ms) / bin_ms) as i32);
    let word_count = ((bin_count + 63) as u32 >> 6) as usize;
    let mut packed = vec![0i64; word_count];
    let last_bin = bin_count - 1;
    for cue in cues {
        let (start, end) = span(cue);
        let first = ((start / bin_ms) as i32).clamp(0, last_bin);
        let last_exclusive = (((end + bin_ms - 1) / bin_ms) as i32).clamp(first + 1, bin_count.max(first + 1));
        let last_inclusive = last_exclusive - 1;
        let first_word = (first >> 6) as usize;
        let last_word = (last_inclusive >> 6) as usize;
        if first_word == last_word {
            packed[first_word] |= activity_range_mask(first & 63, last_inclusive & 63);
        } else {
            packed[first_word] |= -1i64 << (first & 63);
            for w in packed.iter_mut().take(last_word).skip(first_word + 1) {
                *w = -1;
            }
            packed[last_word] |= activity_range_mask(0, last_inclusive & 63);
        }
    }
    let mut word_prefix = vec![0i32; word_count + 1];
    let mut active_count = 0i32;
    let mut first_active = -1i32;
    let mut last_active = -1i32;
    for w in 0..word_count {
        let word = packed[w];
        if word != 0 {
            if first_active < 0 {
                first_active = ((w as i32) << 6) + word.trailing_zeros() as i32;
            }
            last_active = ((w as i32) << 6) + (63 - word.leading_zeros() as i32);
            active_count += word.count_ones() as i32;
        }
        word_prefix[w + 1] = active_count;
    }
    Some(ActivityTimeline { bin_count, packed, word_prefix, active_count, first_active, last_active })
}

fn word_at(packed: &[i64], index: i64) -> i64 {
    if index >= 0 && (index as usize) < packed.len() {
        packed[index as usize]
    } else {
        0
    }
}

fn count_shifted_activity_intersection(
    reference: &ActivityTimeline,
    target: &ActivityTimeline,
    offset_bins: i32,
    source_start: i32,
    source_end: i32,
) -> i32 {
    let clamped_start = source_start.max(target.first_active).max(reference.first_active - offset_bins);
    let clamped_end = source_end.min(target.last_active).min(reference.last_active - offset_bins);
    if clamped_end < clamped_start {
        return 0;
    }
    let first_word = ((clamped_start as u32) >> 6) as i64;
    let last_word = ((clamped_end as u32) >> 6) as i64;
    let t = &target.packed;
    let r = &reference.packed;
    let word_shift = (offset_bins >> 6) as i64;
    let bit_offset = (offset_bins & 63) as u32;

    if first_word == last_word {
        let aligned = packed_activity_window(r, ((first_word as i32) << 6) + offset_bins);
        let mask = activity_range_mask(clamped_start & 63, clamped_end & 63);
        return (word_at(t, first_word) & aligned & mask).count_ones() as i32;
    }
    let first_mask = -1i64 << (clamped_start & 63);
    let last_mask = activity_range_mask(0, clamped_end & 63);

    if bit_offset == 0 {
        let mut intersection =
            (word_at(t, first_word) & word_at(r, first_word + word_shift) & first_mask).count_ones() as i32;
        let mut w = first_word + 1;
        while w < last_word {
            intersection += (word_at(t, w) & word_at(r, w + word_shift)).count_ones() as i32;
            w += 1;
        }
        intersection += (word_at(t, last_word) & word_at(r, last_word + word_shift) & last_mask).count_ones() as i32;
        return intersection;
    }

    let inv_bit_offset = 64 - bit_offset;
    let mut intersection = (word_at(t, first_word)
        & packed_activity_window(r, ((first_word as i32) << 6) + offset_bins)
        & first_mask)
        .count_ones() as i32;
    let interior_start = first_word + 1;
    if interior_start < last_word {
        let mut r_idx = interior_start + word_shift;
        let mut prev = word_at(r, r_idx) as u64;
        let mut w = interior_start;
        while w < last_word {
            r_idx += 1;
            let next = word_at(r, r_idx) as u64;
            let aligned = ((prev >> bit_offset) | (next << inv_bit_offset)) as i64;
            intersection += (word_at(t, w) & aligned).count_ones() as i32;
            prev = next;
            w += 1;
        }
    }
    intersection += (word_at(t, last_word) & packed_activity_window(r, ((last_word as i32) << 6) + offset_bins) & last_mask)
        .count_ones() as i32;
    intersection
}

fn packed_activity_window(packed: &[i64], start_bit: i32) -> i64 {
    let word_index = (start_bit >> 6) as i64;
    let bit_offset = (start_bit & 63) as u32;
    let low = word_at(packed, word_index) as u64;
    if bit_offset == 0 {
        return low as i64;
    }
    let high = word_at(packed, word_index + 1) as u64;
    ((low >> bit_offset) | (high << (64 - bit_offset))) as i64
}

fn activity_range_mask(first_bit: i32, last_bit: i32) -> i64 {
    let lower = -1i64 << first_bit;
    let upper = if last_bit == 63 { -1i64 } else { (1i64 << (last_bit + 1)).wrapping_sub(1) };
    lower & upper
}

fn score_activity_offset(reference: &ActivityTimeline, target: &ActivityTimeline, offset_bins: i32) -> Option<f64> {
    let source_start = 0.max(-offset_bins);
    let source_end = target.last_index().min(reference.last_index() - offset_bins);
    if source_end < source_start {
        return None;
    }
    let full_target_visible = source_start <= target.first_active && source_end >= target.last_active;
    let visible_target = if full_target_visible {
        target.active_count
    } else {
        target.prefix_count(source_end + 1) - target.prefix_count(source_start)
    };
    if visible_target <= 0 {
        return None;
    }
    let intersection = count_shifted_activity_intersection(reference, target, offset_bins, source_start, source_end);
    let reference_window_start = 0.max(target.first_active + offset_bins);
    let reference_window_end = reference.last_index().min(target.last_active + offset_bins);
    if reference_window_end < reference_window_start {
        return None;
    }
    let reference_in_window = reference.prefix_count(reference_window_end + 1) - reference.prefix_count(reference_window_start);
    if reference_in_window <= 0 {
        return None;
    }
    let precision = intersection as f64 / visible_target as f64;
    let recall = intersection as f64 / reference_in_window as f64;
    let base_score = precision * 0.72 + recall * 0.28;
    if full_target_visible {
        return Some(base_score);
    }
    let visibility = visible_target as f64 / target.active_count as f64;
    Some(base_score * (0.85 + 0.15 * visibility.clamp(0.0, 1.0)))
}

/// Kotlin `coarseOffsetRange` (inclusive bounds).
fn coarse_offset_range(reference: &ActivityTimeline, target: &ActivityTimeline, max_offset_ms: i64) -> (i32, i32) {
    let base_bins = (max_offset_ms / ACTIVITY_COARSE_BIN_MS) as i32;
    let reference_span = reference.last_active - reference.first_active;
    let target_span = target.last_active - target.first_active;
    if target_span as f64 >= reference_span as f64 * PARTIAL_TARGET_SPAN_RATIO {
        return (-base_bins, base_bins);
    }
    (
        (-base_bins).min(reference.first_active - target.first_active - base_bins),
        base_bins.max(reference.last_active - target.last_active + base_bins),
    )
}

fn elapsed_ms(mark: Option<Instant>) -> i64 {
    mark.map(|m| m.elapsed().as_millis() as i64).unwrap_or(0)
}

/// Callers have already passed the activity score and margin gates.
#[allow(clippy::too_many_arguments)]
fn finalize_discovered_result(
    result: AutoSyncTimelineRetimeResult,
    reference_size: usize,
    target_size: usize,
    candidate_scale: f64,
    candidate_intercept_ms: f64,
    candidate_activity_score: f64,
    candidate_activity_margin: f64,
    delay_only: bool,
) -> AutoSyncTimelineRetimeResult {
    let coverage_segments = coverage_segments_passed(&result, target_size);
    let simple_ratio = structural_group_ratio(&result, reference_size, target_size);
    let small_sample = (target_size as i32) < SMALL_SAMPLE_CUE_LIMIT;
    let required_coverage_segments = if small_sample { SMALL_SAMPLE_REQUIRED_COVERAGE_SEGMENTS } else { 3 };

    // A long unmatched target run alone is tolerated when every other gate passes: it is typically
    // localized content the reference lacks (lyrics, credits, sign translations).
    let matched_target_count = target_size as i32 - result.skipped_target_cues;
    let min_matched = MIN_MATCHED_TARGET_CUES.min(target_size as i32);
    let skip_run_only_failure = !result.confident
        && result.longest_target_skip_run > MAX_LONGEST_TARGET_SKIP_RUN
        && matched_target_count >= min_matched
        && result.target_coverage >= MIN_TARGET_COVERAGE
        && result.average_group_cost <= MAX_AVERAGE_GROUP_COST;

    // Symmetric acceptance for targets with substantial extra cues absent from the reference.
    let needs_asymmetric_check = result.target_coverage < DISCOVERED_MIN_TARGET_COVERAGE
        || coverage_segments < required_coverage_segments
        || !result.confident;
    let asymmetric_accepted = needs_asymmetric_check
        && reference_size >= ASYMMETRIC_EXTRA_TARGET_MIN_CUES
        && target_size >= ASYMMETRIC_EXTRA_TARGET_MIN_CUES
        && matched_target_count >= min_matched
        && result.reference_coverage >= ASYMMETRIC_EXTRA_TARGET_MIN_REF_COVERAGE
        && result.target_coverage >= ASYMMETRIC_EXTRA_TARGET_MIN_TARGET_COVERAGE
        && result.average_group_cost <= ASYMMETRIC_EXTRA_TARGET_MAX_AVERAGE_GROUP_COST
        && simple_ratio >= DISCOVERED_MIN_SIMPLE_GROUP_RATIO
        && reference_coverage_segments_passed(&result, reference_size) >= 3;

    let mut reasons: Vec<String> = Vec::new();
    if !skip_run_only_failure && !asymmetric_accepted {
        if let Some(reason) = &result.reject_reason {
            reasons.push(reason.clone());
        }
    }
    if !asymmetric_accepted && coverage_segments < required_coverage_segments {
        reasons.push(format!("coverageSegments={coverage_segments}<{required_coverage_segments}"));
    }
    if !asymmetric_accepted && result.target_coverage < DISCOVERED_MIN_TARGET_COVERAGE {
        reasons.push(format!(
            "targetCoverage={:?}<{:?}",
            round3(result.target_coverage),
            DISCOVERED_MIN_TARGET_COVERAGE
        ));
    }
    if result.average_group_cost > DISCOVERED_MAX_AVERAGE_GROUP_COST {
        reasons.push(format!(
            "avgGroupCost={:?}>{:?}",
            round3(result.average_group_cost),
            DISCOVERED_MAX_AVERAGE_GROUP_COST
        ));
    }
    if simple_ratio < DISCOVERED_MIN_SIMPLE_GROUP_RATIO {
        reasons.push(format!("simpleRatio={:?}<{:?}", round3(simple_ratio), DISCOVERED_MIN_SIMPLE_GROUP_RATIO));
    }
    let mut distinct: Vec<String> = Vec::new();
    for reason in reasons {
        if !distinct.contains(&reason) {
            distinct.push(reason);
        }
    }
    let confirmed = distinct.is_empty();

    AutoSyncTimelineRetimeResult {
        confident: confirmed,
        localized_mismatch_ignored: confirmed && (skip_run_only_failure || asymmetric_accepted),
        reject_reason: if distinct.is_empty() { None } else { Some(distinct.join(",")) },
        alignment_source: if delay_only { "delay-only-validated" } else { "activity-correlation" }.into(),
        alignment_scale: candidate_scale,
        alignment_intercept_ms: candidate_intercept_ms,
        activity_score: candidate_activity_score,
        activity_margin: candidate_activity_margin,
        coverage_segments_passed: if asymmetric_accepted { coverage_segments.max(3) } else { coverage_segments },
        simple_group_ratio: simple_ratio,
        ..result
    }
}

#[allow(clippy::too_many_arguments)]
fn retime_with_seed(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    coarse_scale: f64,
    coarse_intercept_ms: f64,
    reference_estimated_end_starts_ms: &HashSet<i64>,
    skip_cue_materialization: bool,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<AutoSyncTimelineRetimeResult>> {
    let ref_size = reference.len();
    let tgt_size = target.len();
    if ref_size < MIN_CUES || tgt_size < MIN_CUES {
        return Ok(None);
    }
    if !coarse_scale.is_finite() || !(0.85..=1.15).contains(&coarse_scale) {
        return Ok(None);
    }
    if !coarse_intercept_ms.is_finite() {
        return Ok(None);
    }

    let has_estimated_ends = !reference_estimated_end_starts_ms.is_empty();
    let mut reference_starts = vec![0.0f64; ref_size];
    let mut reference_ends = vec![0.0f64; ref_size];
    let mut estimated_end_prefix = vec![0i32; if has_estimated_ends { ref_size + 1 } else { 0 }];
    for (index, cue) in reference.iter().enumerate() {
        if (index & 0xFF) == 0 {
            check(cancellation_check)?;
        }
        reference_starts[index] = cue.start_time_ms as f64;
        reference_ends[index] = cue.end_time_ms as f64;
        if has_estimated_ends {
            estimated_end_prefix[index + 1] = estimated_end_prefix[index]
                + i32::from(reference_estimated_end_starts_ms.contains(&cue.start_time_ms));
        }
    }

    let mut target_starts = vec![0.0f64; tgt_size];
    let mut target_ends = vec![0.0f64; tgt_size];
    for (index, cue) in target.iter().enumerate() {
        if (index & 0xFF) == 0 {
            check(cancellation_check)?;
        }
        target_starts[index] = transform_time_double(cue.start_time_ms, coarse_scale, coarse_intercept_ms);
        target_ends[index] = transform_time_double(cue.end_time_ms, coarse_scale, coarse_intercept_ms);
    }

    let centers = compute_dp_centers(reference, &target_starts, &target_ends);
    let row_count = tgt_size + 1;
    let mut rows = DpRows { starts: vec![0; row_count], ends: vec![0; row_count], offsets: vec![0; row_count] };
    let mut total_cells = 0usize;
    for t in 0..=tgt_size {
        let mut start = if t == 0 { 0 } else { (centers[t] - BAND_RADIUS_CUES).max(0) };
        let end = (ref_size as i64).min(centers[t] + BAND_RADIUS_CUES);
        // Bridge unsubtitled reference blocks without disconnecting the banded DP.
        if t > 0 {
            let jump = centers[t] - centers[t - 1];
            if jump > BAND_RADIUS_CUES && jump <= DP_MAX_GAP_BRIDGE_CUES {
                start = start.min((centers[t - 1] - BAND_RADIUS_CUES).max(0));
            }
        }
        rows.starts[t] = start;
        rows.ends[t] = end;
        rows.offsets[t] = total_cells;
        total_cells += (end - start + 1).max(0) as usize;
    }

    let mut transition_codes = vec![0u8; total_cells];
    let data = DpData {
        reference_starts,
        reference_ends,
        estimated_end_prefix,
        has_estimated_ends,
        target_starts,
        target_ends,
    };
    let Some(best_final_ref) = fill_banded_dp(&data, &rows, &mut transition_codes, cancellation_check)? else {
        return Ok(None);
    };
    let Some(backtracked) = backtrack_dp_groups(best_final_ref, &data, &rows, &transition_codes) else {
        return Ok(None);
    };
    Ok(Some(build_retime_result_from_groups(reference, target, &data, backtracked, skip_cue_materialization)))
}

struct DpData {
    reference_starts: Vec<f64>,
    reference_ends: Vec<f64>,
    estimated_end_prefix: Vec<i32>,
    has_estimated_ends: bool,
    /// Target times after the coarse transform.
    target_starts: Vec<f64>,
    target_ends: Vec<f64>,
}

struct DpRows {
    starts: Vec<i64>,
    ends: Vec<i64>,
    offsets: Vec<usize>,
}

fn compute_dp_centers(reference: &[SubtitleSyncCue], target_starts: &[f64], target_ends: &[f64]) -> Vec<i64> {
    let ref_size = reference.len();
    let tgt_size = target_starts.len();
    let mut centers = vec![0i64; tgt_size + 1];
    let mut center_scan = 0usize;
    for target_index in 0..tgt_size {
        let predicted_start = round_to_long(target_starts[target_index]).max(0);
        while center_scan < ref_size && reference[center_scan].start_time_ms < predicted_start {
            center_scan += 1;
        }
        centers[target_index] = center_scan as i64;
    }
    let predicted_end = round_to_long(target_ends[tgt_size - 1]).max(0);
    centers[tgt_size] = lower_bound_reference(reference, predicted_end) as i64;
    centers
}

/// The state one DP cell shares across its group transitions.
struct DpCell<'a> {
    cost: f64,
    start_error: f64,
    codes: &'a mut [u8],
}

/// `reference` = (end, duration, midpoint, end is estimated), `target` = (end, duration, midpoint),
/// `row` = (row start, row offset), `at` = the reference index the group ends at.
impl DpCell<'_> {
    #[allow(clippy::too_many_arguments)]
    fn relax(
        &mut self,
        costs: &mut [f64],
        reference: (f64, f64, f64, bool),
        target: (f64, f64, f64),
        row: (i64, usize),
        code: u8,
        complexity_cost: f64,
        at: i64,
    ) -> bool {
        let index = (at - row.0) as usize;
        let current_best = costs[index];
        let min_start_term = self.start_error * if reference.3 { 0.58 } else { 0.34 };
        if self.cost + min_start_term + complexity_cost + 1e-9 >= current_best {
            return false;
        }
        let group_cost = compute_group_cost(self.start_error, reference, target);
        if group_cost > MAX_GROUP_COST {
            return false;
        }
        let candidate = self.cost + group_cost + complexity_cost;
        if candidate + 1e-9 < current_best {
            costs[index] = candidate;
            self.codes[row.1 + index] = code;
            return true;
        }
        false
    }
}

/// Returns the best final reference index, or `None` when no path reaches the last row.
fn fill_banded_dp(
    data: &DpData,
    rows: &DpRows,
    codes: &mut [u8],
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<i64>> {
    let ref_size = data.reference_starts.len() as i64;
    let tgt_size = data.target_starts.len();
    let band_width = (BAND_RADIUS_CUES * 2 + 1) as usize;
    let row_alloc_width = |row: usize| -> usize {
        if row <= tgt_size {
            band_width.max((rows.ends[row] - rows.starts[row] + 1).max(0) as usize)
        } else {
            band_width
        }
    };
    let mut costs0 = vec![f64::INFINITY; row_alloc_width(0)];
    let mut costs1 = vec![f64::INFINITY; row_alloc_width(1)];
    let mut costs2 = vec![f64::INFINITY; row_alloc_width(2)];
    let mut costs3 = vec![f64::INFINITY; row_alloc_width(3)];
    let mut min_reach0: i64 = 0;
    let mut min_reach1 = i64::MAX;
    let mut min_reach2 = i64::MAX;
    let mut min_reach3 = i64::MAX;

    costs0[0] = 0.0;
    codes[0] = DP_CODE_START;

    for t in 0..=tgt_size {
        if (t & 15) == 0 {
            check(cancellation_check)?;
        }
        let cur_start = rows.starts[t];
        let cur_end = rows.ends[t];
        let cur_off = rows.offsets[t];
        let mut r = min_reach0;

        if r <= cur_end {
            let has_t1 = t < tgt_size;
            let has_t2 = t + 1 < tgt_size;
            let has_t3 = t + 2 < tgt_size;
            let row = |has: bool, i: usize| -> (i64, i64, usize) {
                if has {
                    (rows.starts[i], rows.ends[i], rows.offsets[i])
                } else {
                    (0, -1, 0)
                }
            };
            let (s1, e1, o1) = row(has_t1, t + 1);
            let (s2, e2, o2) = row(has_t2, t + 2);
            let (s3, e3, o3) = row(has_t3, t + 3);

            let tgt_start = if has_t1 { data.target_starts[t] } else { 0.0 };
            let span = |has: bool, i: usize| -> (f64, f64, f64) {
                if has {
                    let end = data.target_ends[i];
                    (end, (end - tgt_start).max(1.0), (tgt_start + end) * 0.5)
                } else {
                    (0.0, 1.0, 0.0)
                }
            };
            let tgt1 = span(has_t1, t);
            let tgt2 = span(has_t2, t + 1);
            let tgt3 = span(has_t3, t + 2);

            while r <= cur_end {
                let cell_cost = costs0[(r - cur_start) as usize];
                if cell_cost != f64::INFINITY {
                    if r < cur_end {
                        let next = (r + 1 - cur_start) as usize;
                        let cand = cell_cost + SKIP_REFERENCE_COST;
                        if cand + 1e-9 < costs0[next] {
                            costs0[next] = cand;
                            codes[cur_off + next] = DP_CODE_SKIP_REF;
                        }
                    }

                    if has_t1 && r >= s1 && r <= e1 {
                        let next = (r - s1) as usize;
                        let cand = cell_cost + SKIP_TARGET_COST;
                        if cand + 1e-9 < costs1[next] {
                            costs1[next] = cand;
                            codes[o1 + next] = DP_CODE_SKIP_TGT;
                            if r < min_reach1 {
                                min_reach1 = r;
                            }
                        }
                    }

                    if has_t1 && r < ref_size {
                        let ri = r as usize;
                        let ref_start = data.reference_starts[ri];
                        let start_error = (ref_start - tgt_start).abs() * INV_START_END_TOLERANCE_MS;
                        if start_error * 0.34 <= MAX_GROUP_COST {
                            let est_base = if data.has_estimated_ends { data.estimated_end_prefix[ri] } else { 0 };
                            let reference_group = |last: usize, after: i64| -> (f64, f64, f64, bool) {
                                let end = data.reference_ends[last];
                                let est = data.has_estimated_ends
                                    && data.estimated_end_prefix[after as usize] != est_base;
                                (end, (end - ref_start).max(1.0), (ref_start + end) * 0.5, est)
                            };
                            let mut cell = DpCell { cost: cell_cost, start_error, codes: &mut *codes };

                            let r1 = r + 1;
                            let in11 = r1 >= s1 && r1 <= e1;
                            let in12 = has_t2 && r1 >= s2 && r1 <= e2;
                            let in13 = has_t3 && r1 >= s3 && r1 <= e3;
                            if in11 || in12 || in13 {
                                let g = reference_group(ri, r1);
                                if in11
                                    && cell.relax(&mut costs1, g, tgt1, (s1, o1), DP_CODE_GROUP_1_1, 0.0, r1)
                                    && r1 < min_reach1
                                {
                                    min_reach1 = r1;
                                }
                                if in12
                                    && cell.relax(
                                        &mut costs2, g, tgt2, (s2, o2), DP_CODE_GROUP_1_2, GROUP_COMPLEXITY_COST, r1,
                                    )
                                    && r1 < min_reach2
                                {
                                    min_reach2 = r1;
                                }
                                if in13
                                    && cell.relax(
                                        &mut costs3, g, tgt3, (s3, o3), DP_CODE_GROUP_1_3, GROUP_COMPLEXITY_COST * 2.0,
                                        r1,
                                    )
                                    && r1 < min_reach3
                                {
                                    min_reach3 = r1;
                                }
                            }

                            let r2 = r + 2;
                            if r2 <= ref_size {
                                let in21 = r2 >= s1 && r2 <= e1;
                                let in22 = has_t2 && r2 >= s2 && r2 <= e2;
                                if in21 || in22 {
                                    let g = reference_group(ri + 1, r2);
                                    if in21
                                        && cell.relax(
                                            &mut costs1, g, tgt1, (s1, o1), DP_CODE_GROUP_2_1, GROUP_COMPLEXITY_COST,
                                            r2,
                                        )
                                        && r2 < min_reach1
                                    {
                                        min_reach1 = r2;
                                    }
                                    if in22
                                        && cell.relax(
                                            &mut costs2, g, tgt2, (s2, o2), DP_CODE_GROUP_2_2,
                                            GROUP_COMPLEXITY_COST * 2.0, r2,
                                        )
                                        && r2 < min_reach2
                                    {
                                        min_reach2 = r2;
                                    }
                                }
                            }

                            let r3 = r + 3;
                            if r3 <= ref_size && r3 >= s1 && r3 <= e1 {
                                let g = reference_group(ri + 2, r3);
                                if cell.relax(
                                    &mut costs1, g, tgt1, (s1, o1), DP_CODE_GROUP_3_1, GROUP_COMPLEXITY_COST * 2.0, r3,
                                ) && r3 < min_reach1
                                {
                                    min_reach1 = r3;
                                }
                            }
                        }
                    }
                }
                r += 1;
            }
        }

        if t < tgt_size {
            let next_row_width = row_alloc_width(t + 4);
            let mut recycled = std::mem::take(&mut costs0);
            recycled.clear();
            recycled.resize(next_row_width, f64::INFINITY);
            costs0 = std::mem::take(&mut costs1);
            costs1 = std::mem::take(&mut costs2);
            costs2 = std::mem::take(&mut costs3);
            costs3 = recycled;
            min_reach0 = min_reach1;
            min_reach1 = min_reach2;
            min_reach2 = min_reach3;
            min_reach3 = i64::MAX;
        }
    }

    let final_start = rows.starts[tgt_size];
    let final_end = rows.ends[tgt_size];
    let mut best_final_ref = None;
    let mut best_final_cost = f64::INFINITY;
    for ref_idx in final_start..=final_end {
        let cost = costs0[(ref_idx - final_start) as usize];
        if cost < best_final_cost {
            best_final_cost = cost;
            best_final_ref = Some(ref_idx);
        }
    }
    Ok(best_final_ref)
}

fn compute_group_cost(start_error: f64, reference: (f64, f64, f64, bool), target: (f64, f64, f64)) -> f64 {
    let (ref_end, ref_dur, ref_mid, estimated) = reference;
    let (tgt_end, tgt_dur, tgt_mid) = target;
    let end_error = (ref_end - tgt_end).abs() * INV_START_END_TOLERANCE_MS;
    let midpoint_error = (ref_mid - tgt_mid).abs() * INV_MIDPOINT_TOLERANCE_MS;
    let duration_error = (ref_dur - tgt_dur).abs() * INV_DURATION_TOLERANCE_MS;
    if estimated {
        start_error * 0.58 + end_error * 0.16 + midpoint_error * 0.16 + duration_error * 0.10
    } else {
        start_error * 0.34 + end_error * 0.34 + midpoint_error * 0.18 + duration_error * 0.14
    }
}

struct BacktrackedGroups {
    groups: Vec<AutoSyncCueGroup>,
    group_cost_sum: f64,
    one_to_one: i32,
    one_to_two: i32,
    two_to_one: i32,
    one_to_three: i32,
    three_to_one: i32,
    two_to_two: i32,
}

fn backtrack_dp_groups(best_final_ref: i64, data: &DpData, rows: &DpRows, codes: &[u8]) -> Option<BacktrackedGroups> {
    let tgt_size = data.target_starts.len() as i64;
    let mut out = BacktrackedGroups {
        groups: Vec::with_capacity(tgt_size as usize),
        group_cost_sum: 0.0,
        one_to_one: 0,
        one_to_two: 0,
        two_to_one: 0,
        one_to_three: 0,
        three_to_one: 0,
        two_to_two: 0,
    };
    let mut bt_ref = best_final_ref;
    let mut bt_tgt = tgt_size;
    while bt_ref != 0 || bt_tgt != 0 {
        if bt_tgt < 0 || bt_tgt > tgt_size {
            return None;
        }
        let rs = rows.starts[bt_tgt as usize];
        let re = rows.ends[bt_tgt as usize];
        if bt_ref < rs || bt_ref > re {
            return None;
        }
        match codes[rows.offsets[bt_tgt as usize] + (bt_ref - rs) as usize] {
            DP_CODE_SKIP_REF => bt_ref -= 1,
            DP_CODE_SKIP_TGT => bt_tgt -= 1,
            code => {
                let (rc, tc, counter): (i64, i64, &mut i32) = match code {
                    DP_CODE_GROUP_1_1 => (1, 1, &mut out.one_to_one),
                    DP_CODE_GROUP_1_2 => (1, 2, &mut out.one_to_two),
                    DP_CODE_GROUP_2_1 => (2, 1, &mut out.two_to_one),
                    DP_CODE_GROUP_1_3 => (1, 3, &mut out.one_to_three),
                    DP_CODE_GROUP_3_1 => (3, 1, &mut out.three_to_one),
                    DP_CODE_GROUP_2_2 => (2, 2, &mut out.two_to_two),
                    _ => return None,
                };
                *counter += 1;
                let prev_r = bt_ref - rc;
                let prev_t = bt_tgt - tc;
                if prev_r < 0 || prev_t < 0 {
                    return None;
                }
                let gc = group_cost(data, prev_r as usize, rc as usize, prev_t as usize, tc as usize);
                out.group_cost_sum += gc;
                out.groups.push(AutoSyncCueGroup {
                    reference_start_index: prev_r as i32,
                    reference_count: rc as i32,
                    target_start_index: prev_t as i32,
                    target_count: tc as i32,
                    cost: gc,
                });
                bt_ref = prev_r;
                bt_tgt = prev_t;
            }
        }
    }
    if out.groups.is_empty() {
        return None;
    }
    out.groups.reverse();
    Some(out)
}

fn group_cost(data: &DpData, ref_index: usize, ref_count: usize, tgt_index: usize, tgt_count: usize) -> f64 {
    let reference_start = data.reference_starts[ref_index];
    let reference_end = data.reference_ends[ref_index + ref_count - 1];
    let target_start = data.target_starts[tgt_index];
    let target_end = data.target_ends[tgt_index + tgt_count - 1];
    let reference_duration = (reference_end - reference_start).max(1.0);
    let target_duration = (target_end - target_start).max(1.0);
    let start_error = (reference_start - target_start).abs() * INV_START_END_TOLERANCE_MS;
    let estimated = data.has_estimated_ends
        && data.estimated_end_prefix[ref_index + ref_count] != data.estimated_end_prefix[ref_index];
    compute_group_cost(
        start_error,
        (reference_end, reference_duration, (reference_start + reference_end) * 0.5, estimated),
        (target_end, target_duration, (target_start + target_end) * 0.5),
    )
}

fn build_retime_result_from_groups(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    data: &DpData,
    backtracked: BacktrackedGroups,
    skip_cue_materialization: bool,
) -> AutoSyncTimelineRetimeResult {
    let ref_size = reference.len();
    let tgt_size = target.len();
    let groups = backtracked.groups;
    let mut matched_target = vec![false; tgt_size];
    let mut matched_target_count = 0i32;
    let matched_reference_count: i32 = groups.iter().map(|g| g.reference_count).sum();
    for group in &groups {
        for index in group.target_start_index..group.target_start_index + group.target_count {
            if !matched_target[index as usize] {
                matched_target[index as usize] = true;
                matched_target_count += 1;
            }
        }
    }

    let retimed: Vec<AutoSyncRetimedCue> = if skip_cue_materialization {
        Vec::new()
    } else {
        let mut out: Vec<AutoSyncRetimedCue> = target
            .iter()
            .enumerate()
            .map(|(index, cue)| {
                let start = round_to_long(data.target_starts[index]).max(0);
                let end = round_to_long(data.target_ends[index]).max(start + 1);
                AutoSyncRetimedCue {
                    original_start_time_ms: cue.start_time_ms,
                    original_end_time_ms: cue.end_time_ms,
                    start_time_ms: start,
                    end_time_ms: end,
                }
            })
            .collect();
        // Target ranges of groups are disjoint, so every shift can be read before any is applied.
        let raw_shifts: Vec<i64> = groups
            .iter()
            .map(|g| {
                reference[g.reference_start_index as usize].start_time_ms
                    - out[g.target_start_index as usize].start_time_ms
            })
            .collect();
        let group_shifts = reject_local_shift_outliers(&raw_shifts);
        for (group, shift) in groups.iter().zip(group_shifts) {
            transplant_group_timing(group, &mut out, shift);
        }
        // Keep output monotonic even when malformed source cues overlap backwards.
        let mut previous_start = i64::MIN;
        for cue in out.iter_mut() {
            let start = cue.start_time_ms.max(previous_start);
            let end = cue.end_time_ms.max(start + 1);
            cue.start_time_ms = start;
            cue.end_time_ms = end;
            previous_start = start;
        }
        // Preserve pre-existing overlaps, but never create new overlaps between sequential cues.
        for index in 0..out.len().saturating_sub(1) {
            if target[index].end_time_ms > target[index + 1].start_time_ms {
                continue;
            }
            let next_start = out[index + 1].start_time_ms;
            if out[index].end_time_ms > next_start && next_start > out[index].start_time_ms {
                out[index].end_time_ms = next_start;
            }
        }
        out
    };

    let target_coverage = matched_target_count as f64 / tgt_size as f64;
    let reference_coverage = matched_reference_count as f64 / ref_size as f64;
    let skipped_target = tgt_size as i32 - matched_target_count;
    let skipped_reference = ref_size as i32 - matched_reference_count;
    let longest_target_skip_run = longest_false_run(&matched_target);
    let average_group_cost = backtracked.group_cost_sum / groups.len() as f64;

    // Offset each matched group still needs after the seed transform.
    let mut residuals: Vec<f64> = groups
        .iter()
        .map(|g| {
            (data.reference_starts[g.reference_start_index as usize]
                - data.target_starts[g.target_start_index as usize])
                .abs()
        })
        .collect();
    residuals.sort_by(f64::total_cmp);
    let median_group_residual_ms = residuals[residuals.len() / 2];

    let min_matched_target = MIN_MATCHED_TARGET_CUES.min(tgt_size as i32);
    let mut reasons: Vec<String> = Vec::new();
    if matched_target_count < min_matched_target {
        reasons.push(format!("matchedTarget={matched_target_count}<{min_matched_target}"));
    }
    if target_coverage < MIN_TARGET_COVERAGE {
        reasons.push(format!("targetCoverage={:?}<{:?}", round3(target_coverage), MIN_TARGET_COVERAGE));
    }
    if average_group_cost > MAX_AVERAGE_GROUP_COST {
        reasons.push(format!("avgGroupCost={:?}>{:?}", round3(average_group_cost), MAX_AVERAGE_GROUP_COST));
    }
    if longest_target_skip_run > MAX_LONGEST_TARGET_SKIP_RUN {
        reasons.push(format!("targetSkipRun={longest_target_skip_run}>{MAX_LONGEST_TARGET_SKIP_RUN}"));
    }
    let confident = reasons.is_empty();

    AutoSyncTimelineRetimeResult {
        cues: retimed,
        groups,
        target_coverage,
        reference_coverage,
        skipped_target_cues: skipped_target,
        skipped_reference_cues: skipped_reference,
        longest_target_skip_run,
        average_group_cost,
        one_to_one_groups: backtracked.one_to_one,
        one_to_two_groups: backtracked.one_to_two,
        two_to_one_groups: backtracked.two_to_one,
        one_to_three_groups: backtracked.one_to_three,
        three_to_one_groups: backtracked.three_to_one,
        two_to_two_groups: backtracked.two_to_two,
        confident,
        alignment_source: "provided".into(),
        alignment_scale: 1.0,
        alignment_intercept_ms: 0.0,
        activity_score: 0.0,
        activity_margin: 0.0,
        coverage_segments_passed: 0,
        simple_group_ratio: 0.0,
        localized_mismatch_ignored: false,
        median_group_residual_ms,
        reject_reason: if reasons.is_empty() { None } else { Some(reasons.join(",")) },
    }
}

fn with_validated_delay_only_cues(
    result: AutoSyncTimelineRetimeResult,
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    offset_ms: f64,
) -> AutoSyncTimelineRetimeResult {
    // Callers pass structural DP results, which always have at least one group.
    let mut residuals: Vec<f64> = result
        .groups
        .iter()
        .map(|g| {
            (reference[g.reference_start_index as usize].start_time_ms as f64
                - (target[g.target_start_index as usize].start_time_ms as f64 + offset_ms))
                .abs()
        })
        .collect();
    residuals.sort_by(f64::total_cmp);
    let refined_residual = residuals.get(residuals.len() / 2).copied().unwrap_or(0.0);
    AutoSyncTimelineRetimeResult {
        cues: build_uniform_delay_cues(target, round_to_long(offset_ms)),
        alignment_intercept_ms: offset_ms,
        median_group_residual_ms: refined_residual,
        ..result
    }
}

/// Median of a non-empty slice (sorts it).
fn median_of_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let count = values.len();
    if count & 1 == 1 {
        values[count / 2]
    } else {
        (values[count / 2 - 1] + values[count / 2]) * 0.5
    }
}

fn median_of_i64(values: &mut [i64]) -> f64 {
    values.sort_unstable();
    let count = values.len();
    if count & 1 == 1 {
        values[count / 2] as f64
    } else {
        (values[count / 2 - 1] + values[count / 2]) as f64 * 0.5
    }
}

/// Snaps a validated delay-only offset from the 100 ms bin grid to the exact median matched
/// cue-start offset.
fn refine_validated_delay_offset(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    groups: &[AutoSyncCueGroup],
    current_offset_ms: f64,
) -> f64 {
    if groups.len() < DELAY_REFINEMENT_MIN_GROUPS {
        return current_offset_ms;
    }
    let one_to_one = |g: &AutoSyncCueGroup| g.reference_count == 1 && g.target_count == 1;
    let use_only_one_to_one = groups.iter().filter(|g| one_to_one(g)).count() >= DELAY_REFINEMENT_MIN_GROUPS;
    let mut diffs: Vec<f64> = groups
        .iter()
        .filter(|g| !use_only_one_to_one || one_to_one(g))
        .map(|g| {
            (reference[g.reference_start_index as usize].start_time_ms
                - target[g.target_start_index as usize].start_time_ms) as f64
        })
        .collect();
    let median = median_of_f64(&mut diffs);
    if median.is_finite() && (median - current_offset_ms).abs() <= DELAY_REFINEMENT_MAX_DELTA_MS {
        median
    } else {
        current_offset_ms
    }
}

/// Robust outer-tertile paired slope and median intercept estimator from matched DP groups.
fn estimate_refined_affine_transform(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    groups: &[AutoSyncCueGroup],
) -> Option<(f64, f64)> {
    let one_to_one: Vec<&AutoSyncCueGroup> =
        groups.iter().filter(|g| g.reference_count == 1 && g.target_count == 1).collect();
    let selected: Vec<&AutoSyncCueGroup> =
        if one_to_one.len() >= 24 { one_to_one } else { groups.iter().collect() };
    let n = selected.len();
    if n < 18 {
        return None;
    }
    let third = n / 3;
    let ref_start = |g: &AutoSyncCueGroup| reference[g.reference_start_index as usize].start_time_ms;
    let tgt_start = |g: &AutoSyncCueGroup| target[g.target_start_index as usize].start_time_ms;
    let mut slopes: Vec<f64> = Vec::with_capacity(third);
    for k in 0..third {
        let low = selected[k];
        let high = selected[n - third + k];
        let dt = (tgt_start(high) - tgt_start(low)) as f64;
        if dt < 60_000.0 {
            continue;
        }
        let slope = (ref_start(high) - ref_start(low)) as f64 / dt;
        if slope.is_finite() && (ACTIVITY_MIN_SCALE..=ACTIVITY_MAX_SCALE).contains(&slope) {
            slopes.push(slope);
        }
    }
    if slopes.len() < 6 {
        return None;
    }
    let refined_scale = median_of_f64(&mut slopes);
    let mut intercepts: Vec<f64> =
        selected.iter().map(|g| ref_start(g) as f64 - tgt_start(g) as f64 * refined_scale).collect();
    let refined_intercept = median_of_f64(&mut intercepts);
    (refined_scale.is_finite() && refined_intercept.is_finite()).then_some((refined_scale, refined_intercept))
}

fn can_try_wide_offset_fallback(reference_coarse: &ActivityTimeline, target_coarse: &ActivityTimeline) -> bool {
    let reference_span = reference_coarse.last_active - reference_coarse.first_active;
    let target_span = target_coarse.last_active - target_coarse.first_active;
    // Skip if already widened for a partial target (CD1/CD2).
    if (target_span as f64) < reference_span as f64 * PARTIAL_TARGET_SPAN_RATIO {
        return false;
    }
    reference_span as i64 * ACTIVITY_COARSE_BIN_MS >= ACTIVITY_WIDE_MAX_OFFSET_MS
}

/// Fast stride-2 probe over only the outer +-180s..+-600s wings across three representative scales.
fn has_wide_outer_wing_candidate(
    reference_coarse: &ActivityTimeline,
    target_activity: &PreparedActivity,
    target: &[SubtitleSyncCue],
    required_score: f64,
    inner_best_score: f64,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<bool> {
    let inner_bins = (ACTIVITY_MAX_OFFSET_MS / ACTIVITY_COARSE_BIN_MS) as i32;
    let outer_bins = (ACTIVITY_WIDE_MAX_OFFSET_MS / ACTIVITY_COARSE_BIN_MS) as i32;
    let trigger_score = (required_score - 0.05).max(inner_best_score + ACTIVITY_MIN_MARGIN);
    for scale in [1.0, 25.0 / 23.976, 23.976 / 25.0] {
        check(cancellation_check)?;
        let Some(target_coarse) = target_activity.scaled_coarse(scale, target) else { continue };
        let hit = |offset: i32| {
            score_activity_offset(reference_coarse, &target_coarse, offset).is_some_and(|s| s >= trigger_score)
        };
        let mut offset = -outer_bins;
        while offset < -inner_bins {
            if hit(offset) {
                return Ok(true);
            }
            offset += 2;
        }
        offset = inner_bins + 2;
        while offset <= outer_bins {
            if hit(offset) {
                return Ok(true);
            }
            offset += 2;
        }
    }
    Ok(false)
}

fn can_try_sparse_target(reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]) -> bool {
    target.len() >= SPARSE_TARGET_MIN_CUES && reference.len() >= target.len() * SPARSE_TARGET_MIN_REF_RATIO
}

struct SparsePeakCandidate {
    scale: f64,
    offset_ms: f64,
    score: f64,
    match_ratio: f64,
    activity_coverage: f64,
    matched_count: usize,
    median_abs_residual_ms: f64,
    segments_passed: i32,
    longest_skip_run: i32,
}

/// Conservative fallback for sparse external subtitles (such as forced tracks) aligned directly
/// against a much denser full-dialogue embedded reference.
fn find_sparse_target_alignment(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    reference_activity: &PreparedActivity,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<AutoSyncTimelineRetimeResult>> {
    let starts = &reference_activity.starts;
    if let Some(found) =
        search_sparse_target_at_max_offset(reference, target, starts, ACTIVITY_MAX_OFFSET_MS, cancellation_check)?
    {
        return Ok(Some(found));
    }
    let ref_span_ms = (reference[reference.len() - 1].start_time_ms - reference[0].start_time_ms).max(0);
    if ref_span_ms < ACTIVITY_WIDE_MAX_OFFSET_MS {
        return Ok(None);
    }
    search_sparse_target_at_max_offset(reference, target, starts, ACTIVITY_WIDE_MAX_OFFSET_MS, cancellation_check)
}

fn search_sparse_target_at_max_offset(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    ref_starts: &[i64],
    max_offset_ms: i64,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<AutoSyncTimelineRetimeResult>> {
    let ref_size = ref_starts.len().min(reference.len());
    let ref_starts = &ref_starts[..ref_size];
    let tgt_size = target.len();

    let bin_ms = SPARSE_TARGET_BIN_MS;
    let half_bins = max_offset_ms / bin_ms;
    let bin_count = (half_bins * 2 + 1) as usize;
    let distinct_bins = (SPARSE_TARGET_DISTINCT_OFFSET_MS + bin_ms - 1) / bin_ms;
    let mut votes = vec![0i32; bin_count];
    let mut scaled_starts = vec![0i64; tgt_size];
    const PEAKS: usize = 8;
    let mut candidates: Vec<SparsePeakCandidate> = Vec::new();

    for scale in SPARSE_TARGET_SCALES {
        check(cancellation_check)?;
        votes.fill(0);
        for t in 0..tgt_size {
            let ts = if scale == 1.0 {
                target[t].start_time_ms
            } else {
                round_to_long(target[t].start_time_ms as f64 * scale)
            };
            scaled_starts[t] = ts;
            let mut r = lower_bound_long(ref_starts, ts - max_offset_ms);
            let mut last_bin = usize::MAX;
            while r < ref_size && ref_starts[r] <= ts + max_offset_ms {
                let bin = ((ref_starts[r] - ts + max_offset_ms) / bin_ms).clamp(0, bin_count as i64 - 1) as usize;
                if bin != last_bin {
                    votes[bin] += 1;
                    last_bin = bin;
                }
                r += 1;
            }
        }
        let mut peak_bins: Vec<usize> = Vec::with_capacity(PEAKS);
        while peak_bins.len() < PEAKS {
            let mut best_bin = None;
            let mut best_sum = 3;
            for b in 0..bin_count {
                let sum = votes[b]
                    + if b > 0 { votes[b - 1] } else { 0 }
                    + if b + 1 < bin_count { votes[b + 1] } else { 0 };
                if sum <= best_sum {
                    continue;
                }
                if !peak_bins.iter().any(|&p| (b as i64 - p as i64).abs() < distinct_bins) {
                    best_sum = sum;
                    best_bin = Some(b);
                }
            }
            let Some(best_bin) = best_bin else { break };
            peak_bins.push(best_bin);
        }
        for &peak in &peak_bins {
            if let Some(c) = evaluate_sparse_peak_candidate(
                reference,
                target,
                ref_starts,
                &scaled_starts,
                scale,
                (peak as i64 - half_bins) * bin_ms,
            ) {
                candidates.push(c);
            }
        }
    }

    // The first highest score wins (Kotlin maxByOrNull).
    let mut best_index: Option<usize> = None;
    for (i, c) in candidates.iter().enumerate() {
        if best_index.map(|b| c.score > candidates[b].score).unwrap_or(true) {
            best_index = Some(i);
        }
    }
    let Some(best_index) = best_index else { return Ok(None) };
    let best = &candidates[best_index];
    let target_end_ms = target.iter().map(|c| c.end_time_ms).max().unwrap_or(0) as f64;
    let best_end_pos = target_end_ms * best.scale + best.offset_ms;
    let mut second_score = 0.0;
    for (i, other) in candidates.iter().enumerate() {
        if i == best_index {
            continue;
        }
        let diff = (best.offset_ms - other.offset_ms)
            .abs()
            .max((best_end_pos - (target_end_ms * other.scale + other.offset_ms)).abs());
        if diff >= SPARSE_TARGET_DISTINCT_OFFSET_MS as f64 && other.score > second_score {
            second_score = other.score;
        }
    }
    let margin = best.score - second_score;
    let is_small = tgt_size < SPARSE_TARGET_SMALL_LIMIT;
    let required_segments = if tgt_size < 12 { 2 } else { 3 };
    let pick = |small: f64, normal: f64| if is_small { small } else { normal };
    if best.matched_count < SPARSE_TARGET_MIN_CUES
        || best.match_ratio < pick(SPARSE_TARGET_SMALL_MIN_MATCH_RATIO, SPARSE_TARGET_MIN_MATCH_RATIO)
        || best.activity_coverage
            < pick(SPARSE_TARGET_SMALL_MIN_ACTIVITY_COVERAGE, SPARSE_TARGET_MIN_ACTIVITY_COVERAGE)
        || margin < pick(SPARSE_TARGET_SMALL_MIN_MARGIN, SPARSE_TARGET_MIN_MARGIN)
        || best.median_abs_residual_ms
            > pick(SPARSE_TARGET_SMALL_MAX_MEDIAN_RESIDUAL_MS, SPARSE_TARGET_MAX_MEDIAN_RESIDUAL_MS)
        || best.segments_passed < required_segments
    {
        return Ok(None);
    }

    let retimed = if best.scale == 1.0 {
        build_uniform_delay_cues(target, round_to_long(best.offset_ms))
    } else {
        target
            .iter()
            .map(|cue| {
                let start = transform_time(cue.start_time_ms, best.scale, best.offset_ms);
                let end = transform_time(cue.end_time_ms, best.scale, best.offset_ms).max(start + 1);
                AutoSyncRetimedCue {
                    original_start_time_ms: cue.start_time_ms,
                    original_end_time_ms: cue.end_time_ms,
                    start_time_ms: start,
                    end_time_ms: end,
                }
            })
            .collect()
    };
    let matched = best.matched_count as i32;
    Ok(Some(AutoSyncTimelineRetimeResult {
        cues: retimed,
        groups: Vec::new(),
        target_coverage: best.match_ratio,
        reference_coverage: best.matched_count as f64 / ref_size as f64,
        skipped_target_cues: tgt_size as i32 - matched,
        skipped_reference_cues: ref_size as i32 - matched,
        longest_target_skip_run: best.longest_skip_run,
        average_group_cost: best.median_abs_residual_ms / START_END_TOLERANCE_MS,
        one_to_one_groups: matched,
        one_to_two_groups: 0,
        two_to_one_groups: 0,
        one_to_three_groups: 0,
        three_to_one_groups: 0,
        two_to_two_groups: 0,
        confident: true,
        alignment_source: if best.scale == 1.0 { "sparse-target-delay" } else { "sparse-target-affine" }.into(),
        alignment_scale: best.scale,
        alignment_intercept_ms: best.offset_ms,
        activity_score: best.score,
        activity_margin: margin,
        coverage_segments_passed: best.segments_passed,
        simple_group_ratio: 1.0,
        localized_mismatch_ignored: false,
        median_group_residual_ms: best.median_abs_residual_ms,
        reject_reason: None,
    }))
}

fn nearest_ref_index(ref_starts: &[i64], expected: i64, min_exclusive: i64, max_dist: i64) -> Option<usize> {
    let ins = lower_bound_long(ref_starts, expected);
    let mut best_idx = None;
    let mut best_dist = max_dist + 1;
    if ins < ref_starts.len() && ins as i64 > min_exclusive {
        let d = (ref_starts[ins] - expected).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = Some(ins);
        }
    }
    if ins > 0 && ins as i64 - 1 > min_exclusive {
        let d = (ref_starts[ins - 1] - expected).abs();
        if d < best_dist {
            best_idx = Some(ins - 1);
        }
    }
    best_idx
}

fn evaluate_sparse_peak_candidate(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    ref_starts: &[i64],
    scaled_starts: &[i64],
    scale: f64,
    approx_offset_ms: i64,
) -> Option<SparsePeakCandidate> {
    let ref_size = ref_starts.len();
    let tgt_size = scaled_starts.len();
    let mut coarse_diffs: Vec<i64> = Vec::with_capacity(tgt_size);
    for &start in scaled_starts {
        if let Some(idx) = nearest_ref_index(ref_starts, start + approx_offset_ms, -1, 1_000) {
            coarse_diffs.push(ref_starts[idx] - start);
        }
    }
    if coarse_diffs.len() < 4 {
        return None;
    }
    let refined_offset_ms = median_of_i64(&mut coarse_diffs);
    let rounded_offset_ms = round_to_long(refined_offset_ms);

    let mut matched = vec![false; tgt_size];
    let mut abs_residuals: Vec<f64> = Vec::with_capacity(tgt_size);
    let mut signed_offsets = vec![0.0f64; tgt_size];
    let mut last_ref_idx = -1i64;
    for t in 0..tgt_size {
        let chosen = nearest_ref_index(
            ref_starts,
            scaled_starts[t] + rounded_offset_ms,
            last_ref_idx,
            SPARSE_TARGET_MATCH_TOLERANCE_MS,
        );
        if let Some(idx) = chosen {
            last_ref_idx = idx as i64;
            matched[t] = true;
            let signed = (ref_starts[idx] - scaled_starts[t]) as f64;
            signed_offsets[t] = signed;
            abs_residuals.push((signed - refined_offset_ms).abs());
        }
    }
    let matched_count = abs_residuals.len();
    if matched_count == 0 {
        return None;
    }
    let median_abs_residual_ms = median_of_f64(&mut abs_residuals);

    let mut total_target_dur = 0i64;
    let mut overlapped_dur = 0i64;
    for t in 0..tgt_size {
        let ts = scaled_starts[t] + rounded_offset_ms;
        let te_raw = if scale == 1.0 {
            target[t].end_time_ms + rounded_offset_ms
        } else {
            round_to_long(target[t].end_time_ms as f64 * scale) + rounded_offset_ms
        };
        let te = te_raw.max(ts + 1).min(ts + ACTIVITY_MAX_CUE_DURATION_MS);
        total_target_dur += te - ts;
        let mut r = lower_bound_long(ref_starts, ts - ACTIVITY_MAX_CUE_DURATION_MS);
        let mut covered_until = ts;
        while r < ref_size && ref_starts[r] < te {
            let r_start = reference[r].start_time_ms;
            let r_end = reference[r].end_time_ms.max(r_start + 1).min(r_start + ACTIVITY_MAX_CUE_DURATION_MS);
            if r_end > covered_until {
                let seg_start = covered_until.max(r_start);
                let seg_end = te.min(r_end);
                if seg_end > seg_start {
                    overlapped_dur += seg_end - seg_start;
                    covered_until = seg_end;
                    if covered_until >= te {
                        break;
                    }
                }
            }
            r += 1;
        }
    }
    let activity_coverage =
        if total_target_dur <= 0 { 0.0 } else { overlapped_dur as f64 / total_target_dur as f64 };

    let segment_count = if tgt_size < 12 { 2 } else { 3 };
    let mut segments_passed = 0;
    for seg in 0..segment_count {
        let from = seg * tgt_size / segment_count;
        let to = if seg == segment_count - 1 { tgt_size } else { (seg + 1) * tgt_size / segment_count };
        let mut seg_offsets: Vec<f64> = (from..to).filter(|&i| matched[i]).map(|i| signed_offsets[i]).collect();
        let seg_matched = seg_offsets.len();
        if seg_matched >= 2
            && seg_matched as f64 / (to - from).max(1) as f64 >= SPARSE_TARGET_SEGMENT_MIN_MATCH_RATIO
        {
            seg_offsets.sort_by(f64::total_cmp);
            if (seg_offsets[seg_matched / 2] - refined_offset_ms).abs() <= SPARSE_TARGET_SEGMENT_MAX_OFFSET_DELTA_MS {
                segments_passed += 1;
            }
        }
    }
    let match_ratio = matched_count as f64 / tgt_size as f64;
    Some(SparsePeakCandidate {
        scale,
        offset_ms: refined_offset_ms,
        score: match_ratio * 0.65 + activity_coverage * 0.35,
        match_ratio,
        activity_coverage,
        matched_count,
        median_abs_residual_ms,
        segments_passed,
        longest_skip_run: longest_false_run(&matched),
    })
}

fn lower_bound_long(values: &[i64], target: i64) -> usize {
    values.partition_point(|&v| v < target)
}

struct ActivityAlignment {
    scale: f64,
    intercept_ms: f64,
    score: f64,
    margin: f64,
    delay_only_seed: Option<Arc<DelayOnlySearchSeed>>,
}

#[allow(clippy::too_many_arguments)]
fn discover_activity_alignment(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    reference_activity: &PreparedActivity,
    target_activity: &PreparedActivity,
    precomputed_unit_evidence: Option<&DelayOnlySearchEvidence>,
    max_offset_ms: i64,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<Option<ActivityAlignment>> {
    let reference_coarse = &reference_activity.coarse;
    let scales = activity_scale_candidates(reference, target);
    let scale_count = scales.len();
    let mut scores_per_scale: Vec<Option<Vec<f64>>> = vec![None; scale_count];
    let mut first_offset_per_scale = vec![0i32; scale_count];

    let mut best_scale_index: Option<usize> = None;
    let mut best_offset_index = 0usize;
    let mut best_score = f64::NEG_INFINITY;
    let mut unit_scale_index: Option<usize> = None;
    let mut unit_best_offset_index: Option<usize> = None;
    let mut unit_best_score = f64::NEG_INFINITY;

    for scale_idx in 0..scale_count {
        check(cancellation_check)?;
        let scale = scales[scale_idx];
        if scale == 1.0 {
            unit_scale_index = Some(scale_idx);
        }

        let (scores, scale_best_idx): (Vec<f64>, Option<usize>) = match precomputed_unit_evidence {
            Some(evidence) if scale == 1.0 => {
                first_offset_per_scale[scale_idx] = evidence.first_offset_bins;
                let index = (evidence.seed.coarse.intercept_ms / ACTIVITY_COARSE_BIN_MS) as i32
                    - evidence.first_offset_bins;
                let index = usize::try_from(index).ok().filter(|&i| i < evidence.coarse_scores.len());
                (evidence.coarse_scores.clone(), index)
            }
            _ => {
                let Some(target_coarse) = target_activity.scaled_coarse(scale, target) else { continue };
                let (first_offset, last_offset) =
                    coarse_offset_range(reference_coarse, &target_coarse, max_offset_ms);
                let count = (last_offset - first_offset + 1).max(0) as usize;
                let mut scores = vec![f64::NAN; count];
                first_offset_per_scale[scale_idx] = first_offset;
                let index = score_coarse_range_into(
                    reference_coarse, &target_coarse, first_offset, &mut scores, cancellation_check,
                )?;
                (scores, index)
            }
        };
        if let Some(index) = scale_best_idx {
            let scale_best_score = scores[index];
            if scale == 1.0 && scale_best_score > unit_best_score {
                unit_best_score = scale_best_score;
                unit_best_offset_index = Some(index);
            }
            if scale_best_score > best_score {
                best_score = scale_best_score;
                best_scale_index = Some(scale_idx);
                best_offset_index = index;
            }
        }
        scores_per_scale[scale_idx] = Some(scores);
    }

    let Some(best_scale_index) = best_scale_index else { return Ok(None) };
    let best_scale = scales[best_scale_index];
    let best_intercept_ms =
        (first_offset_per_scale[best_scale_index] as i64 + best_offset_index as i64) * ACTIVITY_COARSE_BIN_MS;
    let coarse_best = ActivityCandidate { scale: best_scale, intercept_ms: best_intercept_ms, score: best_score };

    let target_end_ms = target.iter().map(|c| c.end_time_ms).max().unwrap_or(0) as f64;
    let best_end_pos = target_end_ms * best_scale + best_intercept_ms as f64;
    let mut second_score = 0.0;
    let mut has_second = false;
    for scale_idx in 0..scale_count {
        let Some(scores) = &scores_per_scale[scale_idx] else { continue };
        let scale = scales[scale_idx];
        let first_offset = first_offset_per_scale[scale_idx];
        let scaled_end = target_end_ms * scale;
        for (i, &score) in scores.iter().enumerate() {
            if scale_idx == best_scale_index && i == best_offset_index {
                continue;
            }
            if score.is_nan() || (has_second && score <= second_score) {
                continue;
            }
            let intercept_ms = (first_offset as i64 + i as i64) * ACTIVITY_COARSE_BIN_MS;
            let start_diff = (best_intercept_ms - intercept_ms).abs() as f64;
            let end_diff = (best_end_pos - (scaled_end + intercept_ms as f64)).abs();
            if start_diff.max(end_diff) >= ACTIVITY_DISTINCT_TRANSFORM_MS {
                second_score = score;
                has_second = true;
            }
        }
    }
    let margin = best_score - if has_second { second_score } else { 0.0 };

    let reference_fine = &reference_activity.fine;
    let target_fine = if best_scale == 1.0 {
        target_activity.fine.clone()
    } else {
        match build_activity_timeline(target, best_scale, ACTIVITY_FINE_BIN_MS) {
            Some(timeline) => Arc::new(timeline),
            None => return Ok(None),
        }
    };

    let best_scores = scores_per_scale[best_scale_index].as_deref().unwrap_or(&[]);
    let (tie_start_ms, tie_end_ms) = find_coarse_tie_range_ms(
        best_scores, first_offset_per_scale[best_scale_index], best_offset_index, best_score,
    );

    let reused_fine = match precomputed_unit_evidence {
        Some(evidence) if best_scale == 1.0 => *evidence.seed.fine.lock(),
        _ => None,
    };
    let fine_best = match reused_fine {
        Some(f) => Some(f),
        None => fine_activity_search(
            reference_fine,
            &target_fine,
            best_scale,
            best_intercept_ms,
            tie_start_ms,
            tie_end_ms,
            &reference_activity.starts,
            &target_activity.starts,
            cancellation_check,
        )?,
    };

    let best = fine_best.unwrap_or(coarse_best);
    let unit_seed = match precomputed_unit_evidence {
        Some(evidence) => {
            if best_scale == 1.0 {
                let mut fine = evidence.seed.fine.lock();
                if fine.is_none() {
                    *fine = fine_best;
                }
            }
            Some(evidence.seed.clone())
        }
        None => match (unit_scale_index, unit_best_offset_index) {
            (Some(unit_scale), Some(unit_offset)) => scores_per_scale[unit_scale].as_deref().map(|unit_scores| {
                let seed = build_delay_only_search_seed_from_scores(
                    unit_scores, first_offset_per_scale[unit_scale], unit_offset, unit_best_score,
                );
                if best_scale == 1.0 {
                    *seed.fine.lock() = fine_best;
                }
                Arc::new(seed)
            }),
            _ => None,
        },
    };

    Ok(Some(ActivityAlignment {
        scale: best.scale,
        intercept_ms: best.intercept_ms as f64,
        score: best.score,
        margin,
        delay_only_seed: unit_seed,
    }))
}

fn activity_scale_candidates(reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]) -> Vec<f64> {
    let mut candidates: Vec<f64> = SPARSE_TARGET_SCALES.to_vec();
    let span = |cues: &[SubtitleSyncCue], from: usize, to: usize| cues[to].start_time_ms - cues[from].start_time_ms;
    let reference_span = span(reference, 0, reference.len() - 1);
    let target_span = span(target, 0, target.len() - 1);
    if reference_span > 0 && target_span > 0 {
        let ratio = reference_span as f64 / target_span as f64;
        if (ACTIVITY_MIN_SCALE..=ACTIVITY_MAX_SCALE).contains(&ratio) {
            candidates.push(ratio);
        }
    }
    // The trimmed p10..p90 span ratio is immune to extra intro recaps or outro credits.
    if reference.len() >= 20 && target.len() >= 20 {
        let ref_trim = span(reference, reference.len() / 10, reference.len() * 9 / 10);
        let tgt_trim = span(target, target.len() / 10, target.len() * 9 / 10);
        if ref_trim > 0 && tgt_trim > 0 {
            let ratio = ref_trim as f64 / tgt_trim as f64;
            if (ACTIVITY_MIN_SCALE..=ACTIVITY_MAX_SCALE).contains(&ratio)
                && !candidates.iter().any(|c| (c - ratio).abs() < 0.0012)
            {
                candidates.push(ratio);
            }
        }
    }

    // 1.0 first, so a span ratio just under it cannot crowd out a plain constant delay.
    candidates.sort_by(f64::total_cmp);
    let mut unique: Vec<f64> = vec![1.0];
    for candidate in candidates {
        if !unique.iter().any(|u| (u - candidate).abs() < ACTIVITY_SCALE_DEDUP) {
            unique.push(candidate);
        }
    }
    unique.sort_by(f64::total_cmp);
    unique
}

fn reference_coverage_segments_passed(result: &AutoSyncTimelineRetimeResult, reference_size: usize) -> i32 {
    compute_coverage_segments_passed(
        result, reference_size, true, REF_COVERAGE_SEGMENT_MIN_COVERAGE, REF_COVERAGE_SEGMENT_MAX_AVERAGE_COST,
    )
}

fn coverage_segments_passed(result: &AutoSyncTimelineRetimeResult, target_size: usize) -> i32 {
    compute_coverage_segments_passed(
        result, target_size, false, COVERAGE_SEGMENT_MIN_COVERAGE, COVERAGE_SEGMENT_MAX_AVERAGE_COST,
    )
}

fn compute_coverage_segments_passed(
    result: &AutoSyncTimelineRetimeResult,
    size: usize,
    use_reference: bool,
    min_coverage: f64,
    max_avg_cost: f64,
) -> i32 {
    if size < MIN_CUES || result.groups.is_empty() {
        return 0;
    }
    let mut matched = vec![false; size];
    let mut cost_sums = [0.0f64; 3];
    let mut cost_counts = [0usize; 3];
    for group in &result.groups {
        let start = if use_reference { group.reference_start_index } else { group.target_start_index } as usize;
        let count = if use_reference { group.reference_count } else { group.target_count } as usize;
        for index in start..(start + count).min(size) {
            matched[index] = true;
        }
        let segment = ((start + count.saturating_sub(1) / 2) * 3 / size.max(1)).min(2);
        cost_sums[segment] += group.cost;
        cost_counts[segment] += 1;
    }
    let mut passed = 0;
    for segment in 0..3 {
        let start = segment * size / 3;
        let end = if segment == 2 { size } else { (segment + 1) * size / 3 };
        let length = (end - start).max(1);
        let matched_count = matched[start..end].iter().filter(|&&m| m).count();
        let count = cost_counts[segment];
        let avg_cost = if count == 0 { f64::INFINITY } else { cost_sums[segment] / count as f64 };
        if matched_count as f64 / length as f64 >= min_coverage
            && avg_cost <= max_avg_cost
            && count >= COVERAGE_SEGMENT_MIN_GROUPS.min(length)
        {
            passed += 1;
        }
    }
    passed
}

fn structural_group_ratio(result: &AutoSyncTimelineRetimeResult, reference_size: usize, target_size: usize) -> f64 {
    if result.groups.is_empty() {
        return 0.0;
    }
    let mut compatible =
        result.one_to_one_groups + result.one_to_two_groups + result.two_to_one_groups + result.two_to_two_groups;
    let enough_timeline_coverage = result.target_coverage >= SEGMENTATION_MIN_TIMELINE_COVERAGE
        && result.reference_coverage >= SEGMENTATION_MIN_TIMELINE_COVERAGE;
    if enough_timeline_coverage {
        let reference_per_target = reference_size as f64 / target_size.max(1) as f64;
        let target_per_reference = target_size as f64 / reference_size.max(1) as f64;
        if reference_per_target >= SEGMENTATION_IMBALANCE_RATIO {
            compatible += result.three_to_one_groups;
        }
        if target_per_reference >= SEGMENTATION_IMBALANCE_RATIO {
            compatible += result.one_to_three_groups;
        }
    }
    compatible as f64 / result.groups.len() as f64
}

/// Conservative post-confidence repair for a supported 2:2 reply boundary (output only).
fn refine_grouped_reply_timing(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    mut result: AutoSyncTimelineRetimeResult,
    reference_estimated_end_starts_ms: &HashSet<i64>,
    cancellation_check: CancellationCheck<'_>,
) -> anyhow::Result<AutoSyncTimelineRetimeResult> {
    if !result.confident || result.two_to_two_groups == 0 || result.cues.len() != target.len() {
        return Ok(result);
    }
    let mut refined: Option<Vec<AutoSyncRetimedCue>> = None;

    for (group_index, group) in result.groups.iter().enumerate() {
        if (group_index & 0xFF) == 0 {
            check(cancellation_check)?;
        }
        if group.reference_count != 2 || group.target_count != 2 {
            continue;
        }
        let first_ref_index = group.reference_start_index as usize;
        let second_ref_index = first_ref_index + 1;
        let first_tgt_index = group.target_start_index as usize;
        let second_tgt_index = first_tgt_index + 1;
        let first_reference = &reference[first_ref_index];
        let second_reference = &reference[second_ref_index];
        let first_target = &target[first_tgt_index];
        let second_target = &target[second_tgt_index];

        if !is_valid_cue_interval(first_reference)
            || !is_valid_cue_interval(second_reference)
            || !is_valid_cue_interval(first_target)
            || !is_valid_cue_interval(second_target)
        {
            continue;
        }
        if reference_estimated_end_starts_ms.contains(&first_reference.start_time_ms)
            || reference_estimated_end_starts_ms.contains(&second_reference.start_time_ms)
        {
            continue;
        }

        let reference_gap_ms = second_reference.start_time_ms - first_reference.end_time_ms;
        if first_reference.start_time_ms >= second_reference.start_time_ms
            || reference_gap_ms < GROUPED_REPLY_MIN_REFERENCE_GAP_MS
            || has_ambiguous_reference_gap(reference, first_ref_index, second_ref_index)
        {
            continue;
        }

        if first_target.start_time_ms >= second_target.start_time_ms
            || first_target.end_time_ms > second_target.start_time_ms
            || (first_tgt_index > 0 && target[first_tgt_index - 1].end_time_ms > first_target.start_time_ms)
            || (second_tgt_index + 1 < target.len()
                && second_target.end_time_ms > target[second_tgt_index + 1].start_time_ms)
        {
            continue;
        }

        let current = refined.as_ref().unwrap_or(&result.cues);
        let first_output = current[first_tgt_index];
        let second_output = current[second_tgt_index];
        if first_output.end_time_ms > second_output.start_time_ms {
            continue;
        }
        if (first_output.start_time_ms - first_reference.start_time_ms).abs() > GROUPED_REPLY_ENDPOINT_TOLERANCE_MS
            || (second_output.end_time_ms - second_reference.end_time_ms).abs()
                > GROUPED_REPLY_ENDPOINT_TOLERANCE_MS
        {
            continue;
        }
        let start_adjustment_ms = second_reference.start_time_ms - second_output.start_time_ms;
        if !(GROUPED_REPLY_MIN_EARLY_START_MS..=GROUPED_REPLY_MAX_START_ADJUSTMENT_MS).contains(&start_adjustment_ms) {
            continue;
        }

        let local_group_shift_ms = first_reference.start_time_ms
            - transform_time(first_target.start_time_ms, result.alignment_scale, result.alignment_intercept_ms);
        let supported = |direction: i64| {
            has_supporting_simple_group(
                reference,
                target,
                &result.groups,
                group_index,
                direction,
                local_group_shift_ms,
                result.alignment_scale,
                result.alignment_intercept_ms,
            )
        };
        if !supported(-1) || !supported(1) {
            continue;
        }

        let proposed_start_ms = second_reference.start_time_ms;
        if proposed_start_ms < first_output.end_time_ms
            || proposed_start_ms >= second_output.end_time_ms
            || (second_tgt_index + 1 < current.len()
                && proposed_start_ms >= current[second_tgt_index + 1].start_time_ms)
        {
            continue;
        }

        let current_duration_ms = second_output.end_time_ms - second_output.start_time_ms;
        let proposed_duration_ms = second_output.end_time_ms - proposed_start_ms;
        if proposed_duration_ms < GROUPED_REPLY_MIN_RESULT_DURATION_MS
            || proposed_duration_ms * 2 < current_duration_ms
        {
            continue;
        }

        let output = refined.get_or_insert_with(|| result.cues.clone());
        output[second_tgt_index] = AutoSyncRetimedCue { start_time_ms: proposed_start_ms, ..second_output };
    }

    if let Some(cues) = refined {
        result.cues = cues;
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn has_supporting_simple_group(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    groups: &[AutoSyncCueGroup],
    group_index: usize,
    direction: i64,
    expected_shift_ms: i64,
    scale: f64,
    intercept_ms: f64,
) -> bool {
    for distance in 1..=GROUPED_REPLY_CONTEXT_GROUP_RADIUS {
        let neighbor_index = group_index as i64 + direction * distance;
        if neighbor_index < 0 || neighbor_index >= groups.len() as i64 {
            break;
        }
        let neighbor = &groups[neighbor_index as usize];
        if neighbor.reference_count != 1 || neighbor.target_count != 1 {
            continue;
        }
        let reference_cue = &reference[neighbor.reference_start_index as usize];
        let target_cue = &target[neighbor.target_start_index as usize];
        if !is_valid_cue_interval(reference_cue) || !is_valid_cue_interval(target_cue) {
            continue;
        }
        let neighbor_shift_ms =
            reference_cue.start_time_ms - transform_time(target_cue.start_time_ms, scale, intercept_ms);
        return (neighbor_shift_ms - expected_shift_ms).abs() <= GROUPED_REPLY_CONTEXT_SHIFT_TOLERANCE_MS;
    }
    false
}

fn has_ambiguous_reference_gap(reference: &[SubtitleSyncCue], first_index: usize, second_index: usize) -> bool {
    let gap_start_ms = reference[first_index].end_time_ms;
    let second_start_ms = reference[second_index].start_time_ms;
    let start_index = first_index.saturating_sub(GROUPED_REPLY_REFERENCE_NEIGHBOR_RADIUS);
    let end_index = (reference.len() - 1).min(second_index + GROUPED_REPLY_REFERENCE_NEIGHBOR_RADIUS);
    for index in start_index..=end_index {
        if index == first_index || index == second_index {
            continue;
        }
        let cue = &reference[index];
        if !is_valid_cue_interval(cue) {
            return true;
        }
        if cue.start_time_ms < second_start_ms && cue.end_time_ms > gap_start_ms {
            return true;
        }
        if (cue.start_time_ms - second_start_ms).abs() <= GROUPED_REPLY_ENDPOINT_TOLERANCE_MS {
            return true;
        }
    }
    false
}

fn is_valid_cue_interval(cue: &SubtitleSyncCue) -> bool {
    cue.start_time_ms >= 0 && cue.end_time_ms > cue.start_time_ms
}

/// Replaces each group shift too far from the median of its neighbours with that median.
fn reject_local_shift_outliers(shifts: &[i64]) -> Vec<i64> {
    let window_size = LOCAL_SHIFT_RADIUS_GROUPS * 2 + 1;
    if shifts.len() < window_size {
        return shifts.to_vec();
    }
    (0..shifts.len())
        .map(|index| {
            let from = index.saturating_sub(LOCAL_SHIFT_RADIUS_GROUPS);
            let to = (shifts.len() - 1).min(index + LOCAL_SHIFT_RADIUS_GROUPS);
            let mut window = shifts[from..=to].to_vec();
            window.sort_unstable();
            let median = window[window.len() / 2];
            if (shifts[index] - median).abs() <= LOCAL_SHIFT_MAX_DEVIATION_MS {
                shifts[index]
            } else {
                median
            }
        })
        .collect()
}

fn transplant_group_timing(group: &AutoSyncCueGroup, output: &mut [AutoSyncRetimedCue], group_shift_ms: i64) {
    let start = group.target_start_index as usize;
    // Move the matched group as one unit toward its reference start, keeping each cue's duration.
    for cue in output.iter_mut().skip(start).take(group.target_count as usize) {
        let duration_ms = (cue.end_time_ms - cue.start_time_ms).max(1);
        let new_start = (cue.start_time_ms + group_shift_ms).max(0);
        cue.start_time_ms = new_start;
        cue.end_time_ms = new_start + duration_ms;
    }
}

fn lower_bound_reference(reference: &[SubtitleSyncCue], time_ms: i64) -> usize {
    reference.partition_point(|c| c.start_time_ms < time_ms)
}

fn transform_time(time_ms: i64, scale: f64, intercept_ms: f64) -> i64 {
    round_to_long(transform_time_double(time_ms, scale, intercept_ms)).max(0)
}

fn transform_time_double(time_ms: i64, scale: f64, intercept_ms: f64) -> f64 {
    time_ms as f64 * scale + intercept_ms
}

fn round3(value: f64) -> f64 {
    round_to_long(value * 1_000.0) as f64 / 1_000.0
}

fn longest_false_run(values: &[bool]) -> i32 {
    let mut longest = 0;
    let mut current = 0;
    for &value in values {
        if value {
            current = 0;
        } else {
            current += 1;
            longest = longest.max(current);
        }
    }
    longest
}
