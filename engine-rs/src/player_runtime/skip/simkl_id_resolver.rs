//! Port of `features/player/skip/SimklIdResolver.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::core::http::HttpError;
use crate::core::Core;
use crate::tracking::{SimklConfig, SIMKL_API_BASE_URL};

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedIds {
    pub simkl_id: i64,
    pub r#type: String,
    pub mal: Option<String>,
    pub anilist: Option<String>,
    pub imdb: Option<String>,
    pub tvdb_season: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EpisodeMapping {
    pub anime_episode: i32,
    pub tvdb_season: i32,
    pub tvdb_episode: i32,
}

#[derive(Clone, Debug, PartialEq)]
struct AnimeSeasonEntry {
    simkl_id: i64,
    tvdb_season: i32,
}

/// Why a Simkl lookup failed: HTTP status (404 = Simkl knows nothing) or anything else.
enum LookupError {
    Http(HttpError),
    Other,
}

impl From<HttpError> for LookupError {
    fn from(error: HttpError) -> Self {
        LookupError::Http(error)
    }
}

/// Calls `on_failure` when Simkl could not answer, as opposed to knowing nothing about the title.
fn report_failure(error: &LookupError, on_failure: &(dyn Fn() + Send + Sync)) {
    let is_404 = matches!(error, LookupError::Http(HttpError::Status { status: 404, .. }));
    if !is_404 {
        on_failure();
    }
}

// kotlinx.serialization accessors: `jsonPrimitive` throws on objects/arrays, `content` of JsonNull is "null",
// `int`/`long` throw when the content is not a number.
fn primitive_content(value: &Value) -> Result<String, LookupError> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Null => Ok("null".to_string()),
        _ => Err(LookupError::Other),
    }
}

fn primitive_long(value: &Value) -> Result<i64, LookupError> {
    match value {
        Value::Number(n) => n.as_i64().ok_or(LookupError::Other),
        Value::String(s) => s.parse::<i64>().map_err(|_| LookupError::Other),
        _ => Err(LookupError::Other),
    }
}

fn primitive_int(value: &Value) -> Result<i32, LookupError> {
    let long = primitive_long(value)?;
    i32::try_from(long).map_err(|_| LookupError::Other)
}

fn opt_long(value: Option<&Value>) -> Result<Option<i64>, LookupError> {
    value.map(primitive_long).transpose()
}

fn opt_int(value: Option<&Value>) -> Result<Option<i32>, LookupError> {
    value.map(primitive_int).transpose()
}

fn as_object(value: &Value) -> Result<&serde_json::Map<String, Value>, LookupError> {
    value.as_object().ok_or(LookupError::Other)
}

fn as_array(value: &Value) -> Result<&Vec<Value>, LookupError> {
    value.as_array().ok_or(LookupError::Other)
}

fn parse_json(text: &str) -> Result<Value, LookupError> {
    serde_json::from_str(text).map_err(|_| LookupError::Other)
}

/// Kotlin `object SimklIdResolver` (`app.player_runtime.simkl_id_resolver`).
/// `on_failure` is called when Simkl could not answer (not on 404).
pub struct SimklIdResolver {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub base_url: String,
    ids_cache: Mutex<HashMap<String, Option<ResolvedIds>>>,
    episode_cache: Mutex<HashMap<i64, Vec<EpisodeMapping>>>,
    anime_season_cache: Mutex<HashMap<String, Vec<AnimeSeasonEntry>>>,
}

impl SimklIdResolver {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            base_url: SIMKL_API_BASE_URL.to_string(),
            ids_cache: Mutex::new(HashMap::new()),
            episode_cache: Mutex::new(HashMap::new()),
            anime_season_cache: Mutex::new(HashMap::new()),
        }
    }

    fn client_id(&self) -> String {
        SimklConfig::client_id()
    }

    fn common_params(&self) -> String {
        let client_id = self.client_id();
        let app_name = SimklConfig::app_name();
        format!("client_id={client_id}&app-name={app_name}&app-version=1.0")
    }

    async fn http_get_text(&self, url: &str) -> Result<String, LookupError> {
        Ok(self.core.http.get_text(url, &[("Accept", "application/json")]).await?)
    }

    /// Kotlin `idsCache[key]?.let { return it }`: a cached null is a miss.
    fn cached_ids(&self, key: &str) -> Option<ResolvedIds> {
        self.ids_cache.lock().get(key).cloned().flatten()
    }

    pub async fn resolve_ids(
        &self,
        source: &str,
        id: &str,
        content_type_hint: Option<&str>,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<ResolvedIds> {
        let cache_key = match content_type_hint {
            Some(hint) => format!("{source}:{id}:{hint}"),
            None => format!("{source}:{id}"),
        };
        if let Some(cached) = self.cached_ids(&cache_key) {
            return Some(cached);
        }
        if self.client_id().trim().is_empty() {
            return None;
        }
        match self.resolve_ids_inner(source, id, content_type_hint).await {
            Ok(Some(ids)) => {
                self.ids_cache.lock().insert(cache_key, Some(ids.clone()));
                Some(ids)
            }
            Ok(None) => None,
            Err(error) => {
                report_failure(&error, on_failure);
                None
            }
        }
    }

    async fn resolve_ids_inner(&self, source: &str, id: &str, content_type_hint: Option<&str>) -> Result<Option<ResolvedIds>, LookupError> {
        let search_text = self
            .http_get_text(&format!("{}/search/id?{source}={id}&{}", self.base_url, self.common_params()))
            .await?;
        let search = parse_json(&search_text)?;
        let results = as_array(&search)?;
        if results.is_empty() {
            return Ok(None);
        }

        let matched_result = match content_type_hint {
            Some(hint) => {
                let expected_types: &[&str] = match hint.to_lowercase().as_str() {
                    "movie" | "film" => &["movie"],
                    "series" | "tv" | "show" | "tvshow" => &["show", "tv"],
                    "anime" => &["anime"],
                    _ => &[],
                };
                let mut found = None;
                for entry in results {
                    let t = match as_object(entry)?.get("type") {
                        Some(v) => Some(primitive_content(v)?),
                        None => None,
                    };
                    if t.map(|t| expected_types.contains(&t.as_str())).unwrap_or(false) {
                        found = Some(entry);
                        break;
                    }
                }
                found.unwrap_or(&results[0])
            }
            None => &results[0],
        };

        let matched = as_object(matched_result)?;
        let simkl_id = match matched.get("ids") {
            Some(ids) => opt_long(as_object(ids)?.get("simkl"))?,
            None => None,
        };
        let Some(simkl_id) = simkl_id else { return Ok(None) };

        let r#type = match matched.get("type") {
            Some(v) => primitive_content(v)?,
            None => "anime".to_string(),
        };
        let media_type = match r#type.as_str() {
            "movie" => "movies",
            "show" => "tv",
            _ => "anime",
        };

        let details_text = self
            .http_get_text(&format!("{}/{media_type}/{simkl_id}?extended=full&{}", self.base_url, self.common_params()))
            .await?;
        let details = parse_json(&details_text)?;
        Ok(Some(resolved_ids(as_object(&details)?, simkl_id, media_type)?))
    }

    pub async fn get_episode_mapping(&self, simkl_id: i64, r#type: &str, on_failure: &(dyn Fn() + Send + Sync)) -> Vec<EpisodeMapping> {
        if let Some(cached) = self.episode_cache.lock().get(&simkl_id).cloned() {
            return cached;
        }
        if self.client_id().trim().is_empty() {
            return Vec::new();
        }
        match self.get_episode_mapping_inner(simkl_id, r#type).await {
            Ok(mapping) => {
                self.episode_cache.lock().insert(simkl_id, mapping.clone());
                mapping
            }
            Err(error) => {
                report_failure(&error, on_failure);
                Vec::new()
            }
        }
    }

    async fn get_episode_mapping_inner(&self, simkl_id: i64, r#type: &str) -> Result<Vec<EpisodeMapping>, LookupError> {
        let text = self
            .http_get_text(&format!("{}/{}/episodes/{simkl_id}?{}", self.base_url, r#type, self.common_params()))
            .await?;
        let parsed = parse_json(&text)?;
        let episodes = as_array(&parsed)?;
        let mut mapping = Vec::new();
        for ep in episodes {
            let obj = as_object(ep)?;
            let Some(ep_num) = opt_int(obj.get("episode"))? else { continue };
            let Some(tvdb) = obj.get("tvdb") else { continue };
            let tvdb = as_object(tvdb)?;
            let Some(tvdb_season) = opt_int(tvdb.get("season"))? else { continue };
            let Some(tvdb_episode) = opt_int(tvdb.get("episode"))? else { continue };
            if ep_num > 0 && tvdb_season > 0 && tvdb_episode > 0 {
                mapping.push(EpisodeMapping { anime_episode: ep_num, tvdb_season, tvdb_episode });
            }
        }
        Ok(mapping)
    }

    pub async fn resolve_episode_tvdb(
        &self,
        source: &str,
        id: &str,
        episode: i32,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<(i32, i32)> {
        let ids = self.resolve_ids(source, id, None, on_failure).await?;
        self.get_episode_mapping(ids.simkl_id, &ids.r#type, on_failure)
            .await
            .into_iter()
            .find(|it| it.anime_episode == episode)
            .map(|it| (it.tvdb_season, it.tvdb_episode))
    }

    /// Given an IMDB ID and a TVDB-style season+episode, resolve the anime-specific IDs
    /// (MAL, AniList, Kitsu) for the correct season entry.
    pub async fn resolve_ids_for_imdb_episode(
        &self,
        imdb_id: &str,
        season: i32,
        episode: i32,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<ResolvedIds> {
        let _ = episode;
        let base = self.resolve_ids("imdb", imdb_id, None, on_failure).await?;
        if base.r#type != "anime" {
            return Some(base);
        }

        // If the parent entry already owns this season, no sibling lookup needed.
        if base.tvdb_season == Some(season) {
            return Some(base);
        }

        // Fetch the parent with full_anime_seasons to discover per-season entries.
        let season_simkl_id = self.resolve_season_simkl_id(base.simkl_id, &base.r#type, season, on_failure).await;
        if let Some(season_simkl_id) = season_simkl_id {
            if season_simkl_id != base.simkl_id {
                if let Some(sibling) = self.resolve_ids_by_simkl_id(season_simkl_id, &base.r#type, on_failure).await {
                    return Some(sibling);
                }
            }
        }
        Some(base)
    }

    async fn resolve_season_simkl_id(
        &self,
        parent_simkl_id: i64,
        r#type: &str,
        tvdb_season: i32,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<i64> {
        let cache_key = format!("anime_seasons:{parent_simkl_id}");
        if let Some(seasons) = self.anime_season_cache.lock().get(&cache_key) {
            return seasons.iter().find(|it| it.tvdb_season == tvdb_season).map(|it| it.simkl_id);
        }
        let result: Result<Option<Vec<AnimeSeasonEntry>>, LookupError> = async {
            let text = self
                .http_get_text(&format!(
                    "{}/{}/{parent_simkl_id}?extended=full_anime_seasons&{}",
                    self.base_url,
                    r#type,
                    self.common_params()
                ))
                .await?;
            let parsed = parse_json(&text)?;
            let details = as_object(&parsed)?;
            let Some(seasons_array) = details.get("mapped_tvdb_seasons") else { return Ok(None) };
            let mut seasons = Vec::new();
            for entry in as_array(seasons_array)? {
                let obj = as_object(entry)?;
                let Some(simkl_id) = opt_long(obj.get("simkl_id"))?.filter(|it| *it > 0) else { continue };
                let Some(mapped_season) = opt_int(obj.get("tvdb_season"))?.filter(|it| *it > 0) else { continue };
                seasons.push(AnimeSeasonEntry { simkl_id, tvdb_season: mapped_season });
            }
            Ok(Some(seasons))
        }
        .await;
        match result {
            Ok(Some(seasons)) => {
                let found = seasons.iter().find(|it| it.tvdb_season == tvdb_season).map(|it| it.simkl_id);
                self.anime_season_cache.lock().insert(cache_key, seasons);
                found
            }
            Ok(None) => None,
            Err(error) => {
                report_failure(&error, on_failure);
                None
            }
        }
    }

    async fn resolve_ids_by_simkl_id(&self, simkl_id: i64, r#type: &str, on_failure: &(dyn Fn() + Send + Sync)) -> Option<ResolvedIds> {
        let cache_key = format!("simkl:{simkl_id}");
        if let Some(cached) = self.cached_ids(&cache_key) {
            return Some(cached);
        }
        let result: Result<ResolvedIds, LookupError> = async {
            let text = self
                .http_get_text(&format!("{}/{}/{simkl_id}?extended=full&{}", self.base_url, r#type, self.common_params()))
                .await?;
            let parsed = parse_json(&text)?;
            resolved_ids(as_object(&parsed)?, simkl_id, r#type)
        }
        .await;
        match result {
            Ok(ids) => {
                self.ids_cache.lock().insert(cache_key, Some(ids.clone()));
                Some(ids)
            }
            Err(error) => {
                report_failure(&error, on_failure);
                None
            }
        }
    }
}

fn resolved_ids(details: &serde_json::Map<String, Value>, simkl_id: i64, r#type: &str) -> Result<ResolvedIds, LookupError> {
    let ids = match details.get("ids") {
        Some(v) => Some(as_object(v)?),
        None => None,
    };
    let id_field = |key: &str| -> Result<Option<String>, LookupError> {
        match ids.and_then(|ids| ids.get(key)) {
            Some(v) => Ok(Some(primitive_content(v)?).filter(|s| !s.trim().is_empty())),
            None => Ok(None),
        }
    };
    Ok(ResolvedIds {
        simkl_id,
        r#type: r#type.to_string(),
        mal: id_field("mal")?,
        anilist: id_field("anilist")?,
        imdb: id_field("imdb")?,
        tvdb_season: opt_int(details.get("season"))?.filter(|it| *it > 0),
    })
}
