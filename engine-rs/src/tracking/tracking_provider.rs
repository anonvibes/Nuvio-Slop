//! Port of features/tracking/TrackingProvider.kt (interfaces only).
use std::collections::HashSet;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::StateFlow;

use super::tracking_reads::{TrackingLibraryProvider, TrackingProgressProvider, TrackingWatchedProvider};
use super::tracking_ratings::TrackingRatingProvider;
use super::tracking_writes::{TrackingHistoryWriter, TrackingListWriter, TrackingScrobbler};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingProviderId { Simkl, Mdblist }

impl TrackingProviderId {
    pub const ENTRIES: [TrackingProviderId; 2] = [TrackingProviderId::Simkl, TrackingProviderId::Mdblist];
    pub fn storage_id(&self) -> &'static str { match self { Self::Simkl => "simkl", Self::Mdblist => "mdblist" } }
    pub fn display_name(&self) -> &'static str { match self { Self::Simkl => "Simkl", Self::Mdblist => "MDBList" } }
    /// Kotlin enum `name`.
    pub fn name(&self) -> &'static str { match self { Self::Simkl => "SIMKL", Self::Mdblist => "MDBLIST" } }
    pub fn from_storage(_value: Option<&str>) -> Option<TrackingProviderId> { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingCapability {
    Authentication, LibraryRead, LibraryWrite, WatchedRead, WatchedWrite,
    ProgressRead, ProgressWrite, Scrobble, Recommendations, Ratings,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingProviderDescriptor {
    pub id: TrackingProviderId,
    pub display_name: String,
    pub capabilities: HashSet<TrackingCapability>,
}

pub trait TrackingProfileStore: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn on_profile_changed(&self);
    fn clear_local_state(&self);
    fn remove_stored_profile(&self, profile_id: i32);
}

pub trait TrackingAuthProvider: TrackingProfileStore {
    fn descriptor(&self) -> TrackingProviderDescriptor;
    fn account_generation(&self) -> i64 { 0 }
    fn is_authenticated(&self) -> StateFlow<bool>;
    fn ensure_loaded(&self);
}

/// Kotlin `object TrackingProviderRegistry`; held as `app.tracking.tracking_provider_registry`.
pub struct TrackingProviderRegistry {
    pub connected_provider_ids: StateFlow<Vec<TrackingProviderId>>,
    #[allow(dead_code)]
    inner: Mutex<RegistryInner>,
}

#[derive(Default)]
#[allow(dead_code)]
struct RegistryInner {
    auth_providers: Vec<Arc<dyn TrackingAuthProvider>>,
    profile_stores: Vec<Arc<dyn TrackingProfileStore>>,
    list_writers: Vec<Arc<dyn TrackingListWriter>>,
    history_writers: Vec<Arc<dyn TrackingHistoryWriter>>,
    scrobblers: Vec<Arc<dyn TrackingScrobbler>>,
    library_providers: Vec<Arc<dyn TrackingLibraryProvider>>,
    watched_providers: Vec<Arc<dyn TrackingWatchedProvider>>,
    progress_providers: Vec<Arc<dyn TrackingProgressProvider>>,
    rating_providers: Vec<Arc<dyn TrackingRatingProvider>>,
}

impl TrackingProviderRegistry {
    pub fn new() -> Self {
        Self { connected_provider_ids: StateFlow::new(Vec::new()), inner: Mutex::new(RegistryInner::default()) }
    }
    pub fn register(&self, _provider: Arc<dyn TrackingAuthProvider>) { todo!() }
    pub fn register_profile_store(&self, _store: Arc<dyn TrackingProfileStore>) { todo!() }
    pub fn register_list_writer(&self, _writer: Arc<dyn TrackingListWriter>) { todo!() }
    pub fn register_history_writer(&self, _writer: Arc<dyn TrackingHistoryWriter>) { todo!() }
    pub fn register_scrobbler(&self, _scrobbler: Arc<dyn TrackingScrobbler>) { todo!() }
    pub fn register_library_provider(&self, _provider: Arc<dyn TrackingLibraryProvider>) { todo!() }
    pub fn register_watched_provider(&self, _provider: Arc<dyn TrackingWatchedProvider>) { todo!() }
    pub fn register_progress_provider(&self, _provider: Arc<dyn TrackingProgressProvider>) { todo!() }
    pub fn register_rating_provider(&self, _provider: Arc<dyn TrackingRatingProvider>) { todo!() }
    pub fn auth_provider(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingAuthProvider>> { todo!() }
    pub fn is_authenticated(&self, _id: TrackingProviderId) -> bool { todo!() }
    pub fn connected_provider_ids_snapshot(&self) -> Vec<TrackingProviderId> { todo!() }
    pub fn scrobbler(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingScrobbler>> { todo!() }
    pub fn library_provider(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingLibraryProvider>> { todo!() }
    pub fn library_providers(&self) -> Vec<Arc<dyn TrackingLibraryProvider>> { todo!() }
    pub fn watched_provider(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingWatchedProvider>> { todo!() }
    pub fn progress_provider(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingProgressProvider>> { todo!() }
    pub fn progress_providers(&self) -> Vec<Arc<dyn TrackingProgressProvider>> { todo!() }
    pub fn rating_provider(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingRatingProvider>> { todo!() }
    pub fn list_writer(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingListWriter>> { todo!() }
    pub fn history_writer(&self, _id: TrackingProviderId) -> Option<Arc<dyn TrackingHistoryWriter>> { todo!() }
    pub fn connected_scrobblers(&self) -> Vec<Arc<dyn TrackingScrobbler>> { todo!() }
    pub fn connected_library_providers(&self) -> Vec<Arc<dyn TrackingLibraryProvider>> { todo!() }
    pub fn connected_watched_providers(&self) -> Vec<Arc<dyn TrackingWatchedProvider>> { todo!() }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn remove_stored_profiles(&self, _profile_ids: &[i32]) { todo!() }
}

impl Default for TrackingProviderRegistry { fn default() -> Self { Self::new() } }
