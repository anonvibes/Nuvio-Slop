//! TmdbService.kt, and the entity types at the end of TmdbMetadataService.kt.
use std::collections::HashMap;
use std::sync::Arc;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::home::MetaPreview;

/// ktor `encodeURLParameter`: only the unreserved characters stay as they are.
const PARAMETER: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

#[derive(Default)]
struct Caches {
    imdb_to_tmdb: HashMap<String, String>,
    tmdb_to_imdb: HashMap<String, String>,
}

pub struct TmdbService {
    core: Arc<Core>,
    caches: parking_lot::Mutex<Caches>,
}

#[derive(Deserialize)]
struct TmdbFindResponse {
    #[serde(default)]
    movie_results: Vec<TmdbExternalResult>,
    #[serde(default)]
    tv_results: Vec<TmdbExternalResult>,
}

#[derive(Deserialize)]
struct TmdbExternalResult {
    id: i32,
}

#[derive(Deserialize)]
struct TmdbExternalIdsResponse {
    #[serde(default)]
    imdb_id: Option<String>,
}

fn starts_with_tt(value: &str) -> bool {
    value.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("tt"))
}

impl TmdbService {
    pub fn new(core: Arc<Core>) -> Self { Self { core, caches: Default::default() } }

    pub async fn ensure_tmdb_id(&self, video_id: &str, media_type: &str, fallback_imdb_id: Option<&str>) -> Option<String> {
        let id = video_id.strip_prefix("tmdb:").unwrap_or(video_id);
        let id = id.strip_prefix("movie:").unwrap_or(id);
        let id = id.strip_prefix("series:").unwrap_or(id);
        let normalized = id.split(':').next().unwrap_or("").split('/').next().unwrap_or("").trim();

        if normalized.is_empty() { return None; }
        if normalized.chars().all(|c| c.is_numeric()) { return Some(normalized.to_string()); }
        if starts_with_tt(normalized) { return self.imdb_to_tmdb(normalized, media_type).await; }

        // Fallback: use the IMDB ID supplied by the addon's meta response
        let fallback = fallback_imdb_id
            .map(|v| v.trim().split(':').next().unwrap_or(""))
            .filter(|v| starts_with_tt(v))?;
        self.imdb_to_tmdb(fallback, media_type).await
    }

    pub async fn tmdb_to_imdb(&self, tmdb_id: i32, media_type: &str) -> Option<String> {
        let kind = Self::normalize_media_type(media_type);
        let cache_key = format!("{tmdb_id}:{kind}");
        if let Some(found) = self.caches.lock().tmdb_to_imdb.get(&cache_key) { return Some(found.clone()); }

        let endpoint = if kind == "tv" { format!("tv/{tmdb_id}/external_ids") } else { format!("movie/{tmdb_id}/external_ids") };
        let app = self.core.app();
        let body: TmdbExternalIdsResponse = app.metadata.tmdb_metadata_service.fetch(&endpoint, &[]).await?;
        let imdb_id = body.imdb_id.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())?;

        let mut caches = self.caches.lock();
        caches.tmdb_to_imdb.insert(cache_key, imdb_id.clone());
        caches.imdb_to_tmdb.insert(format!("{imdb_id}:{kind}"), tmdb_id.to_string());
        Some(imdb_id)
    }

    async fn imdb_to_tmdb(&self, imdb_id: &str, media_type: &str) -> Option<String> {
        let kind = Self::normalize_media_type(media_type);
        let cache_key = format!("{imdb_id}:{kind}");
        if let Some(found) = self.caches.lock().imdb_to_tmdb.get(&cache_key) { return Some(found.clone()); }

        let app = self.core.app();
        let query = [("external_source".to_string(), "imdb_id".to_string())];
        let body: TmdbFindResponse =
            app.metadata.tmdb_metadata_service.fetch(&format!("find/{imdb_id}"), &query).await?;
        let movie = body.movie_results.first().map(|r| r.id);
        let tv = body.tv_results.first().map(|r| r.id);
        let found = match kind.as_str() {
            "movie" => movie,
            "tv" => tv,
            _ => movie.or(tv),
        }
        .filter(|id| *id > 0)
        .map(|id| id.to_string());

        match &found {
            Some(id) => {
                let mut caches = self.caches.lock();
                caches.imdb_to_tmdb.insert(cache_key, id.clone());
                caches.tmdb_to_imdb.insert(format!("{id}:{kind}"), imdb_id.to_string());
            }
            None => crate::core::log::line("TmdbService", &format!("No TMDB ID found for {imdb_id} ({kind})")),
        }
        found
    }

    pub fn normalize_media_type(media_type: &str) -> String {
        let lower = media_type.trim().to_lowercase();
        match lower.as_str() {
            "movie" | "film" => "movie".into(),
            "tv" | "series" | "show" | "tvshow" => "tv".into(),
            _ => lower,
        }
    }
}

/// `buildTmdbUrl(endpoint, apiKey, query)`
pub fn build_tmdb_url(endpoint: &str, api_key: &str, query: &[(String, String)]) -> String {
    build_tmdb_url_with_base("https://api.themoviedb.org/3", endpoint, api_key, query)
}

pub(crate) fn build_tmdb_url_with_base(base: &str, endpoint: &str, api_key: &str, query: &[(String, String)]) -> String {
    let mut params: Vec<(&str, &str)> = vec![("api_key", api_key)];
    for (key, value) in query {
        if value.trim().is_empty() { continue; }
        match params.iter_mut().find(|(k, _)| *k == key.as_str()) {
            Some(slot) => slot.1 = value,
            None => params.push((key, value)),
        }
    }
    let joined: Vec<String> =
        params.iter().map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, PARAMETER))).collect();
    format!("{base}/{}?{}", endpoint.strip_prefix('/').unwrap_or(endpoint), joined.join("&"))
}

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

impl TmdbEntityMediaType {
    pub fn value(&self) -> &'static str { match self { Self::Movie => "movie", Self::Tv => "tv" } }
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

impl TmdbEntityRailType {
    pub const ENTRIES: [Self; 3] = [Self::Popular, Self::TopRated, Self::Recent];
    pub fn value(&self) -> &'static str {
        match self { Self::Popular => "popular", Self::TopRated => "top_rated", Self::Recent => "recent" }
    }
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
