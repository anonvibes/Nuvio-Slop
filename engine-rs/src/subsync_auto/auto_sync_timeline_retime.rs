//! Kotlin `AutoSyncTimelineRetime.kt` (`object AutoSyncTimelineRetimer`, stateless, plus its result types).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;

use super::auto_sync_timeline_time_mapper::round_to_long;
use super::CancellationCheck;
use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncTimelineRetimer;

const MIN_CUES: usize = 4;
const PARTIAL_TARGET_SPAN_RATIO: f64 = 0.75;
const ACTIVITY_COARSE_BIN_MS: i64 = 500;
const ACTIVITY_FINE_BIN_MS: i64 = 100;
const ACTIVITY_MAX_OFFSET_MS: i64 = 180_000;
const ACTIVITY_FINE_RADIUS_MS: i64 = 750;
const ACTIVITY_TIE_SCORE_EPSILON: f64 = 0.002;
const ACTIVITY_TIE_MAX_SPREAD_MS: i64 = 3_000;
const START_AGREEMENT_TOLERANCE_MS: i64 = 200;
const ACTIVITY_MAX_CUE_DURATION_MS: i64 = 20_000;
const ACTIVITY_MAX_TIMELINE_MS: i64 = 8 * 60 * 60 * 1_000;
const DELAY_ONLY_MIN_SCORE: f64 = 0.78;
const DELAY_ONLY_MIN_MARGIN: f64 = 0.02;
const DELAY_ONLY_STABLE_OVERRIDE_MIN_MARGIN: f64 = 0.01;
const DELAY_ONLY_MIN_SEGMENT_SCORE: f64 = 0.68;
const DELAY_ONLY_SEGMENT_SEARCH_RADIUS_MS: i64 = 1_000;
const DELAY_ONLY_MAX_SEGMENT_OFFSET_DELTA_MS: i64 = 500;
const DELAY_ONLY_DISTINCT_OFFSET_MS: i64 = 3_000;
const SMALL_SAMPLE_CUE_LIMIT: i32 = 8;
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
        let _ = (reference, target, coarse_scale, coarse_intercept_ms, discover_alignment,
            allow_ambiguous_delay_only_margin, reference_estimated_end_starts_ms, prepared_reference_activity,
            prepared_target_activity, precomputed_delay_only, precomputed_delay_only_evidence,
            allow_precomputed_delay_fast_path, cancellation_check, timing_observer);
        todo!("AutoSyncTimelineRetime.kt:AutoSyncTimelineRetimer.retime (with finalizeDiscoveredResult, retimeWithSeed, banded DP, sparse-target and wide-offset fallbacks, discoverActivityAlignment, grouped-reply refinement)")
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
