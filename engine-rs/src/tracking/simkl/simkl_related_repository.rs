//! SimklRelatedRepository.kt.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Deserialize;

use crate::content::MetaDetails;
use crate::core::Core;
use crate::home::{MetaPreview, PosterShape};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod, SimklRetryPolicy};
use super::simkl_projections::simkl_poster_url;

const RELATED_LIMIT: usize = 20;
const RELATED_CACHE_TTL_MS: i64 = 10 * 60_000;
const SIMKL_REDIRECT_SOURCES: [&str; 8] = ["tmdb", "tvdb", "mal", "anidb", "anilist", "kitsu", "simkl", "imdb"];

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct RelatedItemDto {
    title: Option<String>,
    en_title: Option<String>,
    year: Option<i32>,
    poster: Option<String>,
    fanart: Option<String>,
    r#type: Option<String>,
    anime_type: Option<String>,
    ids: Option<RelatedIdsDto>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct RelatedIdsDto {
    simkl: Option<i64>,
    #[serde(deserialize_with = "text")]
    imdb: Option<String>,
    #[serde(deserialize_with = "text")]
    tmdb: Option<String>,
    #[serde(deserialize_with = "text")]
    tvdb: Option<String>,
    #[serde(deserialize_with = "text")]
    mal: Option<String>,
    #[serde(deserialize_with = "text")]
    anidb: Option<String>,
    #[serde(deserialize_with = "text")]
    anilist: Option<String>,
    #[serde(deserialize_with = "text")]
    kitsu: Option<String>,
}

fn text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(deserializer)? {
        Some(serde_json::Value::String(s)) => Some(s),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DetailDto {
    similar: Option<Vec<RelatedItemDto>>,
    users_recommendations: Option<Vec<RelatedItemDto>>,
}

pub struct SimklRelatedRepository {
    core: Arc<Core>,
    cache: Mutex<HashMap<String, (Vec<MetaPreview>, i64)>>,
}

impl SimklRelatedRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, cache: Mutex::new(HashMap::new()) } }

    pub async fn get_related(
        &self,
        meta: &MetaDetails,
        fallback_item_id: Option<&str>,
        fallback_item_type: Option<&str>,
    ) -> Vec<MetaPreview> {
        let Some((source, id)) = parse_redirect_param(Some(&meta.id))
            .or_else(|| meta.imdb_id.clone().filter(|i| !i.trim().is_empty()).map(|i| ("imdb".to_string(), i)))
            .or_else(|| parse_redirect_param(fallback_item_id))
        else {
            return Vec::new();
        };
        let hint = Some(meta.type_.as_str()).filter(|t| !t.trim().is_empty()).or(fallback_item_type);
        let app = self.core.app();
        let Some(resolved) = app.player_runtime.simkl_id_resolver.resolve_ids(&source, &id, hint, &|| {}).await else {
            return Vec::new();
        };
        let cache_key = format!("{}|{}", resolved.r#type, resolved.simkl_id);
        let now = crate::core::time::now_millis();
        let cached = self.cache.lock().get(&cache_key).cloned();
        if let Some((items, updated_at)) = cached {
            if now - updated_at <= RELATED_CACHE_TTL_MS {
                return items;
            }
        }
        let Some(detail) = self.fetch_detail(&resolved.r#type, resolved.simkl_id).await else { return Vec::new() };
        let mut raw = detail.users_recommendations.unwrap_or_default();
        for item in detail.similar.unwrap_or_default() {
            let simkl = item.ids.as_ref().and_then(|i| i.simkl);
            if !raw.iter().any(|e| e.ids.as_ref().and_then(|i| i.simkl) == simkl) {
                raw.push(item);
            }
        }
        let preference = app.tracking.simkl_sync_repository.anime_id_preference();
        let mut seen = HashSet::new();
        let items: Vec<MetaPreview> = raw
            .iter()
            .take(RELATED_LIMIT)
            .filter_map(|item| to_meta_preview(item, preference))
            .filter(|p| seen.insert(format!("{}:{}", p.r#type, p.id)))
            .collect();
        self.cache.lock().insert(cache_key, (items.clone(), crate::core::time::now_millis()));
        items
    }

    async fn fetch_detail(&self, kind: &str, simkl_id: i64) -> Option<DetailDto> {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Get, format!("/{kind}/{simkl_id}"));
        request.requires_authentication = false;
        request.retry_policy = SimklRetryPolicy::TransientFailures;
        let failed = |message: String| {
            crate::core::log::line("SimklRelated", &format!("Failed to fetch Simkl detail {kind}/{simkl_id}: {message}"));
        };
        match self.core.app().tracking.simkl_api.execute(request).await {
            Ok(response) if (200..=299).contains(&response.status) => {
                serde_json::from_str(&response.body).map_err(|e| failed(e.to_string())).ok()
            }
            Ok(_) => None,
            Err(error) => {
                failed(error.to_string());
                None
            }
        }
    }
}

fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

fn to_meta_preview(item: &RelatedItemDto, preference: SimklAnimeIdPreference) -> Option<MetaPreview> {
    let title = filled(&item.en_title).or_else(|| filled(&item.title))?;
    let content_id = resolve_content_id(item.ids.as_ref()?, item.r#type.as_deref(), preference)?;
    let year = item.year?;
    let fanart = wide_image_url("fanart", item.fanart.as_deref());
    let poster_crop = wide_image_url("posters", item.poster.as_deref());
    Some(MetaPreview {
        id: content_id,
        r#type: resolve_content_type(item.r#type.as_deref(), item.anime_type.as_deref()).to_string(),
        name: title.to_string(),
        poster: simkl_poster_url(item.poster.as_deref()),
        banner: fanart.or(poster_crop),
        logo: None,
        poster_shape: PosterShape::Poster,
        description: None,
        release_info: Some(year.to_string()),
        raw_release_date: None,
        popularity: None,
        vote_count: None,
        imdb_rating: None,
        genres: Vec::new(),
        raw_poster_url: None,
        landscape_poster: None,
        raw_landscape_poster_url: None,
        runtime: None,
        status: None,
        age_rating: None,
        language: None,
        external_ratings: Vec::new(),
    })
}

fn parse_redirect_param(content_id: Option<&str>) -> Option<(String, String)> {
    let raw = content_id.map(str::trim).filter(|r| !r.is_empty())?;
    if raw.starts_with("tt") {
        return Some(("imdb".into(), raw.split(':').next().unwrap_or(raw).to_string()));
    }
    let (prefix, value) = raw.split_once(':')?;
    let prefix = prefix.to_lowercase();
    if value.trim().is_empty() || !SIMKL_REDIRECT_SOURCES.contains(&prefix.as_str()) {
        return None;
    }
    Some((prefix, value.to_string()))
}

fn resolve_content_type(kind: Option<&str>, anime_type: Option<&str>) -> &'static str {
    let movie = kind.is_some_and(|k| k.trim().to_lowercase() == "movie") || anime_type == Some("movie");
    if movie { "movie" } else { "series" }
}

fn resolve_content_id(ids: &RelatedIdsDto, kind: Option<&str>, preference: SimklAnimeIdPreference) -> Option<String> {
    let prefixed = |prefix: &str, value: &Option<String>| filled(value).map(|v| format!("{prefix}:{v}"));
    if kind.is_some_and(|k| k.trim().to_lowercase() == "anime") {
        let preferred = match preference {
            SimklAnimeIdPreference::Mal => {
                prefixed("mal", &ids.mal).or_else(|| prefixed("kitsu", &ids.kitsu)).or_else(|| prefixed("anidb", &ids.anidb))
            }
            SimklAnimeIdPreference::Kitsu => {
                prefixed("kitsu", &ids.kitsu).or_else(|| prefixed("mal", &ids.mal)).or_else(|| prefixed("anidb", &ids.anidb))
            }
            SimklAnimeIdPreference::Tvdb => prefixed("tvdb", &ids.tvdb),
            SimklAnimeIdPreference::Imdb => None,
        };
        if preferred.is_some() {
            return preferred;
        }
    }
    filled(&ids.imdb)
        .map(str::to_string)
        .or_else(|| prefixed("tmdb", &ids.tmdb))
        .or_else(|| prefixed("tvdb", &ids.tvdb))
        .or_else(|| prefixed("mal", &ids.mal))
        .or_else(|| prefixed("anilist", &ids.anilist))
        .or_else(|| prefixed("kitsu", &ids.kitsu))
        .or_else(|| prefixed("anidb", &ids.anidb))
        .or_else(|| ids.simkl.map(|s| format!("simkl:{s}")))
}

fn wide_image_url(folder: &str, path: Option<&str>) -> Option<String> {
    let path = path?.trim().trim_matches('/');
    (!path.trim().is_empty()).then(|| format!("https://wsrv.nl/?url=https://simkl.in/{folder}/{path}_w.webp&q=90"))
}
