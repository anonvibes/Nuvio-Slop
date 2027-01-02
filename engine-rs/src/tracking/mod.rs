//! Area `tracking`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: core/tracking, features/tracking, features/simkl, bridge IntegrationsBridge.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod integrations_bridge;
pub mod rewatch_run_position;
pub mod simkl;
pub mod tracking_library_membership;
pub mod tracking_library_sorter;
pub mod tracking_list_manager;
pub mod tracking_media;
pub mod tracking_provider;
pub mod tracking_provider_bootstrap;
pub mod tracking_ratings;
pub mod tracking_reads;
pub mod tracking_refresh_gate;
pub mod tracking_scrobble_coordinator;
pub mod tracking_settings;
pub mod tracking_sources;
pub mod tracking_writes;

pub use rewatch_run_position::*;
pub use simkl::*;
pub use tracking_library_membership::*;
pub use tracking_library_sorter::*;
pub use tracking_list_manager::*;
pub use tracking_media::*;
pub use tracking_provider::*;
pub use tracking_provider_bootstrap::*;
pub use tracking_ratings::*;
pub use tracking_reads::*;
pub use tracking_refresh_gate::*;
pub use tracking_scrobble_coordinator::*;
pub use tracking_settings::*;
pub use tracking_sources::*;
pub use tracking_writes::*;

pub struct Service {
    pub tracking_provider_registry: TrackingProviderRegistry,
    pub tracking_settings_repository: TrackingSettingsRepository,
    pub tracking_ratings: TrackingRatings,
    pub tracking_scrobble_coordinator: TrackingScrobbleCoordinator,
    pub simkl_auth_repository: SimklAuthRepository,
    pub simkl_sync_repository: SimklSyncRepository,
    pub simkl_anime_watched_fallback: SimklAnimeWatchedFallback,
    pub simkl_api: SimklApiClient,
    pub simkl_progress_repository: SimklProgressRepository,
    pub simkl_library_repository: SimklLibraryRepository,
    pub simkl_related_repository: SimklRelatedRepository,
    pub simkl_rewatch_consent: SimklRewatchConsentRepository,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            tracking_provider_registry: TrackingProviderRegistry::new(),
            tracking_settings_repository: TrackingSettingsRepository::new(core.clone()),
            tracking_ratings: TrackingRatings::new(core.clone()),
            tracking_scrobble_coordinator: TrackingScrobbleCoordinator::new(core.clone()),
            simkl_auth_repository: SimklAuthRepository::new(core.clone()),
            simkl_sync_repository: SimklSyncRepository::new(core.clone()),
            simkl_anime_watched_fallback: SimklAnimeWatchedFallback::new(core.clone()),
            simkl_api: SimklApiClient::new(core.clone()),
            simkl_progress_repository: SimklProgressRepository::new(core.clone()),
            simkl_library_repository: SimklLibraryRepository::new(core.clone()),
            simkl_related_repository: SimklRelatedRepository::new(core.clone()),
            simkl_rewatch_consent: SimklRewatchConsentRepository::default(),
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    ensure_tracking_providers_registered(app);
    integrations_bridge::register(app, bridge);
}
