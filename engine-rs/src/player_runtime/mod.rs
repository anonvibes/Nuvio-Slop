//! Area `player_runtime`: Kotlin packages `features/player` (runtime parts) and `features/player/skip`.
//! See engine-rs/PORTING.md before adding code here.
//!
//! Compose-only Kotlin files in this area's list (PlayerScreen*, overlays, gesture/layout/badges/panels,
//! PlatformExoPlayback) have no engine logic to port beyond the pure helpers exposed here; the playback
//! runtime (source fallback, auto-sync adapter, party controls, still-watching, next-episode auto play,
//! stream-info polling) is filled in during stage 2.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod chapter_skip_intervals;
pub mod parental_guide_repository;
pub mod playback_match_text;
pub mod player_chapters;
pub mod player_loading_status;
pub mod player_models;
pub mod player_still_watching;
pub mod player_streams_repository;
pub mod session;
pub mod session_addon_subtitles;
pub mod session_controls;
pub mod session_engine;
pub mod session_episodes;
pub mod session_events;
pub mod session_extras;
pub mod session_fallback;
pub mod session_host;
pub mod session_info;
pub mod session_next_episode;
pub mod session_party;
pub mod session_presence;
pub mod session_skip;
pub mod session_sleep;
pub mod session_sources;
pub mod session_state;
pub mod session_still_watching;
pub mod session_style;
pub mod session_switch;
pub mod session_tracks;
pub mod skip;
pub mod sleep_timer;

pub use chapter_skip_intervals::*;
pub use parental_guide_repository::*;
pub use playback_match_text::*;
pub use player_chapters::*;
pub use player_loading_status::*;
pub use player_models::*;
pub use player_still_watching::*;
pub use player_streams_repository::*;
pub use skip::player_next_episode_rules;
pub use skip::*;
pub use sleep_timer::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub skip_intro_api: SkipIntroApi,
    pub skip_intro_repository: SkipIntroRepository,
    pub simkl_id_resolver: SimklIdResolver,
    pub parental_guide_repository: ParentalGuideRepository,
    pub player_streams_repository: PlayerStreamsRepository,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            skip_intro_api: SkipIntroApi::new(core.clone()),
            skip_intro_repository: SkipIntroRepository::new(core.clone()),
            simkl_id_resolver: SimklIdResolver::new(core.clone()),
            parental_guide_repository: ParentalGuideRepository::new(core.clone()),
            player_streams_repository: PlayerStreamsRepository::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Register this area's bridge methods and topic snapshots here and spawn its observers.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    session_host::register(app, bridge);
}
