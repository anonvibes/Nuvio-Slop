//! Port of features/tracking/TrackingScrobbleCoordinator.kt (interfaces only).
use std::sync::Arc;

use crate::core::Core;

use super::tracking_provider::TrackingProviderId;
use super::tracking_writes::{TrackingScrobbleAction, TrackingScrobbleEvent, TrackingScrobbler};

#[derive(Debug)]
pub struct TrackingScrobbleFailure {
    pub provider_id: TrackingProviderId,
    pub cause: anyhow::Error,
}

/// Kotlin `object TrackingScrobbleCoordinator`; `app.tracking.tracking_scrobble_coordinator`.
pub struct TrackingScrobbleCoordinator {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl TrackingScrobbleCoordinator {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn scrobble(&self, _profile_id: i32, _action: TrackingScrobbleAction, _event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> { todo!() }
    pub async fn scrobble_seek(&self, _profile_id: i32, _action: TrackingScrobbleAction, _event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> { todo!() }
}

pub async fn dispatch_tracking_seek_scrobble(_scrobblers: &[Arc<dyn TrackingScrobbler>], _profile_id: i32, _action: TrackingScrobbleAction, _event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> { todo!() }
pub async fn dispatch_tracking_scrobble(_scrobblers: &[Arc<dyn TrackingScrobbler>], _profile_id: i32, _action: TrackingScrobbleAction, _event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> { todo!() }
