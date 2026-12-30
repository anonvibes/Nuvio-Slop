//! Port of features/tracking/TrackingScrobbleCoordinator.kt (interfaces only).
use std::sync::Arc;

use crate::core::Core;

use super::tracking_provider::TrackingProviderId;
use super::tracking_writes::{TrackingScrobbleAction, TrackingScrobbleEvent, TrackingScrobbler, TrackingSeekScrobblePolicy};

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
    pub async fn scrobble(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> {
        self.send(profile_id, action, event, false).await
    }
    pub async fn scrobble_seek(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> {
        self.send(profile_id, action, event, true).await
    }

    async fn send(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent, seek: bool) -> Vec<TrackingScrobbleFailure> {
        let app = self.core.app();
        if profile_id != app.account.profile_repository.active_profile_id() {
            return Vec::new();
        }
        let registry = &app.tracking.tracking_provider_registry;
        registry.ensure_loaded();
        let scrobblers = registry.connected_scrobblers();
        let failures = if seek {
            dispatch_tracking_seek_scrobble(&scrobblers, profile_id, action, event).await
        } else {
            dispatch_tracking_scrobble(&scrobblers, profile_id, action, event).await
        };
        let label = if seek { "seek scrobble" } else { "scrobble" };
        for failure in &failures {
            crate::core::log::line(
                "TrackingScrobble",
                &format!("{} {label} {} failed: {}", failure.provider_id.storage_id(), action.wire_value(), failure.cause),
            );
        }
        failures
    }
}

pub async fn dispatch_tracking_seek_scrobble(scrobblers: &[Arc<dyn TrackingScrobbler>], profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> {
    let restarting: Vec<_> = scrobblers
        .iter()
        .filter(|s| s.seek_scrobble_policy() == TrackingSeekScrobblePolicy::StopAndRestart)
        .cloned()
        .collect();
    dispatch_tracking_scrobble(&restarting, profile_id, action, event).await
}

pub async fn dispatch_tracking_scrobble(scrobblers: &[Arc<dyn TrackingScrobbler>], profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> Vec<TrackingScrobbleFailure> {
    futures::future::join_all(scrobblers.iter().map(|scrobbler| async move {
        scrobbler
            .scrobble(profile_id, action, event)
            .await
            .err()
            .map(|cause| TrackingScrobbleFailure { provider_id: scrobbler.provider_id(), cause })
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}
