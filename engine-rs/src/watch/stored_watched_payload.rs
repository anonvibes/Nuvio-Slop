//! Port of watched/StoredWatchedPayload.kt (internal compact storage format).
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::watched_models::{watched_item_key, WatchedItem};

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedItemEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")] pub season: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub episode: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub video_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")] pub marked_at_epoch_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedItemGroup {
    pub id: String,
    #[serde(rename = "type")] pub r#type: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub poster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub release_info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub tracking_provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub tracking_provider_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub tracking_source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub entries: Vec<StoredWatchedItemEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedAliasGroup {
    #[serde(rename = "type")] pub r#type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub ids: Vec<String>,
    /// Kotlin `Map<Int, List<Int>>` (JSON object with string keys).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub seasons: BTreeMap<i32, Vec<i32>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProviderWatchedPayload {
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub items: Vec<WatchedItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub item_groups: Vec<StoredWatchedItemGroup>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub fully_watched_series_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub extra_watched_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub extra_watched_key_groups: Vec<StoredWatchedAliasGroup>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub dirty_watched_keys: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchedPayload {
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub items: Vec<WatchedItem>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub fully_watched_series_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub expanded_sibling_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "is_zero")] pub last_successful_push_epoch_ms: i64,
    #[serde(default, skip_serializing_if = "is_zero")] pub delta_cursor_event_id: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub delta_initialized: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")] pub dirty_watched_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub pending_deletes: Vec<WatchedItem>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub provider_payloads: BTreeMap<String, StoredProviderWatchedPayload>,
}

/// Kotlin saves with `encodeDefaults = false`, which keeps the payload under the restore limit.
fn is_zero(value: &i64) -> bool {
    *value == 0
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

/// Kotlin `StoredWatchedPayloadTest`.
#[cfg(test)]
mod tests {
    use super::*;

    fn item(season: i32, episode: i32, marked: i64) -> WatchedItem {
        WatchedItem {
            id: "tt1234567".into(),
            r#type: "series".into(),
            name: "Show".into(),
            poster: Some("poster".into()),
            release_info: Some("2026".into()),
            season: Some(season),
            episode: Some(episode),
            video_id: Some(format!("video-{episode}")),
            tracking_provider_id: Some("simkl".into()),
            tracking_provider_item_id: Some("123".into()),
            tracking_source_url: Some("https://simkl.invalid/tv/123".into()),
            marked_at_epoch_ms: marked,
        }
    }

    #[test]
    fn a_legacy_payload_has_no_provider_snapshots() {
        let restored: StoredWatchedPayload = serde_json::from_str("{\"items\":[]}").expect("legacy");
        assert!(restored.provider_payloads.is_empty());
    }

    #[test]
    fn provider_snapshots_round_trip() {
        let provider = StoredProviderWatchedPayload {
            items: vec![item(1, 1, 1_000)],
            fully_watched_series_keys: BTreeSet::from(["series:tt7654321:-1:-1".to_string()]),
            extra_watched_keys: BTreeSet::from(["movie:tmdb:123:-1:-1".to_string()]),
            dirty_watched_keys: BTreeSet::from(["movie:tt1234567:-1:-1".to_string()]),
            ..Default::default()
        };
        let payload = StoredWatchedPayload {
            provider_payloads: BTreeMap::from([("simkl".to_string(), provider.clone())]),
            ..Default::default()
        };
        let text = serde_json::to_string(&payload).expect("encode");
        let restored: StoredWatchedPayload = serde_json::from_str(&text).expect("decode");
        assert_eq!(restored.provider_payloads.get("simkl"), Some(&provider));
    }

    #[test]
    fn compact_items_keep_all_metadata() {
        let items = vec![item(1, 1, 1_000), item(1, 2, 2_000)];
        let groups = compact_provider_watched_items(&items);
        assert_eq!(groups.len(), 1);
        assert_eq!(expand_provider_watched_items(&groups), items);
    }

    #[test]
    fn compact_extra_keys_round_trip_ids_with_colons() {
        let keys = vec![
            watched_item_key("series", "tmdb:123", Some(1), Some(1)),
            watched_item_key("series", "tmdb:123", Some(1), Some(2)),
            watched_item_key("series", "simkl:456", Some(1), Some(1)),
            watched_item_key("movie", "tmdb:789", None, None),
        ];
        let restored = expand_extra_watched_keys(&compact_extra_watched_keys(&keys));
        assert_eq!(restored, keys.into_iter().collect::<BTreeSet<_>>());
    }

    #[test]
    fn compact_snapshots_avoid_the_growth_of_expanded_aliases() {
        let mut items = Vec::new();
        for show in 0..10 {
            for season in 1..=10 {
                for episode in 1..=10 {
                    items.push(WatchedItem {
                        id: format!("tt{show:07}"),
                        r#type: "series".into(),
                        name: format!("Show {show}"),
                        poster: None,
                        release_info: None,
                        season: Some(season),
                        episode: Some(episode),
                        video_id: None,
                        tracking_provider_id: None,
                        tracking_provider_item_id: None,
                        tracking_source_url: None,
                        marked_at_epoch_ms: 1_000 + i64::from(episode - 1),
                    });
                }
            }
        }
        let mut extra = BTreeSet::new();
        for item in &items {
            let show: i32 = item.id.trim_start_matches("tt").parse().expect("index");
            let ids = [
                item.id.clone(),
                format!("tmdb:{}", show + 100),
                format!("tvdb:{}", show + 200),
                format!("trakt:{}", show + 300),
                format!("show-{show}"),
            ];
            let stored = watched_item_key(&item.r#type, &item.id, item.season, item.episode);
            for r#type in crate::watch::watched_item_type_aliases(&item.r#type) {
                for id in &ids {
                    let key = watched_item_key(&r#type, id, item.season, item.episode);
                    if key != stored {
                        extra.insert(key);
                    }
                }
            }
        }
        let keys: Vec<String> = extra.iter().cloned().collect();
        let legacy =
            StoredProviderWatchedPayload { items: items.clone(), extra_watched_keys: extra.clone(), ..Default::default() };
        let compact = StoredProviderWatchedPayload {
            item_groups: compact_provider_watched_items(&items),
            extra_watched_key_groups: compact_extra_watched_keys(&keys),
            ..Default::default()
        };
        let legacy_size = serde_json::to_string(&legacy).expect("encode").len();
        let compact_size = serde_json::to_string(&compact).expect("encode").len();

        let restored = expand_provider_watched_items(&compact.item_groups);
        assert_eq!(restored.len(), items.len());
        assert!(items.iter().all(|item| restored.contains(item)));
        assert_eq!(expand_extra_watched_keys(&compact.extra_watched_key_groups), extra);
        assert!(compact_size * 8 < legacy_size, "compact={compact_size} legacy={legacy_size}");
    }

}
