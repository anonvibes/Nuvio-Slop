//! Port of features/tracking/TrackingRefreshGate.kt (interfaces only).
use std::future::Future;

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
    pub async fn run_if_needed<F, Fut>(&self, _profile_generation: i64, _should_run: impl Fn() -> bool, _block: F) -> TrackingRefreshGateOutcome
    where F: FnOnce() -> Fut, Fut: Future<Output = ()> { todo!() }
}
