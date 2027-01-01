//! Area `content`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: features/addons, features/details(+components), features/shuffle, features/trailer,
//! features/calendar, and the bridges CalendarBridge, DetailsExtrasBridge, RandomPickBridge, UserBrowser.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod addon_events;
pub mod addon_manifest_cache;
pub mod addon_manifest_parser;
pub mod addon_models;
pub mod addon_platform;
pub mod addon_repository;
mod bridge;
pub mod calendar;
mod json;
pub mod meta_details_helpers;
pub mod meta_details_models;
pub mod meta_details_repository;
pub mod meta_screen_settings;
pub mod profile_addon_import;
pub mod shuffle;
pub mod trailer;

pub use addon_events::*;
pub use addon_manifest_cache::*;
pub use addon_manifest_parser::*;
pub use addon_models::*;
pub use addon_platform::*;
pub use addon_repository::*;
pub use bridge::{calendar_snapshot, pick_random_title, pickable_catalogs, watched_snapshot, PickableCatalog};
pub use calendar::*;
pub(crate) use json::content;
pub(crate) use json::string_list;
pub use meta_details_helpers::*;
pub use meta_details_models::*;
pub use meta_details_repository::*;
pub use meta_screen_settings::*;
pub use profile_addon_import::*;
pub use shuffle::*;
pub use trailer::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub addon_repository: AddonRepository,
    pub addon_manifest_cache: AddonManifestCache,
    pub addon_event_dispatcher: AddonEventDispatcher,
    pub meta_details_repository: MetaDetailsRepository,
    pub meta_screen_settings_repository: MetaScreenSettingsRepository,
    pub meta_screen_settings_storage: MetaScreenSettingsStorage,
    pub episode_shuffle_repository: EpisodeShuffleRepository,
    pub episode_shuffle_storage: EpisodeShuffleStorage,
    pub trailer_playback_resolver: TrailerPlaybackResolver,
    pub calendar_repository: CalendarRepository,
    pub calendar_storage: CalendarStorage,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            addon_repository: AddonRepository::new(core.clone()),
            addon_manifest_cache: AddonManifestCache::new(core.clone()),
            addon_event_dispatcher: AddonEventDispatcher::new(core.clone()),
            meta_details_repository: MetaDetailsRepository::new(core.clone()),
            meta_screen_settings_repository: MetaScreenSettingsRepository::new(core.clone()),
            meta_screen_settings_storage: MetaScreenSettingsStorage::new(core.clone()),
            episode_shuffle_repository: EpisodeShuffleRepository::new(core.clone()),
            episode_shuffle_storage: EpisodeShuffleStorage::new(core.clone()),
            trailer_playback_resolver: TrailerPlaybackResolver::new(core.clone()),
            calendar_repository: CalendarRepository::new(core.clone()),
            calendar_storage: CalendarStorage::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    bridge::register(app, bridge);
}
