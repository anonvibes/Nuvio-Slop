use std::sync::Arc;

use crate::core::Core;

/// Kotlin `object SimklAnimeWatchedFallback`; `app.tracking.simkl_anime_watched_fallback`.
pub struct SimklAnimeWatchedFallback {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl SimklAnimeWatchedFallback {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn is_watched(&self, _video_id: &str, _episode: i32) -> bool { todo!() }
}
