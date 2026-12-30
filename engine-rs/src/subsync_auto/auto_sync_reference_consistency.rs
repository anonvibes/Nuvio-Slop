//! Kotlin `AutoSyncReferenceConsistency.kt` (stateless).

use std::collections::HashSet;
use std::sync::Arc;

use super::{CancellationCheck, PreparedActivity};

pub struct AutoSyncReferenceConsistency;

#[derive(Clone)]
pub struct Reference {
    pub key: String,
    pub activity: Arc<PreparedActivity>,
    pub cue_count: i32,
}

impl AutoSyncReferenceConsistency {
    pub const MAX_CHECKED_REFERENCES: usize = 8;

    /// Keys of references that disagree with the others.
    pub fn find_outliers(references: &[Reference], cancellation_check: CancellationCheck<'_>) -> anyhow::Result<HashSet<String>> {
        let _ = (references, cancellation_check);
        todo!()
    }
    pub fn is_same_source(first: &PreparedActivity, second: &PreparedActivity) -> bool {
        let _ = (first, second);
        todo!()
    }
}
