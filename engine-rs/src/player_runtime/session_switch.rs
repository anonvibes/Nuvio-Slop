//! In-place switching (PlayerScreenRuntimeSourceActions.kt: `switchToSource`, `switchToEpisodeStream`,
//! `switchToDownloadedEpisode`, `saveDirectStreamForReuse`, the server / YouTube / debrid resolution before
//! a switch). The player keeps running; only its source changes. P2P is not part of this app.

use std::sync::Arc;

use crate::app::App;
use crate::content::MetaVideo;
use crate::library::DownloadItem;
use crate::player_settings::SubtitleRequestExtras;
use crate::streams::StreamItem;
use crate::tracking::TrackingScrobbleAction;

use super::session::PlaybackSession;
use super::session_fallback::FallbackTried;
use super::session_host::{open_external_url, sanitize_playback_headers, sanitize_playback_response_headers, youtube_stream_resolver};
use super::session_state::{player_source_identity_key, source_filename_from_url, ActiveSource};

/// What a picked stream needs to become playable.
pub(super) struct ResolvedStream {
    pub stream: StreamItem,
    /// A media server was asked for a playback session.
    pub prepared_by_server: bool,
    /// A YouTube link was turned into a direct one; it expires, so it is not kept for reuse.
    pub from_youtube: bool,
}

pub(super) enum ResolveFailure {
    /// The debrid link expired; the list should be searched again.
    Stale(String),
    Failed(String),
}

/// Server preparation, YouTube resolution and debrid resolution, in the order the Kotlin pick applies them.
pub(super) async fn resolve_for_player(
    app: &Arc<App>,
    mut stream: StreamItem,
    season: Option<i32>,
    episode: Option<i32>,
) -> Result<ResolvedStream, ResolveFailure> {
    use crate::debrid::DirectDebridPlayableResult as R;
    let mut prepared_by_server = false;
    let mut from_youtube = false;
    for _ in 0..4 {
        if stream.needs_server_preparation() {
            stream = app
                .servers
                .server_playback
                .prepare(stream)
                .await
                .map_err(|error| ResolveFailure::Failed(crate::servers::server_playback_message(&error)))?;
            prepared_by_server = true;
            continue;
        }
        if stream.you_tube_id_to_resolve().is_some() {
            stream = youtube_stream_resolver(app)
                .resolve(&stream)
                .await
                .ok_or_else(|| ResolveFailure::Failed("Could not load this YouTube video.".to_string()))?;
            from_youtube = true;
            continue;
        }
        let resolver = &app.debrid.direct_debrid_playback_resolver;
        if resolver.should_resolve_to_playable_stream(&stream) {
            let result = resolver.resolve_to_playable_stream(&stream, season, episode, false).await;
            match result {
                R::Success(resolved) => {
                    stream = resolved;
                    break;
                }
                other => {
                    let message = other.toast_message().unwrap_or_default();
                    return Err(if matches!(other, R::Stale) {
                        ResolveFailure::Stale(message)
                    } else {
                        ResolveFailure::Failed(message)
                    });
                }
            }
        }
        break;
    }
    Ok(ResolvedStream { stream, prepared_by_server, from_youtube })
}

#[derive(Clone, Copy, Default)]
struct EpisodeResume {
    position_ms: i64,
    fraction: Option<f32>,
}

impl PlaybackSession {
    pub(super) fn cancel_episode_pick(&self) {
        if let Some(job) = self.sources.lock().pick_job.take() {
            job.abort();
        }
    }

    /// `switchToSource`: a row of the sources panel.
    pub(super) fn switch_to_source(self: &Arc<Self>, stream: StreamItem) {
        // An NZB link is not playable here.
        if stream.is_usenet() {
            return;
        }
        let Some(app) = self.app() else { return };
        // A slower pick made earlier must not replace this one when it is ready.
        self.cancel_episode_pick();
        let active = self.active();
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let resolved = resolve_for_player(&app, stream, active.season, active.episode).await;
            let Some(me) = weak.upgrade() else { return };
            match resolved {
                Ok(resolved) => me.apply_source(&app, resolved.stream, !resolved.from_youtube),
                Err(ResolveFailure::Stale(message)) => {
                    me.notify(&message);
                    me.load_sources(true);
                }
                Err(ResolveFailure::Failed(message)) => me.notify(&message),
            }
        });
        self.sources.lock().pick_job = Some(job);
    }

    /// Opens a stream that is a web page rather than a video. True when it was one.
    fn open_external_source(self: &Arc<Self>, app: &Arc<App>, stream: &StreamItem) -> bool {
        if !stream.should_open_externally() {
            return false;
        }
        let Some(url) = stream.external_open_url() else { return false };
        let _ = tokio::task::spawn_blocking(move || open_external_url(&url));
        self.bump_token("closeModalsToken");
        self.set_controls_visible(true);
        app.player_runtime.player_streams_repository.pause_search_for_playback();
        true
    }

    fn apply_source(self: &Arc<Self>, app: &Arc<App>, stream: StreamItem, save_for_reuse: bool) {
        if self.open_external_source(app, &stream) {
            return;
        }
        let Some(url) = stream.playable_direct_url() else { return };
        let previous = self.active();
        if url == previous.url {
            let mut active = self.active.lock();
            if let Some(key) = player_source_identity_key(&stream) {
                active.identity_key = Some(key);
            }
            return;
        }
        // Before the first load the position is 0; the pending resume must be kept.
        let position_ms = self.initial_load_completed().then(|| self.snapshot().position_ms.max(0));
        self.flush_watch_progress(app, TrackingScrobbleAction::Stop);
        if save_for_reuse {
            self.save_direct_stream_for_reuse(app, &stream, &url, &previous.video_id, previous.season, previous.episode);
        }
        {
            let mut active = self.active.lock();
            apply_stream_fields(&mut active, &stream, &url);
            if let Some(position_ms) = position_ms {
                active.initial_position_ms = position_ms;
                active.initial_progress_fraction = None;
            }
        }
        self.state_controls_visible();
        app.player_runtime.player_streams_repository.pause_search_for_playback();
        self.bump_token("closeModalsToken");
        self.party_share_source();
        self.restart_player(&previous.url);
    }

    fn state_controls_visible(&self) {
        self.set_controls_visible(true);
    }

    /// Points the running player at the active source and restarts the per-source work.
    pub(super) fn restart_player(self: &Arc<Self>, previous_url: &str) {
        let Some(app) = self.app() else { return };
        let Some(player) = self.player() else { return };
        if previous_url != self.active_url() {
            app.servers.server_playback.stop(Some(previous_url));
        }
        self.bump_generation();
        self.reset_playback_flags();
        let request = self.attach_request(&app);
        player.replace_source(request);
        self.start_source(&player);
        self.push_controls_now();
    }

    /// `switchToEpisodeStream`: resolves the stream, then plays it as the new episode.
    /// `auto_selection` is set when auto source selection picked it (the sources it tried before).
    pub(super) fn switch_to_episode_stream(
        self: &Arc<Self>,
        stream: StreamItem,
        episode: MetaVideo,
        is_auto_play: bool,
        auto_selection: Option<FallbackTried>,
    ) {
        if stream.is_usenet() {
            return;
        }
        let Some(app) = self.app() else { return };
        self.cancel_episode_pick();
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let resolved = resolve_for_player(&app, stream, episode.season, episode.episode).await;
            let Some(me) = weak.upgrade() else { return };
            match resolved {
                Ok(resolved) => {
                    // A media server may hold a newer resume point than this device.
                    let server_resume = if resolved.prepared_by_server {
                        let saved = me.episode_progress(&app, &episode).map(|p| p.last_updated_epoch_ms);
                        app.servers
                            .server_playback
                            .newer_resume_position_ms(resolved.stream.playable_direct_url().as_deref(), saved)
                            .await
                    } else {
                        None
                    };
                    me.apply_episode_stream(
                        &app,
                        resolved.stream,
                        episode,
                        server_resume,
                        !resolved.from_youtube,
                        is_auto_play,
                        auto_selection,
                    );
                }
                Err(ResolveFailure::Stale(message)) => {
                    me.notify(&message);
                    me.load_episode_streams(&episode, true);
                }
                Err(ResolveFailure::Failed(message)) => me.notify(&message),
            }
        });
        self.sources.lock().pick_job = Some(job);
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_episode_stream(
        self: &Arc<Self>,
        app: &Arc<App>,
        stream: StreamItem,
        episode: MetaVideo,
        server_resume_ms: Option<i64>,
        save_for_reuse: bool,
        is_auto_play: bool,
        auto_selection: Option<FallbackTried>,
    ) {
        if self.open_external_source(app, &stream) {
            return;
        }
        let Some(url) = stream.playable_direct_url() else { return };
        let previous = self.active();
        self.count_episode_switch(is_auto_play);
        self.reset_episode_panel_and_next_episode(app);
        self.flush_watch_progress(app, TrackingScrobbleAction::Stop);
        let resume = match server_resume_ms {
            Some(position_ms) => EpisodeResume { position_ms, fraction: None },
            None => self.resolve_episode_resume(app, &episode),
        };
        if save_for_reuse {
            self.save_direct_stream_for_reuse(app, &stream, &url, &episode.id, episode.season, episode.episode);
        }
        self.restart_source_fallback(&url, auto_selection);
        {
            let mut active = self.active.lock();
            apply_stream_fields(&mut active, &stream, &url);
            apply_episode_fields(&mut active, &episode, episode.id.clone(), resume);
        }
        self.state_controls_visible();
        self.party_publish_episode();
        self.restart_player(&previous.url);
    }

    /// `switchToDownloadedEpisode`
    pub(super) fn switch_to_downloaded_episode(
        self: &Arc<Self>,
        item: DownloadItem,
        episode: MetaVideo,
        is_auto_play: bool,
    ) {
        let Some(app) = self.app() else { return };
        let Some(uri) = app.library.downloads_repository.playable_local_file_uri(&item) else { return };
        self.cancel_episode_pick();
        let previous = self.active();
        self.count_episode_switch(is_auto_play);
        self.reset_episode_panel_and_next_episode(&app);
        self.flush_watch_progress(&app, TrackingScrobbleAction::Stop);
        let video_id = Some(episode.id.clone()).filter(|id| !id.trim().is_empty()).unwrap_or_else(|| {
            crate::watch::build_playback_video_id(&self.args.parent_meta_id, episode.season, episode.episode, Some(episode.id.as_str()))
        });
        let resume = self.resolve_episode_resume(&app, &episode);
        self.restart_source_fallback(&uri, None);
        {
            let mut active = self.active.lock();
            active.external_subtitles = crate::library::download_subtitles::local_subtitles(&uri);
            active.url = uri.clone();
            active.headers = Vec::new();
            active.response_headers = Vec::new();
            active.clear_keys = None;
            active.stream_type = None;
            active.identity_key = None;
            active.stream_title = Some(if !item.stream_title.trim().is_empty() {
                item.stream_title.clone()
            } else if !episode.title.trim().is_empty() {
                episode.title.clone()
            } else {
                self.args.title.clone()
            });
            active.stream_subtitle = item.stream_subtitle.clone();
            active.filename = source_filename_from_url(&uri);
            active.provider_name = Some(if item.provider_name.trim().is_empty() {
                "Downloaded".to_string()
            } else {
                item.provider_name.clone()
            });
            active.provider_addon_id = item.provider_addon_id.clone().filter(|id| !id.trim().is_empty());
            active.stream = None;
            active.binge_group = None;
            active.subtitle_extras = None;
            active.info_hash = None;
            apply_episode_fields(&mut active, &episode, video_id, resume);
        }
        self.state_controls_visible();
        self.party_publish_episode();
        self.restart_player(&previous.url);
    }

    /// `resetEpisodePanelAndNextEpisodeState`
    fn reset_episode_panel_and_next_episode(&self, app: &Arc<App>) {
        self.cancel_next_episode_auto_play();
        self.cancel_still_watching_prompt();
        self.close_episode_streams();
        self.bump_token("closeModalsToken");
        app.player_runtime.player_streams_repository.clear_episode_streams();
    }

    pub(super) fn episode_progress(&self, app: &Arc<App>, episode: &MetaVideo) -> Option<crate::watch::WatchProgressEntry> {
        let built = crate::watch::build_playback_video_id(
            &self.args.parent_meta_id,
            episode.season,
            episode.episode,
            Some(episode.id.as_str()),
        );
        let video_id = if episode.id.trim().is_empty() { built.as_str() } else { episode.id.as_str() };
        app.watch.watch_progress_repository.progress_for_video(
            video_id,
            Some(self.args.parent_meta_id.as_str()),
            episode.season,
            episode.episode,
        )
    }

    /// `resolveEpisodeResume`
    fn resolve_episode_resume(&self, app: &Arc<App>, episode: &MetaVideo) -> EpisodeResume {
        let entry = self.episode_progress(app, episode).filter(|e| !e.is_completed);
        EpisodeResume {
            position_ms: entry.as_ref().map(|e| e.last_position_ms).filter(|p| *p > 0).unwrap_or(0),
            fraction: entry
                .as_ref()
                .and_then(|e| e.progress_percent)
                .filter(|p| *p > 0.0)
                .map(|p| (p / 100.0).clamp(0.0, 1.0)),
        }
    }

    /// `saveDirectStreamForReuse`, when "reuse the last link" is on.
    pub(super) fn save_direct_stream_for_reuse(
        &self,
        app: &Arc<App>,
        stream: &StreamItem,
        url: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
    ) {
        // A media server's link ends with its session.
        if stream.server_target.is_some()
            || video_id.trim().is_empty()
            || !app.player_settings.player_settings_repository.ui_state.value().stream_reuse_last_link_enabled
        {
            return;
        }
        let key = crate::streams::StreamLinkCacheRepository::content_key(
            &self.content_type(),
            video_id,
            Some(self.args.parent_meta_id.as_str()),
            season,
            episode,
        );
        let hints = &stream.behavior_hints;
        app.streams.stream_link_cache_repository.save(
            &key,
            crate::streams::CachedStreamLink {
                url: url.to_string(),
                stream_name: stream.stream_label(),
                addon_name: stream.addon_name.clone(),
                addon_id: stream.addon_id.clone(),
                cached_at_ms: crate::core::time::now_millis(),
                request_headers: sanitize_playback_headers(hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref())),
                response_headers: sanitize_playback_response_headers(
                    hints.proxy_headers.as_ref().and_then(|h| h.response.as_ref()),
                ),
                filename: hints.filename.clone(),
                video_hash: hints.video_hash.clone(),
                video_size: hints.video_size,
                info_hash: stream.p2p_info_hash(),
                file_idx: stream.p2p_file_idx(),
                sources: Vec::new(),
                binge_group: hints.binge_group.clone(),
                stream_type: stream.stream_type.clone(),
                content_language: self.args.content_language.clone(),
                addon_logo: stream.addon_logo.clone(),
                stream_description: stream.stream_subtitle(),
                clear_keys: hints.clear_keys.clone(),
                nzb_url: None,
                release_title: None,
                published_at: None,
                usenet_season: None,
                usenet_episode: None,
            },
        );
        if let Some(group) = &hints.binge_group {
            app.streams
                .binge_group_cache_repository
                .save(&self.args.parent_meta_id, group, hints.filename.as_deref(), stream.info_hash.as_deref());
        }
    }
}

/// `applyStreamMetadata` plus the source fields a switch sets.
pub(super) fn apply_stream_fields(active: &mut ActiveSource, stream: &StreamItem, url: &str) {
    let proxy = stream.behavior_hints.proxy_headers.as_ref();
    active.external_subtitles = stream.external_subtitles.clone();
    active.url = url.to_string();
    active.headers = sanitize_playback_headers(proxy.and_then(|h| h.request.as_ref())).into_iter().collect();
    active.response_headers = sanitize_playback_response_headers(proxy.and_then(|h| h.response.as_ref())).into_iter().collect();
    active.clear_keys = stream.behavior_hints.clear_keys.clone();
    active.stream_type = stream.stream_type.clone();
    active.identity_key = player_source_identity_key(stream);
    active.stream_title = Some(stream.stream_label());
    active.stream_subtitle = stream.stream_subtitle();
    active.provider_name = Some(stream.addon_name.clone());
    active.provider_addon_id = Some(stream.addon_id.clone());
    active.binge_group = stream.behavior_hints.binge_group.clone();
    active.filename = stream.behavior_hints.filename.clone().or_else(|| source_filename_from_url(url));
    active.info_hash = stream.info_hash.clone();
    active.subtitle_extras = SubtitleRequestExtras::from(&stream.behavior_hints, Some(url));
    active.stream = Some(stream.clone());
}

fn apply_episode_fields(active: &mut ActiveSource, episode: &MetaVideo, video_id: String, resume: EpisodeResume) {
    active.season = episode.season;
    active.episode = episode.episode;
    active.episode_title = Some(episode.title.clone());
    active.episode_thumbnail = episode.thumbnail.clone();
    active.pause_description = episode.overview.clone().unwrap_or_default();
    active.video_id = video_id;
    active.initial_position_ms = resume.position_ms;
    active.initial_progress_fraction = resume.fraction;
}
