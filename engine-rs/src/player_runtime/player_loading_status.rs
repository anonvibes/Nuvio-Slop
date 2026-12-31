//! Port of `features/player/PlayerLoadingStatus.kt`; returns the English text the Kotlin resources hold.
//! The player start-up steps, as NuvioTV shows them: the engine is created, then it opens the
//! source and reads its tracks, then it buffers until it can play.

use super::player_models::PlayerPlaybackSnapshot;

pub const PLAYER_LOADING_BUILDING: &str = "Building player\u{2026}";
pub const PLAYER_LOADING_STARTING: &str = "Starting stream\u{2026}";
pub const PLAYER_LOADING_BUFFERING: &str = "Buffering\u{2026}";

pub fn player_loading_status_message(show_status: bool, controller_ready: bool, snapshot: &PlayerPlaybackSnapshot) -> Option<String> {
    let text = if !show_status {
        return None;
    } else if !controller_ready {
        PLAYER_LOADING_BUILDING
    } else if snapshot.is_loading && snapshot.is_opening {
        PLAYER_LOADING_STARTING
    } else {
        PLAYER_LOADING_BUFFERING
    };
    Some(text.to_string())
}

#[cfg(test)]
mod tests {
    //! PlayerLoadingStatusTest.kt
    use super::*;

    fn snapshot(is_opening: bool) -> PlayerPlaybackSnapshot {
        PlayerPlaybackSnapshot { is_loading: true, is_opening, ..Default::default() }
    }

    #[test]
    fn loading_status_defaults_on_like_tv() {
        assert!(crate::player_settings::PlayerSettingsUiState::default().show_player_loading_status);
    }

    #[test]
    fn a_disabled_status_hides_every_step() {
        for controller_ready in [false, true] {
            for state in [PlayerPlaybackSnapshot::default(), snapshot(true), snapshot(false)] {
                assert_eq!(player_loading_status_message(false, controller_ready, &state), None);
            }
        }
    }

    #[test]
    fn the_status_follows_the_start_up_steps() {
        let message = |ready: bool, state: PlayerPlaybackSnapshot| player_loading_status_message(true, ready, &state);
        assert_eq!(message(false, snapshot(true)).as_deref(), Some(PLAYER_LOADING_BUILDING));
        assert_eq!(message(true, snapshot(true)).as_deref(), Some(PLAYER_LOADING_STARTING));
        assert_eq!(message(true, snapshot(false)).as_deref(), Some(PLAYER_LOADING_BUFFERING));
        // A fresh snapshot is still opening the stream.
        assert_eq!(message(true, PlayerPlaybackSnapshot::default()).as_deref(), Some(PLAYER_LOADING_STARTING));
    }
}
