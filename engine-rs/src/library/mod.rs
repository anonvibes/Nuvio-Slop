//! Area `library`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: features/library (+sync), features/downloads, features/cloud,
//! bridge LibraryExtrasBridge, bridge/features DownloadsBridge.

#![allow(non_camel_case_types, clippy::upper_case_acronyms)]

use std::sync::Arc;

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, MethodOptions};
use crate::core::{Core, StateFlow};

pub mod cloud_library_models;
pub mod cloud_library_repository;
pub mod data_use_preset;
pub mod download_quality_options_loader;
pub mod download_subtitles;
pub mod downloads_platform_downloader;
pub mod download_filter_models;
pub mod download_filter_settings_repository;
pub mod downloads_bridge;
pub mod downloads_models;
pub mod downloads_repository;
pub mod library_display_settings;
pub mod library_extras_bridge;
pub mod library_local_state;
pub mod library_sync;
pub mod library_models;
pub mod library_repository;
pub mod library_watched;

pub use cloud_library_models::*;
pub use cloud_library_repository::*;
pub use data_use_preset::*;
pub use download_quality_options_loader::*;
pub use download_filter_models::*;
pub use download_filter_settings_repository::*;
pub use downloads_bridge::*;
pub use downloads_models::*;
pub use downloads_repository::*;
pub use library_display_settings::*;
pub use library_extras_bridge::*;
pub use library_local_state::*;
pub use library_sync::*;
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
            downloads_bridge: DownloadsBridge::new(core.clone()),
            library_extras_bridge: LibraryExtrasBridge::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// `library.snapshot/add/remove` and topic "library" belong to the runtime; so do `downloads.enqueue/
/// qualityOptions/startQuality/play`.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in DOWNLOAD_METHODS {
        let app = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params, _ctx| {
            let app = app.clone();
            async move {
                let reply = app.library.downloads_bridge.dispatch(&app, method, &params).await?;
                reply.ok_or_else(|| BridgeError::failed("Unknown method"))
            }
        });
    }
    for method in EXTRAS_METHODS {
        let app = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params, _ctx| {
            let app = app.clone();
            async move { app.library.library_extras_bridge.dispatch(method, &params).await }
        });
    }
    let snapshots = app.clone();
    bridge.register_snapshot("downloads", move || {
        let app = snapshots.clone();
        async move { Some(app.library.downloads_bridge.snapshot()) }
    });
    let snapshots = app.clone();
    bridge.register_snapshot("libraryExtras", move || {
        let app = snapshots.clone();
        async move { Some(app.library.library_extras_bridge.snapshot()) }
    });
    let snapshots = app.clone();
    bridge.register_snapshot("cloud", move || {
        let app = snapshots.clone();
        async move { Some(app.library.library_extras_bridge.cloud_snapshot()) }
    });

    LibraryRepository::start_observers(app);

    let library = &app.library;
    on_change(app, &library.library_extras_bridge.changes, emit_extras);
    on_change(app, &library.library_repository.ui_state, emit_extras);
    on_change(app, &library.library_display_settings_repository.ui_state, emit_extras);
    on_change(app, &library.cloud_library_repository.ui_state, emit_cloud);
    on_change(app, &library.downloads_repository.ui_state, emit_downloads);
    on_change(app, &library.download_filter_settings_repository.ui_state, emit_downloads);
    // Watch state is part of each download row, so it only matters while there are downloads.
    on_change(app, &app.watch.watch_progress_repository.ui_state, emit_downloads_if_any);
    on_change(app, &app.watch.watched_repository.ui_state, emit_downloads_if_any);
}

const DOWNLOAD_METHODS: [&str; 16] = [
    "downloads.snapshot",
    "downloads.pause",
    "downloads.resume",
    "downloads.retry",
    "downloads.remove",
    "downloads.pauseAll",
    "downloads.resumeAll",
    "downloads.markSeen",
    "downloads.openFolder",
    "downloads.filter.setMaxSizeBytes",
    "downloads.filter.setShowUnknownSize",
    "downloads.filter.setBitrateLimitEnabled",
    "downloads.filter.setDataUse",
    "downloads.filter.setTierBitrateKbps",
    "downloads.filter.setScaleBitrateByCodec",
    "downloads.filter.reset",
];

const EXTRAS_METHODS: [&str; 5] = ["library.extras", "library.setLayout", "library.setSort", "cloud.snapshot", "cloud.refresh"];

fn emit_extras(app: &Arc<App>) {
    app.core.bridge.emit("libraryExtras", app.library.library_extras_bridge.snapshot());
}

fn emit_cloud(app: &Arc<App>) {
    app.core.bridge.emit("cloud", app.library.library_extras_bridge.cloud_snapshot());
}

fn emit_downloads(app: &Arc<App>) {
    app.core.bridge.emit("downloads", app.library.downloads_bridge.snapshot());
}

fn emit_downloads_if_any(app: &Arc<App>) {
    if app.library.downloads_repository.ui_state.with(|s| !s.items.is_empty()) {
        emit_downloads(app);
    }
}

/// Runs `emit` on every change after the current value. Kotlin `later`: these only keep other pages up
/// to date, so they stay out of the way of the launch; changes made while waiting are sent afterwards.
fn on_change<T: Clone + Send + Sync + 'static>(app: &Arc<App>, flow: &StateFlow<T>, emit: fn(&Arc<App>)) {
    let mut rx = flow.subscribe();
    let app = app.clone();
    rx.borrow_and_update();
    tokio::spawn(async move {
        app.runtime.desktop_bridge_runtime.wait_for_screens().await;
        while rx.changed().await.is_ok() {
            rx.borrow_and_update();
            emit(&app);
        }
    });
}
