//! Episodes panel of the headless player runtime (PlayerScreenRuntimeUi.kt
//! `prepareEpisodesForPlayerControls`, `requestEpisodeStreamsForPlayerControls`,
//! `buildPlayerControlEpisodeItems`, `buildPlayerControlSeasonItems`, and the episode events).

use std::sync::Arc;

use serde_json::{json, Value};

use crate::content::MetaVideo;
use crate::streams::StreamAutoPlayMode;

use super::session::PlaybackSession;
use super::session_sources::{flatten_streams, stream_filters, stream_items};

/// Per-playback state of the episodes panel.
#[derive(Default)]
pub struct EpisodesState {
    /// PlayerScreenRuntime.playerMetaVideos.
    pub videos: Vec<MetaVideo>,
    /// The episode whose stream list is open (`episodeStreamsPanelState`).
    pub streams_for: Option<MetaVideo>,
    loading_videos: bool,
}

/// `playerControlsEpisodeCode`
fn episode_code(video: &MetaVideo) -> String {
    match (video.season, video.episode) {
        (Some(season), Some(episode)) => format!("S{season} E{episode}"),
        (None, Some(episode)) => format!("E{episode}"),
        _ => String::new(),
    }
}

impl PlaybackSession {
    /// Returns true when `kind` belongs to the episodes panel.
    pub(super) fn handle_episodes_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "episodes" => self.open_episodes_panel(),
            "selectEpisode" => {
                let Some(episode) = self.episode_at(value) else { return true };
                self.cancel_next_episode_auto_play();
                let Some(app) = self.app() else { return true };
                let downloaded = app.library.downloads_repository.find_playable_download(
                    &self.args.parent_meta_id,
                    episode.season,
                    episode.episode,
                    Some(episode.id.as_str()),
                );
                if let Some(item) = downloaded {
                    self.switch_to_downloaded_episode(item, episode, false);
                    self.bump_token("closeModalsToken");
                } else if app.player_settings.player_settings_repository.ui_state.value().stream_auto_play_mode
                    != StreamAutoPlayMode::MANUAL
                {
                    self.play_selected_episode(episode);
                } else {
                    self.load_episode_streams(&episode, false);
                }
                self.push_controls_now();
            }
            // A long press always opens the stream list, even when a tap would pick a stream.
            "openEpisodeStreams" => {
                let Some(episode) = self.episode_at(value) else { return true };
                self.cancel_next_episode_auto_play();
                self.load_episode_streams(&episode, false);
            }
            "selectEpisodeStream" => {
                if value < 0.0 {
                    return true;
                }
                let Some(episode) = self.episodes.lock().streams_for.clone() else { return true };
                let Some(app) = self.app() else { return true };
                let state = app.player_runtime.player_streams_repository.episode_streams_state.value();
                let Some(stream) = flatten_streams(&state.groups).into_iter().nth(value as usize) else { return true };
                self.switch_to_episode_stream(stream, episode, false, None);
                self.bump_token("closeModalsToken");
                self.push_controls_now();
            }
            "backToEpisodes" => {
                self.close_episode_streams();
                if let Some(app) = self.app() {
                    app.player_runtime.player_streams_repository.clear_episode_streams();
                }
                self.push_controls_now();
            }
            "reloadEpisodeStreams" => {
                let episode = self.episodes.lock().streams_for.clone();
                if let Some(episode) = episode {
                    self.load_episode_streams(&episode, true);
                }
            }
            _ => return false,
        }
        true
    }

    /// The row `value` names: an index into the series' episode list.
    fn episode_at(&self, value: f64) -> Option<MetaVideo> {
        if value < 0.0 {
            return None;
        }
        self.episodes.lock().videos.get(value as usize).cloned()
    }

    /// `prepareEpisodesForPlayerControls`
    pub(super) fn open_episodes_panel(self: &Arc<Self>) {
        if !self.is_series() {
            return;
        }
        if self.episodes.lock().videos.is_empty() {
            self.start_meta_lookup();
        }
        self.refresh_episodes_panel();
        self.push_controls_now();
    }

    /// Reads the series' episode list (the details cache first) for the panel and the next-episode card.
    pub(super) fn start_meta_lookup(self: &Arc<Self>) {
        if !self.is_series() || self.args.parent_meta_id.is_empty() {
            return;
        }
        if std::mem::replace(&mut self.episodes.lock().loading_videos, true) {
            return;
        }
        let weak = Arc::downgrade(self);
        let Some(app) = self.app() else { return };
        let r#type = self.args.parent_meta_type.clone();
        let id = self.args.parent_meta_id.clone();
        self.spawn_session_task(async move {
            let repository = &app.content.meta_details_repository;
            let details = match repository.peek(&r#type, &id) {
                Some(details) => Some(details),
                None => repository.fetch(&r#type, &id, true).await,
            };
            let Some(me) = weak.upgrade() else { return };
            {
                let mut state = me.episodes.lock();
                state.loading_videos = false;
                if let Some(details) = details {
                    state.videos = details.videos;
                }
            }
            me.refresh_episodes_panel();
            me.refresh_next_episode_info();
            me.push_controls_now();
        });
    }

    /// The episode rows and season tabs.
    pub(super) fn refresh_episodes_panel(&self) {
        let Some(app) = self.app() else { return };
        let videos = self.episodes.lock().videos.clone();
        let active = self.active();
        let parent_id = &self.args.parent_meta_id;
        let parent_type = &self.args.parent_meta_type;
        let progress = app.watch.watch_progress_repository.ui_state.value().by_video_id();
        let watched_keys = app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone());

        let mut seasons: Vec<i32> = Vec::new();
        // Listed in viewing order; each item keeps its index in the list, which "selectEpisode" uses.
        let items: Vec<Value> = crate::content::numbered_episodes_in_viewing_order(&videos)
            .into_iter()
            .map(|(index, video)| {
                let video_id =
                    crate::watch::build_playback_video_id(parent_id, video.season, video.episode, Some(video.id.as_str()));
                let watched = progress.get(&video_id).is_some_and(|p| p.is_effectively_completed())
                    || crate::watch::WatchingActions::is_episode_watched_in(&app, &watched_keys, parent_type, parent_id, &video);
                let season = video.season.unwrap_or(0).max(0);
                if !seasons.contains(&season) {
                    seasons.push(season);
                }
                let released = video
                    .released
                    .as_deref()
                    .filter(|r| !r.trim().is_empty())
                    .map(crate::core::format::format_release_date_for_display)
                    .unwrap_or_default();
                json!({
                    "index": index,
                    "id": video.id,
                    "title": video.title,
                    "code": episode_code(&video),
                    "overview": video.overview.clone().unwrap_or_default(),
                    "thumbnail": video.thumbnail.clone().unwrap_or_default(),
                    "released": released,
                    "season": season,
                    "episode": video.episode.unwrap_or(0),
                    "isCurrent": video.season == active.season && video.episode == active.episode,
                    "isWatched": watched,
                })
            })
            .collect();
        // Specials (season 0) go last.
        seasons.sort_by_key(|season| (*season == 0, *season));
        let seasons: Vec<Value> = seasons
            .into_iter()
            .map(|season| {
                let label = if season == 0 { "Specials".to_string() } else { format!("Season {season}") };
                json!({ "season": season, "label": label, "isSelected": active.season == Some(season) })
            })
            .collect();
        let blur = app.content.meta_screen_settings_repository.ui_state.with(|s| s.blur_unwatched_episodes);
        self.set_control_array("episodeItems", json!(items));
        self.set_control_array("episodeSeasons", json!(seasons));
        self.set_control_scalar("blurUnwatchedEpisodes", json!(blur));
    }

    /// The stream list of the picked episode.
    pub(super) fn refresh_episode_streams_panel(&self) {
        let Some(app) = self.app() else { return };
        let selected = self.episodes.lock().streams_for.clone();
        let state = app.player_runtime.player_streams_repository.episode_streams_state.value();
        let label = selected
            .as_ref()
            .map(|video| {
                let code = episode_code(video);
                match (code.is_empty(), video.title.trim().is_empty()) {
                    (false, false) => format!("{code} • {}", video.title),
                    (true, false) => video.title.clone(),
                    _ => code,
                }
            })
            .unwrap_or_default();
        self.set_control_scalar("episodeStreamsVisible", json!(selected.is_some()));
        self.set_control_scalar("episodeStreamsIsLoading", json!(state.is_any_loading));
        self.set_control_scalar("selectedEpisodeLabel", json!(label));
        self.set_control_array("episodeStreamFilters", json!(stream_filters(&state.groups)));
        self.set_control_array("episodeStreamItems", json!(stream_items(&app, &state.groups, |_| false)));
    }

    pub(super) fn is_showing_episode_streams(&self) -> bool {
        self.episodes.lock().streams_for.is_some()
    }

    /// Opens the stream list of `episode`.
    pub(super) fn show_episode_streams(&self, episode: MetaVideo) {
        self.episodes.lock().streams_for = Some(episode);
        self.refresh_episode_streams_panel();
        self.push_controls_now();
    }

    pub(super) fn close_episode_streams(&self) {
        self.episodes.lock().streams_for = None;
        self.refresh_episode_streams_panel();
    }

    /// `requestEpisodeStreamsForPlayerControls`
    pub(super) fn load_episode_streams(&self, episode: &MetaVideo, force_refresh: bool) {
        let Some(app) = self.app() else { return };
        app.player_runtime.player_streams_repository.load_episode_streams(
            &self.content_type(),
            &episode.id,
            episode.season,
            episode.episode,
            force_refresh,
            Some(&self.args.title),
            Some(&self.args.parent_meta_id),
        );
        self.show_episode_streams(episode.clone());
    }
}
