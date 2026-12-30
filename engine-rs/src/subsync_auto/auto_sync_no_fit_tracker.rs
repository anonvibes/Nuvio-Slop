//! Kotlin `AutoSyncNoFitTracker.kt`.

use super::{AutoSyncTimelineRetimeResult, PreparedActivity};

#[derive(Default)]
pub struct AutoSyncNoFitTracker {
    #[allow(dead_code)]
    no_fit_references: Vec<std::sync::Arc<PreparedActivity>>,
}

impl AutoSyncNoFitTracker {
    pub fn new() -> Self {
        Self::default()
    }
    /// Returns true when this no-fit is from a different source than earlier ones.
    pub fn record_no_fit(&mut self, reference: &std::sync::Arc<PreparedActivity>) -> bool {
        let _ = reference;
        todo!()
    }
    pub fn is_no_fit(result: Option<&AutoSyncTimelineRetimeResult>) -> bool {
        let _ = result;
        todo!()
    }
    pub fn confirms_no_fit(result: Option<&AutoSyncTimelineRetimeResult>, sampled_reference: bool) -> bool {
        let _ = (result, sampled_reference);
        todo!()
    }
    pub fn is_confirmed_no_fit(evaluated_pairs: i32, no_fit_pairs: i32, ranked_references: i32, abandoned: bool) -> bool {
        let _ = (evaluated_pairs, no_fit_pairs, ranked_references, abandoned);
        todo!()
    }
}
