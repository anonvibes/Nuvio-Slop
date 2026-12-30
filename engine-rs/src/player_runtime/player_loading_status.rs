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
