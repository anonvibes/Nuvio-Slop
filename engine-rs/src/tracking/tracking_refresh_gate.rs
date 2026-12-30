//! Port of features/tracking/TrackingRefreshGate.kt (interfaces only).
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackingRefreshGateOutcome { Coalesced, Executed, FreshnessSkipped }

#[derive(Default)]
pub struct TrackingRefreshGate {
    #[allow(dead_code)]
    mutex: tokio::sync::Mutex<Option<i64>>,
    #[allow(dead_code)]
    completion_sequence: std::sync::atomic::AtomicU64,
}
impl TrackingRefreshGate {
    pub fn new() -> Self { Self::default() }
    pub async fn run_if_needed<F, Fut>(&self, profile_generation: i64, should_run: impl Fn() -> bool, block: F) -> TrackingRefreshGateOutcome
    where F: FnOnce() -> Fut, Fut: Future<Output = ()> {
        let observed = self.completion_sequence.load(Ordering::SeqCst);
        let last_completed = self.mutex.lock().await;
        if self.completion_sequence.load(Ordering::SeqCst) != observed && *last_completed == Some(profile_generation) {
            return TrackingRefreshGateOutcome::Coalesced;
        }
        if !should_run() {
            return TrackingRefreshGateOutcome::FreshnessSkipped;
        }
        // Kotlin `finally`: recorded even when the block is cancelled.
        struct Completed<'a> {
            last: tokio::sync::MutexGuard<'a, Option<i64>>,
            sequence: &'a AtomicU64,
            generation: i64,
        }
        impl Drop for Completed<'_> {
            fn drop(&mut self) {
                *self.last = Some(self.generation);
                self.sequence.fetch_add(1, Ordering::SeqCst);
            }
        }
        let _completed = Completed { last: last_completed, sequence: &self.completion_sequence, generation: profile_generation };
        block().await;
        TrackingRefreshGateOutcome::Executed
    }
}
