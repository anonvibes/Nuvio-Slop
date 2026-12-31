//! Kotlin `interface PlayerEngineController` (features/player/PlayerEngine.kt): what the playback screen
//! and auto sync call on the player. The desktop implementation wraps a `PlayerSession`; auto sync wraps
//! another controller (`AutoSyncMpvCoordinator::wrap_auto_sync`). Kotlin default bodies are kept as default methods.
//! Android-only `playbackEngine` is dropped.

use async_trait::async_trait;

use crate::player_runtime::PlayerChapter;
use crate::player_settings::{AudioTrack, NightMode, PlayerLiveStats, PlayerMediaInfo, SubtitleStyleState, SubtitleTrack};

#[async_trait]
pub trait PlayerEngineController: Send + Sync {
    fn play(&self);
    fn pause(&self);
    fn seek_to(&self, position_ms: i64);
    fn try_seek_to(&self, position_ms: i64) -> bool {
        self.seek_to(position_ms);
        true
    }
    fn seek_by(&self, offset_ms: i64);
    fn retry(&self);
    fn set_playback_speed(&self, speed: f32);
    /// Adjusts output volume by `delta_fraction` on a 0..1 scale; true when the platform applied it.
    fn adjust_volume_by(&self, _delta_fraction: f32) -> bool {
        false
    }
    /// Plays the listener's volume scaled by `fraction` without remembering it (sleep-timer fade).
    fn set_volume_fade(&self, _fraction: f32) {}
    fn get_audio_tracks(&self) -> Vec<AudioTrack>;
    fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack>;
    fn apply_audio_language_preferences(&self, languages: &[String]);
    fn select_audio_track(&self, index: i32);
    fn select_subtitle_track(&self, index: i32);
    fn set_subtitle_uri(&self, url: &str);
    fn clear_external_subtitle(&self);
    fn clear_external_subtitle_and_select(&self, track_index: i32);
    /// Kotlin default `use_libass = false`.
    fn apply_subtitle_style(&self, _style: &SubtitleStyleState, _use_libass: bool) {}
    fn set_subtitle_visible(&self, _visible: bool) {}
    fn set_subtitle_delay_ms(&self, _delay_ms: i32) {}
    fn supports_ass_style_customization(&self) -> bool {
        false
    }
    fn renders_ass_natively(&self) -> bool {
        false
    }
    /// Plays the audio `delay_ms` later than the video; negative values play it earlier.
    fn set_audio_delay_ms(&self, _delay_ms: i32) {}
    fn set_night_mode(&self, _mode: NightMode) {}
    fn clear_now_playing_info(&self) {}
    /// Barrier for platforms that must release native resources before their route is removed.
    fn release_before_navigation(
        &self,
        on_released: Box<dyn FnOnce() + Send>,
        _on_release_failed: Box<dyn FnOnce(String) + Send>,
    ) {
        on_released()
    }
    async fn get_media_info(&self) -> PlayerMediaInfo {
        PlayerMediaInfo::default()
    }
    /// Live values for the Stream info panel; None means "nothing new right now".
    async fn get_live_stats(&self) -> Option<PlayerLiveStats> {
        None
    }
    /// The loaded file's chapters, unsorted; empty when the engine cannot read them.
    async fn get_chapters(&self) -> Vec<PlayerChapter> {
        Vec::new()
    }
}
