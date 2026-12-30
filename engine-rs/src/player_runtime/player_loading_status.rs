//! Port of `features/player/PlayerLoadingStatus.kt`; returns the English text the Kotlin resources hold.

use super::player_models::PlayerPlaybackSnapshot;

pub fn player_loading_status_message(show_status: bool, controller_ready: bool, snapshot: &PlayerPlaybackSnapshot) -> Option<String> {
    let _ = (show_status, controller_ready, snapshot);
    todo!()
}
