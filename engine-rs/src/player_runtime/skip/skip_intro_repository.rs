//! Port of `features/player/skip/SkipIntroRepository.kt`.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;

use crate::core::Core;
use crate::player_settings::PlayerSettingsUiState;

use super::skip_models::{movie_interval_or_null, AnimeSkipEpisode, AnimeSkipTimestamp, SkipInterval, SubmitIntroRequest};

const NO_ID: &str = "__none__";

type OnFailure = Arc<dyn Fn() + Send + Sync>;

/// Kotlin `object SkipIntroRepository` (`app.player_runtime.skip_intro_repository`).
pub struct SkipIntroRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    cache: Mutex<SkipIntervalCache>,
    anime_skip_show_id_cache: Mutex<HashMap<String, String>>,
}

impl SkipIntroRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, cache: Mutex::new(SkipIntervalCache::new()), anime_skip_show_id_cache: Mutex::new(HashMap::new()) }
    }

    fn settings(&self) -> PlayerSettingsUiState {
        self.core.app().player_settings.player_settings_repository.ui_state.value()
    }

    fn intro_db_configured(&self) -> bool {
        self.core.app().player_runtime.skip_intro_api.intro_db_configured()
    }

    /// Kotlin `cache.getOrLookUp(key) { onFailure -> ... }`, without holding the cache lock across the lookup.
    async fn cached_look_up<F, Fut>(&self, key: &str, look_up: F) -> Vec<SkipInterval>
    where
        F: FnOnce(OnFailure) -> Fut,
        Fut: Future<Output = Vec<SkipInterval>>,
    {
        if let Some(hit) = self.cache.lock().get(key) {
            return hit;
        }
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let result = look_up(Arc::new(move || flag.store(true, Ordering::SeqCst))).await;
        self.cache.lock().remember(key, &result, failed.load(Ordering::SeqCst));
        result
    }

    pub async fn get_movie_skip_intervals(
        &self,
        content_id: Option<&str>,
        video_id: Option<&str>,
        require_skip_intro_enabled: bool,
    ) -> Vec<SkipInterval> {
        if !self.intro_db_configured() || (require_skip_intro_enabled && !self.settings().skip_intro_enabled) {
            return Vec::new();
        }
        let app = self.core.app();
        let imdb_id = resolve_movie_skip_imdb_id(
            content_id,
            video_id,
            |id| {
                let app = app.clone();
                async move { app.metadata.tmdb_service.tmdb_to_imdb(id, "movie").await }
            },
            |source, id| {
                let app = app.clone();
                async move {
                    app.player_runtime.simkl_id_resolver.resolve_ids(&source, &id, None, &|| {}).await.and_then(|ids| ids.imdb)
                }
            },
        )
        .await;
        let Some(imdb_id) = imdb_id else { return Vec::new() };
        let cache_key = format!("movie:{imdb_id}");
        let api_app = app.clone();
        self.cached_look_up(&cache_key, move |on_failure| async move {
            match api_app.player_runtime.skip_intro_api.get_intro_db_movie_segments(&imdb_id).await {
                Some(data) => data.movie_skip_intervals(),
                None => {
                    on_failure();
                    Vec::new()
                }
            }
        })
        .await
    }

    pub async fn get_skip_intervals(
        &self,
        imdb_id: Option<&str>,
        season: i32,
        episode: i32,
        require_skip_intro_enabled: bool,
    ) -> Vec<SkipInterval> {
        let Some(imdb_id) = imdb_id else { return Vec::new() };
        let settings = self.settings();
        if require_skip_intro_enabled && !settings.skip_intro_enabled {
            return Vec::new();
        }
        let anime_skip_client_id = enabled_anime_skip_client_id(&settings);
        let cache_key = skip_cache_key(&format!("{imdb_id}:{season}:{episode}"), &anime_skip_client_id);
        self.cached_look_up(&cache_key, |on_failure| self.look_up_imdb_episode(imdb_id, season, episode, &anime_skip_client_id, on_failure))
            .await
    }

    async fn look_up_imdb_episode(
        &self,
        imdb_id: &str,
        season: i32,
        episode: i32,
        anime_skip_client_id: &str,
        on_failure: OnFailure,
    ) -> Vec<SkipInterval> {
        let app = self.core.app();
        let resolver = &app.player_runtime.simkl_id_resolver;
        let intro_db = async {
            if self.intro_db_configured() {
                self.fetch_from_intro_db(imdb_id, season, episode, &on_failure).await
            } else {
                Vec::new()
            }
        };
        let rest = async {
            // Resolve IMDB -> season-specific MAL/AniList via Simkl full_anime_seasons
            let simkl_ids = resolver.resolve_ids_for_imdb_episode(imdb_id, season, episode, &*on_failure).await;
            let mal_id = simkl_ids.as_ref().and_then(|ids| ids.mal.clone());
            let anilist_id = simkl_ids.as_ref().and_then(|ids| ids.anilist.clone());

            // Remap the TVDB episode number to the anime-entry-local episode number.
            let anime_episode = match &simkl_ids {
                Some(ids) => resolver
                    .get_episode_mapping(ids.simkl_id, &ids.r#type, &*on_failure)
                    .await
                    .into_iter()
                    .find(|it| it.tvdb_season == season && it.tvdb_episode == episode)
                    .map(|it| it.anime_episode)
                    .unwrap_or(episode),
                None => episode,
            };

            let ani_skip = async {
                match &mal_id {
                    Some(mal) => self.fetch_from_ani_skip(mal, anime_episode, &on_failure).await,
                    None => Vec::new(),
                }
            };
            let anime_skip = async {
                match &anilist_id {
                    Some(anilist) => self.fetch_from_anime_skip(anilist, anime_episode, anime_skip_client_id, &on_failure).await,
                    None => Vec::new(),
                }
            };
            tokio::join!(ani_skip, anime_skip)
        };
        let (intro_db, (ani_skip, anime_skip)) = tokio::join!(intro_db, rest);
        merge_by_priority(&[intro_db, ani_skip, anime_skip])
    }

    pub async fn get_skip_intervals_for_mal(
        &self,
        mal_id: &str,
        episode: i32,
        require_skip_intro_enabled: bool,
        imdb_id: Option<&str>,
        imdb_season: Option<i32>,
        imdb_episode: Option<i32>,
    ) -> Vec<SkipInterval> {
        self.get_skip_intervals_for_anime("mal", mal_id, episode, require_skip_intro_enabled, imdb_id, imdb_season, imdb_episode).await
    }

    pub async fn get_skip_intervals_for_kitsu(
        &self,
        kitsu_id: &str,
        episode: i32,
        require_skip_intro_enabled: bool,
        imdb_id: Option<&str>,
        imdb_season: Option<i32>,
        imdb_episode: Option<i32>,
    ) -> Vec<SkipInterval> {
        self.get_skip_intervals_for_anime("kitsu", kitsu_id, episode, require_skip_intro_enabled, imdb_id, imdb_season, imdb_episode)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn get_skip_intervals_for_anime(
        &self,
        source: &str,
        id: &str,
        episode: i32,
        require_skip_intro_enabled: bool,
        imdb_id: Option<&str>,
        imdb_season: Option<i32>,
        imdb_episode: Option<i32>,
    ) -> Vec<SkipInterval> {
        let settings = self.settings();
        if require_skip_intro_enabled && !settings.skip_intro_enabled {
            return Vec::new();
        }
        let anime_skip_client_id = enabled_anime_skip_client_id(&settings);
        let cache_key = skip_cache_key(&format!("{source}:{id}:{episode}"), &anime_skip_client_id);
        self.cached_look_up(&cache_key, |on_failure| {
            self.look_up_anime_episode(source, id, episode, imdb_id, imdb_season, imdb_episode, &anime_skip_client_id, on_failure)
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn look_up_anime_episode(
        &self,
        source: &str,
        id: &str,
        episode: i32,
        imdb_id: Option<&str>,
        imdb_season: Option<i32>,
        imdb_episode: Option<i32>,
        anime_skip_client_id: &str,
        on_failure: OnFailure,
    ) -> Vec<SkipInterval> {
        let app = self.core.app();
        let resolver = &app.player_runtime.simkl_id_resolver;
        let intro_db_configured = self.intro_db_configured();
        // A MAL id can ask AniSkip at once; a Kitsu id has to wait for Simkl to name the MAL id.
        let early_ani_skip = async {
            if source == "mal" {
                Some(self.fetch_from_ani_skip(id, episode, &on_failure).await)
            } else {
                None
            }
        };
        let rest = async {
            let simkl_ids = resolver.resolve_ids(source, id, None, &*on_failure).await;
            let resolved_imdb_id: Option<String> = imdb_id.map(str::to_string).or_else(|| simkl_ids.as_ref().and_then(|s| s.imdb.clone()));

            let late_ani_skip = async {
                if source == "mal" {
                    return Vec::new();
                }
                match simkl_ids.as_ref().and_then(|s| s.mal.clone()) {
                    Some(mal) => self.fetch_from_ani_skip(&mal, episode, &on_failure).await,
                    None => Vec::new(),
                }
            };

            let intro_db = async {
                let mut intro_db = Vec::new();
                if let (Some(resolved_imdb), true) = (&resolved_imdb_id, intro_db_configured) {
                    let tvdb = if imdb_season.is_none() && simkl_ids.is_some() {
                        resolver.resolve_episode_tvdb(source, id, episode, &*on_failure).await
                    } else {
                        None
                    };
                    let intro_db_season = imdb_season.or(tvdb.map(|t| t.0));
                    if let Some(intro_db_season) = intro_db_season {
                        let intro_db_episode = imdb_episode.or(tvdb.map(|t| t.1)).unwrap_or(episode);
                        intro_db = self.fetch_from_intro_db(resolved_imdb, intro_db_season, intro_db_episode, &on_failure).await;
                    }
                }
                intro_db
            };

            // Anime-Skip only needs the AniList id, so it must not depend on the IntroDB episode mapping.
            let anilist_id = simkl_ids.as_ref().and_then(|s| s.anilist.clone());
            let anime_skip = async {
                match &anilist_id {
                    Some(anilist) => self.fetch_from_anime_skip(anilist, episode, anime_skip_client_id, &on_failure).await,
                    None => Vec::new(),
                }
            };
            tokio::join!(late_ani_skip, intro_db, anime_skip)
        };
        let (early, (late, intro_db, anime_skip)) = tokio::join!(early_ani_skip, rest);
        let ani_skip = early.unwrap_or(late);
        merge_by_priority(&[intro_db, ani_skip, anime_skip])
    }

    async fn fetch_from_intro_db(&self, imdb_id: &str, season: i32, episode: i32, on_failure: &OnFailure) -> Vec<SkipInterval> {
        let app = self.core.app();
        let Some(data) = app.player_runtime.skip_intro_api.get_intro_db_segments(imdb_id, season, episode).await else {
            on_failure();
            return Vec::new();
        };
        [
            movie_interval_or_null(data.intro.as_ref(), "intro"),
            movie_interval_or_null(data.recap.as_ref(), "recap"),
            movie_interval_or_null(data.outro.as_ref(), "outro"),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    async fn fetch_from_ani_skip(&self, mal_id: &str, episode: i32, on_failure: &OnFailure) -> Vec<SkipInterval> {
        let app = self.core.app();
        let Some(data) = app.player_runtime.skip_intro_api.get_ani_skip_times(mal_id, episode).await else {
            on_failure();
            return Vec::new();
        };
        if !data.found {
            return Vec::new();
        }
        data.results
            .unwrap_or_default()
            .into_iter()
            .map(|result| SkipInterval {
                start_time: result.interval.start_time,
                end_time: result.interval.end_time,
                r#type: result.skip_type,
                provider: "aniskip".to_string(),
            })
            .collect()
    }

    async fn fetch_from_anime_skip(&self, anilist_id: &str, episode: i32, client_id: &str, on_failure: &OnFailure) -> Vec<SkipInterval> {
        if client_id.trim().is_empty() {
            return Vec::new();
        }
        let app = self.core.app();
        let show_ids = self.resolve_anime_skip_show_ids(anilist_id, client_id, on_failure).await;
        for show_id in show_ids {
            let query = format!("{{ findEpisodesByShowId(showId: \"{show_id}\") {{ number baseDuration timestamps {{ at type {{ name }} }} }} }}");
            let episodes = app
                .player_runtime
                .skip_intro_api
                .query_anime_skip(client_id, &query)
                .await
                .and_then(|r| r.data)
                .and_then(|d| d.find_episodes_by_show_id);
            let Some(episodes) = episodes else {
                on_failure();
                continue;
            };
            let matching: Vec<AnimeSkipEpisode> =
                episodes.into_iter().filter(|ep| ep.number.as_deref().and_then(|n| n.parse::<i32>().ok()) == Some(episode)).collect();
            let result = best_anime_skip_intervals(&matching);
            if !result.is_empty() {
                return result;
            }
        }
        Vec::new()
    }

    async fn resolve_anime_skip_show_ids(&self, anilist_id: &str, client_id: &str, on_failure: &OnFailure) -> Vec<String> {
        if let Some(cached) = self.anime_skip_show_id_cache.lock().get(anilist_id).cloned() {
            return if cached == NO_ID { Vec::new() } else { vec![cached] };
        }
        let app = self.core.app();
        let query = format!("{{ findShowsByExternalId(service: ANILIST, serviceId: \"{anilist_id}\") {{ id }} }}");
        // None when the request failed: that says nothing about the show, so it is not remembered.
        let shows = app
            .player_runtime
            .skip_intro_api
            .query_anime_skip(client_id, &query)
            .await
            .and_then(|r| r.data)
            .and_then(|d| d.find_shows_by_external_id);
        if shows.is_none() {
            on_failure();
        }
        let show_ids: Vec<String> = shows.as_ref().map(|s| s.iter().map(|it| it.id.clone()).collect()).unwrap_or_default();
        if show_ids.len() == 1 {
            self.anime_skip_show_id_cache.lock().insert(anilist_id.to_string(), show_ids[0].clone());
        } else if shows.as_ref().map(|s| s.is_empty()).unwrap_or(false) {
            self.anime_skip_show_id_cache.lock().insert(anilist_id.to_string(), NO_ID.to_string());
        }
        show_ids
    }

    pub async fn submit_intro(
        &self,
        imdb_id: &str,
        season: i32,
        episode: i32,
        start_sec: f64,
        end_sec: f64,
        segment_type: &str,
    ) -> bool {
        let settings = self.settings();
        let api_key = settings.intro_db_api_key.trim().to_string();
        if !settings.intro_submit_enabled || api_key.is_empty() {
            return false;
        }
        let request = SubmitIntroRequest {
            imdb_id: imdb_id.to_string(),
            season,
            episode,
            start_sec,
            end_sec,
            start_ms: (start_sec * 1000.0) as i64,
            end_ms: (end_sec * 1000.0) as i64,
            segment_type: segment_type.to_string(),
        };
        self.core.app().player_runtime.skip_intro_api.submit_intro(&api_key, &request).await
    }

    pub async fn verify_intro_db_api_key(&self, api_key: &str) -> bool {
        self.core.app().player_runtime.skip_intro_api.verify_intro_db_api_key(api_key).await
    }
}

fn merge_by_priority(provider_results: &[Vec<SkipInterval>]) -> Vec<SkipInterval> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut chosen = Vec::new();
    for result in provider_results {
        for interval in result {
            let Some(category) = segment_category(&interval.r#type) else { continue };
            if seen.insert(category) {
                chosen.push(interval.clone());
            }
        }
    }
    chosen
}

/// The Anime-Skip client id to ask with, or blank when Anime-Skip is off.
fn enabled_anime_skip_client_id(settings: &PlayerSettingsUiState) -> String {
    if settings.anime_skip_enabled {
        settings.anime_skip_client_id.trim().to_string()
    } else {
        String::new()
    }
}

/// Providers that can be switched on and off are part of the key, so a change asks again.
pub fn skip_cache_key(episode_key: &str, anime_skip_client_id: &str) -> String {
    format!("{episode_key}|{anime_skip_client_id}")
}

/// Kotlin `internal class SkipIntervalCache`: remembers only successful, non-empty lookups.
#[derive(Default)]
pub struct SkipIntervalCache {
    entries: HashMap<String, Vec<SkipInterval>>,
}

impl SkipIntervalCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn get(&self, key: &str) -> Option<Vec<SkipInterval>> {
        self.entries.get(key).cloned()
    }

    pub(crate) fn remember(&mut self, key: &str, result: &[SkipInterval], failed: bool) {
        if !failed && !result.is_empty() {
            self.entries.insert(key.to_string(), result.to_vec());
        }
    }

    /// `look_up` gets an `on_failure` callback it calls when the provider could not answer.
    pub async fn get_or_look_up<F, Fut>(&mut self, key: &str, look_up: F) -> Vec<SkipInterval>
    where
        F: FnOnce(Arc<dyn Fn() + Send + Sync>) -> Fut,
        Fut: Future<Output = Vec<SkipInterval>>,
    {
        if let Some(hit) = self.get(key) {
            return hit;
        }
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let result = look_up(Arc::new(move || flag.store(true, Ordering::SeqCst))).await;
        self.remember(key, &result, failed.load(Ordering::SeqCst));
        result
    }
}

static IMDB_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^tt[0-9]+$").expect("regex"));

/// Kotlin `resolveMovieSkipImdbId(contentId, videoId, resolveTmdb, resolveAnime)`.
pub async fn resolve_movie_skip_imdb_id<T, TFut, A, AFut>(
    content_id: Option<&str>,
    video_id: Option<&str>,
    resolve_tmdb: T,
    resolve_anime: A,
) -> Option<String>
where
    T: Fn(i32) -> TFut,
    TFut: Future<Output = Option<String>>,
    A: Fn(String, String) -> AFut,
    AFut: Future<Output = Option<String>>,
{
    let mut ids: Vec<String> = Vec::new();
    for id in [content_id, video_id].into_iter().flatten() {
        let trimmed = id.trim().to_string();
        if !ids.contains(&trimmed) {
            ids.push(trimmed);
        }
    }
    if let Some(found) = ids
        .iter()
        .map(|it| it.split(':').next().unwrap_or("").to_string())
        .find(|it| IMDB_PATTERN.is_match(it))
    {
        return Some(found);
    }
    for id in &ids {
        let parts: Vec<&str> = id.split(':').collect();
        let Some(value) = parts.get(1).filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit())) else { continue };
        let prefix = parts[0].to_lowercase();
        let resolved = match prefix.as_str() {
            "tmdb" => match value.parse::<i32>().ok().filter(|it| *it > 0) {
                Some(tmdb) => resolve_tmdb(tmdb).await,
                None => None,
            },
            "mal" | "kitsu" => resolve_anime(prefix.clone(), value.to_string()).await,
            _ => None,
        };
        if let Some(found) = resolved.map(|s| s.trim().to_string()).filter(|s| IMDB_PATTERN.is_match(s)) {
            return Some(found);
        }
    }
    None
}

/// Kotlin `List<AnimeSkipEpisode>.bestAnimeSkipIntervals()`: the entry covering the most segment
/// categories, then the most segments; on a tie the earlier entry wins.
pub fn best_anime_skip_intervals(episodes: &[AnimeSkipEpisode]) -> Vec<SkipInterval> {
    let score = |intervals: &Vec<SkipInterval>| {
        let categories: HashSet<String> = intervals.iter().filter_map(|it| segment_category(&it.r#type)).collect();
        (categories.len(), intervals.len())
    };
    let mut best: Option<(Vec<SkipInterval>, (usize, usize))> = None;
    for episode in episodes {
        let intervals = to_anime_skip_intervals(episode.timestamps.as_deref().unwrap_or(&[]), episode.base_duration);
        if intervals.is_empty() {
            continue;
        }
        let s = score(&intervals);
        match &best {
            Some((_, best_score)) if *best_score >= s => {}
            _ => best = Some((intervals, s)),
        }
    }
    best.map(|(intervals, _)| intervals).unwrap_or_default()
}

/// Kotlin `List<AnimeSkipTimestamp>.toAnimeSkipIntervals(baseDuration)`: each timestamp ends where the next
/// begins; only an ending in the second half (when the duration is known) may run open-ended.
pub fn to_anime_skip_intervals(timestamps: &[AnimeSkipTimestamp], base_duration: Option<f64>) -> Vec<SkipInterval> {
    let mut sorted: Vec<&AnimeSkipTimestamp> = timestamps.iter().collect();
    sorted.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut out = Vec::new();
    for (i, ts) in sorted.iter().enumerate() {
        let r#type = match ts.r#type.name.to_lowercase().as_str() {
            "intro" | "new intro" => "op",
            "credits" | "new credits" => "ed",
            "mixed intro" => "mixed-op",
            "mixed credits" => "mixed-ed",
            "recap" => "recap",
            _ => continue,
        };
        let end_time = match sorted.get(i + 1) {
            Some(next) => {
                if next.at > ts.at {
                    next.at
                } else {
                    continue;
                }
            }
            None => {
                if segment_category(r#type).as_deref() == Some("ending") && base_duration.map(|d| ts.at >= d / 2.0).unwrap_or(true) {
                    f64::MAX
                } else {
                    continue;
                }
            }
        };
        out.push(SkipInterval { start_time: ts.at, end_time, r#type: r#type.to_string(), provider: "animeskip".to_string() });
    }
    out
}

pub fn segment_category(r#type: &str) -> Option<String> {
    match r#type.to_lowercase().as_str() {
        "intro" | "op" | "mixed-op" => Some("opening".to_string()),
        "outro" | "ed" | "mixed-ed" | "credits" | "ending" => Some("ending".to_string()),
        "recap" => Some("recap".to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    //! SkipIntervalCacheTest.kt and AnimeSkipIntervalsTest.kt
    use super::*;
    use crate::player_runtime::skip::AnimeSkipTimestampType;

    fn interval(start_time: f64, end_time: f64, r#type: &str, provider: &str) -> SkipInterval {
        SkipInterval { start_time, end_time, r#type: r#type.to_string(), provider: provider.to_string() }
    }

    /// Asks twice for the same key and counts how often the providers were asked.
    async fn look_ups(result: Vec<SkipInterval>, fails: bool) -> i32 {
        let mut cache = SkipIntervalCache::new();
        let mut count = 0;
        for _ in 0..2 {
            let answer = result.clone();
            let found = cache
                .get_or_look_up("key", |on_failure| {
                    count += 1;
                    async move {
                        if fails {
                            on_failure();
                        }
                        answer
                    }
                })
                .await;
            assert_eq!(found, result);
        }
        count
    }

    #[tokio::test]
    async fn only_a_complete_answer_is_remembered() {
        let outro = vec![interval(1300.0, 1390.0, "ed", "aniskip")];
        assert_eq!(look_ups(outro.clone(), false).await, 1);
        assert_eq!(look_ups(outro, true).await, 2);
        assert_eq!(look_ups(Vec::new(), false).await, 2);
    }

    #[test]
    fn switching_anime_skip_on_changes_the_key() {
        assert_ne!(skip_cache_key("tt1:1:1", ""), skip_cache_key("tt1:1:1", "client"));
    }

    fn ts(at: f64, name: &str) -> AnimeSkipTimestamp {
        AnimeSkipTimestamp { at, r#type: AnimeSkipTimestampType { name: name.to_string() } }
    }

    fn anime(start_time: f64, end_time: f64, r#type: &str) -> SkipInterval {
        interval(start_time, end_time, r#type, "animeskip")
    }

    #[test]
    fn a_lone_opening_or_recap_without_an_end_is_dropped() {
        assert!(to_anime_skip_intervals(&[ts(22.0, "Intro")], Some(1430.0)).is_empty());
        assert!(to_anime_skip_intervals(&[ts(0.0, "Recap")], Some(1430.0)).is_empty());
    }

    #[test]
    fn trailing_credits_run_to_the_end_only_late_in_the_episode() {
        let full = to_anime_skip_intervals(&[ts(0.0, "Intro"), ts(90.0, "Canon"), ts(1300.0, "Credits")], Some(1430.0));
        assert_eq!(full, vec![anime(0.0, 90.0, "op"), anime(1300.0, f64::MAX, "ed")]);
        assert_eq!(
            to_anime_skip_intervals(&[ts(1300.0, "Mixed Credits")], Some(1430.0)),
            vec![anime(1300.0, f64::MAX, "mixed-ed")]
        );
        assert!(to_anime_skip_intervals(&[ts(22.0, "Credits")], Some(1430.0)).is_empty());
        assert_eq!(to_anime_skip_intervals(&[ts(1300.0, "Credits")], None), vec![anime(1300.0, f64::MAX, "ed")]);
    }

    #[test]
    fn segments_end_where_the_next_marker_starts() {
        let markers = [ts(1300.0, "Credits"), ts(90.0, "Canon"), ts(1390.0, "Preview"), ts(0.0, "Recap"), ts(30.0, "New Intro")];
        assert_eq!(
            to_anime_skip_intervals(&markers, Some(1430.0)),
            vec![anime(0.0, 30.0, "recap"), anime(30.0, 90.0, "op"), anime(1300.0, 1390.0, "ed")]
        );
        let duplicated = [ts(10.0, "Intro"), ts(10.0, "Canon"), ts(100.0, "Credits"), ts(200.0, "Canon")];
        assert_eq!(to_anime_skip_intervals(&duplicated, Some(1430.0)), vec![anime(100.0, 200.0, "ed")]);
    }

    fn episode(timestamps: &[AnimeSkipTimestamp]) -> AnimeSkipEpisode {
        AnimeSkipEpisode { number: Some("1042".to_string()), base_duration: Some(1430.0), timestamps: Some(timestamps.to_vec()) }
    }

    #[test]
    fn the_entry_covering_the_most_categories_wins() {
        let best = best_anime_skip_intervals(&[
            episode(&[ts(974.0, "Intro")]),
            episode(&[ts(13.0, "Intro"), ts(130.0, "Canon")]),
            episode(&[
                ts(0.0, "Intro"),
                ts(130.0, "Recap"),
                ts(300.0, "Canon"),
                ts(1300.0, "Credits"),
                ts(1395.0, "Preview"),
            ]),
        ]);
        let types: Vec<&str> = best.iter().map(|it| it.r#type.as_str()).collect();
        assert_eq!(types, vec!["op", "recap", "ed"]);
    }

    #[test]
    fn more_segments_break_a_tie_and_the_earlier_entry_wins_a_full_tie() {
        let two = episode(&[ts(0.0, "Intro"), ts(30.0, "Canon"), ts(600.0, "Mixed Intro"), ts(650.0, "Canon")]);
        let one = episode(&[ts(10.0, "Intro"), ts(100.0, "Canon")]);
        let other = episode(&[ts(20.0, "Intro"), ts(110.0, "Canon")]);
        assert_eq!(best_anime_skip_intervals(&[one.clone(), two]).len(), 2);
        let best = best_anime_skip_intervals(&[one, other]);
        assert_eq!(best.len(), 1);
        assert_eq!(best[0].start_time, 10.0);
    }

    #[test]
    fn no_usable_entry_gives_no_segments() {
        assert!(best_anime_skip_intervals(&[episode(&[ts(22.0, "Intro")]), episode(&[])]).is_empty());
    }
}
