//! Port of watchprogress/WatchProgressMetadataProjection.kt.
use std::collections::HashMap;

use parking_lot::Mutex;

use crate::content::MetaDetails;
use crate::tracking::WatchProgressSource;
use crate::watch::watch_progress_models::{WatchProgressEntry, WATCH_PROGRESS_SOURCE_LOCAL};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WatchProgressMetadataKey {
    pub meta_id: String,
    pub meta_type: String,
}

pub fn metadata_key(entry: &WatchProgressEntry) -> WatchProgressMetadataKey {
    let meta_type = if entry.parent_meta_type.trim().is_empty() { &entry.content_type } else { &entry.parent_meta_type };
    WatchProgressMetadataKey { meta_id: entry.parent_meta_id.clone(), meta_type: meta_type.clone() }
}

fn filled(value: Option<&String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty()).cloned()
}

pub fn enrich_watch_progress_entry(current: &WatchProgressEntry, meta: &MetaDetails) -> WatchProgressEntry {
    let episode_video = match (current.season_number, current.episode_number) {
        (Some(s), Some(e)) => meta.videos.iter().find(|v| v.season == Some(s) && v.episode == Some(e)),
        _ => None,
    };
    let video_id = episode_video
        .filter(|v| current.source != WATCH_PROGRESS_SOURCE_LOCAL && !v.id.trim().is_empty())
        .map(|v| v.id.clone())
        .unwrap_or_else(|| current.video_id.clone());
    WatchProgressEntry {
        video_id,
        title: filled(Some(&meta.name)).unwrap_or_else(|| current.title.clone()),
        poster: filled(meta.poster.as_ref()).or_else(|| current.poster.clone()),
        background: filled(meta.background.as_ref()).or_else(|| current.background.clone()),
        logo: filled(meta.logo.as_ref()).or_else(|| current.logo.clone()),
        episode_title: episode_video.and_then(|v| filled(Some(&v.title))).or_else(|| current.episode_title.clone()),
        episode_thumbnail: episode_video.and_then(|v| filled(v.thumbnail.as_ref())).or_else(|| current.episode_thumbnail.clone()),
        pause_description: episode_video
            .and_then(|v| filled(v.overview.as_ref()))
            .or_else(|| filled(meta.description.as_ref()))
            .or_else(|| current.pause_description.clone()),
        ..current.clone()
    }
}

pub fn needs_remote_metadata_enrichment(entry: &WatchProgressEntry) -> bool {
    let blank = |v: &Option<String>| v.as_deref().map(|v| v.trim().is_empty()).unwrap_or(true);
    entry.title.trim().is_empty()
        || entry.title.to_lowercase() == entry.parent_meta_id.to_lowercase()
        || blank(&entry.poster)
        || blank(&entry.background)
}

#[derive(Default)]
struct OverlayState {
    source: Option<WatchProgressSource>,
    metadata_by_key: HashMap<WatchProgressMetadataKey, MetaDetails>,
}

#[derive(Default)]
pub struct ProviderProgressMetadataOverlay {
    state: Mutex<OverlayState>,
}

impl ProviderProgressMetadataOverlay {
    pub fn clear(&self) {
        let mut st = self.state.lock();
        st.source = None;
        st.metadata_by_key.clear();
    }

    pub fn put(&self, source: WatchProgressSource, key: WatchProgressMetadataKey, metadata: MetaDetails) -> bool {
        let mut st = self.state.lock();
        if st.source != Some(source) {
            st.source = Some(source);
            st.metadata_by_key.clear();
        }
        let changed = st.metadata_by_key.get(&key) != Some(&metadata);
        st.metadata_by_key.insert(key, metadata);
        changed
    }

    pub fn project(&self, source: WatchProgressSource, entries: Vec<WatchProgressEntry>) -> Vec<WatchProgressEntry> {
        let st = self.state.lock();
        if st.source != Some(source) || st.metadata_by_key.is_empty() {
            return entries;
        }
        entries
            .into_iter()
            .map(|e| match st.metadata_by_key.get(&metadata_key(&e)) {
                Some(meta) => enrich_watch_progress_entry(&e, meta),
                None => e,
            })
            .collect()
    }
}
