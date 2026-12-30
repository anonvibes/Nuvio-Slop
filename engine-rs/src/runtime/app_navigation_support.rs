//! Port of `AppNavigationSupport.kt`.

use crate::app::App;
use crate::player_runtime::PlayerLaunch;
use crate::player_settings::ExternalPlayerPlaybackRequest;

/// Kotlin `PlayerLaunch.toExternalPlayerPlaybackRequest()`. Reads the duration from
/// `app.watch.watch_progress_repository.progress_for_video(..)` and the session from
/// `crate::player_settings::external_playback_session()`.
/// (Takes `app` because it is an extension function, not a method of an area object.)
pub fn to_external_player_playback_request(launch: &PlayerLaunch, app: &App) -> ExternalPlayerPlaybackRequest {
    let _ = (launch, app);
    todo!()
}
