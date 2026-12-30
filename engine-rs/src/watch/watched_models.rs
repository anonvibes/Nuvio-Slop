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
    pub fn normalized_marked_at(&self) -> WatchedItem { todo!() }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchedUiState {
    pub items: Vec<WatchedItem>,
    pub watched_keys: BTreeSet<String>,
    pub is_loaded: bool,
    pub has_loaded_remote_items: bool,
}

pub fn to_watched_item(preview: &crate::home::MetaPreview, marked_at_epoch_ms: i64) -> WatchedItem { todo!() }
pub fn normalize_watched_marked_at_epoch_ms(value: i64) -> i64 { todo!() }
pub fn watched_item_key(r#type: &str, id: &str, season: Option<i32>, episode: Option<i32>) -> String { todo!() }
pub fn watched_item_type_aliases(r#type: &str) -> BTreeSet<String> { todo!() }
/// Insertion-ordered like Kotlin `linkedSetOf`.
pub fn watched_item_keys(r#type: &str, id: &str, season: Option<i32>, episode: Option<i32>) -> Vec<String> { todo!() }

// WatchedEpisodeActions.kt (Kotlin extension functions on MetaDetails).
use crate::content::{MetaDetails, MetaVideo};
pub fn to_series_watched_item(meta: &MetaDetails, marked_at_epoch_ms: i64) -> WatchedItem { todo!() }
pub fn to_episode_watched_item(meta: &MetaDetails, video: &MetaVideo, marked_at_epoch_ms: i64) -> WatchedItem { todo!() }
pub fn released_playable_episodes(meta: &MetaDetails, today_iso_date: &str) -> Vec<MetaVideo> { todo!() }
pub fn released_main_season_episodes(meta: &MetaDetails, today_iso_date: &str) -> Vec<MetaVideo> { todo!() }
pub fn previous_released_episodes_before(meta: &MetaDetails, episode: &MetaVideo, today_iso_date: &str) -> Vec<MetaVideo> { todo!() }
pub fn released_episodes_for_season(meta: &MetaDetails, season: i32, today_iso_date: &str) -> Vec<MetaVideo> { todo!() }
pub fn has_watched_all_main_season_episodes(meta: &MetaDetails, today_iso_date: &str, is_episode_watched: &dyn Fn(&MetaVideo) -> bool) -> bool { todo!() }
pub fn episode_playback_id(meta: &MetaDetails, video: &MetaVideo) -> String { todo!() }
