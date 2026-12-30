//! Kotlin `AutoSyncDelayPreflight.kt` (stateless).
//!
//! Scheduling-only fixed-delay preflight: every score, margin and offset comes from the
//! retimer's delay-only validator; this only ranks references and carries the winner forward.

use std::collections::HashMap;
use std::sync::Arc;

use super::automatic_subtitle_sync::{is_sdh_reference_track_impl, prepared_reference_activity_impl};
use super::{AutoSyncDelayOnlyAlignment, AutoSyncTimelineRetimer, CancellationCheck, DelayOnlySearchEvidence, PreparedActivity, ReferenceTrack};
use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncDelayPreflight;

const MIN_PROBED_BEFORE_FAST_STOP: i32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub reference_key: String,
    pub alignment: AutoSyncDelayOnlyAlignment,
}

impl Match {
    pub fn score(&self) -> f64 { self.alignment.score }
    pub fn margin(&self) -> f64 { self.alignment.margin }
    pub fn segments_passed(&self) -> i32 { self.alignment.segments_passed }
}

#[derive(Clone, Debug)]
pub struct Evidence {
    pub search: DelayOnlySearchEvidence,
    pub validated_alignment: Option<AutoSyncDelayOnlyAlignment>,
}

#[derive(Clone, Debug)]
pub struct Result {
    pub best: Option<Match>,
    /// Kotlin `linkedMapOf` (insertion order kept).
    pub evidence_by_reference_key: Vec<(String, Evidence)>,
}

impl AutoSyncDelayPreflight {
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate<T: std::borrow::Borrow<ReferenceTrack>>(
        reference_tracks: &[T],
        target: &[SubtitleSyncCue],
        reference_activity_cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
        prepared_target_activity: &PreparedActivity,
        early_stop_fast_delay: bool,
        max_unmatched_references: i32,
        cancellation_check: CancellationCheck<'_>,
    ) -> anyhow::Result<Result> {
        let mut best: Option<Match> = None;
        let mut best_fast_eligible = false;
        let mut evidence: Vec<(String, Evidence)> = Vec::new();
        let mut probed_count = 0i32;

        for track in reference_tracks {
            let track: &ReferenceTrack = track.borrow();
            if let Some(check) = cancellation_check {
                check()?;
            }
            let Some(prepared_reference) = prepared_reference_activity_impl(track, reference_activity_cache) else {
                continue;
            };
            let Some(search_evidence) = AutoSyncTimelineRetimer::prepare_delay_only_search_evidence(
                &prepared_reference,
                prepared_target_activity,
                cancellation_check,
            )?
            else {
                continue;
            };
            probed_count += 1;

            let relax_delay_margin = AutoSyncTimelineRetimer::should_relax_delay_only_margin(
                is_sdh_reference_track_impl(track),
                track.cues.len() as i32,
                target.len() as i32,
            );
            let alignment = AutoSyncTimelineRetimer::find_delay_only_alignment_prepared(
                &prepared_reference,
                prepared_target_activity,
                target.len() as i32,
                relax_delay_margin,
                Some(&*search_evidence.seed),
                false,
                f64::INFINITY,
                cancellation_check,
            )?;

            let ev = Evidence { search: search_evidence, validated_alignment: alignment.clone() };
            if let Some(slot) = evidence.iter_mut().find(|(k, _)| *k == track.key) {
                slot.1 = ev; // LinkedHashMap re-put keeps the original position
            } else {
                evidence.push((track.key.clone(), ev));
            }

            if let Some(alignment) = alignment {
                let candidate = Match { reference_key: track.key.clone(), alignment };
                let candidate_fast_eligible = !relax_delay_margin
                    && candidate.alignment.score >= AutoSyncTimelineRetimer::DELAY_ONLY_FAST_PATH_MIN_SCORE
                    && candidate.alignment.margin >= AutoSyncTimelineRetimer::DELAY_ONLY_FAST_PATH_MIN_MARGIN
                    && candidate.alignment.segments_passed >= AutoSyncTimelineRetimer::DELAY_ONLY_FAST_PATH_REQUIRED_SEGMENTS;
                let better = match &best {
                    None => true,
                    Some(cb) => {
                        candidate.score() > cb.score()
                            || (candidate.score() == cb.score() && candidate.margin() > cb.margin())
                            || (candidate.score() == cb.score()
                                && candidate.margin() == cb.margin()
                                && candidate.segments_passed() > cb.segments_passed())
                    }
                };
                if better {
                    best = Some(candidate);
                    if candidate_fast_eligible {
                        best_fast_eligible = true;
                    }
                }
            }

            if early_stop_fast_delay && best_fast_eligible && probed_count >= MIN_PROBED_BEFORE_FAST_STOP {
                break;
            }
            if best.is_none() && probed_count >= max_unmatched_references {
                break;
            }
        }
        Ok(Result { best, evidence_by_reference_key: evidence })
    }
}
