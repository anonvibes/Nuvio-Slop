//! Port of StreamLinkCacheRepository.kt + StreamLinkCacheStorage(.desktop).kt, BingeGroupCacheRepository.kt + Storage.
use std::collections::BTreeMap;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use crate::core::Core;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedStreamLink {
    #[serde(default)] pub url: String,
    pub stream_name: String,
    pub addon_name: String,
    pub addon_id: String,
    pub cached_at_ms: i64,
    #[serde(default)] pub request_headers: BTreeMap<String, String>,
    #[serde(default)] pub response_headers: BTreeMap<String, String>,
    #[serde(default)] pub filename: Option<String>,
    #[serde(default)] pub video_hash: Option<String>,
    #[serde(default)] pub video_size: Option<i64>,
    #[serde(default)] pub info_hash: Option<String>,
    #[serde(default)] pub file_idx: Option<i32>,
    #[serde(default)] pub sources: Vec<String>,
    #[serde(default)] pub binge_group: Option<String>,
    #[serde(default)] pub stream_type: Option<String>,
    #[serde(default)] pub content_language: Option<String>,
    #[serde(default)] pub addon_logo: Option<String>,
    #[serde(default)] pub stream_description: Option<String>,
    #[serde(default)] pub clear_keys: Option<String>,
    #[serde(default)] pub nzb_url: Option<String>,
    #[serde(default)] pub release_title: Option<String>,
    #[serde(default)] pub published_at: Option<i64>,
    #[serde(default)] pub usenet_season: Option<i32>,
    #[serde(default)] pub usenet_episode: Option<i32>,
}

pub struct StreamLinkCacheRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl StreamLinkCacheRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn content_key(_type_: &str, _video_id: &str, _parent_meta_id: Option<&str>, _season: Option<i32>, _episode: Option<i32>) -> String { todo!() }
    /// Kotlin `save(contentKey, url, streamName, ...)`: all optional fields travel in `entry`
    /// (`cached_at_ms` is overwritten with now).
    pub fn save(&self, _content_key: &str, _entry: CachedStreamLink) { todo!() }
    pub fn remove(&self, _content_key: &str) { todo!() }
    pub fn get_valid(&self, _content_key: &str, _max_age_ms: i64) -> Option<CachedStreamLink> { todo!() }
    pub fn update_video_hash(&self, _content_key: &str, _video_hash: Option<&str>, _video_size: Option<i64>) { todo!() }
}

pub struct BingeGroupCacheRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl BingeGroupCacheRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn save(&self, _content_id: &str, _binge_group: &str, _filename: Option<&str>, _info_hash: Option<&str>) { todo!() }
    pub fn get(&self, _content_id: &str) -> Option<String> { todo!() }
    pub fn get_filename(&self, _content_id: &str) -> Option<String> { todo!() }
    pub fn get_info_hash(&self, _content_id: &str) -> Option<String> { todo!() }
}
