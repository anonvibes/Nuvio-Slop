//! Port of `features/player/skip/SimklIdResolver.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::Core;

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

/// Kotlin `object SimklIdResolver` (`app.player_runtime.simkl_id_resolver`).
/// `on_failure` is called when Simkl could not answer (not on 404).
pub struct SimklIdResolver {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub base_url: String,
    #[allow(dead_code)]
    ids_cache: Mutex<HashMap<String, Option<ResolvedIds>>>,
    #[allow(dead_code)]
    episode_cache: Mutex<HashMap<i64, Vec<EpisodeMapping>>>,
    #[allow(dead_code)]
    anime_season_cache: Mutex<HashMap<String, Vec<AnimeSeasonEntry>>>,
}

impl SimklIdResolver {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            base_url: "https://api.simkl.com".to_string(),
            ids_cache: Mutex::new(HashMap::new()),
            episode_cache: Mutex::new(HashMap::new()),
            anime_season_cache: Mutex::new(HashMap::new()),
        }
    }

    pub async fn resolve_ids(
        &self,
        source: &str,
        id: &str,
        content_type_hint: Option<&str>,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<ResolvedIds> {
        let _ = (source, id, content_type_hint, on_failure);
        todo!()
    }

    pub async fn get_episode_mapping(&self, simkl_id: i64, r#type: &str, on_failure: &(dyn Fn() + Send + Sync)) -> Vec<EpisodeMapping> {
        let _ = (simkl_id, r#type, on_failure);
        todo!()
    }

    pub async fn resolve_episode_tvdb(
        &self,
        source: &str,
        id: &str,
        episode: i32,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<(i32, i32)> {
        let _ = (source, id, episode, on_failure);
        todo!()
    }

    pub async fn resolve_ids_for_imdb_episode(
        &self,
        imdb_id: &str,
        season: i32,
        episode: i32,
        on_failure: &(dyn Fn() + Send + Sync),
    ) -> Option<ResolvedIds> {
        let _ = (imdb_id, season, episode, on_failure);
        todo!()
    }
}
