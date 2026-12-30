//! SimklPlaybackReconciliation.kt.
use std::collections::HashSet;

use crate::tracking::tracking_media::{parse_tracking_external_ids, TrackingExternalIds};
use crate::watch::{WatchProgressEntry, WatchedItem};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_projections::*;
use super::simkl_sync_models::*;

pub fn reconcile_watched_playback(preference: SimklAnimeIdPreference, mut snapshot: SimklSyncSnapshot) -> SimklSyncSnapshot {
    if snapshot.playback.is_empty() {
        return snapshot;
    }
    let watched = to_simkl_watched_projection(&snapshot, preference).items;
    let entries = &snapshot.entries;
    snapshot.playback.retain(|session| {
        !to_watch_progress_entry(session, entries, preference).is_some_and(|progress| {
            entries.iter().any(|e| hides_playback(e, &progress, preference))
                || watched.iter().any(|w| supersedes(w, &progress))
        })
    });
    snapshot
}

pub struct SimklHiddenContentIndex {
    /// What the index was built from, to know when it is stale.
    source: Vec<SimklLibraryEntry>,
    preference: SimklAnimeIdPreference,
    pub canonical_content_ids: HashSet<String>,
    canonical_identity_keys: HashSet<String>,
    external_identity_keys: HashSet<String>,
}

impl SimklHiddenContentIndex {
    pub fn build(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> Self {
        let mut canonical = HashSet::new();
        let mut external = HashSet::new();
        for entry in &snapshot.entries {
            if !hides_continue_watching(entry.status) {
                continue;
            }
            let Some(media) = entry.media() else { continue };
            canonical.extend(canonical_content_id_with(media, preference));
            external.extend(identity_keys(&to_tracking_external_ids(media)));
        }
        Self {
            source: snapshot.entries.clone(),
            preference,
            canonical_identity_keys: canonical.iter().map(|c| c.to_lowercase()).collect(),
            canonical_content_ids: canonical,
            external_identity_keys: external,
        }
    }

    pub fn is_current(&self, snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> bool {
        self.preference == preference && self.source == snapshot.entries
    }

    pub fn contains(&self, content_id: &str) -> bool {
        self.canonical_identity_keys.contains(&content_id.to_lowercase())
            || identity_keys(&parse_tracking_external_ids(Some(content_id)))
                .iter()
                .any(|k| self.external_identity_keys.contains(k))
    }
}

fn identity_keys(ids: &TrackingExternalIds) -> Vec<String> {
    let text = |prefix: &str, v: &Option<String>| {
        v.as_ref().filter(|s| !s.trim().is_empty()).map(|s| format!("{prefix}:{}", s.to_lowercase()))
    };
    let number = |prefix: &str, v: Option<i64>| v.map(|v| format!("{prefix}:{v}"));
    [
        number("simkl", ids.simkl),
        text("imdb", &ids.imdb),
        number("tmdb", ids.tmdb),
        text("tvdb", &ids.tvdb),
        number("mal", ids.mal),
        number("anidb", ids.anidb),
        number("anilist", ids.anilist),
        number("kitsu", ids.kitsu),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn hides_continue_watching(status: Option<SimklListStatus>) -> bool {
    matches!(status, Some(SimklListStatus::OnHold) | Some(SimklListStatus::Dropped))
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn supersedes(item: &WatchedItem, progress: &WatchProgressEntry) -> bool {
    if !eq_ignore_case(&item.r#type, &progress.content_type)
        || item.season != progress.season_number
        || item.episode != progress.episode_number
    {
        return false;
    }
    let same_provider_item = item.tracking_provider_item_id.as_deref().filter(|s| !s.trim().is_empty()).is_some_and(|a| {
        progress.tracking_provider_item_id.as_deref().is_some_and(|b| eq_ignore_case(a, b))
    });
    (same_provider_item || eq_ignore_case(&item.id, &progress.parent_meta_id))
        && item.marked_at_epoch_ms >= progress.last_updated_epoch_ms
}

fn hides_playback(entry: &SimklLibraryEntry, progress: &WatchProgressEntry, preference: SimklAnimeIdPreference) -> bool {
    let provider_item = entry.media().and_then(simkl_tracking_provider_item_id);
    let same_provider_item = provider_item.as_deref().is_some_and(|a| {
        progress.tracking_provider_item_id.as_deref().is_some_and(|b| eq_ignore_case(a, b))
    });
    if !same_provider_item && !matches_content_id(entry, &progress.parent_meta_id, preference) {
        return false;
    }
    if hides_continue_watching(entry.status) {
        true
    } else if entry.status == Some(SimklListStatus::Completed) {
        parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref()).is_some_and(|at| at >= progress.last_updated_epoch_ms)
    } else {
        false
    }
}
