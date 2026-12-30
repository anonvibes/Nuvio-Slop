//! LibraryRepository.kt (+ LibraryLocalState, LibraryStorage, LibraryStoragePayload, LibrarySyncReconciler,
//! LibraryProviderOrders as private helpers in later files).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingLibraryTab, TrackingMembershipApplyResult, TrackingProviderId, TrackingRefreshIntent};
use super::library_models::{LibraryItem, LibraryUiState};

/// Kotlin `LOCAL_LIBRARY_LIST_KEY`.
pub const LOCAL_LIBRARY_LIST_KEY: &str = "local";

pub struct LibraryRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<LibraryUiState>,
}

impl LibraryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(LibraryUiState::default()) }
    }

    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self, profile_id: i32) { let _ = profile_id; todo!() }
    pub fn clear_local_state(&self) { todo!() }

    /// Kotlin default `refreshIntent = TrackingRefreshIntent.AUTOMATIC`.
    pub async fn pull_from_server(&self, profile_id: i32, refresh_intent: TrackingRefreshIntent) {
        let _ = (profile_id, refresh_intent);
        todo!()
    }

    /// Kotlin default `confirmedRemovalProviders = emptySet()`.
    pub async fn toggle_saved(
        &self,
        item: LibraryItem,
        confirmed_removal_providers: BTreeSet<TrackingProviderId>,
    ) -> anyhow::Result<TrackingMembershipApplyResult> {
        let _ = (item, confirmed_removal_providers);
        todo!()
    }

    pub fn save(&self, item: LibraryItem) { let _ = item; todo!() }
    pub fn remove(&self, id: &str) { let _ = id; todo!() }
    /// Kotlin `isSaved(id, type = null)`.
    pub fn is_saved(&self, id: &str, r#type: Option<&str>) -> bool { let _ = (id, r#type); todo!() }
    pub fn saved_item(&self, id: &str) -> Option<LibraryItem> { let _ = id; todo!() }
    /// Kotlin `libraryListTabs(item = null)`.
    pub fn library_list_tabs(&self, item: Option<&LibraryItem>) -> Vec<TrackingLibraryTab> { let _ = item; todo!() }

    pub async fn get_membership_snapshot(&self, item: &LibraryItem) -> BTreeMap<String, bool> {
        let _ = item;
        todo!()
    }

    pub async fn apply_membership_changes(
        &self,
        item: LibraryItem,
        desired_membership: BTreeMap<String, bool>,
        confirmed_removal_providers: BTreeSet<TrackingProviderId>,
    ) -> anyhow::Result<TrackingMembershipApplyResult> {
        let _ = (item, desired_membership, confirmed_removal_providers);
        todo!()
    }
}

/// Kotlin `String.toLibraryDisplayTitle()`.
pub fn to_library_display_title(value: &str) -> String { let _ = value; todo!() }
/// Kotlin `localLibraryListTab()`.
pub fn local_library_list_tab() -> TrackingLibraryTab { todo!() }
/// Kotlin `libraryTabsWithLocal(providerTabs)`.
pub fn library_tabs_with_local(provider_tabs: Vec<TrackingLibraryTab>) -> Vec<TrackingLibraryTab> { let _ = provider_tabs; todo!() }
