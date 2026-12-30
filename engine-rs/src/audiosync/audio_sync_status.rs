//! Port of AudioSyncStatus.kt.

/// Progress worth showing to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioSyncStatus {
    Failed,
    Unavailable,
    Listening,
    Withdrawn,
    Estimated { offset_ms: i64 },
    Synced { offset_ms: i64, rate_corrected: bool },
    Adjusted { offset_ms: i64 },
}
