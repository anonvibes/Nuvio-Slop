//! Area `player_settings`. See engine-rs/PORTING.md before adding code here.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod external_playback;
pub mod external_player_platform;
pub mod playback_helpers;
pub mod playback_settings_bridge;
pub mod player_language_preferences;
pub mod player_live_stats;
pub mod player_settings_repository;
pub mod player_settings_storage;
pub mod player_track_preference_storage;
pub mod player_track_selection;
pub mod subtitle_appearance;
pub mod subtitle_audio_models;
pub mod subtitle_fonts;
pub mod subtitle_repository;
pub mod subtitle_text;

pub use external_playback::{record_external_playback_progress, send_external_playback_event, ExternalPlaybackSample};
pub use external_player_platform::*;
pub(crate) use external_player_platform::choose_file;
pub use playback_helpers::*;
pub use player_language_preferences::*;
pub use player_live_stats::*;
pub use player_settings_repository::*;
pub use player_settings_storage::*;
pub use player_track_preference_storage::*;
pub use player_track_selection::*;
pub use subtitle_appearance::*;
pub use subtitle_audio_models::*;
pub use subtitle_fonts::*;
pub use subtitle_repository::*;
pub use subtitle_text::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub player_settings_repository: PlayerSettingsRepository,
    pub player_settings_storage: PlayerSettingsStorage,
    pub player_track_preference_storage: PlayerTrackPreferenceStorage,
    pub subtitle_repository: SubtitleRepository,
    pub subtitle_forwarder: SubtitleForwarder,
    pub subtitle_cache_provider: SubtitleCacheProvider,
    pub subtitle_fonts: SubtitleFonts,
    pub subtitle_font_resolver: SubtitleFontResolver,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        external_player_platform::attach(&core);
        Self {
            player_settings_repository: PlayerSettingsRepository::new(core.clone()),
            player_settings_storage: PlayerSettingsStorage::new(core.clone()),
            player_track_preference_storage: PlayerTrackPreferenceStorage::new(core.clone()),
            subtitle_repository: SubtitleRepository::new(core.clone()),
            subtitle_forwarder: SubtitleForwarder::new(core.clone()),
            subtitle_cache_provider: SubtitleCacheProvider::new(core.clone()),
            subtitle_fonts: SubtitleFonts::new(core.clone()),
            subtitle_font_resolver: SubtitleFontResolver::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    playback_settings_bridge::register(app, bridge);
}

#[cfg(test)]
mod tests_live_stats;
#[cfg(test)]
mod tests_panel;
#[cfg(test)]
mod tests_selection;
#[cfg(test)]
mod tests_bridge;
