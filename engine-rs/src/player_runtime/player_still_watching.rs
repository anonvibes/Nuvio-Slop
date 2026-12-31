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

#[cfg(test)]
mod tests {
    //! PlayerStillWatchingTest.kt
    use super::*;

    #[test]
    fn still_watching_defaults_match_tv() {
        let settings = crate::player_settings::PlayerSettingsUiState::default();
        assert!(!settings.still_watching_enabled);
        assert_eq!(settings.still_watching_episode_threshold, 3);
    }

    #[test]
    fn the_prompt_needs_every_condition() {
        assert!(should_enter_still_watching_prompt(true, true, true, 3, 3));
        assert!(!should_enter_still_watching_prompt(false, true, true, 5, 3));
        assert!(!should_enter_still_watching_prompt(true, false, true, 5, 3));
        assert!(!should_enter_still_watching_prompt(true, true, false, 5, 3));
        assert!(!should_enter_still_watching_prompt(true, true, true, 2, 3));
    }
}
