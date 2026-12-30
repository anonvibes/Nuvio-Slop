//! Port of core/tracking/TrackingProviderBootstrap.kt, plus the registrations the Kotlin Simkl
//! objects perform in their `init` blocks.
use std::sync::Arc;

use crate::app::App;

use super::simkl::{
    SimklAuthProviderPort, SimklMutationPort, SimklProfileStorePort, SimklRatingsPort, SimklTrackingLibraryProvider,
    SimklTrackingProgressProvider, SimklWatchedSyncAdapter,
};

/// Kotlin `ensureTrackingProvidersRegistered()`; idempotent. Needs a tokio runtime.
pub fn ensure_tracking_providers_registered(app: &App) {
    let registry = &app.tracking.tracking_provider_registry;
    let core = app.core.clone();
    static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _guard = LOCK.lock();
    if registry.library_provider(super::tracking_provider::TrackingProviderId::Simkl).is_some() {
        return;
    }
    app.metadata.mdb_list_tracker.register();
    registry.register(Arc::new(SimklAuthProviderPort::new(core.clone())));
    registry.register_profile_store(Arc::new(SimklProfileStorePort::new(core.clone())));
    let writer = Arc::new(SimklMutationPort::new(core.clone()));
    registry.register_list_writer(writer.clone());
    registry.register_history_writer(writer.clone());
    registry.register_scrobbler(writer);
    app.tracking.simkl_progress_repository.start_observing();
    app.tracking.simkl_library_repository.start_observing();
    let watched = Arc::new(SimklWatchedSyncAdapter::new(core.clone()));
    watched.start_observing(app);
    registry.register_library_provider(Arc::new(SimklTrackingLibraryProvider::new(core.clone())));
    registry.register_watched_provider(watched);
    registry.register_progress_provider(Arc::new(SimklTrackingProgressProvider::new(core.clone())));
    registry.register_rating_provider(Arc::new(SimklRatingsPort::new(core)));
}
