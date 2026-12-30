//! Port of watching/application/{WatchingActions,WatchingState}.kt.
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::content::{MetaDetails, MetaVideo};
use crate::core::Core;
use super::continue_watching::CurrentDateProvider;
use super::watch_progress_models::{ContinueWatchingItem, WatchProgressEntry};
use super::watched_models::{
    episode_playback_id, released_main_season_episodes, to_episode_watched_item, to_series_watched_item, to_watched_item,
    watched_item_keys, WatchedItem,
};
use super::watching_domain::is_series_like_watching_content_type;

/// Kotlin `object WatchingActions`.
pub struct WatchingActions { core: Arc<Core> }
impl WatchingActions {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    pub async fn toggle_poster_watched(&self, preview: &crate::home::MetaPreview) {
        let app = self.core.app();
        let watched = &app.watch.watched_repository;
        if !is_series_like_watching_content_type(Some(&preview.r#type), false) {
            watched.toggle_watched(to_watched_item(preview, 0));
            return;
        }
        let is_currently_watched = watched.is_watched(&preview.id, &preview.r#type, None, None)
            || watched.is_fully_watched_series(&preview.id, &preview.r#type);
        let meta = app.content.meta_details_repository.fetch(&preview.r#type, &preview.id, true).await;
        let Some(meta) = meta else {
            if is_currently_watched {
                watched.unmark_watched(to_watched_item(preview, 0));
                watched.update_fully_watched_series(&preview.id, &preview.r#type, false);
            }
            return;
        };
        let today = CurrentDateProvider::today_iso_date();
        let released_main = released_main_season_episodes(&meta, &today);
        if released_main.is_empty() {
            if is_currently_watched {
                watched.unmark_watched(to_series_watched_item(&meta, 0));
                watched.update_fully_watched_series(&meta.id, &meta.type_, false);
            }
            return;
        }
        let mut series_items = vec![to_series_watched_item(&meta, 0)];
        series_items.extend(released_main.iter().map(|v| to_episode_watched_item(&meta, v, 0)));
        if is_currently_watched {
            watched.unmark_watched_all(series_items);
        } else {
            watched.mark_watched_all(series_items);
        }
        let video_ids: Vec<String> = released_main.iter().map(|v| episode_playback_id(&meta, v)).collect();
        app.watch.watch_progress_repository.clear_progress(&video_ids, Some(&meta.id));
        watched.update_fully_watched_series(&meta.id, &meta.type_, !is_currently_watched);
    }

    pub fn toggle_episode_watched(&self, meta: &MetaDetails, episode: &MetaVideo, is_currently_watched: bool) {
        self.toggle_episodes_watched(meta, std::slice::from_ref(episode), is_currently_watched);
    }
    pub fn toggle_previous_episodes_watched(&self, meta: &MetaDetails, episodes: &[MetaVideo], are_currently_watched: bool) {
        self.toggle_episodes_watched(meta, episodes, are_currently_watched);
    }
    pub fn toggle_season_watched(&self, meta: &MetaDetails, episodes: &[MetaVideo], are_currently_watched: bool) {
        self.toggle_episodes_watched(meta, episodes, are_currently_watched);
    }

    /// `today_iso_date` None = Kotlin default CurrentDateProvider.todayIsoDate().
    pub fn reconcile_series_watched_state(&self, meta: &MetaDetails, today_iso_date: Option<&str>) {
        if !is_series_like_watching_content_type(Some(&meta.type_), false) {
            return;
        }
        let today = today_iso_date.map(str::to_string).unwrap_or_else(CurrentDateProvider::today_iso_date);
        let app = self.core.app();
        let app2 = app.clone();
        let meta2 = meta.clone();
        let is_completed = move |episode: &MetaVideo| -> bool {
            app2.watch
                .watch_progress_repository
                .progress_for_video(&episode_playback_id(&meta2, episode), Some(&meta2.id), episode.season, episode.episode)
                .map(|e| e.is_completed)
                == Some(true)
        };
        app.watch.watched_repository.reconcile_series_watched_state(meta, &today, &is_completed);
    }

    pub fn on_progress_entry_updated(&self, entry: &WatchProgressEntry, sync_remote: bool) {
        if !entry.is_completed {
            return;
        }
        let item = WatchedItem {
            id: entry.parent_meta_id.clone(),
            r#type: entry.parent_meta_type.clone(),
            name: entry.title.clone(),
            poster: entry.poster.clone(),
            release_info: None,
            season: entry.season_number,
            episode: entry.episode_number,
            video_id: None,
            tracking_provider_id: None,
            tracking_provider_item_id: None,
            tracking_source_url: None,
            marked_at_epoch_ms: entry.last_updated_epoch_ms,
        };
        let app = self.core.app();
        app.watch.watched_repository.mark_watched_from_playback_completion(item, sync_remote);
        if !sync_remote || !entry.is_episode() {
            return;
        }
        let (t, id) = (entry.parent_meta_type.clone(), entry.parent_meta_id.clone());
        tokio::spawn(async move {
            let Some(meta) = app.content.meta_details_repository.fetch(&t, &id, true).await else { return };
            app.watch.watching_actions.reconcile_series_watched_state(&meta, None);
        });
    }

    pub fn mark_continue_watching_watched(&self, item: &ContinueWatchingItem) {
        if !item.can_mark_watched() {
            return;
        }
        let app = self.core.app();
        app.watch.watched_repository.mark_watched(item.to_watched_item(0));
        app.watch.watch_progress_repository.clear_progress(std::slice::from_ref(&item.video_id), Some(&item.parent_meta_id));
        if !is_series_like_watching_content_type(Some(&item.parent_meta_type), false) {
            return;
        }
        let (t, id) = (item.parent_meta_type.clone(), item.parent_meta_id.clone());
        tokio::spawn(async move {
            if let Some(meta) = app.content.meta_details_repository.fetch(&t, &id, true).await {
                app.watch.watching_actions.reconcile_series_watched_state(&meta, None);
            }
        });
    }

    fn toggle_episodes_watched(&self, meta: &MetaDetails, episodes: &[MetaVideo], are_currently_watched: bool) {
        if episodes.is_empty() {
            return;
        }
        let app = self.core.app();
        let items: Vec<WatchedItem> = episodes.iter().map(|e| to_episode_watched_item(meta, e, 0)).collect();
        if are_currently_watched {
            app.watch.watched_repository.unmark_watched_all(items);
        } else {
            app.watch.watched_repository.mark_watched_all(items);
        }
        let ids: Vec<String> = episodes.iter().map(|e| episode_playback_id(meta, e)).collect();
        app.watch.watch_progress_repository.clear_progress(&ids, Some(&meta.id));
        self.reconcile_series_watched_state(meta, None);
    }
}

/// Kotlin `object WatchingState` (stateless).
pub struct WatchingState;
impl WatchingState {
    /// Key check only. The Kotlin function also asks `SimklAnimeWatchedFallback`, which needs the App
    /// (there is no global); callers that have the App use `is_episode_watched_in` for the full behaviour.
    pub fn is_episode_watched(watched_keys: &BTreeSet<String>, meta_type: &str, meta_id: &str, episode: &MetaVideo) -> bool {
        let keys = watched_item_keys(meta_type, meta_id, episode.season, episode.episode);
        keys.iter().any(|k| watched_keys.contains(k))
    }
    /// Full Kotlin `WatchingState.isEpisodeWatched`, including the Simkl anime fallback.
    pub fn is_episode_watched_in(app: &crate::app::App, watched_keys: &BTreeSet<String>, meta_type: &str, meta_id: &str, episode: &MetaVideo) -> bool {
        if Self::is_episode_watched(watched_keys, meta_type, meta_id, episode) {
            return true;
        }
        // Fallback for franchise-parent anime: meta.id may differ from the Simkl entry id.
        if let Some(episode_number) = episode.episode {
            return app.tracking.simkl_anime_watched_fallback.is_watched(&episode.id, episode_number);
        }
        false
    }
}
