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
    pub fn from_storage(_value: Option<&str>) -> WatchProgressSource { todo!() }
}

pub const DEFAULT_WATCH_PROGRESS_SOURCE: WatchProgressSource = WatchProgressSource::NuvioSync;
pub const DEFAULT_LIBRARY_SOURCE_MODE: LibrarySourceMode = LibrarySourceMode::Local;

pub fn library_source_mode_from_storage(_value: Option<&str>) -> LibrarySourceMode { todo!() }

/// Kotlin extension `LibrarySourceMode.providerId`.
pub fn library_source_mode_provider_id(_mode: LibrarySourceMode) -> Option<TrackingProviderId> { todo!() }

pub fn effective_watch_progress_source(
    _requested_source: WatchProgressSource,
    _is_provider_authenticated: impl Fn(TrackingProviderId) -> bool,
) -> WatchProgressSource { todo!() }

pub fn effective_library_source_mode(
    _requested_source: LibrarySourceMode,
    _is_provider_authenticated: impl Fn(TrackingProviderId) -> bool,
) -> LibrarySourceMode { todo!() }
