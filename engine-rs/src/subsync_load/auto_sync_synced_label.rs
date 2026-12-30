//! AutoSyncSyncedLabel.kt (status object only; the Compose chip/indicator are not ported).

use crate::core::StateFlow;
use crate::subsync_auto::AutoSyncAnalysisOutcome;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AutoSyncState {
    InProgress,
    Synced,
    NotNeeded,
    NoFit,
    NoReference,
    NoAudio,
    Failed,
}

/// Kotlin `AutoSyncAnalysisOutcome?.toFailureState()`.
pub fn to_failure_state(_outcome: Option<AutoSyncAnalysisOutcome>) -> AutoSyncState {
    todo!()
}

/// Kotlin `AutoSyncSyncedSubtitle.Status`. Kotlin compares by identity (compareAndSet):
/// `run_id` makes each started status distinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub url: String,
    pub state: AutoSyncState,
    pub run_id: u64,
}

pub struct AutoSyncSyncedSubtitle {
    pub status: StateFlow<Option<Status>>,
}

impl Default for AutoSyncSyncedSubtitle {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoSyncSyncedSubtitle {
    pub fn new() -> Self {
        Self { status: StateFlow::new(None) }
    }
    pub fn start(&self, _subtitle_url: &str) -> Status {
        todo!()
    }
    /// Kotlin default state = SYNCED.
    pub fn mark(&self, _subtitle_url: &str, _state: AutoSyncState) {
        todo!()
    }
    pub fn fail(&self, _run: Option<&Status>) {
        todo!()
    }
    pub fn end(&self, _run: Option<&Status>) {
        todo!()
    }
    pub fn clear(&self) {
        todo!()
    }
}
