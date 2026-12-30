//! Port of features/tracking/TrackingSources.kt (interfaces only).
use serde::{Deserialize, Serialize};

use crate::library::LibrarySourceMode;

use super::tracking_provider::TrackingProviderId;

/// Default is NUVIO_SYNC (Kotlin DEFAULT_WATCH_PROGRESS_SOURCE).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WatchProgressSource { Simkl, #[default] NuvioSync, Mdblist }

impl WatchProgressSource {
    pub fn name(&self) -> &'static str { match self { Self::Simkl => "SIMKL", Self::NuvioSync => "NUVIO_SYNC", Self::Mdblist => "MDBLIST" } }
    pub fn provider_id(&self) -> Option<TrackingProviderId> {
        match self { Self::Simkl => Some(TrackingProviderId::Simkl), Self::Mdblist => Some(TrackingProviderId::Mdblist), Self::NuvioSync => None }
    }
    pub fn from_storage(value: Option<&str>) -> WatchProgressSource {
        [Self::Simkl, Self::NuvioSync, Self::Mdblist].into_iter().find(|s| Some(s.name()) == value).unwrap_or(DEFAULT_WATCH_PROGRESS_SOURCE)
    }
}

pub const DEFAULT_WATCH_PROGRESS_SOURCE: WatchProgressSource = WatchProgressSource::NuvioSync;
pub const DEFAULT_LIBRARY_SOURCE_MODE: LibrarySourceMode = LibrarySourceMode::Local;

pub fn library_source_mode_from_storage(value: Option<&str>) -> LibrarySourceMode {
    match value {
        Some("SIMKL") => LibrarySourceMode::Simkl,
        Some("MDBLIST") => LibrarySourceMode::Mdblist,
        _ => DEFAULT_LIBRARY_SOURCE_MODE,
    }
}

/// Kotlin extension `LibrarySourceMode.providerId`.
pub fn library_source_mode_provider_id(mode: LibrarySourceMode) -> Option<TrackingProviderId> {
    match mode {
        LibrarySourceMode::Local => None,
        LibrarySourceMode::Simkl => Some(TrackingProviderId::Simkl),
        LibrarySourceMode::Mdblist => Some(TrackingProviderId::Mdblist),
    }
}

pub fn effective_watch_progress_source(
    requested_source: WatchProgressSource,
    is_provider_authenticated: impl Fn(TrackingProviderId) -> bool,
) -> WatchProgressSource {
    match requested_source.provider_id() {
        Some(id) if is_provider_authenticated(id) => requested_source,
        _ => WatchProgressSource::NuvioSync,
    }
}

pub fn effective_library_source_mode(
    requested_source: LibrarySourceMode,
    is_provider_authenticated: impl Fn(TrackingProviderId) -> bool,
) -> LibrarySourceMode {
    match library_source_mode_provider_id(requested_source) {
        Some(id) if is_provider_authenticated(id) => requested_source,
        _ => LibrarySourceMode::Local,
    }
}
