//! Port of `features/player/skip/SkipIntroRepository.kt`.

use std::future::Future;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::Core;

use super::skip_models::{AnimeSkipEpisode, AnimeSkipTimestamp, SkipInterval};

/// Kotlin `object SkipIntroRepository` (`app.player_runtime.skip_intro_repository`).
pub struct SkipIntroRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    #[allow(dead_code)]
    cache: Mutex<SkipIntervalCache>,
}

impl SkipIntroRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, cache: Mutex::new(SkipIntervalCache::new()) }
    }

    pub async fn get_movie_skip_intervals(
        &self,
        content_id: Option<&str>,
        video_id: Option<&str>,
        require_skip_intro_enabled: bool,
    ) -> Vec<SkipInterval> {
        let _ = (content_id, video_id, require_skip_intro_enabled);
        todo!()
    }

    pub async fn get_skip_intervals(
        &self,
        imdb_id: Option<&str>,
        season: i32,
        episode: i32,
        require_skip_intro_enabled: bool,
    ) -> Vec<SkipInterval> {
        let _ = (imdb_id, season, episode, require_skip_intro_enabled);
        todo!()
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
        let _ = (mal_id, episode, require_skip_intro_enabled, imdb_id, imdb_season, imdb_episode);
        todo!()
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
        let _ = (kitsu_id, episode, require_skip_intro_enabled, imdb_id, imdb_season, imdb_episode);
        todo!()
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
        let _ = (imdb_id, season, episode, start_sec, end_sec, segment_type);
        todo!()
    }

    pub async fn verify_intro_db_api_key(&self, api_key: &str) -> bool {
        let _ = api_key;
        todo!()
    }
}

pub fn skip_cache_key(episode_key: &str, anime_skip_client_id: &str) -> String {
    let _ = (episode_key, anime_skip_client_id);
    todo!()
}

/// Kotlin `internal class SkipIntervalCache`: remembers only successful, non-empty lookups.
#[derive(Default)]
pub struct SkipIntervalCache {
    #[allow(dead_code)]
    entries: std::collections::HashMap<String, Vec<SkipInterval>>,
}

impl SkipIntervalCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// `look_up` gets an `on_failure` callback it calls when the provider could not answer.
    pub async fn get_or_look_up<F, Fut>(&mut self, key: &str, look_up: F) -> Vec<SkipInterval>
    where
        F: FnOnce(Arc<dyn Fn() + Send + Sync>) -> Fut,
        Fut: Future<Output = Vec<SkipInterval>>,
    {
        let _ = (key, look_up);
        todo!()
    }
}

/// Kotlin `List<AnimeSkipEpisode>.bestAnimeSkipIntervals()`.
pub fn best_anime_skip_intervals(episodes: &[AnimeSkipEpisode]) -> Vec<SkipInterval> {
    let _ = episodes;
    todo!()
}

/// Kotlin `List<AnimeSkipTimestamp>.toAnimeSkipIntervals(baseDuration)`.
pub fn to_anime_skip_intervals(timestamps: &[AnimeSkipTimestamp], base_duration: Option<f64>) -> Vec<SkipInterval> {
    let _ = (timestamps, base_duration);
    todo!()
}

pub fn segment_category(r#type: &str) -> Option<String> {
    let _ = r#type;
    todo!()
}
