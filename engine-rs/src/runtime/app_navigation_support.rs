//! Port of `AppNavigationSupport.kt`.

use crate::app::App;
use crate::player_runtime::PlayerLaunch;
use crate::player_settings::ExternalPlayerPlaybackRequest;

/// Kotlin `PlayerLaunch.toExternalPlayerPlaybackRequest()`.
pub fn to_external_player_playback_request(launch: &PlayerLaunch, app: &App) -> ExternalPlayerPlaybackRequest {
    let video_id = launch.video_id.as_deref().unwrap_or(&launch.parent_meta_id);
    let duration_ms = app
        .watch
        .watch_progress_repository
        .progress_for_video(video_id, Some(&launch.parent_meta_id), launch.season_number, launch.episode_number)
        .map(|entry| entry.duration_ms)
        .filter(|duration| *duration > 0);
    ExternalPlayerPlaybackRequest {
        source_url: launch.source_url.clone(),
        title: launch.title.clone(),
        source_headers: launch.source_headers.clone(),
        resume_position_ms: launch.initial_position_ms,
        subtitles: None,
        season: launch.season_number,
        episode: launch.episode_number,
        episode_title: launch.episode_title.clone(),
        duration_ms,
        playback_session: Some(crate::player_settings::external_playback_session(launch)),
    }
}
