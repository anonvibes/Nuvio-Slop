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
    pub fn search_after_selected_failed(&self, outcome: Option<AutoSyncAnalysisOutcome>) -> bool {
        let _ = outcome;
        todo!()
    }
    pub fn alternative_candidates(&self, candidates: &[AutoSyncSubtitleCandidate]) -> Vec<AutoSyncSubtitleCandidate> {
        let _ = candidates;
        todo!()
    }
    pub fn uses_alternative_provider(&self) -> bool {
        todo!()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSyncStartAction {
    Run,
    AttachOriginal,
}

pub fn decide_auto_sync_start(enabled: bool) -> AutoSyncStartAction {
    let _ = enabled;
    todo!()
}
