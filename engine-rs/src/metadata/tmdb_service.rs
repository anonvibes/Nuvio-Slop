//! TmdbService.kt, TmdbMetadataService.kt, TmdbImages.kt, TmdbAgeRatings.kt, ProgressiveTmdbEnrichment.kt
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::{MetaDetails, PersonDetail};
use crate::core::Core;
use crate::home::MetaPreview;

use super::tmdb_settings::TmdbSettings;

pub struct TmdbService {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl TmdbService {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn ensure_tmdb_id(&self, _video_id: &str, _media_type: &str, _fallback_imdb_id: Option<&str>) -> Option<String> { todo!() }
    pub async fn tmdb_to_imdb(&self, _tmdb_id: i32, _media_type: &str) -> Option<String> { todo!() }
}

/// `buildTmdbUrl(endpoint, apiKey, query)`
pub fn build_tmdb_url(_endpoint: &str, _api_key: &str, _query: &[(String, String)]) -> String { todo!() }
pub fn build_image_url(_path: Option<&str>, _size: &str) -> Option<String> { todo!() }
pub fn normalize_tmdb_language(_language: Option<&str>) -> String { todo!() }
pub fn tmdb_image_languages(_language: &str) -> String { todo!() }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TmdbEntityKind {
    #[serde(rename = "company")]
    Company,
    #[serde(rename = "network")]
    Network,
}

impl TmdbEntityKind {
    pub fn route_value(&self) -> &'static str { match self { Self::Company => "company", Self::Network => "network" } }
    pub fn from_route_value(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("network") { Self::Network } else { Self::Company }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TmdbEntityMediaType {
    #[serde(rename = "movie")]
    Movie,
    #[serde(rename = "tv")]
    Tv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TmdbEntityRailType {
    #[serde(rename = "popular")]
    Popular,
    #[serde(rename = "top_rated")]
    TopRated,
    #[serde(rename = "recent")]
    Recent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbEntityHeader {
    pub id: i32,
    pub kind: TmdbEntityKind,
    pub name: String,
    pub logo: Option<String>,
    pub origin_country: Option<String>,
    pub secondary_label: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbEntityRail {
    pub media_type: TmdbEntityMediaType,
    pub rail_type: TmdbEntityRailType,
    pub items: Vec<MetaPreview>,
    pub current_page: i32,
    pub has_more: bool,
    pub is_loading: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbEntityBrowseData {
    pub header: TmdbEntityHeader,
    pub rails: Vec<TmdbEntityRail>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbEntityRailPageResult {
    pub items: Vec<MetaPreview>,
    pub has_more: bool,
    pub failed: bool,
}

/// ProgressiveTmdbEnrichment.kt stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TmdbEnrichmentStage { BasicInfo, Details, Artwork, Credits, Episodes, MoreLikeThis, Collections, Trailers }

/// Result of the TMDB details fetch (`TmdbEnrichment`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TmdbEnrichment {
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub title: Option<String>,
    pub original_title: Option<String>,
}

/// `TmdbFailureTracker`
#[derive(Default)]
pub struct TmdbFailureTracker;

pub type ProgressCallback = Box<dyn Fn(MetaDetails, std::collections::HashSet<TmdbEnrichmentStage>) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

pub struct TmdbMetadataService {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl TmdbMetadataService {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn cached_original_title(&self, _tmdb_id: &str, _type: &str) -> Option<String> { todo!() }
    pub async fn fetch_person_detail(&self, _person_id: i32, _prefer_crew_credits: Option<bool>) -> Option<PersonDetail> { todo!() }
    pub async fn fetch_entity_browse(&self, _entity_kind: TmdbEntityKind, _entity_id: i32, _source_type: &str, _fallback_name: Option<&str>) -> Option<TmdbEntityBrowseData> { todo!() }
    pub async fn fetch_entity_rail_page(&self, _entity_kind: TmdbEntityKind, _entity_id: i32, _media_type: TmdbEntityMediaType, _rail_type: TmdbEntityRailType, _language: &str, _page: i32) -> TmdbEntityRailPageResult { todo!() }
    pub async fn enrich_meta(&self, _meta: MetaDetails, _fallback_item_id: &str, _settings: &TmdbSettings, _include_episodes: bool, _on_progress: Option<ProgressCallback>) -> MetaDetails { todo!() }
    pub async fn enrich_episodes(&self, _meta: MetaDetails, _fallback_item_id: &str, _settings: &TmdbSettings) -> MetaDetails { todo!() }
    pub async fn fetch_standalone_meta(&self, _type: &str, _id: &str, _settings: &TmdbSettings) -> Option<MetaDetails> { todo!() }
    pub fn clear_details_caches(&self) { todo!() }
}
