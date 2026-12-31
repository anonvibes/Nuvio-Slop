//! What happens when a source does not play (PlayerScreenRuntimeSourceFallback.kt,
//! PlayerSourceFallbackRun.kt, `tryRefreshExpiredLinkAfterError` of PlayerScreenRuntimeEffects.kt):
//! an expired link is fetched again, and an auto-picked source that fails is replaced by the next one.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinHandle;

use crate::app::App;
use crate::player_settings::PlayerSettingsUiState;
use crate::streams::{StreamAutoPlayMode, StreamItem};
use crate::tracking::TrackingScrobbleAction;
use crate::watch::is_short_placeholder_duration;

use super::session::{PlaybackArgs, PlaybackSession};
use super::session_state::player_source_identity_key;
use super::session_switch::apply_stream_fields;

const SOURCE_FALLBACK_POLL_COUNT: u32 = 30;
const SOURCE_FALLBACK_POLL_INTERVAL_MS: u64 = 500;
const CREDENTIAL_REFRESH_POLL_COUNT: u32 = 30;
const CREDENTIAL_REFRESH_POLL_INTERVAL_MS: u64 = 500;
/// Advertised sizes below this may be genuinely short videos.
pub const ERROR_CLIP_MIN_ADVERTISED_BYTES: i64 = 100 << 20;
const ERROR_CLIP_MESSAGE: &str = "This source sent an error video instead of the title. It may no longer be available.";

/// The sources auto source selection tried before the one that plays, and how many further ones.
#[derive(Clone, Debug, Default)]
pub(super) struct FallbackTried {
    pub keys: HashSet<String>,
    pub attempts: i32,
}

#[derive(Default)]
pub struct FallbackState {
    auto_selected_url: Option<String>,
    link_cache_url: Option<String>,
    attempts: i32,
    tried: HashSet<String>,
    error_clip_checked_url: Option<String>,
    refresh_attempted_url: Option<String>,
    fallback_job: Option<JoinHandle<()>>,
    refresh_job: Option<JoinHandle<()>>,
}

impl FallbackState {
    pub fn new(args: &PlaybackArgs) -> Self {
        let url = Some(args.source_url.clone()).filter(|u| !u.trim().is_empty());
        Self {
            auto_selected_url: url.clone().filter(|_| args.source_auto_selected),
            link_cache_url: url.filter(|_| args.source_from_link_cache),
            ..Default::default()
        }
    }

    fn replacement_in_progress(&self) -> bool {
        let active = |job: &Option<JoinHandle<()>>| job.as_ref().is_some_and(|j| !j.is_finished());
        active(&self.fallback_job) || active(&self.refresh_job)
    }
}

/// The add-on names auto-play may pick from.
pub(super) fn enabled_addon_display_names(app: &Arc<App>) -> BTreeSet<String> {
    let state = app.content.addon_repository.ui_state.value();
    crate::content::enabled_addons(&state.addons).into_iter().map(|a| a.display_title()).collect()
}

/// What resolving one auto-selected source gave.
pub(super) enum SourceResolveAttempt<T, F> {
    Resolved(T),
    Failed(F),
}

pub(super) struct SourceFallbackRun<T, F> {
    /// What the source that resolved gave, or none when none did.
    pub resolved: Option<T>,
    /// The failure of the last source tried, to show when none resolved.
    pub failure: Option<F>,
    /// The sources tried, the one that resolved included.
    pub tried: FallbackTried,
}

/// Kotlin `resolveWithSourceFallback`: resolves `first` and, while a source cannot be played, the one
/// `next_candidate` picks next, up to `max_sources` further ones.
pub(super) async fn resolve_with_source_fallback<T, F, R, Fut, N>(
    first: StreamItem,
    max_sources: i32,
    mut resolve: R,
    mut next_candidate: N,
) -> SourceFallbackRun<T, F>
where
    R: FnMut(StreamItem) -> Fut,
    Fut: std::future::Future<Output = SourceResolveAttempt<T, F>>,
    N: FnMut(&StreamItem, &HashSet<String>) -> Option<StreamItem>,
{
    let mut tried = FallbackTried::default();
    let mut candidate = first;
    loop {
        let attempt = resolve(candidate.clone()).await;
        if let Some(key) = player_source_identity_key(&candidate) {
            tried.keys.insert(key);
        }
        let failure = match attempt {
            SourceResolveAttempt::Resolved(value) => {
                return SourceFallbackRun { resolved: Some(value), failure: None, tried };
            }
            SourceResolveAttempt::Failed(failure) => failure,
        };
        let next = if tried.attempts < max_sources { next_candidate(&candidate, &tried.keys) } else { None };
        let Some(next) = next else {
            return SourceFallbackRun { resolved: None, failure: Some(failure), tried };
        };
        tried.attempts += 1;
        candidate = next;
    }
}

/// The best stream auto source selection would pick from `streams`, leaving out the sources already tried
/// and other copies of the torrent that failed.
pub(super) fn next_source_fallback_candidate(
    app: &Arc<App>,
    streams: &[StreamItem],
    settings: &PlayerSettingsUiState,
    mode: StreamAutoPlayMode,
    tried_keys: &HashSet<String>,
    failed_addon_id: Option<&str>,
    failed_info_hash: Option<&str>,
    content_title: &str,
    runtime_seconds: Option<i64>,
) -> Option<StreamItem> {
    let untried: Vec<StreamItem> = streams
        .iter()
        .filter(|stream| {
            let tried = player_source_identity_key(stream).is_some_and(|key| tried_keys.contains(&key));
            let same_torrent = failed_info_hash.is_some_and(|hash| {
                Some(stream.addon_id.as_str()) == failed_addon_id
                    && stream.p2p_info_hash().is_some_and(|h| h.eq_ignore_ascii_case(hash))
            });
            !tried && !same_torrent
        })
        .cloned()
        .collect();
    let debrid = app.debrid.debrid_settings_repository.snapshot();
    let resolver_id = debrid.active_resolver_provider_id();
    let data_saver = app.social.data_saver_playback_repository.active_targets();
    let max_resolution = app.social.data_saver_settings_repository.snapshot().max_resolution;
    crate::streams::StreamAutoPlaySelector::evaluate_auto_play_stream_capped(
        &untried,
        mode,
        &settings.stream_auto_play_regex,
        settings.stream_auto_play_source,
        &enabled_addon_display_names(app),
        &settings.stream_auto_play_selected_addons,
        &settings.stream_auto_play_selected_plugins,
        None,
        false,
        false,
        debrid.can_resolve_playable_links(),
        resolver_id.as_deref(),
        Some(content_title),
        debrid.stream_preferences.prefer_matching_release_titles,
        data_saver.as_ref(),
        runtime_seconds,
        max_resolution,
    )
    .ready_streams
    .into_iter()
    .next()
}

/// Only the host of `url`: stream URLs carry tokens.
fn source_host(url: &str) -> String {
    let authority = url.split_once("://").map(|(_, rest)| rest).unwrap_or_default();
    let authority = authority.split('/').next().unwrap_or_default().split('?').next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    if authority.starts_with('[') {
        format!("{}]", authority.split(']').next().unwrap_or_default())
    } else {
        authority.split(':').next().unwrap_or_default().to_string()
    }
}

/// A remote HTTP source under the real-content length is an error clip rather than the title.
pub fn looks_like_error_clip(duration_ms: i64, source_url: &str, advertised_size_bytes: Option<i64>, is_youtube: bool) -> bool {
    if !is_short_placeholder_duration(duration_ms) || is_youtube {
        return false;
    }
    if advertised_size_bytes.is_some_and(|size| size < ERROR_CLIP_MIN_ADVERTISED_BYTES) {
        return false;
    }
    let scheme = source_url.split_once("://").map(|(s, _)| s.to_lowercase()).unwrap_or_default();
    if scheme != "http" && scheme != "https" {
        return false;
    }
    let host = source_host(source_url).to_lowercase();
    let host = host.trim_matches(|c| c == '[' || c == ']');
    !host.is_empty() && host != "localhost" && !host.starts_with("127.") && host != "::1" && host != "0.0.0.0"
}

/// `findCredentialRefreshCandidate`
fn find_credential_refresh_candidate(
    streams: &[StreamItem],
    failed_url: &str,
    expected: &ExpectedSource,
    can_resolve: impl Fn(&StreamItem) -> bool,
) -> Option<StreamItem> {
    let mut best: Option<(i32, &StreamItem)> = None;
    for stream in streams {
        let url = stream.playable_direct_url();
        let has_fresh_url = url.as_deref().is_some_and(|u| !u.trim().is_empty() && u != failed_url);
        if !has_fresh_url && !stream.debrid_resolved && !can_resolve(stream) {
            continue;
        }
        let provider_matches = match expected.addon_id.as_deref().filter(|id| !id.trim().is_empty()) {
            Some(id) => stream.addon_id == id,
            None => stream.addon_name == expected.provider_name,
        };
        if !provider_matches {
            continue;
        }
        let mut score = 100;
        if let Some(hash) = expected.info_hash.as_deref().filter(|h| !h.trim().is_empty()) {
            if stream.p2p_info_hash().is_some_and(|h| h.eq_ignore_ascii_case(hash)) {
                score += 60;
            }
        }
        if stream.stream_label() == expected.stream_title {
            score += 40;
        }
        if let Some(filename) = expected.filename.as_deref().filter(|f| !f.trim().is_empty()) {
            if stream.behavior_hints.filename.as_deref() == Some(filename) {
                score += 30;
            }
        }
        if let Some(group) = expected.binge_group.as_deref().filter(|g| !g.trim().is_empty()) {
            if stream.behavior_hints.binge_group.as_deref() == Some(group) {
                score += 20;
            }
        }
        if url.as_deref().is_some_and(crate::streams::has_likely_expiring_playback_credentials) {
            score += 5;
        }
        if best.map_or(true, |(top, _)| score > top) {
            best = Some((score, stream));
        }
    }
    best.map(|(_, stream)| stream.clone())
}

struct ExpectedSource {
    addon_id: Option<String>,
    provider_name: String,
    stream_title: String,
    binge_group: Option<String>,
    info_hash: Option<String>,
    filename: Option<String>,
}

fn playback_settings(app: &Arc<App>) -> PlayerSettingsUiState {
    app.player_settings.player_settings_repository.ui_state.value().clone()
}

impl PlaybackSession {
    pub(super) fn cancel_fallback_jobs(&self) {
        let mut fallback = self.fallback.lock();
        if let Some(job) = fallback.fallback_job.take() {
            job.abort();
        }
        if let Some(job) = fallback.refresh_job.take() {
            job.abort();
        }
    }

    /// `restartSourceFallback`: the fallback starts over for a source that replaced the playing one.
    pub(super) fn restart_source_fallback(&self, source_url: &str, auto_selection: Option<FallbackTried>) {
        let mut fallback = self.fallback.lock();
        if let Some(job) = fallback.fallback_job.take() {
            job.abort();
        }
        fallback.auto_selected_url =
            Some(source_url.to_string()).filter(|u| auto_selection.is_some() && !u.trim().is_empty());
        let tried = auto_selection.unwrap_or_default();
        fallback.attempts = tried.attempts;
        fallback.tried = tried.keys;
    }

    /// A source that does not finish loading in time counts as failed.
    pub(super) fn start_startup_timeout(self: &Arc<Self>, generation: u64) {
        let Some(app) = self.app() else { return };
        let seconds = playback_settings(&app).stream_auto_play_fallback_startup_timeout_seconds.max(0);
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            tokio::time::sleep(Duration::from_secs(seconds as u64)).await;
            let Some(me) = weak.upgrade() else { return };
            if me.generation() != generation || me.initial_load_completed() || me.error_message().is_some() {
                return;
            }
            me.try_fallback_to_next_source(Some(format!("The source did not start within {seconds} seconds.")));
        });
    }

    /// The `onError` of the player surface.
    pub(super) fn on_playback_error(self: &Arc<Self>, message: String) {
        if self.try_refresh_expired_link(&message) {
            return;
        }
        if self.try_fallback_to_next_source(Some(message.clone())) {
            return;
        }
        self.set_error(Some(message));
        self.remove_failed_stream_from_cache();
    }

    fn remove_failed_stream_from_cache(&self) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        if active.video_id.trim().is_empty() {
            return;
        }
        let key = crate::streams::StreamLinkCacheRepository::content_key(
            &self.content_type(),
            &active.video_id,
            Some(self.args.parent_meta_id.as_str()),
            active.season,
            active.episode,
        );
        app.streams.stream_link_cache_repository.remove(&key);
    }

    /// `showErrorUnlessSourceFallback`
    fn show_error_unless_fallback(self: &Arc<Self>, message: Option<String>) {
        if self.try_fallback_to_next_source(message.clone()) {
            return;
        }
        self.set_error(message);
        self.push_controls_now();
    }

    /// Plays `stream` at `url` in place of the current source. Before playback has started the pending
    /// resume position is kept, otherwise playback continues from the current position.
    fn play_replacement_source(self: &Arc<Self>, app: &Arc<App>, stream: &StreamItem, url: &str, video_id: &str) {
        let previous = self.active();
        self.save_direct_stream_for_reuse(app, stream, url, video_id, previous.season, previous.episode);
        {
            let mut fallback = self.fallback.lock();
            if fallback.auto_selected_url.as_deref() == Some(previous.url.as_str()) {
                fallback.auto_selected_url = Some(url.to_string());
            }
        }
        let position_ms = self.initial_load_completed().then(|| self.snapshot().position_ms.max(0));
        self.flush_watch_progress(app, TrackingScrobbleAction::Stop);
        {
            let mut active = self.active.lock();
            let identity = active.identity_key.clone();
            apply_stream_fields(&mut active, stream, url);
            if active.identity_key.is_none() {
                active.identity_key = identity;
            }
            if let Some(position_ms) = position_ms {
                active.initial_position_ms = position_ms;
                active.initial_progress_fraction = None;
            }
        }
        self.bump_token("closeModalsToken");
        self.set_controls_visible(true);
        self.restart_player(&previous.url);
    }

    /// When the auto-picked source fails before playback starts, quietly plays the next one. True when a
    /// fallback runs and the error must not be shown yet.
    pub(super) fn try_fallback_to_next_source(self: &Arc<Self>, message: Option<String>) -> bool {
        let Some(app) = self.app() else { return false };
        if self.fallback.lock().replacement_in_progress() {
            return true;
        }
        let settings = playback_settings(&app);
        if !settings.stream_auto_play_fallback_active() || self.initial_load_completed() {
            return false;
        }
        let active = self.active();
        {
            let fallback = self.fallback.lock();
            if active.url.trim().is_empty()
                || fallback.auto_selected_url.as_deref() != Some(active.url.as_str())
                || fallback.attempts >= settings.stream_auto_play_fallback_max_sources
            {
                return false;
            }
        }
        if active.video_id.trim().is_empty() {
            return false;
        }
        self.start_source_fallback(message, settings.stream_auto_play_mode, false);
        true
    }

    /// Some services answer a dead link with a short error video instead of an error. Checked once per
    /// source. True when the clip must not keep playing.
    pub(super) fn try_fallback_after_error_clip(self: &Arc<Self>) -> bool {
        let duration_ms = self.snapshot().duration_ms;
        {
            let fallback = self.fallback.lock();
            if fallback.fallback_job.as_ref().is_some_and(|j| !j.is_finished()) {
                return true;
            }
        }
        let active = self.active();
        if active.url.trim().is_empty() || duration_ms <= 0 {
            return false;
        }
        {
            let mut fallback = self.fallback.lock();
            if fallback.error_clip_checked_url.as_deref() == Some(active.url.as_str()) {
                return false;
            }
            fallback.error_clip_checked_url = Some(active.url.clone());
        }
        let Some(app) = self.app() else { return false };
        let settings = playback_settings(&app);
        if settings.external_player_enabled {
            return false;
        }
        let stream = active.stream.as_ref();
        if !looks_like_error_clip(
            duration_ms,
            &active.url,
            stream.and_then(|s| s.behavior_hints.video_size),
            stream.is_some_and(|s| s.yt_id.is_some()),
        ) {
            return false;
        }
        crate::core::log::line(
            "PlayerSourceFallback",
            &format!("A source played a {}s clip; treating it as an error video", duration_ms / 1000),
        );
        let message = ERROR_CLIP_MESSAGE.to_string();
        self.set_should_play(false);
        if let Some(player) = self.player() {
            player.pause();
        }
        let attempts = self.fallback.lock().attempts;
        if active.video_id.trim().is_empty() || attempts >= settings.stream_auto_play_fallback_max_sources {
            self.remove_failed_stream_from_cache();
            self.set_error(Some(message));
            return true;
        }
        // Keep the resume position of the title, not the clip's position, for the next source.
        self.set_initial_load_completed(false);
        // Every later source counts as auto-selected, so a failure to start falls back as usual.
        self.fallback.lock().auto_selected_url = Some(active.url.clone());
        let mode = match settings.stream_auto_play_mode {
            StreamAutoPlayMode::MANUAL => StreamAutoPlayMode::FIRST_STREAM,
            mode => mode,
        };
        self.start_source_fallback(Some(message), mode, true);
        true
    }

    /// Plays the next matching source in place of the current one, searching with `mode`.
    fn start_source_fallback(self: &Arc<Self>, message: Option<String>, mode: StreamAutoPlayMode, resume_playback: bool) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        let failed_url = active.url.clone();
        let failed_info_hash =
            active.stream.as_ref().and_then(|s| s.p2p_info_hash()).or_else(|| active.info_hash.clone());
        let failed_addon_id = active.provider_addon_id.clone();
        if let Some(key) = active.stream.as_ref().and_then(player_source_identity_key) {
            self.fallback.lock().tried.insert(key);
        }
        self.set_error(None);
        let title = self.args.title.clone();
        let content_type = self.content_type();
        let parent_meta_id = self.args.parent_meta_id.clone();
        let weak = Arc::downgrade(self);
        let video_id = active.video_id.clone();
        let (season, episode) = (active.season, active.episode);
        let job = tokio::spawn(async move {
            let repository = &app.player_runtime.player_streams_repository;
            repository.load_sources(
                &content_type,
                &video_id,
                season,
                episode,
                false,
                Some(title.as_str()),
                Some(parent_meta_id.as_str()),
            );
            let mut polls = 0;
            loop {
                let Some(me) = weak.upgrade() else { return };
                let settings = playback_settings(&app);
                if me.fallback.lock().attempts >= settings.stream_auto_play_fallback_max_sources {
                    break;
                }
                if me.active_url() != failed_url {
                    repository.stop_sources_loading();
                    return;
                }
                let state = repository.source_state.value().clone();
                let streams: Vec<StreamItem> = state.groups.iter().flat_map(|g| g.streams.iter().cloned()).collect();
                let meta = app.content.meta_details_repository.peek(&content_type, &parent_meta_id);
                let runtime_seconds = crate::library::download_filter_models::download_runtime_resolver::runtime_seconds(
                    meta.as_ref(),
                    Some(video_id.as_str()),
                );
                let tried = me.fallback.lock().tried.clone();
                let next = next_source_fallback_candidate(
                    &app,
                    &streams,
                    &settings,
                    mode,
                    &tried,
                    failed_addon_id.as_deref(),
                    failed_info_hash.as_deref(),
                    &title,
                    runtime_seconds,
                );
                let Some(next) = next else {
                    let search_done =
                        state.empty_state_reason.is_some() || (!state.is_any_loading && !state.groups.is_empty());
                    if search_done || polls >= SOURCE_FALLBACK_POLL_COUNT {
                        break;
                    }
                    drop(me);
                    tokio::time::sleep(Duration::from_millis(SOURCE_FALLBACK_POLL_INTERVAL_MS)).await;
                    polls += 1;
                    continue;
                };
                {
                    let mut fallback = me.fallback.lock();
                    if let Some(key) = player_source_identity_key(&next) {
                        fallback.tried.insert(key);
                    }
                    fallback.attempts += 1;
                }
                drop(me);
                let resolved = app
                    .debrid
                    .direct_debrid_playback_resolver
                    .resolve_to_playable_stream(&next, season, episode, false)
                    .await;
                let playable = match resolved {
                    crate::debrid::DirectDebridPlayableResult::Success(stream) => Some(stream),
                    _ => None,
                };
                let Some(me) = weak.upgrade() else { return };
                if me.active_url() != failed_url {
                    repository.stop_sources_loading();
                    return;
                }
                let Some(playable) = playable else { continue };
                let Some(url) = playable.playable_direct_url().filter(|u| !u.trim().is_empty() && *u != failed_url) else {
                    continue;
                };
                crate::core::log::line("PlayerSourceFallback", "Source failed to start, falling back to the next one");
                repository.stop_sources_loading();
                me.play_replacement_source(&app, &playable, &url, &video_id);
                if resume_playback {
                    me.set_should_play(true);
                }
                return;
            }
            repository.stop_sources_loading();
            let Some(me) = weak.upgrade() else { return };
            // The last source that failed may have been saved for reuse.
            me.remove_failed_stream_from_cache();
            me.set_error(message);
            me.push_controls_now();
        });
        self.fallback.lock().fallback_job = Some(job);
    }

    /// Fetches the playing source again from its add-on (or asks the media server for another way to play
    /// it) when its link has likely expired. Each failed URL is refreshed at most once.
    fn try_refresh_expired_link(self: &Arc<Self>, message: &str) -> bool {
        let Some(app) = self.app() else { return false };
        if self.fallback.lock().replacement_in_progress() {
            return true;
        }
        let active = self.active();
        if active.is_server_source() {
            return self.retry_server_source(&app, message);
        }
        let failed_url = active.url.clone();
        if failed_url.trim().is_empty() {
            return false;
        }
        {
            let mut fallback = self.fallback.lock();
            let from_link_cache = fallback.link_cache_url.as_deref() == Some(failed_url.as_str());
            if !from_link_cache && !crate::streams::has_likely_expiring_playback_credentials(&failed_url) {
                return false;
            }
            if fallback.refresh_attempted_url.as_deref() == Some(failed_url.as_str()) || active.video_id.trim().is_empty() {
                return false;
            }
            fallback.refresh_attempted_url = Some(failed_url.clone());
            fallback.link_cache_url = None;
        }
        self.remove_failed_stream_from_cache();

        let expected = ExpectedSource {
            addon_id: active.provider_addon_id.clone(),
            provider_name: active.provider_name.clone().unwrap_or_default(),
            stream_title: active.stream_title.clone().unwrap_or_default(),
            binge_group: active.binge_group.clone(),
            info_hash: active.stream.as_ref().and_then(|s| s.p2p_info_hash()).or_else(|| active.info_hash.clone()),
            filename: active
                .stream
                .as_ref()
                .and_then(|s| s.behavior_hints.filename.clone())
                .or_else(|| active.filename.clone()),
        };
        self.set_error(None);
        self.set_controls_visible(true);

        let title = self.args.title.clone();
        let content_type = self.content_type();
        let parent_meta_id = self.args.parent_meta_id.clone();
        let video_id = active.video_id.clone();
        let (season, episode) = (active.season, active.episode);
        let message = message.to_string();
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let repository = &app.player_runtime.player_streams_repository;
            repository.load_sources(
                &content_type,
                &video_id,
                season,
                episode,
                true,
                Some(title.as_str()),
                Some(parent_meta_id.as_str()),
            );
            let mut found = None;
            let mut polls = 0;
            while polls < CREDENTIAL_REFRESH_POLL_COUNT && found.is_none() {
                let state = repository.source_state.value().clone();
                let streams: Vec<StreamItem> = state.groups.iter().flat_map(|g| g.streams.iter().cloned()).collect();
                found = find_credential_refresh_candidate(&streams, &failed_url, &expected, |stream| {
                    app.debrid.direct_debrid_playback_resolver.should_resolve_to_playable_stream(stream)
                });
                if found.is_some()
                    || state.empty_state_reason.is_some()
                    || (!state.is_any_loading && !state.groups.is_empty())
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(CREDENTIAL_REFRESH_POLL_INTERVAL_MS)).await;
                polls += 1;
            }
            let refreshed = match found {
                Some(mut candidate) => {
                    if candidate.debrid_resolved {
                        candidate.url = None;
                        candidate.debrid_resolved = false;
                    }
                    let resolved = app
                        .debrid
                        .direct_debrid_playback_resolver
                        .resolve_to_playable_stream(&candidate, season, episode, true)
                        .await;
                    match resolved {
                        crate::debrid::DirectDebridPlayableResult::Success(stream) => Some(stream),
                        _ => None,
                    }
                }
                None => None,
            };
            repository.stop_sources_loading();
            let Some(me) = weak.upgrade() else { return };
            if me.active_url() != failed_url {
                return;
            }
            let replacement = refreshed.and_then(|stream| {
                let url = stream.playable_direct_url().filter(|u| !u.trim().is_empty() && *u != failed_url)?;
                Some((stream, url))
            });
            // This job is done: what follows may start the fallback, which must not see it as running.
            me.fallback.lock().refresh_job = None;
            match replacement {
                Some((stream, url)) => me.play_replacement_source(&app, &stream, &url, &video_id),
                None => me.show_error_unless_fallback(Some(message)),
            }
        });
        self.fallback.lock().refresh_job = Some(job);
        true
    }

    fn retry_server_source(self: &Arc<Self>, app: &Arc<App>, message: &str) -> bool {
        let failed_url = self.active_url();
        {
            let mut fallback = self.fallback.lock();
            if fallback.refresh_attempted_url.as_deref() == Some(failed_url.as_str()) {
                return false;
            }
            fallback.refresh_attempted_url = Some(failed_url.clone());
        }
        // Before the first load the position is 0; the pending resume must be kept.
        let saved_position_ms = self.initial_load_completed().then(|| self.snapshot().position_ms.max(0));
        self.set_error(None);
        let app = app.clone();
        let message = message.to_string();
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let playback = app.servers.server_playback.fallback(&failed_url).await;
            let Some(me) = weak.upgrade() else { return };
            me.fallback.lock().refresh_job = None;
            let Some(playback) = playback else {
                me.show_error_unless_fallback(Some(message));
                return;
            };
            {
                let mut active = me.active.lock();
                active.external_subtitles = playback.subtitles.clone();
                active.url = playback.url.clone();
                active.headers = playback.headers.clone().into_iter().collect();
                if let Some(position_ms) = saved_position_ms {
                    active.initial_position_ms = position_ms;
                    active.initial_progress_fraction = None;
                }
            }
            me.restart_player(&failed_url);
        });
        self.fallback.lock().refresh_job = Some(job);
        true
    }
}

#[cfg(test)]
mod tests {
    //! CachedSourceRefreshCandidateTest.kt, the pure cases of PlayerErrorClipFallbackTest.kt and the two
    //! refresh/fallback cases of PlayerScreenRuntimeStateTest.kt.
    use super::*;
    use serde_json::json;

    const FAILED_URL: &str = "https://cdn.example.com/dld/old?token=expired";

    fn stream(value: serde_json::Value) -> StreamItem {
        serde_json::from_value(value).expect("stream")
    }

    fn torrents(mut value: serde_json::Value) -> StreamItem {
        value["addonName"] = json!("Torrents");
        value["addonId"] = json!("addon:torrents");
        stream(value)
    }

    fn find(streams: &[StreamItem], can_resolve: bool, info_hash: Option<&str>, filename: Option<&str>) -> Option<StreamItem> {
        let expected = ExpectedSource {
            addon_id: Some("addon:torrents".to_string()),
            provider_name: "Torrents".to_string(),
            stream_title: "4K".to_string(),
            binge_group: None,
            info_hash: info_hash.map(str::to_string),
            filename: filename.map(str::to_string),
        };
        find_credential_refresh_candidate(streams, FAILED_URL, &expected, |_| can_resolve)
    }

    #[test]
    fn an_unresolved_debrid_stream_of_the_same_addon_is_a_candidate() {
        let debrid = torrents(json!({ "name": "4K", "infoHash": "abc" }));
        assert_eq!(find(&[debrid.clone()], true, None, None), Some(debrid.clone()));
        // Without a way to resolve it, a stream with no URL is skipped.
        assert_eq!(find(&[debrid], false, None, None), None);
    }

    #[test]
    fn a_prepared_debrid_stream_with_the_failed_url_is_still_a_candidate() {
        let prepared = torrents(json!({ "name": "4K", "url": FAILED_URL, "debridResolved": true }));
        assert_eq!(find(&[prepared.clone()], false, None, None), Some(prepared));
    }

    #[test]
    fn the_same_torrent_wins_over_another_stream_with_the_same_name() {
        let other = torrents(json!({ "name": "4K", "infoHash": "other" }));
        let same = torrents(json!({ "name": "4K HDR", "infoHash": "abc", "behaviorHints": { "filename": "Movie.mkv" } }));
        assert_eq!(find(&[other, same.clone()], true, Some("abc"), Some("Movie.mkv")), Some(same));
    }

    #[test]
    fn another_addon_is_never_a_candidate() {
        let other = stream(json!({
            "name": "4K", "url": "https://other.example/new.mkv", "addonName": "Other", "addonId": "addon:other"
        }));
        assert_eq!(find(&[other], true, None, None), None);
    }

    #[test]
    fn short_remote_clips_look_like_error_videos() {
        let url = "https://cdn.example.com/error.mp4?token=secret";
        assert!(looks_like_error_clip(30_000, url, Some(4 << 30), false));
        assert!(looks_like_error_clip(30_000, url, None, false));
        // Real titles, small advertised files, YouTube, local servers and unknown durations are left alone.
        assert!(!looks_like_error_clip(5_400_000, url, Some(4 << 30), false));
        assert!(!looks_like_error_clip(30_000, url, Some(20 << 20), false));
        assert!(!looks_like_error_clip(30_000, url, None, true));
        assert!(!looks_like_error_clip(30_000, "http://127.0.0.1:8090/stream/file.mkv", None, false));
        assert!(!looks_like_error_clip(30_000, "http://localhost:8090/play", None, false));
        assert!(!looks_like_error_clip(30_000, "file:///C:/Downloads/movie.mkv", None, false));
        assert!(!looks_like_error_clip(0, url, None, false));
    }

    #[test]
    fn logs_show_only_the_source_host() {
        assert_eq!(source_host("https://user:pw@cdn.example.com:8443/a/b.mkv?token=secret"), "cdn.example.com");
        assert_eq!(source_host("https://cdn.example.com?token=secret"), "cdn.example.com");
        assert_eq!(source_host("http://[::1]:8090/x"), "[::1]");
        assert_eq!(source_host("not a url"), "");
    }

    fn failed_source_session(auto_selected: bool) -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let repository = &app.player_settings.player_settings_repository;
        repository.set_stream_auto_play_mode(StreamAutoPlayMode::FIRST_STREAM);
        repository.set_stream_auto_play_fallback_on_failure(true);
        repository.set_stream_reuse_last_link_enabled(false);
        let url = "https://example.com/failed.mkv";
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Movie".to_string(),
                source_url: url.to_string(),
                provider_name: Some("Test".to_string()),
                provider_addon_id: Some("test".to_string()),
                stream_title: Some("Failed".to_string()),
                video_id: "tt2026".to_string(),
                parent_meta_id: "tt2026".to_string(),
                parent_meta_type: "movie".to_string(),
                stream: Some(stream(json!({ "name": "Failed", "url": url, "addonName": "Test", "addonId": "test" }))),
                source_auto_selected: auto_selected,
                ..Default::default()
            },
        );
        (app, session)
    }

    fn report_duration(session: &PlaybackSession, duration_ms: i64) {
        session.set_snapshot_for_test(crate::player_runtime::PlayerPlaybackSnapshot {
            is_loading: false,
            duration_ms,
            ..Default::default()
        });
    }

    #[tokio::test]
    async fn an_error_clip_from_a_picked_source_is_caught_even_with_fallback_off() {
        let (app, session) = failed_source_session(false);
        let repository = &app.player_settings.player_settings_repository;
        repository.set_stream_auto_play_fallback_on_failure(false);
        repository.set_stream_auto_play_fallback_max_sources(2);
        // No further source allowed: the clip is stopped and the error shown instead.
        session.fallback.lock().attempts = 2;
        report_duration(&session, 30_000);
        assert!(session.try_fallback_after_error_clip());
        assert_eq!(session.error_message().as_deref(), Some(ERROR_CLIP_MESSAGE));
        assert!(!session.should_play_now());
        // Checked once per source.
        assert!(!session.try_fallback_after_error_clip());
    }

    #[tokio::test]
    async fn a_real_length_source_is_not_an_error_clip() {
        let (_app, session) = failed_source_session(true);
        report_duration(&session, 5_400_000);
        assert!(!session.try_fallback_after_error_clip());
        assert_eq!(session.error_message(), None);
        assert!(session.should_play_now());
    }

    #[tokio::test]
    async fn the_clip_check_waits_for_a_known_duration() {
        let (app, session) = failed_source_session(true);
        report_duration(&session, 0);
        assert!(!session.try_fallback_after_error_clip());
        let max = app.player_settings.player_settings_repository.ui_state.value().stream_auto_play_fallback_max_sources;
        session.fallback.lock().attempts = max;
        report_duration(&session, 30_000);
        assert!(session.try_fallback_after_error_clip());
    }

    fn auto_selected_session() -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let repository = &app.player_settings.player_settings_repository;
        repository.set_stream_auto_play_mode(StreamAutoPlayMode::FIRST_STREAM);
        repository.set_stream_auto_play_fallback_on_failure(true);
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Title".to_string(),
                source_url: "https://example.com/video.mp4?token=expired".to_string(),
                source_auto_selected: true,
                parent_meta_id: "tt1234567".to_string(),
                parent_meta_type: "movie".to_string(),
                video_id: "tt1234567".to_string(),
                ..Default::default()
            },
        );
        (app, session)
    }

    fn running(job: &Option<JoinHandle<()>>) -> bool {
        job.as_ref().is_some_and(|job| !job.is_finished())
    }

    #[tokio::test]
    async fn a_startup_timeout_leaves_an_expired_link_refresh_in_charge() {
        let (_app, session) = auto_selected_session();
        assert!(session.try_refresh_expired_link("expired"));
        assert!(session.try_fallback_to_next_source(Some("timeout".to_string())));
        assert!(session.fallback.lock().fallback_job.is_none());
        assert!(running(&session.fallback.lock().refresh_job));
        session.cancel_fallback_jobs();
        session.show_error_unless_fallback(Some("expired".to_string()));
        assert!(running(&session.fallback.lock().fallback_job));
        session.cancel_fallback_jobs();
    }

    #[tokio::test]
    async fn a_late_playback_error_does_not_refresh_a_link_during_fallback() {
        let (_app, session) = auto_selected_session();
        assert!(session.try_fallback_to_next_source(Some("timeout".to_string())));
        assert!(session.try_refresh_expired_link("expired"));
        {
            let fallback = session.fallback.lock();
            assert!(fallback.refresh_job.is_none());
            assert_eq!(fallback.refresh_attempted_url, None);
            assert!(running(&fallback.fallback_job));
        }
        session.cancel_fallback_jobs();
    }
}

/// PlayerSourceFallbackRunTest.kt
#[cfg(test)]
mod source_fallback_run_tests {
    use super::*;
    use serde_json::json;

    fn source(index: usize) -> StreamItem {
        serde_json::from_value(json!({
            "name": format!("Source {index}"),
            "url": format!("https://example.com/source-{index}.mkv"),
            "addonName": "Test",
            "addonId": "test",
        }))
        .expect("stream")
    }

    fn key(index: usize) -> String {
        player_source_identity_key(&source(index)).expect("key")
    }

    /// Picks the first untried source, like the auto selection in first-stream mode. `outcomes` has one
    /// entry per source that may be tried: its name to play it, or why it cannot be played.
    async fn run(outcomes: &[Result<&str, &str>], max_sources: i32) -> SourceFallbackRun<String, String> {
        let sources: Vec<StreamItem> = (1..=4).map(source).collect();
        resolve_with_source_fallback(
            sources[0].clone(),
            max_sources,
            |stream: StreamItem| {
                let index = (1..=4).position(|i| source(i).url == stream.url).expect("source");
                let outcome = *outcomes.get(index).expect("was not expected to be tried");
                async move {
                    match outcome {
                        Ok(name) => SourceResolveAttempt::Resolved(name.to_string()),
                        Err(why) => SourceResolveAttempt::Failed(why.to_string()),
                    }
                }
            },
            |_: &StreamItem, tried: &HashSet<String>| {
                sources.iter().find(|s| !player_source_identity_key(s).is_some_and(|k| tried.contains(&k))).cloned()
            },
        )
        .await
    }

    #[tokio::test]
    async fn a_source_that_resolves_plays_without_a_fallback() {
        let run = run(&[Ok("Source 1")], 3).await;
        assert_eq!(run.resolved.as_deref(), Some("Source 1"));
        assert_eq!(run.tried.attempts, 0);
        assert_eq!(run.tried.keys, HashSet::from([key(1)]));
    }

    #[tokio::test]
    async fn an_expired_debrid_result_falls_back_to_the_next_source() {
        let run = run(&[Err("expired"), Ok("Source 2")], 3).await;
        assert_eq!(run.resolved.as_deref(), Some("Source 2"));
        assert!(run.failure.is_none());
        // The source that plays counts, the way the player counts the ones it falls back to.
        assert_eq!(run.tried.attempts, 1);
        assert_eq!(run.tried.keys, HashSet::from([key(1), key(2)]));
    }

    #[tokio::test]
    async fn the_configured_number_of_further_sources_is_the_limit() {
        let run = run(&[Err("expired"); 4], 2).await;
        assert!(run.resolved.is_none());
        assert_eq!(run.failure.as_deref(), Some("expired"));
        assert_eq!(run.tried.attempts, 2);
    }

    #[tokio::test]
    async fn with_the_fallback_off_only_the_first_source_is_tried() {
        let run = run(&[Err("not cached")], 0).await;
        assert!(run.resolved.is_none());
        assert_eq!(run.failure.as_deref(), Some("not cached"));
        assert_eq!(run.tried.attempts, 0);
    }
}
