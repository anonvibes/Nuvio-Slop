//! Port of features/tracking/TrackingReads.kt (interfaces only).
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::core::StateFlow;
use crate::library::{LibraryItem, LibrarySection};
use crate::watch::{WatchProgressEntry, WatchedSyncAdapter};

use super::tracking_library_membership::{TrackingMembershipRemovalConfirmation, TrackingMembershipResolution};
use super::tracking_list_manager::{LibraryListPrivacy, TrackingListManager};
use super::tracking_library_sorter::TrackingLibrarySorter;
use super::tracking_provider::TrackingProviderId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingLibraryTabKind { Watchlist, Personal, Status, External }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingLibraryTab {
    pub key: String,
    pub title: String,
    pub provider_id: Option<TrackingProviderId>,
    pub kind: TrackingLibraryTabKind,
    #[serde(default)] pub selection_group: Option<String>,
    #[serde(default)] pub supported_content_types: Option<Vec<String>>,
    #[serde(default = "yes")] pub is_membership_destination: bool,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub privacy: Option<LibraryListPrivacy>,
}
fn yes() -> bool { true }

impl TrackingLibraryTab {
    pub fn supports_content_type(&self, content_type: &str) -> bool {
        self.supported_content_types
            .as_ref()
            .is_none_or(|types| types.iter().any(|t| t.to_lowercase() == content_type.to_lowercase()))
    }
    pub fn membership_title(&self) -> String {
        match self.provider_id {
            Some(id) => format!("{} \u{b7} {}", id.display_name(), self.title),
            None => self.title.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackingLibrarySnapshot {
    pub items: Vec<LibraryItem>,
    pub sections: Vec<LibrarySection>,
    pub tabs: Vec<TrackingLibraryTab>,
    pub has_loaded: bool,
    pub is_loading: bool,
    pub error_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingRefreshIntent { Automatic, UserInitiated, Invalidated }

/// Kotlin `Flow<Unit>` change streams are a counter bumped on every change.
pub type ChangeSignal = StateFlow<u64>;

#[async_trait]
pub trait TrackingLibraryProvider: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn list_sorter(&self) -> Option<Arc<dyn TrackingLibrarySorter>> { None }
    fn list_manager(&self) -> Option<Arc<dyn TrackingListManager>>;
    fn changes(&self) -> ChangeSignal;
    fn connection_refresh_intent(&self) -> TrackingRefreshIntent;
    fn ensure_loaded(&self);
    fn prepare(&self) {}
    fn on_profile_changed(&self) {}
    fn clear_local_state(&self) {}
    async fn refresh(&self, intent: TrackingRefreshIntent) -> anyhow::Result<()>;
    fn snapshot(&self) -> TrackingLibrarySnapshot;
    fn contains(&self, content_id: &str, content_type: Option<&str>) -> bool;
    fn find(&self, content_id: &str) -> Option<LibraryItem>;
    async fn membership(&self, item: &LibraryItem) -> anyhow::Result<BTreeMap<String, bool>>;
    fn toggled_default_membership(&self, current_membership: &BTreeMap<String, bool>) -> BTreeMap<String, bool>;
    fn membership_removal_confirmation(
        &self,
        _item: &LibraryItem,
        _desired_membership: &BTreeMap<String, bool>,
    ) -> Option<TrackingMembershipRemovalConfirmation> { None }
    async fn apply_membership(
        &self,
        profile_id: i32,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
        destructive_removal_confirmed: bool,
    ) -> anyhow::Result<Option<TrackingMembershipResolution>>;
}

pub trait TrackingWatchedProvider: WatchedSyncAdapter + Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackingProgressSnapshot {
    pub entries: Vec<WatchProgressEntry>,
    pub hidden_content_ids: HashSet<String>,
    pub has_loaded_remote_progress: bool,
    pub error_message: Option<String>,
}

#[async_trait]
pub trait TrackingProgressProvider: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn changes(&self) -> ChangeSignal;
    fn show_id_siblings(&self) -> HashMap<String, HashSet<String>> { HashMap::new() }
    fn provides_complete_metadata(&self) -> bool;
    fn owns_completed_history_projection(&self) -> bool { false }
    async fn prepare_next_up_progress_entries(&self, entries: Vec<WatchProgressEntry>, _content_id: &str) -> Vec<WatchProgressEntry> { entries }
    fn ensure_loaded(&self);
    fn on_profile_changed(&self) {}
    fn clear_local_state(&self) {}
    fn on_activated(&self) {}
    async fn refresh(&self, force: bool, source_changed: bool) -> anyhow::Result<()>;
    fn snapshot(&self) -> TrackingProgressSnapshot;
    async fn remove_progress(&self, entries: &[WatchProgressEntry]) -> anyhow::Result<()>;
    fn apply_optimistic_removal(&self, _entries: &[WatchProgressEntry]) {}
    fn apply_optimistic_progress(&self, _entry: &WatchProgressEntry) {}
    fn normalize_parent_content_id(&self, parent_content_id: &str, _video_id: Option<&str>) -> String { parent_content_id.to_string() }
    async fn refresh_episode_progress(&self, _content_id: &str, _force_refresh: bool) {}
    fn is_hidden_from_progress(&self, _content_id: &str) -> bool { false }
}
