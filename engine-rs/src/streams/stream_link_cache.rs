//! Port of StreamLinkCacheRepository.kt + StreamLinkCacheStorage(.desktop).kt, BingeGroupCacheRepository.kt + Storage.
use std::collections::BTreeMap;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use crate::core::Core;
use super::stream_models::{epoch_ms, StreamBehaviorHints, StreamItem, StreamProxyHeaders};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedStreamLink {
    #[serde(default, skip_serializing_if = "String::is_empty")] pub url: String,
    pub stream_name: String,
    pub addon_name: String,
    pub addon_id: String,
    pub cached_at_ms: i64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub request_headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub response_headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub video_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub video_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub info_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub file_idx: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub binge_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub stream_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub content_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub addon_logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub stream_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub clear_keys: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub nzb_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub release_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub published_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub usenet_season: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub usenet_episode: Option<i32>,
}

impl CachedStreamLink {
    /// The saved link as a playable source; None for a Usenet release, which keeps no link.
    pub fn to_stream_item(&self) -> Option<StreamItem> {
        let has_hash = self.info_hash.as_deref().is_some_and(|h| !h.trim().is_empty());
        if self.url.trim().is_empty() && !has_hash { return None; }
        Some(StreamItem {
            name: Some(self.stream_name.clone()),
            title: None,
            description: self.stream_description.clone(),
            url: (!self.url.trim().is_empty()).then(|| self.url.clone()),
            info_hash: self.info_hash.clone(),
            file_idx: self.file_idx,
            external_url: None,
            yt_id: None,
            sources: self.sources.clone(),
            source_name: None,
            addon_name: self.addon_name.clone(),
            addon_id: self.addon_id.clone(),
            addon_logo: self.addon_logo.clone(),
            stream_type: self.stream_type.clone(),
            behavior_hints: StreamBehaviorHints {
                filename: self.filename.clone(),
                video_hash: self.video_hash.clone(),
                video_size: self.video_size,
                binge_group: self.binge_group.clone(),
                not_web_ready: false,
                clear_keys: self.clear_keys.clone(),
                proxy_headers: Some(StreamProxyHeaders {
                    request: Some(self.request_headers.clone()),
                    response: Some(self.response_headers.clone()),
                }),
            },
            client_resolve: None,
            debrid_cache_status: None,
            external_subtitles: Vec::new(),
            badges: Vec::new(),
            server_target: None,
            debrid_resolved: false,
            nzb_url: None,
            nzb_servers: Vec::new(),
            file_must_include: None,
            published_at: None,
            usenet_season: None,
            usenet_episode: None,
        })
    }
}

/// Kotlin `contentId.fold(0L) { acc, c -> acc * 31 + c.code }.toULong()` (UTF-16 units, wrapping).
fn java_hash(text: &str) -> u64 {
    text.encode_utf16().fold(0i64, |acc, c| acc.wrapping_mul(31).wrapping_add(i64::from(c))) as u64
}

const LINK_STORE: &str = "nuvio_stream_link_cache";
const BINGE_STORE: &str = "nuvio_binge_group_cache";

fn scoped(core: &Core, key: &str) -> String {
    crate::core::storage::profile_key(key, core.app().account.profile_repository.active_profile_id())
}

pub struct StreamLinkCacheRepository {
    core: Arc<Core>,
}
impl StreamLinkCacheRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    pub fn content_key(type_: &str, video_id: &str, parent_meta_id: Option<&str>, season: Option<i32>, episode: Option<i32>) -> String {
        let type_ = type_.to_lowercase();
        match (parent_meta_id.filter(|p| !p.trim().is_empty()), season, episode) {
            (Some(parent), Some(season), Some(episode)) => format!("{type_}|{}|s{season}|e{episode}|{video_id}", parent.trim()),
            _ => format!("{type_}|{video_id}"),
        }
    }

    fn entry_key(&self, content_key: &str) -> String { scoped(&self.core, &format!("stream_link_{}", java_hash(content_key))) }

    fn load(&self, key: &str) -> Option<String> { self.core.storage.store(LINK_STORE).get_string(key) }

    fn write(&self, key: &str, entry: &CachedStreamLink) {
        if let Ok(payload) = serde_json::to_string(entry) {
            self.core.storage.store(LINK_STORE).put_string(key, Some(&payload));
        }
    }

    /// Kotlin `save(contentKey, url, streamName, ...)`: all optional fields travel in `entry`
    /// (`cached_at_ms` is overwritten with now).
    pub fn save(&self, content_key: &str, entry: CachedStreamLink) {
        let entry = CachedStreamLink { cached_at_ms: epoch_ms(), ..entry };
        self.write(&self.entry_key(content_key), &entry);
    }

    pub fn remove(&self, content_key: &str) {
        self.core.storage.store(LINK_STORE).remove(&self.entry_key(content_key));
    }

    pub fn get_valid(&self, content_key: &str, max_age_ms: i64) -> Option<CachedStreamLink> {
        if max_age_ms <= 0 { return None; }
        let key = self.entry_key(content_key);
        let raw = self.load(&key)?;
        let blank = |v: &Option<String>| v.as_deref().map_or(true, |s| s.trim().is_empty());
        let entry = serde_json::from_str::<CachedStreamLink>(&raw).ok().filter(|entry| {
            entry.cached_at_ms > 0
                && epoch_ms() - entry.cached_at_ms <= max_age_ms
                && !(entry.url.trim().is_empty() && blank(&entry.info_hash) && blank(&entry.nzb_url))
        });
        if entry.is_none() { self.core.storage.store(LINK_STORE).remove(&key); }
        entry
    }

    /// Patches only the video hash/size of an existing entry, without resetting `cached_at_ms`.
    pub fn update_video_hash(&self, content_key: &str, video_hash: Option<&str>, video_size: Option<i64>) {
        let key = self.entry_key(content_key);
        let Some(raw) = self.load(&key) else { return };
        let Ok(mut entry) = serde_json::from_str::<CachedStreamLink>(&raw) else { return };
        if let Some(hash) = video_hash { entry.video_hash = Some(hash.to_string()); }
        if video_size.is_some() { entry.video_size = video_size; }
        self.write(&key, &entry);
    }
}

pub struct BingeGroupCacheRepository {
    core: Arc<Core>,
}
impl BingeGroupCacheRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    fn key(&self, prefix: &str, content_id: &str) -> String { scoped(&self.core, &format!("{prefix}{}", java_hash(content_id))) }

    pub fn save(&self, content_id: &str, binge_group: &str, filename: Option<&str>, info_hash: Option<&str>) {
        let store = self.core.storage.store(BINGE_STORE);
        store.put_string(&self.key("binge_group_", content_id), Some(binge_group));
        store.put_string(&self.key("binge_group_fn_", content_id), filename.filter(|v| !v.trim().is_empty()));
        store.put_string(&self.key("binge_group_ih_", content_id), info_hash.filter(|v| !v.trim().is_empty()));
    }

    fn load(&self, prefix: &str, content_id: &str) -> Option<String> {
        self.core.storage.store(BINGE_STORE).get_string(&self.key(prefix, content_id))
    }
    pub fn get(&self, content_id: &str) -> Option<String> { self.load("binge_group_", content_id) }
    pub fn get_filename(&self, content_id: &str) -> Option<String> { self.load("binge_group_fn_", content_id) }
    pub fn get_info_hash(&self, content_id: &str) -> Option<String> { self.load("binge_group_ih_", content_id) }
}
