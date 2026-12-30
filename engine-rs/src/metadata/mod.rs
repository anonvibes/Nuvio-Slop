//! Area `metadata` (Kotlin features/mdblist, features/tmdb, bridge MetadataSettingsBridge).
//! See engine-rs/PORTING.md before adding code here.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod mdblist;
pub mod metadata_settings_bridge;
pub mod progressive_tmdb_enrichment;
pub mod tmdb_age_ratings;
pub mod tmdb_images;
pub mod tmdb_metadata_service;
pub mod tmdb_service;
pub mod tmdb_settings;

pub use mdblist::*;
pub use progressive_tmdb_enrichment::*;
pub use tmdb_age_ratings::*;
pub use tmdb_images::{build_image_url, tmdb_image_languages};
pub use tmdb_metadata_service::*;
pub use tmdb_service::{build_tmdb_url, TmdbEntityBrowseData, TmdbEntityHeader, TmdbEntityKind, TmdbEntityMediaType, TmdbEntityRail, TmdbEntityRailPageResult, TmdbEntityRailType, TmdbService};
pub use tmdb_settings::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub tmdb_settings_storage: TmdbSettingsStorage,
    pub tmdb_settings_repository: TmdbSettingsRepository,
    pub tmdb_transport: TmdbTransport,
    pub tmdb_service: TmdbService,
    pub tmdb_metadata_service: TmdbMetadataService,
    pub mdb_list_settings_storage: MdbListSettingsStorage,
    pub mdb_list_settings_repository: MdbListSettingsRepository,
    pub mdb_list_metadata_service: MdbListMetadataService,
    pub mdb_list_tracker: MdbListTracker,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            tmdb_settings_storage: TmdbSettingsStorage::new(core.clone()),
            tmdb_settings_repository: TmdbSettingsRepository::new(core.clone()),
            tmdb_transport: TmdbTransport::new(core.clone()),
            tmdb_service: TmdbService::new(core.clone()),
            tmdb_metadata_service: TmdbMetadataService::new(core.clone()),
            mdb_list_settings_storage: MdbListSettingsStorage::new(core.clone()),
            mdb_list_settings_repository: MdbListSettingsRepository::new(core.clone()),
            mdb_list_metadata_service: MdbListMetadataService::new(core.clone()),
            mdb_list_tracker: MdbListTracker::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    metadata_settings_bridge::register(app, bridge);
}
