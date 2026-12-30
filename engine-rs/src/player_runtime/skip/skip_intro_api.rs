//! Port of `features/player/skip/SkipIntroApi.kt` (IntroDB, AniSkip, Anime-Skip HTTP calls).

use std::sync::Arc;

use crate::core::Core;

use super::skip_models::{AniSkipResponse, AnimeSkipGraphqlResponse, IntroDbSegmentsResponse, SubmitIntroRequest};

pub const ANISKIP_BASE: &str = "https://api.aniskip.com/v2/";
pub const ANIMESKIP_BASE: &str = "https://api.anime-skip.com/";

pub struct SkipIntroApi {
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Base URLs are fields so tests can point them at a FakeServer.
    pub intro_db_url: String,
    pub aniskip_base: String,
    pub anime_skip_url: String,
}

impl SkipIntroApi {
    pub fn new(core: Arc<Core>) -> Self {
        // intro_db_url: Kotlin IntroDbConfig.URL (build config); empty = IntroDB not configured.
        Self { core, intro_db_url: String::new(), aniskip_base: ANISKIP_BASE.to_string(), anime_skip_url: ANIMESKIP_BASE.to_string() }
    }

    pub async fn get_intro_db_movie_segments(&self, imdb_id: &str) -> Option<IntroDbSegmentsResponse> {
        let _ = imdb_id;
        todo!()
    }

    pub async fn get_intro_db_segments(&self, imdb_id: &str, season: i32, episode: i32) -> Option<IntroDbSegmentsResponse> {
        let _ = (imdb_id, season, episode);
        todo!()
    }

    pub async fn submit_intro(&self, api_key: &str, request: &SubmitIntroRequest) -> bool {
        let _ = (api_key, request);
        todo!()
    }

    pub async fn verify_intro_db_api_key(&self, api_key: &str) -> bool {
        let _ = api_key;
        todo!()
    }

    pub async fn get_ani_skip_times(&self, mal_id: &str, episode: i32) -> Option<AniSkipResponse> {
        let _ = (mal_id, episode);
        todo!()
    }

    pub async fn query_anime_skip(&self, client_id: &str, graphql_query: &str) -> Option<AnimeSkipGraphqlResponse> {
        let _ = (client_id, graphql_query);
        todo!()
    }
}
