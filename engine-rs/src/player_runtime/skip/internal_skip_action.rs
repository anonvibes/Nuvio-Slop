//! Port of `features/player/skip/InternalSkipAction.kt`.

use super::skip_models::SkipInterval;

pub const POST_CREDITS_GAP_MS: i64 = 5_000;

#[derive(Clone, Debug, PartialEq)]
pub struct InternalSkipAction {
    pub target_ms: i64,
    pub skips_to_post_credits: bool,
}

/// Kotlin `SkipInterval.internalSkipAction(intervals, durationMs)`.
pub fn internal_skip_action(interval: &SkipInterval, intervals: &[SkipInterval], duration_ms: i64) -> Option<InternalSkipAction> {
    let _ = (interval, intervals, duration_ms);
    todo!()
}
