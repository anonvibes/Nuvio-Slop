//! Port of watched/WatchedModels.kt, StoredWatchedPayload.kt, WatchedEpisodeActions.kt (interfaces).
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedItem {
    pub id: String,
    #[serde(rename = "type")] pub r#type: String,
    pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub release_info: Option<String>,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub video_id: Option<String>,
    #[serde(default)] pub tracking_provider_id: Option<String>,
    #[serde(default)] pub tracking_provider_item_id: Option<String>,
    #[serde(default)] pub tracking_source_url: Option<String>,
    pub marked_at_epoch_ms: i64,
}

impl WatchedItem {
    pub fn tracking_content_id(&self) -> &str { &self.id }
    pub fn is_episode(&self) -> bool { self.season.is_some() && self.episode.is_some() }
    pub fn normalized_marked_at(&self) -> WatchedItem {
        let normalized = normalize_watched_marked_at_epoch_ms(self.marked_at_epoch_ms);
        if normalized == self.marked_at_epoch_ms { self.clone() } else { WatchedItem { marked_at_epoch_ms: normalized, ..self.clone() } }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchedUiState {
    pub items: Vec<WatchedItem>,
    pub watched_keys: BTreeSet<String>,
    pub is_loaded: bool,
    pub has_loaded_remote_items: bool,
}

pub fn to_watched_item(preview: &crate::home::MetaPreview, marked_at_epoch_ms: i64) -> WatchedItem {
    WatchedItem {
        id: preview.id.clone(),
        r#type: preview.r#type.clone(),
        name: preview.name.clone(),
        poster: preview.poster.clone(),
        release_info: preview.release_info.clone(),
        season: None,
        episode: None,
        video_id: None,
        tracking_provider_id: None,
        tracking_provider_item_id: None,
        tracking_source_url: None,
        marked_at_epoch_ms,
    }
}

const COMPACT_WATCHED_TIMESTAMP_MIN: i64 = 19000101000000;
const COMPACT_WATCHED_TIMESTAMP_MAX: i64 = 29991231235959;

pub fn normalize_watched_marked_at_epoch_ms(value: i64) -> i64 {
    if !(COMPACT_WATCHED_TIMESTAMP_MIN..=COMPACT_WATCHED_TIMESTAMP_MAX).contains(&value) {
        return value;
    }
    let raw = value.to_string();
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &raw[0..4], &raw[4..6], &raw[6..8], &raw[8..10], &raw[10..12], &raw[12..14]
    );
    super::release_date::parse_zoned_iso_date_time_to_epoch_ms(&iso).unwrap_or(value)
}

pub fn watched_item_key(r#type: &str, id: &str, season: Option<i32>, episode: Option<i32>) -> String {
    super::watching_domain::watched_key(
        &super::watching_domain::WatchingContentRef { r#type: r#type.to_string(), id: id.to_string() },
        season,
        episode,
    )
}

/// Kotlin `setOf(...)` order (insertion ordered).
fn type_aliases_ordered(r#type: &str) -> Vec<String> {
    match r#type.trim().to_lowercase().as_str() {
        "movie" | "film" => vec!["movie".into(), "film".into()],
        "series" | "show" | "tv" | "tvshow" | "anime" => {
            vec!["series".into(), "show".into(), "tv".into(), "tvshow".into(), "anime".into()]
        }
        _ => vec![r#type.trim().to_string()],
    }
}

pub fn watched_item_type_aliases(r#type: &str) -> BTreeSet<String> { type_aliases_ordered(r#type).into_iter().collect() }

/// Insertion-ordered like Kotlin `linkedSetOf`.
pub fn watched_item_keys(r#type: &str, id: &str, season: Option<i32>, episode: Option<i32>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for alias in type_aliases_ordered(r#type) {
        let k = watched_item_key(&alias, id, season, episode);
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

// WatchedEpisodeActions.kt (Kotlin extension functions on MetaDetails).
use crate::content::{MetaDetails, MetaVideo};
pub fn to_series_watched_item(meta: &MetaDetails, marked_at_epoch_ms: i64) -> WatchedItem {
    WatchedItem {
        id: meta.id.clone(),
        r#type: meta.type_.clone(),
        name: meta.name.clone(),
        poster: meta.poster.clone(),
        release_info: meta.release_info.clone(),
        season: None,
        episode: None,
        video_id: None,
        tracking_provider_id: None,
        tracking_provider_item_id: None,
        tracking_source_url: None,
        marked_at_epoch_ms,
    }
}
pub fn to_episode_watched_item(meta: &MetaDetails, video: &MetaVideo, marked_at_epoch_ms: i64) -> WatchedItem {
    WatchedItem {
        id: meta.id.clone(),
        r#type: meta.type_.clone(),
        name: if video.title.trim().is_empty() { meta.name.clone() } else { video.title.clone() },
        poster: video.thumbnail.clone().or_else(|| meta.background.clone()).or_else(|| meta.poster.clone()),
        release_info: meta.release_info.clone(),
        season: video.season,
        episode: video.episode,
        video_id: Some(video.id.clone()),
        tracking_provider_id: None,
        tracking_provider_item_id: None,
        tracking_source_url: None,
        marked_at_epoch_ms,
    }
}
fn ids_of(episodes: &[super::watching_domain::WatchingReleasedEpisode]) -> std::collections::HashSet<String> {
    episodes.iter().map(|e| e.video_id.clone()).collect()
}
pub fn released_playable_episodes(meta: &MetaDetails, today_iso_date: &str) -> Vec<MetaVideo> {
    let sorted = meta.sorted_playable_episodes();
    let domain: Vec<_> = sorted.iter().map(|v| v.to_domain_released_episode()).collect();
    let ids = ids_of(&super::watching_domain::released_episodes(&domain, today_iso_date, super::release_date::now_epoch_ms()));
    sorted.into_iter().filter(|e| ids.contains(&e.id)).collect()
}
pub fn released_main_season_episodes(meta: &MetaDetails, today_iso_date: &str) -> Vec<MetaVideo> {
    let sorted = meta.sorted_playable_episodes();
    let domain: Vec<_> = sorted.iter().map(|v| v.to_domain_released_episode()).collect();
    let ids = ids_of(&super::watching_domain::released_main_season_episodes(&domain, today_iso_date, super::release_date::now_epoch_ms()));
    sorted.into_iter().filter(|e| ids.contains(&e.id)).collect()
}
pub fn previous_released_episodes_before(meta: &MetaDetails, episode: &MetaVideo, today_iso_date: &str) -> Vec<MetaVideo> {
    let target = episode_playback_id(meta, episode);
    let released: std::collections::HashSet<String> =
        released_playable_episodes(meta, today_iso_date).into_iter().map(|e| e.id).collect();
    meta.sorted_playable_episodes()
        .into_iter()
        .take_while(|e| episode_playback_id(meta, e) != target)
        .filter(|e| released.contains(&e.id))
        .collect()
}
/// Kotlin `releasedEpisodesForSeason(seasonNumber: Int?, ..)`.
pub fn released_episodes_for_season(meta: &MetaDetails, season: i32, today_iso_date: &str) -> Vec<MetaVideo> {
    let normalized = super::watching_domain::normalize_season_number(Some(season));
    released_playable_episodes(meta, today_iso_date)
        .into_iter()
        .filter(|e| super::watching_domain::normalize_season_number(e.season) == normalized)
        .collect()
}
pub fn has_watched_all_main_season_episodes(meta: &MetaDetails, today_iso_date: &str, is_episode_watched: &dyn Fn(&MetaVideo) -> bool) -> bool {
    let sorted = meta.sorted_playable_episodes();
    let domain: Vec<_> = sorted.iter().map(|v| v.to_domain_released_episode()).collect();
    super::watching_domain::has_watched_all_main_season_episodes(&domain, today_iso_date, super::release_date::now_epoch_ms(), &|d| {
        sorted.iter().find(|e| e.id == d.video_id).map(is_episode_watched) == Some(true)
    })
}
pub fn episode_playback_id(meta: &MetaDetails, video: &MetaVideo) -> String {
    super::watching_domain::build_playback_video_id(
        &super::watching_domain::WatchingContentRef { r#type: meta.type_.clone(), id: meta.id.clone() },
        video.season,
        video.episode,
        Some(&video.id),
    )
}
