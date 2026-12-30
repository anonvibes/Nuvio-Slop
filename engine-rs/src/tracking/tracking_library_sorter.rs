//! Port of features/tracking/TrackingLibrarySorter.kt. Kotlin `Flow<List<String>?>` -> StateFlow.
use crate::core::StateFlow;

pub trait TrackingLibrarySorter: Send + Sync {
    fn observe_added_order(&self, list_key: &str, descending: bool) -> StateFlow<Option<Vec<String>>>;
    fn observe_release_order(&self, _list_key: &str, _descending: bool) -> StateFlow<Option<Vec<String>>> { StateFlow::new(None) }
    /// True while the provider's last order lookup failed (Kotlin's flow error).
    fn order_failure(&self) -> Option<StateFlow<bool>> { None }
}
