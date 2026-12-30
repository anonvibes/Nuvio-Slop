//! Area `library`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: features/library (+sync), features/downloads, features/cloud,
//! bridge LibraryExtrasBridge, bridge/features DownloadsBridge.

#![allow(non_camel_case_types, clippy::upper_case_acronyms)]

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod cloud_library_models;
pub mod cloud_library_repository;
pub mod data_use_preset;
pub mod download_filter_models;
pub mod download_filter_settings_repository;
pub mod downloads_bridge;
pub mod downloads_models;
pub mod downloads_repository;
pub mod library_display_settings;
pub mod library_extras_bridge;
pub mod library_models;
pub mod library_repository;
pub mod library_watched;

pub use cloud_library_models::*;
pub use cloud_library_repository::*;
pub use data_use_preset::*;
pub use download_filter_models::*;
pub use download_filter_settings_repository::*;
pub use downloads_bridge::*;
pub use downloads_models::*;
pub use downloads_repository::*;
pub use library_display_settings::*;
pub use library_extras_bridge::*;
pub use library_models::*;
pub use library_repository::*;
pub use library_watched::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub library_repository: LibraryRepository,
    pub library_display_settings_repository: LibraryDisplaySettingsRepository,
    pub downloads_repository: DownloadsRepository,
    pub download_filter_settings_repository: DownloadFilterSettingsRepository,
    pub download_filter_settings_storage: DownloadFilterSettingsStorage,
    pub cloud_library_repository: CloudLibraryRepository,
    pub downloads_bridge: DownloadsBridge,
    pub library_extras_bridge: LibraryExtrasBridge,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            library_repository: LibraryRepository::new(core.clone()),
            library_display_settings_repository: LibraryDisplaySettingsRepository::new(core.clone()),
            downloads_repository: DownloadsRepository::new(core.clone()),
            download_filter_settings_repository: new_download_filter_settings_repository(core.clone()),
            download_filter_settings_storage: DownloadFilterSettingsStorage::new(core.clone()),
            cloud_library_repository: CloudLibraryRepository::new(core.clone()),
            downloads_bridge: DownloadsBridge,
            library_extras_bridge: LibraryExtrasBridge::new(),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Stage 2 registers: downloads.* (DownloadsBridge), library.extras/setLayout/setSort, cloud.* (LibraryExtrasBridge),
/// topics "downloads", "downloadFilter", "libraryExtras", and the library methods/topics owned here.
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
