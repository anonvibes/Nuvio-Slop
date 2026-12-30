//! Kotlin `AutoSyncRunPolicy.kt`.

use super::{AutoSyncAnalysisOutcome, AutoSyncSubtitleCandidate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoSyncCandidateScope {
    StartupSearch,
    SelectedOnly,
    /// Restored selection: check it first, search the other same-language subtitles only if it does not fit.
    SelectedThenSearch,
}

impl AutoSyncCandidateScope {
    /// Whether a failed check of the selected subtitle should be followed by a full search.
    pub fn search_after_selected_failed(&self, outcome: Option<AutoSyncAnalysisOutcome>) -> bool {
        *self == AutoSyncCandidateScope::SelectedThenSearch
            // Nothing in the video to compare with: other subtitles cannot fit either.
            && outcome != Some(AutoSyncAnalysisOutcome::NoSubtitleTracks)
            && outcome != Some(AutoSyncAnalysisOutcome::NoUsableReference)
    }

    pub fn alternative_candidates(&self, candidates: &[AutoSyncSubtitleCandidate]) -> Vec<AutoSyncSubtitleCandidate> {
        if *self == AutoSyncCandidateScope::StartupSearch {
            candidates.to_vec()
        } else {
            Vec::new()
        }
    }

    pub fn uses_alternative_provider(&self) -> bool {
        *self == AutoSyncCandidateScope::StartupSearch
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSyncStartAction {
    Run,
    AttachOriginal,
}

pub fn decide_auto_sync_start(enabled: bool) -> AutoSyncStartAction {
    if enabled {
        AutoSyncStartAction::Run
    } else {
        AutoSyncStartAction::AttachOriginal
    }
}
