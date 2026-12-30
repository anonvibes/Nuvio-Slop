//! Next-episode card and auto play of the headless player runtime (PlayerNextEpisodeAutoPlay.kt:
//! `isAtNextEpisodeThreshold`, `cancelNextEpisodeAutoPlay`, `preloadNextEpisodeSources`;
//! SleepTimerRuntime.kt `onNextEpisodeThresholdChanged`; PlayerScreenRuntimeSourceActions.kt
//! `playNextEpisode`) and the stream choice rule (PlayerNextEpisodeStreamSelection.kt).
//!
//! Not ported yet: the in-place episode switch (`switchToEpisodeStream` / `switchToDownloadedEpisode`,
//! which re-open the native player on another source) and the stream pick with debrid fallback. When the
//! card asks to play the next episode, the episode's streams are searched (so the episodes panel is filled)
//! and the request is logged; playback of the current episode carries on.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;

use crate::content::MetaVideo;
use crate::player_runtime::player_next_episode_rules::{
    has_episode_aired, post_credits_skip_start_ms, resolve_next_episode, should_show_next_episode_card,
};
use crate::player_runtime::{should_enter_still_watching_prompt, SkipInterval};
use crate::watch::is_short_placeholder_duration;

use super::session::PlaybackSession;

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

/// The Kotlin runtime's `NextEpisodeInfo` subset the card needs.
#[derive(Clone, Debug, Default)]
pub struct NextEpisodeCardInfo {
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub title: String,
    pub thumbnail: Option<String>,
    pub has_aired: bool,
}

impl NextEpisodeCardInfo {
    pub fn from_video(video: &MetaVideo) -> Self {
        Self {
            video_id: video.id.clone(),
            season: video.season,
            episode: video.episode,
            title: video.title.clone(),
            thumbnail: video.thumbnail.clone(),
            has_aired: has_episode_aired(video.released.as_deref()),
        }
    }
}

/// Per-playback next-episode state (`nextEpisodeInfo`, `showNextEpisodeCard`, `nextEpisodeCardDismissed`,
/// `nextEpisodeAutoPlayAutomatic`, `nextEpisodeAutoPlaySearching`, `nextEpisodePreloadTriggered`).
#[derive(Default)]
struct NextEpisodeState {
    info: Option<NextEpisodeCardInfo>,
    card_visible: bool,
    card_dismissed: bool,
    automatic: bool,
    searching: bool,
    preload_triggered: bool,
    /// Last published card fields, so the controls are pushed only on a change.
    published: Option<(bool, String)>,
}

/// Kept outside `PlaybackSession` so the session struct needs no new field: keyed by session address.
static STATES: Mutex<Vec<(usize, NextEpisodeState)>> = Mutex::new(Vec::new());

fn key(session: &PlaybackSession) -> usize {
    session as *const PlaybackSession as usize
}

fn with_state<R>(session: &PlaybackSession, f: impl FnOnce(&mut NextEpisodeState) -> R) -> R {
    let k = key(session);
    let mut states = STATES.lock();
    if let Some(pos) = states.iter().position(|(id, _)| *id == k) {
        return f(&mut states[pos].1);
    }
    states.push((k, NextEpisodeState::default()));
    let last = states.len() - 1;
    f(&mut states[last].1)
}

impl PlaybackSession {
    /// Returns true when `kind` was a next-episode card event. Runs after the still-watching handler,
    /// which claims `playNextEpisode` while its prompt is open.
    pub(super) fn handle_next_episode_control(self: &Arc<Self>, kind: &str, _value: f64) -> bool {
        match kind {
            "playNextEpisode" => self.play_next_episode(false),
            "dismissNextEpisode" => {
                // PlayerScreenRuntimeUi.kt: dismissing hides the card until the next threshold crossing.
                self.cancel_next_episode_auto_play();
                with_state(self, |s| {
                    s.card_dismissed = true;
                    s.card_visible = false;
                });
                self.publish_next_episode_fields();
            }
            _ => return false,
        }
        true
    }

    /// Sets the episode after this one from the series' episode list (`resolveNextEpisode` in
    /// PlayerScreenRuntimeEffects.kt). Movies and the last episode clear the card.
    pub fn set_next_episode_videos(self: &Arc<Self>, videos: &[MetaVideo]) {
        let info = resolve_next_episode(videos, self.args.season_number, self.args.episode_number)
            .map(|video| NextEpisodeCardInfo::from_video(&video));
        self.set_next_episode_info(info);
    }

    /// Reads the series' episode list (the details cache first, as PlayerScreenRuntimeEffects.kt reads
    /// `MetaDetailsRepository`) and fills the next-episode card. Movies have no card.
    pub(super) fn start_next_episode_lookup(self: &Arc<Self>) {
        let content_type = if self.args.content_type.is_empty() { &self.args.parent_meta_type } else { &self.args.content_type };
        if content_type.eq_ignore_ascii_case("movie") || self.args.parent_meta_id.is_empty() || self.args.episode_number.is_none() {
            return;
        }
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            let Some(me) = weak.upgrade() else { return };
            let Some(app) = me.app() else { return };
            let r#type = me.args.parent_meta_type.clone();
            let id = me.args.parent_meta_id.clone();
            drop(me);
            let repository = &app.content.meta_details_repository;
            let details = match repository.peek(&r#type, &id) {
                Some(details) => Some(details),
                None => repository.fetch(&r#type, &id, true).await,
            };
            let Some(details) = details else { return };
            let Some(me) = weak.upgrade() else { return };
            me.set_next_episode_videos(&details.videos);
        });
    }

    pub fn set_next_episode_info(self: &Arc<Self>, info: Option<NextEpisodeCardInfo>) {
        with_state(self, |s| {
            s.info = info;
            s.preload_triggered = false;
        });
        self.publish_next_episode_fields();
    }

    /// `isAtNextEpisodeThreshold`, including the source preload it starts ahead of the card.
    fn is_at_next_episode_threshold(self: &Arc<Self>, skip_intervals: &[SkipInterval]) -> bool {
        let Some(app) = self.app() else { return false };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let snapshot = self.snapshot();
        if snapshot.is_loading
            || self.is_scrubbing_timeline()
            || self.error_message().is_some()
            || is_short_placeholder_duration(snapshot.duration_ms)
        {
            return false;
        }
        let info = with_state(self, |s| if s.preload_triggered { None } else { s.info.clone() });
        if settings.preload_next_episode_sources {
            if let Some(info) = info {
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
                    self.preload_next_episode_sources(&info);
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
    fn preload_next_episode_sources(self: &Arc<Self>, info: &NextEpisodeCardInfo) {
        if !info.has_aired {
            return;
        }
        if with_state(self, |s| std::mem::replace(&mut s.preload_triggered, true)) {
            return;
        }
        self.load_next_episode_streams(info);
    }

    fn load_next_episode_streams(&self, info: &NextEpisodeCardInfo) {
        let Some(app) = self.app() else { return };
        let r#type = if self.args.content_type.is_empty() { &self.args.parent_meta_type } else { &self.args.content_type };
        app.player_runtime.player_streams_repository.load_episode_streams(
            r#type,
            &info.video_id,
            info.season,
            info.episode,
            false,
            Some(&self.args.title),
            Some(&self.args.parent_meta_id),
        );
    }

    /// SleepTimerRuntime.kt `onNextEpisodeThresholdChanged`. Call it from the snapshot tick with the
    /// current skip intervals.
    pub(super) fn on_next_episode_threshold_changed(self: &Arc<Self>, skip_intervals: &[SkipInterval]) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let (has_info, dismissed, automatic, visible, has_aired) = with_state(self, |s| {
            (s.info.is_some(), s.card_dismissed, s.automatic, s.card_visible, s.info.as_ref().is_some_and(|i| i.has_aired))
        });
        // PlayerScreenRuntimeEffects.kt: reaching the end re-arms a dismissed card when auto play is on.
        let snapshot = self.snapshot();
        let dismissed = if snapshot.is_ended && dismissed && settings.stream_auto_play_next_episode_enabled && has_aired {
            with_state(self, |s| s.card_dismissed = false);
            false
        } else {
            dismissed
        };
        let should_show = has_info && !dismissed && self.is_at_next_episode_threshold(skip_intervals);
        let blocked = self.sleep_timer.lock().blocks_automatic_next_episode();
        if automatic && (!should_show || !settings.stream_auto_play_next_episode_enabled || blocked) {
            self.cancel_next_episode_auto_play();
        }
        if should_show && !visible {
            with_state(self, |s| s.card_visible = true);
            self.publish_next_episode_fields();
            let auto_play = settings.stream_auto_play_next_episode_enabled;
            if blocked {
                // A sleep timer already stops here, so there is nothing to ask.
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
            with_state(self, |s| s.card_visible = false);
            self.cancel_still_watching_prompt();
            self.publish_next_episode_fields();
        }
    }

    /// `playNextEpisode(automatic)` / `playPlayerEpisode`.
    pub fn play_next_episode(self: &Arc<Self>, automatic: bool) {
        if automatic && self.sleep_timer.lock().blocks_automatic_next_episode() {
            self.cancel_next_episode_auto_play();
            return;
        }
        let info = with_state(self, |s| {
            if s.searching {
                return None;
            }
            let info = s.info.clone().filter(|i| i.has_aired)?;
            s.preload_triggered = false;
            s.automatic = automatic;
            s.searching = true;
            Some(info)
        });
        let Some(info) = info else { return };
        self.load_next_episode_streams(&info);
        crate::core::log::line(
            "PlayerRuntime",
            &format!(
                "next episode requested ({}); switching episode in place is not ported yet, playback carries on",
                if automatic { "auto play" } else { "card" }
            ),
        );
        // Without the switch the request ends here: the card goes away the way it does after a pick.
        with_state(self, |s| {
            s.searching = false;
            s.card_visible = false;
            s.card_dismissed = true;
        });
        self.publish_next_episode_fields();
    }

    /// `cancelNextEpisodeAutoPlay`
    pub(super) fn cancel_next_episode_auto_play(&self) {
        with_state(self, |s| {
            s.automatic = false;
            s.searching = false;
        });
    }

    pub(super) fn drop_next_episode_state(&self) {
        let k = key(self);
        STATES.lock().retain(|(id, _)| *id != k);
    }

    fn publish_next_episode_fields(&self) {
        // The still-watching prompt uses the same card; leave it alone while the prompt is open.
        if self.still_watching_countdown().is_some() {
            return;
        }
        let (visible, title, thumbnail, playable, changed) = with_state(self, |s| {
            let visible = s.card_visible && s.info.is_some();
            let title = match &s.info {
                Some(info) => match (info.season, info.episode) {
                    (Some(season), Some(episode)) if !info.title.trim().is_empty() => format!("S{season} E{episode} • {}", info.title),
                    (Some(season), Some(episode)) => format!("S{season} E{episode}"),
                    _ => info.title.clone(),
                },
                None => String::new(),
            };
            let playable = s.info.as_ref().is_some_and(|i| i.has_aired);
            let thumbnail = s.info.as_ref().and_then(|i| i.thumbnail.clone()).unwrap_or_default();
            let next = (visible, title.clone());
            let changed = s.published.as_ref() != Some(&next);
            s.published = Some(next);
            (visible, title, thumbnail, playable, changed)
        });
        if !changed {
            return;
        }
        self.set_control_scalar("nextEpisodeVisible", json!(visible));
        self.set_control_scalar("nextEpisodeHeaderLabel", json!("Next episode"));
        self.set_control_scalar("nextEpisodeTitle", json!(title));
        self.set_control_scalar("nextEpisodeThumbnail", json!(thumbnail));
        self.set_control_scalar("nextEpisodeStatus", json!(if playable { "" } else { "Not aired yet" }));
        self.set_control_scalar("nextEpisodeActionLabel", json!("Play"));
        self.set_control_scalar("nextEpisodePlayable", json!(playable));
        self.set_control_scalar("nextEpisodeExitLabel", json!(""));
        self.push_controls_now();
    }
}
