//! Port of features/tracking/TrackingProvider.kt (interfaces only).
use std::collections::{BTreeMap, HashMap, HashSet};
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
    pub fn from_storage(value: Option<&str>) -> Option<TrackingProviderId> {
        let value = value?.trim();
        Self::ENTRIES.into_iter().find(|p| p.storage_id().eq_ignore_ascii_case(value) || p.name().eq_ignore_ascii_case(value))
    }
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
    inner: Mutex<RegistryInner>,
}

#[derive(Default)]
struct RegistryInner {
    // Vectors keep Kotlin's linked-map insertion order.
    auth_providers: Vec<Arc<dyn TrackingAuthProvider>>,
    auth_observations: HashMap<TrackingProviderId, tokio::task::JoinHandle<()>>,
    profile_stores: Vec<Arc<dyn TrackingProfileStore>>,
    list_writers: BTreeMap<TrackingProviderId, Arc<dyn TrackingListWriter>>,
    history_writers: BTreeMap<TrackingProviderId, Arc<dyn TrackingHistoryWriter>>,
    scrobblers: BTreeMap<TrackingProviderId, Arc<dyn TrackingScrobbler>>,
    library_providers: BTreeMap<TrackingProviderId, Arc<dyn TrackingLibraryProvider>>,
    watched_providers: BTreeMap<TrackingProviderId, Arc<dyn TrackingWatchedProvider>>,
    progress_providers: BTreeMap<TrackingProviderId, Arc<dyn TrackingProgressProvider>>,
    rating_providers: BTreeMap<TrackingProviderId, Arc<dyn TrackingRatingProvider>>,
}

/// An auth provider seen as a profile store (Kotlin `profileStores += provider`).
struct AuthProfileStore(Arc<dyn TrackingAuthProvider>);

impl TrackingProfileStore for AuthProfileStore {
    fn provider_id(&self) -> TrackingProviderId { self.0.provider_id() }
    fn on_profile_changed(&self) { self.0.on_profile_changed() }
    fn clear_local_state(&self) { self.0.clear_local_state() }
    fn remove_stored_profile(&self, profile_id: i32) { self.0.remove_stored_profile(profile_id) }
}

impl TrackingProviderRegistry {
    pub fn new() -> Self {
        Self { connected_provider_ids: StateFlow::new(Vec::new()), inner: Mutex::new(RegistryInner::default()) }
    }

    /// Needs a tokio runtime: it observes the provider's sign-in state.
    pub fn register(&self, provider: Arc<dyn TrackingAuthProvider>) {
        let id = provider.descriptor().id;
        {
            let mut inner = self.inner.lock();
            match inner.auth_providers.iter().position(|p| p.descriptor().id == id) {
                Some(index) => inner.auth_providers[index] = provider.clone(),
                None => inner.auth_providers.push(provider.clone()),
            }
            if let Some(previous) = inner.auth_observations.remove(&id) {
                previous.abort();
            }
        }
        self.register_profile_store(Arc::new(AuthProfileStore(provider.clone())));
        let connected = self.connected_provider_ids.clone();
        let job = provider.is_authenticated().collect(move |is_authenticated| {
            let connected = connected.clone();
            async move {
                connected.modify(|ids| {
                    if !is_authenticated {
                        ids.retain(|p| *p != id);
                    } else if !ids.contains(&id) {
                        ids.push(id);
                    }
                });
            }
        });
        self.inner.lock().auth_observations.insert(id, job);
    }

    pub fn register_profile_store(&self, store: Arc<dyn TrackingProfileStore>) {
        let mut inner = self.inner.lock();
        let same = |held: &Arc<dyn TrackingProfileStore>| std::ptr::eq(Arc::as_ptr(held) as *const u8, Arc::as_ptr(&store) as *const u8);
        if !inner.profile_stores.iter().any(same) {
            inner.profile_stores.push(store);
        }
    }

    pub fn register_list_writer(&self, writer: Arc<dyn TrackingListWriter>) {
        self.inner.lock().list_writers.insert(writer.provider_id(), writer);
    }
    pub fn register_history_writer(&self, writer: Arc<dyn TrackingHistoryWriter>) {
        self.inner.lock().history_writers.insert(writer.provider_id(), writer);
    }
    pub fn register_scrobbler(&self, scrobbler: Arc<dyn TrackingScrobbler>) {
        self.inner.lock().scrobblers.insert(scrobbler.provider_id(), scrobbler);
    }
    pub fn register_library_provider(&self, provider: Arc<dyn TrackingLibraryProvider>) {
        self.inner.lock().library_providers.insert(provider.provider_id(), provider);
    }
    pub fn register_watched_provider(&self, provider: Arc<dyn TrackingWatchedProvider>) {
        self.inner.lock().watched_providers.insert(TrackingWatchedProvider::provider_id(provider.as_ref()), provider);
    }
    pub fn register_progress_provider(&self, provider: Arc<dyn TrackingProgressProvider>) {
        self.inner.lock().progress_providers.insert(provider.provider_id(), provider);
    }
    pub fn register_rating_provider(&self, provider: Arc<dyn TrackingRatingProvider>) {
        self.inner.lock().rating_providers.insert(provider.provider_id(), provider);
    }

    pub fn auth_provider(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingAuthProvider>> {
        self.inner.lock().auth_providers.iter().find(|p| p.descriptor().id == id).cloned()
    }
    pub fn is_authenticated(&self, id: TrackingProviderId) -> bool {
        self.auth_provider(id).is_some_and(|p| {
            p.ensure_loaded();
            p.is_authenticated().value()
        })
    }
    pub fn connected_provider_ids_snapshot(&self) -> Vec<TrackingProviderId> {
        self.ensure_loaded();
        self.provider_snapshot().into_iter().filter(|p| p.is_authenticated().value()).map(|p| p.descriptor().id).collect()
    }
    pub fn scrobbler(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingScrobbler>> {
        self.inner.lock().scrobblers.get(&id).cloned()
    }
    pub fn library_provider(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingLibraryProvider>> {
        self.inner.lock().library_providers.get(&id).cloned()
    }
    pub fn library_providers(&self) -> Vec<Arc<dyn TrackingLibraryProvider>> {
        self.inner.lock().library_providers.values().cloned().collect()
    }
    pub fn watched_provider(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingWatchedProvider>> {
        self.inner.lock().watched_providers.get(&id).cloned()
    }
    pub fn progress_provider(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingProgressProvider>> {
        self.inner.lock().progress_providers.get(&id).cloned()
    }
    pub fn progress_providers(&self) -> Vec<Arc<dyn TrackingProgressProvider>> {
        self.inner.lock().progress_providers.values().cloned().collect()
    }
    pub fn rating_provider(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingRatingProvider>> {
        self.inner.lock().rating_providers.get(&id).cloned()
    }
    pub fn list_writer(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingListWriter>> {
        self.inner.lock().list_writers.get(&id).cloned()
    }
    pub fn history_writer(&self, id: TrackingProviderId) -> Option<Arc<dyn TrackingHistoryWriter>> {
        self.inner.lock().history_writers.get(&id).cloned()
    }
    pub fn connected_scrobblers(&self) -> Vec<Arc<dyn TrackingScrobbler>> {
        let candidates: Vec<_> = self.inner.lock().scrobblers.clone().into_iter().collect();
        self.connected_ports(candidates, TrackingCapability::Scrobble)
    }
    pub fn connected_library_providers(&self) -> Vec<Arc<dyn TrackingLibraryProvider>> {
        let candidates: Vec<_> = self.inner.lock().library_providers.clone().into_iter().collect();
        self.connected_ports(candidates, TrackingCapability::LibraryRead)
    }
    pub fn connected_watched_providers(&self) -> Vec<Arc<dyn TrackingWatchedProvider>> {
        let candidates: Vec<_> = self.inner.lock().watched_providers.clone().into_iter().collect();
        self.connected_ports(candidates, TrackingCapability::WatchedRead)
    }
    pub fn ensure_loaded(&self) {
        self.provider_snapshot().iter().for_each(|p| p.ensure_loaded());
    }
    pub fn on_profile_changed(&self) {
        self.profile_store_snapshot().iter().for_each(|s| s.on_profile_changed());
    }
    pub fn clear_local_state(&self) {
        self.profile_store_snapshot().iter().for_each(|s| s.clear_local_state());
    }
    pub fn remove_stored_profiles(&self, profile_ids: &[i32]) {
        let stores = self.profile_store_snapshot();
        for profile_id in profile_ids {
            stores.iter().for_each(|s| s.remove_stored_profile(*profile_id));
        }
    }

    fn provider_snapshot(&self) -> Vec<Arc<dyn TrackingAuthProvider>> {
        self.inner.lock().auth_providers.clone()
    }
    fn profile_store_snapshot(&self) -> Vec<Arc<dyn TrackingProfileStore>> {
        self.inner.lock().profile_stores.clone()
    }
    /// `candidates` come from a BTreeMap, so they are already in provider order.
    fn connected_ports<T>(&self, candidates: Vec<(TrackingProviderId, T)>, capability: TrackingCapability) -> Vec<T> {
        candidates
            .into_iter()
            .filter(|(id, _)| {
                self.auth_provider(*id).is_some_and(|p| {
                    p.descriptor().capabilities.contains(&capability) && {
                        p.ensure_loaded();
                        p.is_authenticated().value()
                    }
                })
            })
            .map(|(_, port)| port)
            .collect()
    }
}

impl Default for TrackingProviderRegistry { fn default() -> Self { Self::new() } }
