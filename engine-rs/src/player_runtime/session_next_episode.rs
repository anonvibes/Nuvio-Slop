//! Next-episode card and auto play of the headless player runtime (PlayerNextEpisodeAutoPlay.kt;
//! SleepTimerRuntime.kt `onNextEpisodeThresholdChanged`; PlayerScreenRuntimeSourceActions.kt
//! `playNextEpisode`, `playSelectedEpisode`, `playPlayerEpisode`; the next-episode effects of
//! PlayerScreenRuntimeEffects.kt) and the stream choice rule (PlayerNextEpisodeStreamSelection.kt).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::task::JoinHandle;

use crate::app::App;
use crate::content::MetaVideo;
use crate::player_runtime::player_next_episode_rules::{
    has_episode_aired, post_credits_skip_start_ms, resolve_next_episode, should_show_next_episode_card,
};
use crate::player_runtime::{should_enter_still_watching_prompt, SkipInterval};
use crate::streams::{StreamAutoPlayMode, StreamAutoPlaySource, StreamItem, StreamsUiState};
use crate::watch::is_short_placeholder_duration;

use super::session::PlaybackSession;
use super::session_fallback::{
    enabled_addon_display_names, next_source_fallback_candidate, resolve_with_source_fallback, FallbackTried,
    SourceResolveAttempt,
};

/// PlayerNextEpisodeAutoPlay.kt
const NEXT_EPISODE_HARD_TIMEOUT_MS: u64 = 120_000;

/// PlayerNextEpisodeStreamSelection.kt `NextEpisodeStreamSelectionDecision`.
#[derive(Clone, Debug, PartialEq)]
pub enum NextEpisodeStreamSelectionDecision<T> {
    Selected(T),
    Waiting,
    ManualSelection,
}

/// PlayerNextEpisodeStreamSelection.kt `NextEpisodeStreamSelectionCoordinator`. The caller flattens the
/// streams of all groups and says whether any group is still loading.
pub struct NextEpisodeStreamSelectionCoordinator<T, A, P>
where
    A: Fn(&[T]) -> Option<T>,
    P: Fn(&[T]) -> Option<T>,
{
    select_after_delay: A,
    select_preferred: P,
    selection_delay_elapsed: bool,
    _marker: std::marker::PhantomData<T>,
}

impl<T, A, P> NextEpisodeStreamSelectionCoordinator<T, A, P>
where
    A: Fn(&[T]) -> Option<T>,
    P: Fn(&[T]) -> Option<T>,
{
    pub fn new(select_after_delay: A, select_preferred: P) -> Self {
        Self { select_after_delay, select_preferred, selection_delay_elapsed: false, _marker: std::marker::PhantomData }
    }

    pub fn on_streams_changed(&mut self, streams: &[T], is_loading: bool) -> NextEpisodeStreamSelectionDecision<T> {
        self.decide(streams, is_loading)
    }

    pub fn on_selection_delay_elapsed(&mut self, streams: &[T], is_loading: bool) -> NextEpisodeStreamSelectionDecision<T> {
        self.selection_delay_elapsed = true;
        self.decide(streams, is_loading)
    }

    fn decide(&self, streams: &[T], is_loading: bool) -> NextEpisodeStreamSelectionDecision<T> {
        let selected = if self.selection_delay_elapsed || !is_loading {
            (self.select_after_delay)(streams)
        } else {
            (self.select_preferred)(streams)
        };
        match selected {
            Some(stream) => NextEpisodeStreamSelectionDecision::Selected(stream),
            None if is_loading => NextEpisodeStreamSelectionDecision::Waiting,
            None => NextEpisodeStreamSelectionDecision::ManualSelection,
        }
    }
}

/// The Kotlin runtime's `NextEpisodeInfo`.
#[derive(Clone, Debug)]
pub struct NextEpisodeCardInfo {
    pub video: MetaVideo,
    pub has_aired: bool,
}

impl NextEpisodeCardInfo {
    pub fn from_video(video: MetaVideo) -> Self {
        let has_aired = has_episode_aired(video.released.as_deref());
        Self { video, has_aired }
    }
}

/// Per-playback next-episode state (`nextEpisodeInfo`, `showNextEpisodeCard`, `nextEpisodeCardDismissed`,
/// `nextEpisodeAutoPlay*`, `selectedEpisodeAutoPlay`, `nextEpisodePreloadTriggered`).
#[derive(Default)]
pub struct NextEpisodeState {
    info: Option<NextEpisodeCardInfo>,
    card_visible: bool,
    card_dismissed: bool,
    automatic: bool,
    searching: bool,
    countdown: Option<i32>,
    source_name: Option<String>,
    /// The episode the user picked from the list, while its source is being found.
    selected: Option<MetaVideo>,
    preload_triggered: bool,
    job: Option<JoinHandle<()>>,
    was_ended: bool,
    /// The episode the card state belongs to.
    item: Option<EpisodeItem>,
}

/// Video id, season, episode.
type EpisodeItem = (String, Option<i32>, Option<i32>);
/// Source URL and episode: what an auto play request was made for.
type RequestKey = (String, EpisodeItem);

/// The settings auto selection picks with, fixed when the search starts.
struct Selector {
    mode: StreamAutoPlayMode,
    regex: String,
    source: StreamAutoPlaySource,
    installed: BTreeSet<String>,
    selected_addons: BTreeSet<String>,
    selected_plugins: BTreeSet<String>,
    binge_group: Option<String>,
    debrid_enabled: bool,
    resolver: Option<String>,
    title: String,
    prefer_titles: bool,
    data_saver: Option<crate::social::DataSaverPlaybackConfig>,
    runtime_seconds: Option<i64>,
    max_resolution: crate::library::StreamResolutionTier,
}

impl Selector {
    fn select(&self, streams: &[StreamItem], prefer_binge: bool, binge_only: bool) -> Option<StreamItem> {
        crate::streams::StreamAutoPlaySelector::evaluate_auto_play_stream_capped(
            streams,
            self.mode,
            &self.regex,
            self.source,
            &self.installed,
            &self.selected_addons,
            &self.selected_plugins,
            self.binge_group.as_deref(),
            prefer_binge,
            binge_only,
            self.debrid_enabled,
            self.resolver.as_deref(),
            Some(self.title.as_str()),
            self.prefer_titles,
            self.data_saver.as_ref(),
            self.runtime_seconds,
            self.max_resolution,
        )
        .stream
    }
}

fn flatten(state: &StreamsUiState) -> (Vec<StreamItem>, bool) {
    (state.groups.iter().flat_map(|group| group.streams.iter().cloned()).collect(), state.is_any_loading)
}

fn offline(app: &Arc<App>) -> bool {
    // Kotlin stops only without internet; Nuvio being unreachable does not stop add-on streams.
    app.core.network_status.ui_state.value().condition == crate::core::network::status::NetworkCondition::NoInternet
}

impl PlaybackSession {
    /// Returns true when `kind` was a next-episode card event. Runs after the still-watching handler,
    /// which claims `playNextEpisode` while its prompt is open.
    pub(super) fn handle_next_episode_control(self: &Arc<Self>, kind: &str, _value: f64) -> bool {
        match kind {
            "playNextEpisode" => {
                let ready = {
                    let state = self.next_episode.lock();
                    state.info.as_ref().is_some_and(|i| i.has_aired) && !state.searching && state.countdown.is_none()
                };
                if ready && !self.party_blocks_control() {
                    self.play_next_episode(false);
                }
            }
            "dismissNextEpisode" => {
                if self.still_watching_countdown().is_some() {
                    self.exit_from_still_watching();
                } else {
                    self.cancel_next_episode_auto_play();
                    self.dismiss_next_episode_card();
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn dismiss_next_episode_card(&self) {
        {
            let mut state = self.next_episode.lock();
            state.card_dismissed = true;
            state.card_visible = false;
        }
        self.publish_next_episode_fields();
    }

    /// Run when the source changes. A new episode also forgets the dismissed card.
    pub(super) fn reset_next_episode_state(&self) {
        self.cancel_next_episode_auto_play();
        let active = self.active();
        let item = (active.video_id.clone(), active.season, active.episode);
        {
            let mut state = self.next_episode.lock();
            state.was_ended = false;
            if state.item.as_ref() != Some(&item) {
                state.item = Some(item);
                state.info = None;
                state.card_visible = false;
                state.card_dismissed = false;
                state.preload_triggered = false;
            }
        }
        self.publish_next_episode_fields();
    }

    pub(super) fn start_next_episode_lookup(self: &Arc<Self>) {
        self.refresh_next_episode_info();
    }

    /// The episode after the playing one (`nextEpisodeInfo`), from the series' episode list. Movies and
    /// the last episode have none.
    pub(super) fn refresh_next_episode_info(&self) {
        let Some(app) = self.app() else { return };
        let videos = self.episodes.lock().videos.clone();
        if !self.is_series() || videos.is_empty() {
            self.next_episode.lock().info = None;
            self.publish_next_episode_fields();
            return;
        }
        let active = self.active();
        let (Some(season), Some(episode)) = (active.season, active.episode) else { return };
        let parent_id = self.args.parent_meta_id.clone();
        let parent_type = self.args.parent_meta_type.clone();
        let repository = &app.content.episode_shuffle_repository;
        repository.ensure_loaded();
        let profile = if self.args.profile_id == app.account.profile_repository.active_profile_id() {
            repository.ui_state.value()
        } else {
            repository.read_profile(self.args.profile_id)
        };
        let shuffle = profile.settings(&parent_id, &parent_type);
        let next = if shuffle.enabled {
            let watched_keys = app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone());
            let entries = app.watch.watch_progress_repository.ui_state.with(|s| s.entries.clone());
            repository.shuffle.select(
                self.args.profile_id,
                &parent_id,
                &videos,
                shuffle.include_watched,
                &crate::content::watched_shuffle_episodes(&parent_id, &parent_type, &videos, &watched_keys),
                &crate::content::shuffle_episode_progress(&parent_id, &entries),
                crate::content::ShuffleSurface::Playback,
                Some((season, episode)),
                0,
            )
        } else {
            repository.shuffle.clear_selection(
                self.args.profile_id,
                &parent_id,
                crate::content::ShuffleSurface::Playback,
            );
            resolve_next_episode(&videos, Some(season), Some(episode))
        };
        let info = next
            .filter(|video| video.season.is_some() && video.episode.is_some())
            .map(NextEpisodeCardInfo::from_video);
        {
            let mut state = self.next_episode.lock();
            if state.info.as_ref().map(|i| &i.video.id) != info.as_ref().map(|i| &i.video.id) {
                state.preload_triggered = false;
            }
            state.info = info;
        }
        self.publish_next_episode_fields();
    }

    /// `isAtNextEpisodeThreshold`, including the source preload it starts ahead of the card.
    fn is_at_next_episode_threshold(self: &Arc<Self>, skip_intervals: &[SkipInterval]) -> bool {
        let Some(app) = self.app() else { return false };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let snapshot = self.snapshot();
        if snapshot.is_loading
            || !self.initial_seek_applied()
            || self.is_scrubbing_timeline()
            || self.error_message().is_some()
            || is_short_placeholder_duration(snapshot.duration_ms)
        {
            return false;
        }
        let preload = {
            let state = self.next_episode.lock();
            if state.preload_triggered { None } else { state.info.clone() }
        };
        if settings.preload_next_episode_sources && !offline(&app) {
            if let Some(info) = preload {
                let lead_ms = (settings.stream_auto_play_timeout_seconds as i64 * 1_000).max(10_000).min(30_000);
                let by_card = should_show_next_episode_card(
                    snapshot.position_ms + lead_ms,
                    snapshot.duration_ms,
                    skip_intervals,
                    settings.next_episode_threshold_mode,
                    settings.next_episode_threshold_percent,
                    settings.next_episode_threshold_minutes_before_end,
                );
                let by_end = snapshot.duration_ms > 0 && snapshot.duration_ms - snapshot.position_ms <= lead_ms;
                let by_post_credits = post_credits_skip_start_ms(skip_intervals, snapshot.duration_ms)
                    .is_some_and(|start| snapshot.position_ms + lead_ms >= start);
                if by_card || by_end || by_post_credits {
                    self.preload_next_episode_sources(&app, &info);
                }
            }
        }
        snapshot.is_ended
            || should_show_next_episode_card(
                snapshot.position_ms,
                snapshot.duration_ms,
                skip_intervals,
                settings.next_episode_threshold_mode,
                settings.next_episode_threshold_percent,
                settings.next_episode_threshold_minutes_before_end,
            )
    }

    /// `preloadNextEpisodeSources`
    fn preload_next_episode_sources(&self, app: &Arc<App>, info: &NextEpisodeCardInfo) {
        // The preload fills the same list the user has open for another episode.
        if self.is_showing_episode_streams() || !info.has_aired {
            return;
        }
        if std::mem::replace(&mut self.next_episode.lock().preload_triggered, true) {
            return;
        }
        self.load_next_episode_streams(app, &info.video, false);
    }

    fn load_next_episode_streams(&self, app: &Arc<App>, video: &MetaVideo, force_refresh: bool) {
        app.player_runtime.player_streams_repository.load_episode_streams(
            &self.content_type(),
            &video.id,
            video.season,
            video.episode,
            force_refresh,
            Some(&self.args.title),
            Some(&self.args.parent_meta_id),
        );
    }

    /// SleepTimerRuntime.kt `onNextEpisodeThresholdChanged`. Called from the snapshot tick with the
    /// current skip intervals.
    pub(super) fn on_next_episode_threshold_changed(self: &Arc<Self>, skip_intervals: &[SkipInterval]) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let is_ended = self.snapshot().is_ended;
        let (has_info, dismissed, automatic, visible, has_aired) = {
            let mut state = self.next_episode.lock();
            let has_aired = state.info.as_ref().is_some_and(|i| i.has_aired);
            // Reaching the end re-arms a dismissed card when auto play is on.
            let reached_end = is_ended && !std::mem::replace(&mut state.was_ended, is_ended);
            state.was_ended = is_ended;
            if reached_end && state.card_dismissed && settings.stream_auto_play_next_episode_enabled && has_aired {
                state.card_dismissed = false;
            }
            (state.info.is_some(), state.card_dismissed, state.automatic, state.card_visible, has_aired)
        };
        let should_show = has_info && !dismissed && self.is_at_next_episode_threshold(skip_intervals);
        let blocked = self.sleep_timer.lock().blocks_automatic_next_episode();
        if automatic && (!should_show || !settings.stream_auto_play_next_episode_enabled || blocked) {
            self.cancel_next_episode_auto_play();
            self.publish_next_episode_fields();
        }
        if should_show && !visible {
            self.next_episode.lock().card_visible = true;
            self.publish_next_episode_fields();
            let auto_play = settings.stream_auto_play_next_episode_enabled;
            // Only the party host advances episodes; a sleep timer already stops here.
            if self.is_party_control_locked() || blocked {
            } else if should_enter_still_watching_prompt(
                settings.still_watching_enabled,
                auto_play,
                has_aired,
                self.consecutive_auto_play_count(),
                settings.still_watching_episode_threshold,
            ) {
                self.enter_still_watching_prompt();
            } else if auto_play && has_aired {
                self.play_next_episode(true);
            }
        } else if !should_show && visible && (self.still_watching_countdown().is_none() || !has_info) {
            // Loading, scrubbing and errors briefly drop the threshold; an open prompt stays until answered.
            self.next_episode.lock().card_visible = false;
            self.cancel_still_watching_prompt();
            self.publish_next_episode_fields();
        }
    }

    /// Whether the next-episode card holds this episode, already aired.
    pub(super) fn next_episode_matches(&self, season: i32, episode: i32) -> bool {
        self.next_episode.lock().info.as_ref().is_some_and(|info| {
            info.has_aired && info.video.season == Some(season) && info.video.episode == Some(episode)
        })
    }

    /// `playNextEpisode(automatic)`
    pub fn play_next_episode(self: &Arc<Self>, automatic: bool) {
        if automatic && self.sleep_timer.lock().blocks_automatic_next_episode() {
            self.cancel_next_episode_auto_play();
            self.publish_next_episode_fields();
            return;
        }
        self.play_player_episode(None, automatic);
    }

    /// `playSelectedEpisode`: an episode the user picked, played with auto source selection.
    pub(super) fn play_selected_episode(self: &Arc<Self>, episode: MetaVideo) {
        self.cancel_next_episode_auto_play();
        {
            let mut state = self.next_episode.lock();
            state.selected = Some(episode.clone());
            state.card_dismissed = true;
        }
        self.close_episode_streams();
        self.bump_token("closeModalsToken");
        self.play_player_episode(Some(episode), false);
        self.publish_next_episode_fields();
        self.push_controls_now();
    }

    fn request_key(&self) -> RequestKey {
        let active = self.active();
        (active.url.clone(), (active.video_id.clone(), active.season, active.episode))
    }

    fn is_current_request(self: &Arc<Self>, key: &RequestKey, video_id: &str, explicit: bool, automatic: bool) -> bool {
        if self.is_disposed() || *key != self.request_key() {
            return false;
        }
        if !explicit && !self.next_episode.lock().info.as_ref().is_some_and(|i| i.video.id == video_id) {
            return false;
        }
        if !automatic {
            return true;
        }
        let Some(app) = self.app() else { return false };
        if !app.player_settings.player_settings_repository.ui_state.value().stream_auto_play_next_episode_enabled
            || self.next_episode.lock().card_dismissed
        {
            return false;
        }
        let intervals = self.current_skip_intervals();
        self.is_at_next_episode_threshold(&intervals)
    }

    /// `playPlayerEpisode` and `launchPlayerNextEpisodeAutoPlay`
    fn play_player_episode(self: &Arc<Self>, selected: Option<MetaVideo>, automatic: bool) {
        let Some(app) = self.app() else { return };
        let explicit = selected.is_some();
        let video = {
            let mut state = self.next_episode.lock();
            if state.searching || state.countdown.is_some() {
                return;
            }
            state.preload_triggered = false;
            let chosen = selected.or_else(|| state.info.as_ref().filter(|i| i.has_aired).map(|i| i.video.clone()));
            let Some(chosen) = chosen else { return };
            chosen
        };
        let key = self.request_key();
        if !self.is_current_request(&key, &video.id, explicit, automatic) {
            return;
        }
        self.next_episode.lock().automatic = automatic;

        let downloaded = app.library.downloads_repository.find_playable_download(
            &self.args.parent_meta_id,
            video.season,
            video.episode,
            Some(video.id.as_str()),
        );
        if let Some(item) = downloaded {
            self.next_episode.lock().card_dismissed = true;
            self.switch_to_downloaded_episode(item, video, automatic);
            return;
        }
        // Offline: the auto play fan-out is a network search.
        if offline(&app) {
            return;
        }
        let previous = {
            let mut state = self.next_episode.lock();
            state.searching = true;
            state.source_name = None;
            state.countdown = None;
            state.job.take()
        };
        if let Some(previous) = previous {
            previous.abort();
        }
        self.publish_next_episode_fields();

        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            let settings = app.player_settings.player_settings_repository.ui_state.value();
            let Some(me) = weak.upgrade() else { return };
            let manual_auto = settings.stream_auto_play_mode == StreamAutoPlayMode::MANUAL
                && (settings.stream_auto_play_next_episode_enabled || settings.stream_auto_play_prefer_binge_group);
            let binge_only = manual_auto
                && (!settings.stream_auto_play_next_episode_enabled
                    || !settings.stream_auto_play_next_episode_fallback_enabled)
                && settings.stream_auto_play_prefer_binge_group;
            let mode = if manual_auto { StreamAutoPlayMode::FIRST_STREAM } else { settings.stream_auto_play_mode };
            let binge_group = if settings.stream_auto_play_prefer_binge_group { me.active().binge_group.clone() } else { None };
            let title = me.args.title.clone();
            let content_type = me.content_type();
            let parent_id = me.args.parent_meta_id.clone();

            me.load_next_episode_streams(&app, &video, false);
            if mode == StreamAutoPlayMode::MANUAL {
                me.finish_next_episode_search();
                me.next_episode.lock().card_visible = false;
                me.require_manual_selection(&key, video, explicit, automatic);
                return;
            }
            drop(me);

            let debrid = app.debrid.debrid_settings_repository.snapshot();
            // Data Saver turns file sizes into bitrates with the episode's runtime.
            let runtime_seconds = video.runtime.filter(|r| *r > 0).map(|r| r as i64 * 60).or_else(|| {
                let meta = app.content.meta_details_repository.peek(&content_type, &parent_id);
                crate::library::download_filter_models::download_runtime_resolver::runtime_seconds(
                    meta.as_ref(),
                    Some(video.id.as_str()),
                )
            });
            let selector = Selector {
                mode,
                regex: if manual_auto { String::new() } else { settings.stream_auto_play_regex.clone() },
                source: if manual_auto { StreamAutoPlaySource::ALL_SOURCES } else { settings.stream_auto_play_source },
                installed: enabled_addon_display_names(&app),
                selected_addons: if manual_auto {
                    BTreeSet::new()
                } else {
                    settings.stream_auto_play_selected_addons.clone()
                },
                selected_plugins: if manual_auto {
                    BTreeSet::new()
                } else {
                    settings.stream_auto_play_selected_plugins.clone()
                },
                binge_group,
                debrid_enabled: debrid.can_resolve_playable_links(),
                resolver: debrid.active_resolver_provider_id(),
                title: title.clone(),
                prefer_titles: debrid.stream_preferences.prefer_matching_release_titles,
                data_saver: app.social.data_saver_playback_repository.active_targets(),
                runtime_seconds,
                max_resolution: app.social.data_saver_settings_repository.snapshot().max_resolution,
            };
            let prefer_binge = settings.stream_auto_play_prefer_binge_group;
            let stream = pick_next_episode_stream(
                &app,
                &selector,
                prefer_binge,
                binge_only,
                settings.stream_auto_play_timeout_seconds,
            )
            .await;

            // A debrid result that cannot be played moves on to the next source when falling back is on.
            let max_sources = if settings.stream_auto_play_fallback_active() {
                settings.stream_auto_play_fallback_max_sources
            } else {
                0
            };
            let mut tried = FallbackTried::default();
            let mut resolved: Option<StreamItem> = None;
            let mut failure_message: Option<Option<String>> = None;
            if let Some(first) = stream {
                let (app_ref, video_ref) = (&app, &video);
                let run = resolve_with_source_fallback(
                    first,
                    max_sources,
                    move |current: StreamItem| async move {
                        let result = app_ref
                            .debrid
                            .direct_debrid_playback_resolver
                            .resolve_to_playable_stream(&current, video_ref.season, video_ref.episode, false)
                            .await;
                        match result {
                            crate::debrid::DirectDebridPlayableResult::Success(stream) => {
                                SourceResolveAttempt::Resolved(stream)
                            }
                            other => SourceResolveAttempt::Failed(other),
                        }
                    },
                    |failed: &StreamItem, tried_keys: &HashSet<String>| {
                        let streams =
                            flatten(&app.player_runtime.player_streams_repository.episode_streams_state.value()).0;
                        let info_hash = failed.p2p_info_hash();
                        next_source_fallback_candidate(
                            &app,
                            &streams,
                            &settings,
                            settings.stream_auto_play_mode,
                            tried_keys,
                            Some(failed.addon_id.as_str()),
                            info_hash.as_deref(),
                            &title,
                            runtime_seconds,
                        )
                    },
                )
                .await;
                tried = run.tried;
                resolved = run.resolved;
                failure_message = run.failure.map(|failure| failure.toast_message());
            }

            let Some(me) = weak.upgrade() else { return };
            if let Some(message) = failure_message {
                if let Some(message) = message {
                    me.notify(&message);
                }
                me.load_next_episode_streams(&app, &video, true);
            }
            me.finish_next_episode_search();
            let Some(stream) = resolved else {
                me.require_manual_selection(&key, video, explicit, automatic);
                me.next_episode.lock().card_visible = false;
                me.publish_next_episode_fields();
                me.push_controls_now();
                return;
            };
            let name = stream.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| stream.addon_name.clone());
            me.next_episode.lock().source_name = Some(name.trim().to_string());
            me.publish_next_episode_fields();
            drop(me);
            if !explicit {
                for remaining in (1..=3).rev() {
                    let Some(me) = weak.upgrade() else { return };
                    me.next_episode.lock().countdown = Some(remaining);
                    me.publish_next_episode_fields();
                    me.push_controls_now();
                    drop(me);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
            let Some(me) = weak.upgrade() else { return };
            if me.is_current_request(&key, &video.id, explicit, automatic) {
                // Hidden until the new episode takes over, so the tick does not ask again meanwhile.
                me.next_episode.lock().card_dismissed = true;
                me.switch_to_episode_stream(stream, video, automatic, Some(tried));
            }
            {
                let mut state = me.next_episode.lock();
                state.card_visible = false;
                state.countdown = None;
                state.source_name = None;
            }
            me.publish_next_episode_fields();
            me.push_controls_now();
        });
        self.next_episode.lock().job = Some(job);
    }

    fn finish_next_episode_search(&self) {
        {
            let mut state = self.next_episode.lock();
            state.searching = false;
            state.selected = None;
        }
        self.publish_next_episode_fields();
        self.push_controls_now();
    }

    /// `onManualSelectionRequired`: the episode's streams are offered for the user to pick.
    fn require_manual_selection(self: &Arc<Self>, key: &RequestKey, video: MetaVideo, explicit: bool, automatic: bool) {
        if !self.is_current_request(key, &video.id, explicit, automatic) {
            return;
        }
        self.next_episode.lock().card_dismissed = true;
        self.show_episode_streams(video);
    }

    pub(super) fn next_episode_is_automatic(&self) -> bool {
        self.next_episode.lock().automatic
    }

    /// `cancelNextEpisodeAutoPlay`
    pub(super) fn cancel_next_episode_auto_play(&self) {
        let job = {
            let mut state = self.next_episode.lock();
            state.automatic = false;
            state.searching = false;
            state.selected = None;
            state.source_name = None;
            state.countdown = None;
            state.job.take()
        };
        if let Some(job) = job {
            job.abort();
        }
    }

    /// The card fields PlayerScreenRuntimeUi.kt derives, the still-watching prompt included.
    pub(super) fn publish_next_episode_fields(&self) {
        let Some(app) = self.app() else { return };
        let still_watching = self.still_watching_countdown();
        let (info, shown, selected, searching, countdown, source_name) = {
            let state = self.next_episode.lock();
            (
                state.info.clone(),
                state.card_visible || state.searching || state.countdown.is_some(),
                state.selected.clone(),
                state.searching,
                state.countdown,
                state.source_name.clone(),
            )
        };
        let info_aired = info.as_ref().is_some_and(|i| i.has_aired);
        let card = selected
            .map(|video| NextEpisodeCardInfo { video, has_aired: true })
            .or(info)
            .filter(|_| self.is_series() && (shown || still_watching.is_some()));

        let mut title = String::new();
        let mut thumbnail = String::new();
        let mut blurred = false;
        let mut status = String::new();
        if let Some(card) = &card {
            let video = &card.video;
            title = format!("S{} E{} • {}", video.season.unwrap_or(0), video.episode.unwrap_or(0), video.title);
            thumbnail = video.thumbnail.clone().unwrap_or_default();
            let blur = app.content.meta_screen_settings_repository.ui_state.with(|s| s.blur_unwatched_episodes);
            if blur {
                let completed = self.episode_progress(&app, video).is_some_and(|p| p.is_effectively_completed());
                blurred = !completed && {
                    let watched_keys = app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone());
                    !crate::watch::WatchingState::is_episode_watched_in(
                        &app,
                        &watched_keys,
                        &self.args.parent_meta_type,
                        &self.args.parent_meta_id,
                        video,
                    )
                };
            }
            status = if let Some(remaining) = still_watching {
                format!("Stopping in {remaining}")
            } else if !card.has_aired {
                format!("Airs {}", video.released.as_deref().unwrap_or("TBA"))
            } else if searching {
                "Finding source…".to_string()
            } else {
                match (source_name.filter(|n| !n.trim().is_empty()), countdown) {
                    (Some(name), Some(seconds)) => format!("Playing via {name} in {seconds}s…"),
                    _ => String::new(),
                }
            };
        }
        let aired = card.as_ref().is_some_and(|c| c.has_aired);
        self.set_control_scalar("nextEpisodeVisible", json!(card.is_some()));
        self.set_control_scalar(
            "nextEpisodeHeaderLabel",
            json!(if still_watching.is_some() { "Are you still watching?" } else { "Next Episode" }),
        );
        self.set_control_scalar("nextEpisodeTitle", json!(title));
        self.set_control_scalar("nextEpisodeThumbnail", json!(thumbnail));
        self.set_control_scalar("nextEpisodeThumbnailBlurred", json!(blurred));
        self.set_control_scalar("nextEpisodeStatus", json!(status));
        self.set_control_scalar("nextEpisodeActionLabel", json!(if aired { "Play" } else { "Unaired" }));
        self.set_control_scalar("nextEpisodePlayable", json!(info_aired));
        self.set_control_scalar("nextEpisodeExitLabel", json!(if still_watching.is_some() { "Exit" } else { "" }));
    }
}

/// The wait for a stream to pick: a preferred one (same binge group) at once, any one after the
/// configured delay, and whatever there is when the hard limit passes.
async fn pick_next_episode_stream(
    app: &Arc<App>,
    selector: &Selector,
    prefer_binge: bool,
    binge_only: bool,
    timeout_seconds: i32,
) -> Option<StreamItem> {
    use NextEpisodeStreamSelectionDecision as Decision;
    let mut coordinator = NextEpisodeStreamSelectionCoordinator::new(
        |streams: &[StreamItem]| selector.select(streams, prefer_binge, binge_only),
        |streams: &[StreamItem]| {
            if selector.binge_group.is_none() || !prefer_binge {
                None
            } else {
                selector.select(streams, true, true)
            }
        },
    );
    let mut states = app.player_runtime.player_streams_repository.episode_streams_state.subscribe();
    let mut decision = Decision::Waiting;

    if (1..=30).contains(&timeout_seconds) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds as u64);
        while decision == Decision::Waiting {
            let state = states.borrow_and_update().clone();
            let (streams, loading) = flatten(&state);
            decision = coordinator.on_streams_changed(&streams, loading);
            if decision != Decision::Waiting {
                break;
            }
            tokio::select! {
                changed = states.changed() => if changed.is_err() { break },
                _ = tokio::time::sleep_until(deadline) => break,
            }
        }
    }
    if decision == Decision::Waiting {
        let state = states.borrow_and_update().clone();
        let (streams, loading) = flatten(&state);
        decision = coordinator.on_selection_delay_elapsed(&streams, loading);
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(NEXT_EPISODE_HARD_TIMEOUT_MS);
    while decision == Decision::Waiting {
        tokio::select! {
            changed = states.changed() => if changed.is_err() { break },
            _ = tokio::time::sleep_until(deadline) => break,
        }
        let state = states.borrow_and_update().clone();
        let (streams, loading) = flatten(&state);
        decision = coordinator.on_streams_changed(&streams, loading);
    }
    match decision {
        Decision::Selected(stream) => Some(stream),
        Decision::ManualSelection => None,
        Decision::Waiting => {
            let state = states.borrow().clone();
            selector.select(&flatten(&state).0, prefer_binge, binge_only)
        }
    }
}

#[cfg(test)]
mod tests {
    //! PlayerNextEpisodeStreamSelectionTest.kt, the next-episode cases of PlayerScreenRuntimeStateTest.kt and
    //! SleepTimerTest.kt's automatic play cases.
    use super::*;
    use crate::player_runtime::session::PlaybackArgs;
    use crate::player_runtime::{
        PlayerPlaybackSnapshot, SleepTimerOption, SleepTimerPhase, SleepTimerState, STILL_WATCHING_COUNTDOWN_SECONDS,
    };
    use serde_json::json;

    fn stream(name: &str, addon_id: &str, binge_group: &str) -> StreamItem {
        serde_json::from_value(json!({
            "name": name,
            "url": format!("https://example.com/{addon_id}.mp4"),
            "addonName": name,
            "addonId": addon_id,
            "behaviorHints": { "bingeGroup": binge_group }
        }))
        .expect("stream")
    }

    fn current_group(streams: &[StreamItem]) -> Option<StreamItem> {
        streams.iter().find(|s| s.behavior_hints.binge_group.as_deref() == Some("current")).cloned()
    }

    #[test]
    fn the_selection_keeps_waiting_while_the_matching_source_loads() {
        let unrelated = stream("Fast", "fast", "other");
        let matching = stream("Current", "current", "current");
        let mut coordinator = NextEpisodeStreamSelectionCoordinator::new(current_group, current_group);
        let partial = [unrelated.clone()];
        assert_eq!(coordinator.on_streams_changed(&partial, true), NextEpisodeStreamSelectionDecision::Waiting);
        assert_eq!(coordinator.on_selection_delay_elapsed(&partial, true), NextEpisodeStreamSelectionDecision::Waiting);
        assert_eq!(
            coordinator.on_streams_changed(&[unrelated, matching.clone()], false),
            NextEpisodeStreamSelectionDecision::Selected(matching)
        );
    }

    #[test]
    fn after_the_delay_an_available_match_is_used_at_once() {
        let matching = stream("Current", "current", "current");
        let mut coordinator = NextEpisodeStreamSelectionCoordinator::new(current_group, current_group);
        assert_eq!(
            coordinator.on_selection_delay_elapsed(&[matching.clone()], true),
            NextEpisodeStreamSelectionDecision::Selected(matching)
        );
    }

    #[test]
    fn a_finished_search_without_a_match_asks_the_user() {
        let mut coordinator = NextEpisodeStreamSelectionCoordinator::new(current_group, current_group);
        assert_eq!(
            coordinator.on_streams_changed(&[stream("Fast", "fast", "other")], false),
            NextEpisodeStreamSelectionDecision::ManualSelection
        );
    }

    fn video(id: &str, episode: i32) -> MetaVideo {
        serde_json::from_value(json!({
            "id": id, "title": "Next", "season": 1, "episode": episode, "released": "2001-01-01"
        }))
        .expect("video")
    }

    fn session() -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Show".to_string(),
                source_url: "https://example.com/video.mp4".to_string(),
                parent_meta_id: "tt123".to_string(),
                parent_meta_type: "series".to_string(),
                video_id: "tt123:1:2".to_string(),
                season_number: Some(1),
                episode_number: Some(2),
                ..Default::default()
            },
        );
        (app, session)
    }

    fn near_the_end() -> (Arc<App>, Arc<PlaybackSession>) {
        let (app, session) = session();
        app.player_settings.player_settings_repository.set_stream_auto_play_next_episode_enabled(true);
        session.set_snapshot_for_test(PlayerPlaybackSnapshot {
            is_loading: false,
            is_playing: true,
            duration_ms: 1_000_000,
            position_ms: 995_000,
            ..Default::default()
        });
        session.next_episode.lock().info = Some(NextEpisodeCardInfo::from_video(video("tt123:1:3", 3)));
        (app, session)
    }

    #[tokio::test]
    async fn a_sleep_timer_shows_up_next_without_starting_it() {
        let timers = [
            SleepTimerState { stop_after_episode: true, ..Default::default() },
            SleepTimerState {
                option: SleepTimerOption::EndOfEpisode,
                phase: SleepTimerPhase::Armed,
                ..Default::default()
            },
            SleepTimerState { phase: SleepTimerPhase::Fading, ..Default::default() },
            SleepTimerState { phase: SleepTimerPhase::Stopped, ..Default::default() },
        ];
        for timer in timers {
            let (app, session) = near_the_end();
            app.player_settings.player_settings_repository.set_still_watching_enabled(true);
            for _ in 0..3 {
                session.count_episode_switch(true);
            }
            *session.sleep_timer.lock() = timer;
            session.next_episode.lock().automatic = true;
            session.on_next_episode_threshold_changed(&[]);
            session.play_next_episode(true);
            let state = session.next_episode.lock();
            assert!(state.card_visible);
            assert!(!state.automatic && !state.searching && state.job.is_none());
            drop(state);
            assert_eq!(session.still_watching_countdown(), None);
        }
    }

    #[tokio::test]
    async fn enough_auto_played_episodes_ask_if_you_are_still_watching() {
        let (app, session) = near_the_end();
        app.player_settings.player_settings_repository.set_still_watching_enabled(true);
        for _ in 0..3 {
            session.count_episode_switch(true);
        }
        session.on_next_episode_threshold_changed(&[]);
        assert!(session.next_episode.lock().card_visible);
        assert_eq!(session.still_watching_countdown(), Some(STILL_WATCHING_COUNTDOWN_SECONDS));
        assert!(!session.should_play_now());
        assert!(session.next_episode.lock().job.is_none());
        session.cancel_still_watching_prompt();
    }

    #[tokio::test]
    async fn tapping_next_episode_again_keeps_the_running_search() {
        let (_app, session) = near_the_end();
        {
            let mut state = session.next_episode.lock();
            state.searching = true;
            state.job = Some(tokio::spawn(std::future::pending::<()>()));
        }
        session.play_next_episode(false);
        {
            let mut state = session.next_episode.lock();
            state.searching = false;
            state.countdown = Some(2);
        }
        session.play_next_episode(false);
        assert!(session.next_episode.lock().job.as_ref().is_some_and(|job| !job.is_finished()));
        session.cancel_next_episode_auto_play();
    }

    /// The threshold half of PlayerScreenRuntimeStateTest's ended-snapshot case.
    #[tokio::test]
    async fn an_ended_snapshot_reaches_the_next_episode_threshold_only_with_a_real_duration() {
        let (_app, session) = session();
        for (duration_ms, reached) in [(30_000, false), (121_000, true)] {
            session.set_snapshot_for_test(PlayerPlaybackSnapshot {
                is_loading: false,
                is_ended: true,
                duration_ms,
                ..Default::default()
            });
            assert_eq!(session.is_at_next_episode_threshold(&[]), reached, "{duration_ms}");
        }
    }

    #[tokio::test]
    async fn picking_an_episode_with_regex_auto_play_cancels_the_running_search() {
        let (app, session) = near_the_end();
        app.player_settings.player_settings_repository.set_stream_auto_play_mode(StreamAutoPlayMode::REGEX_MATCH);
        let old = tokio::spawn(std::future::pending::<()>());
        let old_task = old.abort_handle();
        {
            let mut state = session.next_episode.lock();
            state.countdown = Some(2);
            state.job = Some(old);
        }
        session.play_selected_episode(video("tt123:3:8", 8));
        {
            let state = session.next_episode.lock();
            assert!(state.searching);
            assert_eq!(state.selected.as_ref().map(|v| v.id.as_str()), Some("tt123:3:8"));
            assert_eq!(state.countdown, None);
        }
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        assert!(old_task.is_finished());
        session.cancel_next_episode_auto_play();
        assert!(session.next_episode.lock().selected.is_none());
    }

    #[tokio::test]
    async fn picking_an_episode_replaces_a_pending_auto_play() {
        let (app, session) = near_the_end();
        app.player_settings.player_settings_repository.set_stream_auto_play_mode(StreamAutoPlayMode::FIRST_STREAM);
        session.next_episode.lock().countdown = Some(2);
        session.play_selected_episode(video("tt123:3:8", 8));
        {
            let state = session.next_episode.lock();
            assert!(state.searching);
            assert_eq!(state.selected.as_ref().map(|v| v.id.as_str()), Some("tt123:3:8"));
            assert_eq!(state.countdown, None);
        }
        assert_eq!(session.control_scalar("closeModalsToken"), Some(json!(1)));
        session.cancel_next_episode_auto_play();
        assert!(session.next_episode.lock().selected.is_none());
    }
}
