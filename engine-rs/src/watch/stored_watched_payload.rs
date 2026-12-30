//! Port of watched/StoredWatchedPayload.kt (internal compact storage format).
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::watched_models::{watched_item_key, WatchedItem};

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedItemEntry {
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub video_id: Option<String>,
    #[serde(default)] pub marked_at_epoch_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedItemGroup {
    pub id: String,
    #[serde(rename = "type")] pub r#type: String,
    pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub release_info: Option<String>,
    #[serde(default)] pub tracking_provider_id: Option<String>,
    #[serde(default)] pub tracking_provider_item_id: Option<String>,
    #[serde(default)] pub tracking_source_url: Option<String>,
    #[serde(default)] pub entries: Vec<StoredWatchedItemEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedAliasGroup {
    #[serde(rename = "type")] pub r#type: String,
    #[serde(default)] pub ids: Vec<String>,
    /// Kotlin `Map<Int, List<Int>>` (JSON object with string keys).
    #[serde(default)] pub seasons: BTreeMap<i32, Vec<i32>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProviderWatchedPayload {
    #[serde(default)] pub items: Vec<WatchedItem>,
    #[serde(default)] pub item_groups: Vec<StoredWatchedItemGroup>,
    #[serde(default)] pub fully_watched_series_keys: BTreeSet<String>,
    #[serde(default)] pub extra_watched_keys: BTreeSet<String>,
    #[serde(default)] pub extra_watched_key_groups: Vec<StoredWatchedAliasGroup>,
    #[serde(default)] pub dirty_watched_keys: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedPayload {
    #[serde(default)] pub items: Vec<WatchedItem>,
    #[serde(default)] pub fully_watched_series_keys: BTreeSet<String>,
    #[serde(default)] pub expanded_sibling_keys: BTreeSet<String>,
    #[serde(default)] pub last_successful_push_epoch_ms: i64,
    #[serde(default)] pub delta_cursor_event_id: i64,
    #[serde(default)] pub delta_initialized: bool,
    #[serde(default)] pub dirty_watched_keys: BTreeSet<String>,
    #[serde(default)] pub pending_deletes: Vec<WatchedItem>,
    #[serde(default)] pub provider_payloads: BTreeMap<String, StoredProviderWatchedPayload>,
}

pub fn compact_provider_watched_items(items: &[WatchedItem]) -> Vec<StoredWatchedItemGroup> {
    // groupBy keeps first-seen order; the result is sorted afterwards anyway.
    let mut groups: Vec<StoredWatchedItemGroup> = Vec::new();
    for item in items {
        let key = StoredWatchedItemGroup {
            id: item.id.clone(),
            r#type: item.r#type.clone(),
            name: item.name.clone(),
            poster: item.poster.clone(),
            release_info: item.release_info.clone(),
            tracking_provider_id: item.tracking_provider_id.clone(),
            tracking_provider_item_id: item.tracking_provider_item_id.clone(),
            tracking_source_url: item.tracking_source_url.clone(),
            entries: Vec::new(),
        };
        let entry = StoredWatchedItemEntry {
            season: item.season,
            episode: item.episode,
            video_id: item.video_id.clone(),
            marked_at_epoch_ms: item.marked_at_epoch_ms,
        };
        match groups.iter_mut().find(|g| StoredWatchedItemGroup { entries: Vec::new(), ..(*g).clone() } == key) {
            Some(g) => g.entries.push(entry),
            None => groups.push(StoredWatchedItemGroup { entries: vec![entry], ..key }),
        }
    }
    for g in &mut groups {
        g.entries.sort_by(|a, b| {
            (a.season.unwrap_or(-1), a.episode.unwrap_or(-1), a.video_id.clone().unwrap_or_default(), a.marked_at_epoch_ms).cmp(&(
                b.season.unwrap_or(-1),
                b.episode.unwrap_or(-1),
                b.video_id.clone().unwrap_or_default(),
                b.marked_at_epoch_ms,
            ))
        });
    }
    groups.sort_by(|a, b| (&a.r#type, &a.id, &a.name).cmp(&(&b.r#type, &b.id, &b.name)));
    groups
}

pub fn expand_provider_watched_items(groups: &[StoredWatchedItemGroup]) -> Vec<WatchedItem> {
    groups
        .iter()
        .flat_map(|g| {
            g.entries.iter().map(move |e| WatchedItem {
                id: g.id.clone(),
                r#type: g.r#type.clone(),
                name: g.name.clone(),
                poster: g.poster.clone(),
                release_info: g.release_info.clone(),
                season: e.season,
                episode: e.episode,
                video_id: e.video_id.clone(),
                tracking_provider_id: g.tracking_provider_id.clone(),
                tracking_provider_item_id: g.tracking_provider_item_id.clone(),
                tracking_source_url: g.tracking_source_url.clone(),
                marked_at_epoch_ms: e.marked_at_epoch_ms,
            })
        })
        .collect()
}

struct ParsedStoredWatchedKey { r#type: String, id: String, season: i32, episode: i32 }

fn parse_stored_watched_key(key: &str) -> Option<ParsedStoredWatchedKey> {
    let episode_sep = key.rfind(':')?;
    if episode_sep == 0 {
        return None;
    }
    let season_sep = key[..episode_sep].rfind(':')?;
    if season_sep == 0 {
        return None;
    }
    let type_sep = key.find(':')?;
    if type_sep == 0 || type_sep >= season_sep {
        return None;
    }
    let r#type = key[..type_sep].to_string();
    let id = key[type_sep + 1..season_sep].to_string();
    let season: i32 = key[season_sep + 1..episode_sep].parse().ok()?;
    let episode: i32 = key[episode_sep + 1..].parse().ok()?;
    if id.trim().is_empty() {
        return None;
    }
    Some(ParsedStoredWatchedKey { r#type, id, season, episode })
}

pub fn compact_extra_watched_keys(keys: &[String]) -> Vec<StoredWatchedAliasGroup> {
    // (type, id) -> season -> episodes (insertion ordered sets).
    let mut seasons_by_content: Vec<((String, String), Vec<(i32, Vec<i32>)>)> = Vec::new();
    for key in keys {
        let Some(p) = parse_stored_watched_key(key) else { continue };
        let ck = (p.r#type.clone(), p.id.clone());
        let idx = match seasons_by_content.iter().position(|(k, _)| *k == ck) {
            Some(i) => i,
            None => {
                seasons_by_content.push((ck, Vec::new()));
                seasons_by_content.len() - 1
            }
        };
        let seasons = &mut seasons_by_content[idx].1;
        let sidx = match seasons.iter().position(|(s, _)| *s == p.season) {
            Some(i) => i,
            None => {
                seasons.push((p.season, Vec::new()));
                seasons.len() - 1
            }
        };
        if !seasons[sidx].1.contains(&p.episode) {
            seasons[sidx].1.push(p.episode);
        }
    }
    let mut ids_by_signature: Vec<((String, BTreeMap<i32, Vec<i32>>), Vec<String>)> = Vec::new();
    for ((t, id), seasons) in seasons_by_content {
        let normalized: BTreeMap<i32, Vec<i32>> = seasons
            .into_iter()
            .map(|(s, mut eps)| {
                eps.sort();
                (s, eps)
            })
            .collect();
        let sig = (t, normalized);
        match ids_by_signature.iter_mut().find(|(k, _)| *k == sig) {
            Some((_, ids)) => {
                if !ids.contains(&id) {
                    ids.push(id)
                }
            }
            None => ids_by_signature.push((sig, vec![id])),
        }
    }
    let mut out: Vec<StoredWatchedAliasGroup> = ids_by_signature
        .into_iter()
        .map(|((t, seasons), mut ids)| {
            ids.sort();
            StoredWatchedAliasGroup { r#type: t, ids, seasons }
        })
        .collect();
    out.sort_by(|a, b| {
        (&a.r#type, a.ids.first().cloned().unwrap_or_default()).cmp(&(&b.r#type, b.ids.first().cloned().unwrap_or_default()))
    });
    out
}

pub fn expand_extra_watched_keys(groups: &[StoredWatchedAliasGroup]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for g in groups {
        for id in &g.ids {
            for (season, episodes) in &g.seasons {
                for episode in episodes {
                    out.insert(watched_item_key(
                        &g.r#type,
                        id,
                        Some(*season).filter(|s| *s != -1),
                        Some(*episode).filter(|e| *e != -1),
                    ));
                }
            }
        }
    }
    out
}
