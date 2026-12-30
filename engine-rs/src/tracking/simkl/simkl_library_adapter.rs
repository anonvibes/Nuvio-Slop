//! SimklLibraryAdapter.kt: Simkl's list statuses as library tabs and membership.
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use crate::core::{Core, StateFlow};
use crate::library::LibraryItem;
use crate::tracking::tracking_library_membership::*;
use crate::tracking::tracking_list_manager::TrackingListManager;
use crate::tracking::tracking_provider::TrackingProviderId;
use crate::tracking::tracking_reads::*;
use crate::tracking::tracking_writes::*;

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_diagnostics::SimklRefreshOrigin;
use super::simkl_mutation_repository::SimklMutationPort;
use super::simkl_projections::*;
use super::simkl_sync_models::*;

fn simkl_library_tabs() -> Vec<TrackingLibraryTab> {
    simkl_library_status_definitions()
        .into_iter()
        .map(|definition| TrackingLibraryTab {
            kind: if definition.status == SimklListStatus::PlanToWatch {
                TrackingLibraryTabKind::Watchlist
            } else {
                TrackingLibraryTabKind::Status
            },
            key: definition.key,
            title: definition.title,
            provider_id: Some(TrackingProviderId::Simkl),
            selection_group: Some(SIMKL_STATUS_SELECTION_GROUP.to_string()),
            supported_content_types: Some(definition.supported_content_types.into_iter().collect()),
            is_membership_destination: definition.is_membership_destination,
            description: None,
            privacy: None,
        })
        .collect()
}

pub struct SimklLibraryRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<TrackingLibrarySnapshot>,
    pub changes: ChangeSignal,
    /// Serializes publication and remembers what was projected.
    published: Mutex<Option<(SimklSyncSnapshot, i64, bool, bool, Option<String>)>>,
}

impl SimklLibraryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(TrackingLibrarySnapshot {
                items: Vec::new(),
                sections: Vec::new(),
                tabs: simkl_library_tabs(),
                has_loaded: false,
                is_loading: false,
                error_message: None,
            }),
            changes: StateFlow::new(0),
            published: Mutex::new(None),
        }
    }

    pub fn start_observing(&self) {
        let core = self.core.clone();
        self.core.app().tracking.simkl_sync_repository.state.collect(move |_| {
            core.app().tracking.simkl_library_repository.publish();
            async {}
        });
    }

    fn preference(&self) -> SimklAnimeIdPreference {
        self.core.app().tracking.simkl_sync_repository.anime_id_preference()
    }

    pub fn ensure_loaded(&self) {
        let app = self.core.app();
        app.tracking.simkl_auth_repository.ensure_loaded();
        app.tracking.simkl_sync_repository.ensure_loaded();
        self.publish();
    }

    pub async fn refresh(&self, intent: TrackingRefreshIntent) {
        self.core.app().tracking.simkl_sync_repository.refresh_from(intent, SimklRefreshOrigin::Library).await;
        self.publish();
    }

    pub fn is_tracked(&self, content_id: &str, content_type: Option<&str>) -> bool {
        self.ensure_loaded();
        self.find_item(content_id, content_type).is_some()
    }

    pub fn status_membership(&self, content_id: &str, content_type: Option<&str>) -> BTreeMap<String, bool> {
        self.ensure_loaded();
        let keys = self.find_item(content_id, content_type).map(|i| i.list_keys).unwrap_or_default();
        simkl_library_status_definitions()
            .into_iter()
            .map(|d| {
                let selected = keys.contains(&d.key);
                (d.key, selected)
            })
            .collect()
    }

    pub async fn apply_status_membership(
        &self,
        profile_id: i32,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
        destructive_removal_confirmed: bool,
    ) -> anyhow::Result<Option<TrackingMembershipResolution>> {
        let app = self.core.app();
        if profile_id != app.account.profile_repository.active_profile_id() {
            return Ok(None);
        }
        self.ensure_loaded();
        let mut desired: Vec<_> = simkl_library_status_definitions()
            .into_iter()
            .filter(|d| desired_membership.get(&d.key) == Some(&true))
            .collect();
        anyhow::ensure!(desired.len() <= 1, "A Simkl item can have only one list status");
        let desired = desired.pop();
        if let Some(d) = &desired {
            anyhow::ensure!(
                d.supported_content_types.iter().any(|t| t.to_lowercase() == item.r#type.to_lowercase()),
                "{} does not support {}",
                d.title,
                item.r#type
            );
        }
        let current = self.find_item(&item.id, Some(&item.r#type));
        let current_status = current
            .as_ref()
            .and_then(|c| c.list_keys.iter().find_map(|k| simkl_library_status_definition_for_key(k)));
        if desired.as_ref().map(|d| d.status) == current_status.as_ref().map(|d| d.status) {
            return Ok(None);
        }
        let preference = self.preference();
        let (media, confirmation_needed) = app.tracking.simkl_sync_repository.state.with(|s| {
            let media = media_reference(
                &s.snapshot,
                &item.id,
                &item.r#type,
                MediaReferenceFields {
                    title: Some(&item.name),
                    release_info: item.release_info.as_deref(),
                    season: None,
                    episode: None,
                    episode_title: None,
                    video_id: None,
                    poster_url: item.poster.as_deref(),
                },
                preference,
            );
            let id = current.as_ref().map_or(item.id.as_str(), |c| c.id.as_str());
            (media, membership_removal_confirmation(&s.snapshot, id, preference).is_some())
        });
        let port = SimklMutationPort::new(self.core.clone());
        let result = if let Some(d) = &desired {
            TrackingListWriter::move_to_list(&port, profile_id, &[media], d.tracking_status).await?
        } else if current_status.is_some() {
            anyhow::ensure!(
                !confirmation_needed || destructive_removal_confirmed,
                "Removing this item from Simkl would also clear watched history or a rating"
            );
            TrackingListWriter::remove_from_list(&port, profile_id, &[media]).await?
        } else {
            return Ok(None);
        };
        anyhow::ensure!(
            result.is_complete(),
            "Simkl could not match {} of {} library items",
            result.not_found_count,
            result.attempted_count
        );
        let Some(requested) = desired else { return Ok(None) };
        let mut statuses = result.resolved_list_statuses().into_iter();
        let resolved = match (statuses.next(), statuses.next()) {
            (Some(status), None) => simkl_library_status_definitions().into_iter().find(|d| d.tracking_status == status),
            _ => None,
        };
        Ok(resolved.map(|resolved| TrackingMembershipResolution {
            provider_id: TrackingProviderId::Simkl,
            requested_list_key: requested.key,
            resolved_list_key: resolved.key,
        }))
    }

    pub fn membership_removal_confirmation(
        &self,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
    ) -> Option<TrackingMembershipRemovalConfirmation> {
        self.ensure_loaded();
        let current = self.find_item(&item.id, Some(&item.r#type));
        let removes_status = !simkl_library_status_definitions().iter().any(|d| desired_membership.get(&d.key) == Some(&true))
            && current
                .as_ref()
                .is_some_and(|c| c.list_keys.iter().any(|k| simkl_library_status_definition_for_key(k).is_some()));
        if !removes_status {
            return None;
        }
        let preference = self.preference();
        let id = current.as_ref().map_or(item.id.as_str(), |c| c.id.as_str());
        self.core
            .app()
            .tracking
            .simkl_sync_repository
            .state
            .with(|s| membership_removal_confirmation(&s.snapshot, id, preference))
    }

    fn publish(&self) {
        let app = self.core.app();
        let mut published = self.published.lock();
        let preference = self.preference();
        let state = app.tracking.simkl_sync_repository.state.value();
        let key = (state.snapshot.clone(), state.projection_version, state.is_loading, state.has_loaded, state.error_message.clone());
        if published.as_ref() == Some(&key) {
            return;
        }
        let projection = to_simkl_library_projection(&state.snapshot, preference);
        self.ui_state.force_set(TrackingLibrarySnapshot {
            items: projection.items,
            sections: projection.sections,
            tabs: simkl_library_tabs(),
            is_loading: state.is_loading,
            has_loaded: state.has_loaded,
            error_message: state.error_message,
        });
        *published = Some(key);
        self.changes.modify(|v| *v += 1);
    }

    fn find_item(&self, content_id: &str, content_type: Option<&str>) -> Option<LibraryItem> {
        let by_id = |id: &str| {
            self.ui_state.with(|state| {
                state
                    .items
                    .iter()
                    .find(|i| {
                        i.id.to_lowercase() == id.to_lowercase()
                            && content_type.map_or(true, |t| i.r#type.to_lowercase() == t.to_lowercase())
                    })
                    .cloned()
            })
        };
        if let Some(found) = by_id(content_id) {
            return Some(found);
        }
        // The same title under another of its ids. Without a type, a TMDB film and show could be confused.
        content_type?;
        let preference = self.preference();
        let candidates: Vec<String> = self.core.app().tracking.simkl_sync_repository.state.with(|s| {
            s.snapshot
                .entries
                .iter()
                .filter(|e| matches_content_id(e, content_id, preference))
                .filter_map(|e| e.media().and_then(|m| canonical_content_id_with(m, preference)))
                .collect()
        });
        candidates.iter().find_map(|id| by_id(id))
    }
}

pub struct SimklTrackingLibraryProvider {
    core: Arc<Core>,
}

impl SimklTrackingLibraryProvider {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
}

#[async_trait]
impl TrackingLibraryProvider for SimklTrackingLibraryProvider {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }
    fn list_manager(&self) -> Option<Arc<dyn TrackingListManager>> { None }
    fn changes(&self) -> ChangeSignal { self.core.app().tracking.simkl_library_repository.changes.clone() }
    fn connection_refresh_intent(&self) -> TrackingRefreshIntent { TrackingRefreshIntent::Automatic }
    fn ensure_loaded(&self) { self.core.app().tracking.simkl_library_repository.ensure_loaded(); }
    fn on_profile_changed(&self) { self.core.app().tracking.simkl_library_repository.ensure_loaded(); }

    async fn refresh(&self, intent: TrackingRefreshIntent) -> anyhow::Result<()> {
        self.core.app().tracking.simkl_library_repository.refresh(intent).await;
        Ok(())
    }

    fn snapshot(&self) -> TrackingLibrarySnapshot {
        self.core.app().tracking.simkl_library_repository.ui_state.value()
    }

    fn contains(&self, content_id: &str, content_type: Option<&str>) -> bool {
        self.core.app().tracking.simkl_library_repository.is_tracked(content_id, content_type)
    }

    fn find(&self, content_id: &str) -> Option<LibraryItem> {
        self.core.app().tracking.simkl_library_repository.ui_state.with(|s| {
            s.items.iter().find(|i| i.id.to_lowercase() == content_id.to_lowercase()).cloned()
        })
    }

    async fn membership(&self, item: &LibraryItem) -> anyhow::Result<BTreeMap<String, bool>> {
        Ok(self.core.app().tracking.simkl_library_repository.status_membership(&item.id, Some(&item.r#type)))
    }

    fn toggled_default_membership(&self, current_membership: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
        let mut next: BTreeMap<String, bool> = current_membership.keys().map(|k| (k.clone(), false)).collect();
        if !current_membership.values().any(|v| *v) {
            if let Some(plan) =
                simkl_library_status_definitions().into_iter().find(|d| d.status == SimklListStatus::PlanToWatch)
            {
                next.insert(plan.key, true);
            }
        }
        next
    }

    fn membership_removal_confirmation(
        &self,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
    ) -> Option<TrackingMembershipRemovalConfirmation> {
        self.core.app().tracking.simkl_library_repository.membership_removal_confirmation(item, desired_membership)
    }

    async fn apply_membership(
        &self,
        profile_id: i32,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
        destructive_removal_confirmed: bool,
    ) -> anyhow::Result<Option<TrackingMembershipResolution>> {
        self.core
            .app()
            .tracking
            .simkl_library_repository
            .apply_status_membership(profile_id, item, desired_membership, destructive_removal_confirmed)
            .await
    }
}

pub fn membership_removal_confirmation(
    snapshot: &SimklSyncSnapshot,
    content_id: &str,
    preference: SimklAnimeIdPreference,
) -> Option<TrackingMembershipRemovalConfirmation> {
    let entry = snapshot.entries.iter().find(|e| {
        e.media()
            .and_then(|m| canonical_content_id_with(m, preference))
            .is_some_and(|id| id.to_lowercase() == content_id.to_lowercase())
    })?;
    let nothing_to_lose = entry.status == Some(SimklListStatus::PlanToWatch)
        && entry.last_watched_at.is_none()
        && entry.user_rating.is_none()
        && !entry.seasons.iter().any(|s| s.episodes.iter().any(|e| e.watched_at.is_some()));
    (!nothing_to_lose).then(|| TrackingMembershipRemovalConfirmation {
        provider_id: TrackingProviderId::Simkl,
        impacts: HashSet::from([TrackingMembershipRemovalImpact::WatchedHistory, TrackingMembershipRemovalImpact::Rating]),
    })
}
