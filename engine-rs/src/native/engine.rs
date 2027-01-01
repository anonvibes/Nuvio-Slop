//! Kotlin `interface PlayerEngineController` (features/player/PlayerEngine.kt): what the playback screen
//! and auto sync call on the player. The desktop implementation wraps a `PlayerSession`; auto sync wraps
//! another controller (`AutoSyncMpvCoordinator::wrap_auto_sync`). Only the calls used here are kept: tracks,
//! subtitles and media info. Play, pause, seek and volume go straight to `PlayerSession`.

use async_trait::async_trait;

use crate::player_settings::{AudioTrack, PlayerLiveStats, PlayerMediaInfo, SubtitleStyleState, SubtitleTrack};

#[async_trait]
pub trait PlayerEngineController: Send + Sync {
    fn get_audio_tracks(&self) -> Vec<AudioTrack>;
    fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack>;
    fn apply_audio_language_preferences(&self, languages: &[String]);
    fn select_audio_track(&self, index: i32);
    fn select_subtitle_track(&self, index: i32);
    fn set_subtitle_uri(&self, url: &str);
    fn clear_external_subtitle_and_select(&self, track_index: i32);
    fn apply_subtitle_style(&self, _style: &SubtitleStyleState) {}
    fn set_subtitle_visible(&self, _visible: bool) {}
    fn set_subtitle_delay_ms(&self, _delay_ms: i32) {}
    fn supports_ass_style_customization(&self) -> bool {
        false
    }
    fn renders_ass_natively(&self) -> bool {
        false
    }
    async fn get_media_info(&self) -> PlayerMediaInfo {
        PlayerMediaInfo::default()
    }
    /// Live values for the Stream info panel; None means "nothing new right now".
    async fn get_live_stats(&self) -> Option<PlayerLiveStats> {
        None
    }
}
