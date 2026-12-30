//! Port of `features/player/PlayerStillWatching.kt` (pure rules). The `PlayerScreenRuntime.*` extension
//! functions (countdown job, prompt enter/continue/exit) are session logic, ported in `session*.rs`.

pub const DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 3;
pub const MIN_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 2;
pub const MAX_STILL_WATCHING_EPISODE_THRESHOLD: i32 = 6;
pub const STILL_WATCHING_COUNTDOWN_SECONDS: i32 = 60;
pub const STILL_WATCHING_COUNTDOWN_TICK_MS: u64 = 1_000;

pub fn should_enter_still_watching_prompt(
    still_watching_enabled: bool,
    auto_play_next_episode_enabled: bool,
    next_episode_has_aired: bool,
    consecutive_auto_play_count: i32,
    threshold: i32,
) -> bool {
    still_watching_enabled && auto_play_next_episode_enabled && next_episode_has_aired && consecutive_auto_play_count >= threshold
}

pub fn next_consecutive_auto_play_count(current_count: i32, is_auto_play: bool) -> i32 {
    if is_auto_play {
        current_count + 1
    } else {
        0
    }
}
