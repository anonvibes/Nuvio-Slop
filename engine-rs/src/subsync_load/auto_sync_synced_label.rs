//! AutoSyncSyncedLabel.kt (status object only; the Compose chip/indicator are not ported).

use std::sync::atomic::{AtomicU64, Ordering};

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
pub fn to_failure_state(outcome: Option<AutoSyncAnalysisOutcome>) -> AutoSyncState {
    match outcome {
        Some(AutoSyncAnalysisOutcome::NoFit) => AutoSyncState::NoFit,
        Some(AutoSyncAnalysisOutcome::NoSubtitleTracks | AutoSyncAnalysisOutcome::NoUsableReference) => {
            AutoSyncState::NoReference
        }
        Some(AutoSyncAnalysisOutcome::SubtitleUnavailable | AutoSyncAnalysisOutcome::Inconclusive) | None => {
            AutoSyncState::Failed
        }
    }
}

/// Kotlin `AutoSyncSyncedSubtitle.Status`. Kotlin compares by identity (compareAndSet):
/// `run_id` makes each started status distinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub url: String,
    pub state: AutoSyncState,
    pub run_id: u64,
}

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);

fn new_status(url: &str, state: AutoSyncState) -> Status {
    Status { url: url.to_string(), state, run_id: NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed) }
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

    pub fn start(&self, subtitle_url: &str) -> Status {
        let status = new_status(subtitle_url, AutoSyncState::InProgress);
        self.status.set(Some(status.clone()));
        status
    }

    /// Kotlin default state = SYNCED.
    pub fn mark(&self, subtitle_url: &str, state: AutoSyncState) {
        self.status.set(Some(new_status(subtitle_url, state)));
    }

    pub fn fail(&self, run: Option<&Status>) {
        if let Some(run) = run {
            let failed = new_status(&run.url, AutoSyncState::Failed);
            self.status.update(|current| match current {
                Some(current) if current == run => Some(failed),
                other => other.clone(),
            });
        }
    }

    pub fn end(&self, run: Option<&Status>) {
        if let Some(run) = run {
            self.status.update(|current| match current {
                Some(current) if current == run => None,
                other => other.clone(),
            });
        }
    }

    pub fn clear(&self) {
        self.status.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_run_leaves_the_run_that_replaced_it() {
        let synced = AutoSyncSyncedSubtitle::new();
        let first = synced.start("https://subs/a.srt");
        let second = synced.start("https://subs/a.srt");
        synced.end(Some(&first));
        assert_eq!(synced.status.value(), Some(second.clone()));
        synced.fail(Some(&first));
        assert_eq!(synced.status.value(), Some(second.clone()));
        synced.end(Some(&second));
        assert_eq!(synced.status.value(), None);
    }

    #[test]
    fn ending_keeps_the_result_and_clearing_stays_cleared() {
        let synced = AutoSyncSyncedSubtitle::new();
        let run = synced.start("https://subs/b.srt");
        synced.mark("https://subs/b.srt", AutoSyncState::NotNeeded);
        synced.end(Some(&run));
        assert_eq!(synced.status.value().map(|s| s.state), Some(AutoSyncState::NotNeeded));
        let run = synced.start("https://subs/e.srt");
        synced.clear();
        synced.fail(Some(&run));
        assert_eq!(synced.status.value(), None);
        let run = synced.start("https://subs/d.srt");
        synced.fail(Some(&run));
        assert_eq!(synced.status.value().map(|s| s.state), Some(AutoSyncState::Failed));
    }
}
