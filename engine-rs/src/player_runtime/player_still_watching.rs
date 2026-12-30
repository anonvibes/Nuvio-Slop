//! Port of `features/player/PlayerStillWatching.kt` (pure rules; runtime hooks live in the playback runtime).

pub const DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 3;
pub const MIN_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 2;
pub const MAX_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 6;
pub const STILL_WATCHING_COUNTDOWN_SECONDS: i32 = 60;

pub fn should_enter_still_watching_prompt(
    still_watching_enabled: bool,
    auto_play_next_episode_enabled: bool,
    next_episode_has_aired: bool,
    consecutive_auto_play_count: i32,
    threshold: i32,
) -> bool {
    let _ = (still_watching_enabled, auto_play_next_episode_enabled, next_episode_has_aired, consecutive_auto_play_count, threshold);
    todo!()
}

pub fn next_consecutive_auto_play_count(current_count: i32, is_auto_play: bool) -> i32 {
    let _ = (current_count, is_auto_play);
    todo!()
}
