//! Kotlin `AutoSyncReferenceConsistency.kt` (stateless).

use std::collections::HashSet;
use std::sync::Arc;

use super::{AutoSyncTimelineRetimer, CancellationCheck, PreparedActivity};

pub struct AutoSyncReferenceConsistency;

const MAX_CHECKED_SOURCES: usize = 6;
const SAME_SOURCE_MIN_OVERLAP: f64 = 0.90;
const MAX_AGREEING_OFFSET_MS: f64 = 1_000.0;

#[derive(Clone)]
pub struct Reference {
    pub key: String,
    pub activity: Arc<PreparedActivity>,
    pub cue_count: i32,
}

impl AutoSyncReferenceConsistency {
    pub const MAX_CHECKED_REFERENCES: usize = 8;

    /// Keys of references to drop. Empty when there are fewer than three independent sources.
    pub fn find_outliers(references: &[Reference], cancellation_check: CancellationCheck<'_>) -> anyhow::Result<HashSet<String>> {
        let mut sources: Vec<Vec<&Reference>> = Vec::new();
        for reference in references.iter().take(Self::MAX_CHECKED_REFERENCES) {
            let same = sources.iter().position(|source| Self::is_same_source(&source[0].activity, &reference.activity));
            match same {
                Some(i) => sources[i].push(reference),
                None => sources.push(vec![reference]),
            }
        }
        let checked: Vec<&Vec<&Reference>> = sources.iter().take(MAX_CHECKED_SOURCES).collect();
        if checked.len() < 3 {
            return Ok(HashSet::new());
        }
        let n = checked.len();
        let mut agrees = vec![vec![false; n]; n];
        let mut has_agreement = vec![false; n];
        for first in 0..n {
            for second in first + 1..n {
                if has_agreement[first] && has_agreement[second] {
                    continue;
                }
                if let Some(check) = cancellation_check {
                    check()?;
                }
                let agreement = agree_at_near_zero_delay(checked[first][0], checked[second][0])?;
                if agreement {
                    agrees[first][second] = true;
                    agrees[second][first] = true;
                    has_agreement[first] = true;
                    has_agreement[second] = true;
                }
            }
        }
        let mut out = HashSet::new();
        for candidate in 0..n {
            if agrees[candidate].iter().any(|&a| a) {
                continue;
            }
            let others_confirm_each_other = (0..n).any(|first| {
                first != candidate && (0..n).any(|second| second != candidate && second != first && agrees[first][second])
            });
            if others_confirm_each_other {
                for r in checked[candidate].iter() {
                    out.insert(r.key.clone());
                }
            }
        }
        Ok(out)
    }

    /// Near-identical timing (e.g. CHS / CHT / bilingual variants of one source).
    pub fn is_same_source(first: &PreparedActivity, second: &PreparedActivity) -> bool {
        fine_activity_overlap(first, second) >= SAME_SOURCE_MIN_OVERLAP
    }
}

fn agree_at_near_zero_delay(reference: &Reference, target: &Reference) -> anyhow::Result<bool> {
    Ok(AutoSyncTimelineRetimer::find_delay_only_alignment_prepared(
        &reference.activity,
        &target.activity,
        target.cue_count,
        false,
        None,
        false,
        MAX_AGREEING_OFFSET_MS,
        None,
    )?
    .is_some())
}

/// Jaccard overlap of the 100 ms activity bins at zero offset.
fn fine_activity_overlap(first: &PreparedActivity, second: &PreparedActivity) -> f64 {
    let a = &first.fine.packed;
    let b = &second.fine.packed;
    let mut intersection = 0u32;
    let mut union = 0u32;
    for word in 0..a.len().max(b.len()) {
        let left = a.get(word).copied().unwrap_or(0);
        let right = b.get(word).copied().unwrap_or(0);
        intersection += (left & right).count_ones();
        union += (left | right).count_ones();
    }
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}
