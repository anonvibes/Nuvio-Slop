//! Kotlin `AutoSyncDelayPreflight.kt` (stateless).

use std::collections::HashMap;
use std::sync::Arc;



use super::{AutoSyncDelayOnlyAlignment, CancellationCheck, DelayOnlySearchEvidence, PreparedActivity, ReferenceTrack};
use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncDelayPreflight;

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
    pub fn evaluate(
        reference_tracks: &[ReferenceTrack],
        target: &[SubtitleSyncCue],
        reference_activity_cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
        prepared_target_activity: &PreparedActivity,
        early_stop_fast_delay: bool,
        max_unmatched_references: i32,
        cancellation_check: CancellationCheck<'_>,
    ) -> anyhow::Result<Result> {
        let _ = (reference_tracks, target, reference_activity_cache, prepared_target_activity,
            early_stop_fast_delay, max_unmatched_references, cancellation_check);
        todo!()
    }
}
