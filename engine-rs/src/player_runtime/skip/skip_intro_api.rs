//! Port of `features/player/skip/SkipIntroApi.kt` (IntroDB, AniSkip, Anime-Skip HTTP calls).

use std::sync::Arc;

use serde_json::json;

use crate::core::http::HttpError;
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

/// Kotlin `httpGetText(url)`: GET with `Accept: application/json`, non-2xx is an error.
async fn http_get_text(core: &Core, url: &str) -> Result<String, HttpError> {
    core.http.get_text(url, &[("Accept", "application/json")]).await
}

impl SkipIntroApi {
    pub fn new(core: Arc<Core>) -> Self {
        // intro_db_url: Kotlin IntroDbConfig.URL (local.properties INTRODB_API_URL, compiled in). The Rust build
        // does not compile that key in, so IntroDB stays unconfigured (every IntroDB call answers "nothing").
        Self { core, intro_db_url: String::new(), aniskip_base: ANISKIP_BASE.to_string(), anime_skip_url: ANIMESKIP_BASE.to_string() }
    }

    fn intro_db_base(&self) -> String {
        self.intro_db_url.trim_end_matches('/').to_string()
    }

    /// Kotlin `IntroDbConfig.URL.isNotBlank()`.
    pub fn intro_db_configured(&self) -> bool {
        !self.intro_db_url.trim().is_empty()
    }

    // --- IntroDb ---

    pub async fn get_intro_db_movie_segments(&self, imdb_id: &str) -> Option<IntroDbSegmentsResponse> {
        let base_url = self.intro_db_base();
        if base_url.trim().is_empty() {
            return None;
        }
        let text = http_get_text(&self.core, &intro_db_movie_segments_url(&base_url, imdb_id)).await.ok()?;
        serde_json::from_str::<IntroDbSegmentsResponse>(&text).ok()
    }

    pub async fn get_intro_db_segments(&self, imdb_id: &str, season: i32, episode: i32) -> Option<IntroDbSegmentsResponse> {
        let base_url = self.intro_db_base();
        if base_url.trim().is_empty() {
            return None;
        }
        let url = format!("{base_url}/segments?imdb_id={imdb_id}&season={season}&episode={episode}");
        match http_get_text(&self.core, &url).await {
            Ok(text) => serde_json::from_str::<IntroDbSegmentsResponse>(&text).ok(),
            Err(HttpError::Status { status: 404, .. }) => Some(IntroDbSegmentsResponse::default()),
            Err(_) => None,
        }
    }

    async fn post_raw(&self, url: &str, api_key: &str, body: String) -> Option<u16> {
        let request = self
            .core
            .http
            .raw_following()
            .post(url)
            .header("X-API-Key", api_key)
            .header("Content-Type", "application/json")
            .body(body);
        self.core.http.send(request).await.ok().map(|r| r.status)
    }

    pub async fn submit_intro(&self, api_key: &str, request: &SubmitIntroRequest) -> bool {
        let base_url = self.intro_db_base();
        if base_url.trim().is_empty() || api_key.trim().is_empty() {
            return false;
        }
        let url = format!("{base_url}/submit");
        let Ok(body) = serde_json::to_string(request) else { return false };
        matches!(self.post_raw(&url, api_key, body).await, Some(200) | Some(201))
    }

    pub async fn verify_intro_db_api_key(&self, api_key: &str) -> bool {
        let base_url = self.intro_db_base();
        if base_url.trim().is_empty() || api_key.trim().is_empty() {
            return false;
        }
        let url = format!("{base_url}/submit");
        // 400 means Auth passed but payload was empty/invalid -> Key is Valid
        matches!(self.post_raw(&url, api_key, "{}".to_string()).await, Some(200) | Some(201) | Some(400))
    }

    // --- AniSkip ---

    pub async fn get_ani_skip_times(&self, mal_id: &str, episode: i32) -> Option<AniSkipResponse> {
        let types = "types=op&types=ed&types=recap&types=mixed-op&types=mixed-ed";
        let url = format!("{}skip-times/{mal_id}/{episode}?{types}&episodeLength=0", self.aniskip_base);
        match http_get_text(&self.core, &url).await {
            Ok(text) => serde_json::from_str::<AniSkipResponse>(&text).ok(),
            // AniSkip answers 404 when it has no times for the episode.
            Err(HttpError::Status { status: 404, .. }) => Some(AniSkipResponse { found: false, results: None }),
            Err(_) => None,
        }
    }

    // --- Anime-Skip GraphQL ---

    pub async fn query_anime_skip(&self, client_id: &str, graphql_query: &str) -> Option<AnimeSkipGraphqlResponse> {
        let body = json!({ "query": graphql_query });
        // post_json already sets Content-Type: application/json.
        let headers = [("Accept", "application/json"), ("X-Client-ID", client_id)];
        let url = format!("{}graphql", self.anime_skip_url);
        let response = self.core.http.post_json(&url, &headers, &body).await.ok()?;
        if !response.is_success() {
            return None;
        }
        serde_json::from_str::<AnimeSkipGraphqlResponse>(&response.text()).ok()
    }
}

pub fn intro_db_movie_segments_url(base_url: &str, imdb_id: &str) -> String {
    format!("{}/segments?imdb_id={imdb_id}&is_movie=true", base_url.trim_end_matches('/'))
}
