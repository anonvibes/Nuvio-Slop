//! Tracking scrobbles and add-on player events of the running playback
//! (PlayerScreenRuntimePlaybackActions.kt and the progress effect of BindPlayerUiVisibilityEffects).

use std::sync::Arc;

use tokio::task::JoinHandle;

use crate::app::App;
use crate::content::{AddonPlayerAction, AddonPlayerEventTarget};
use crate::tracking::{build_tracking_media_reference, TrackingMediaReference, TrackingScrobbleAction, TrackingScrobbleEvent};
use crate::watch::is_short_placeholder_duration;

use super::skip::player_next_episode_rules::OUTRO_SEGMENT_TYPES;

use super::session::PlaybackSession;

/// `shouldSendStopScrobble`
pub fn should_send_stop_scrobble(has_active_scrobble: bool, progress_percent: f32) -> bool {
    has_active_scrobble || progress_percent >= 80.0
}

/// `shouldUpdateTrackingScrobbleAfterSeek`
pub fn should_update_tracking_scrobble_after_seek(has_active_scrobble: bool, progress_percent: f32) -> bool {
    has_active_scrobble && (1.0..80.0).contains(&progress_percent)
}

#[derive(Default)]
pub struct ScrobbleState {
    pending_seek_scrobble: bool,
    start_requested: bool,
    sent_completion: bool,
    /// A "watching now" start went out for a playback that was already past the completion bar.
    sent_start_above_bar: bool,
    /// A session was opened below the bar, even if a pause has since closed it.
    opened_session: bool,
    start_percent: Option<f32>,
    media: Option<TrackingMediaReference>,
    last_addon_action: Option<AddonPlayerAction>,
    active_addon_target: Option<AddonPlayerEventTarget>,
    /// The last send; the next one waits for it so a stop never overtakes its start.
    sending: Option<JoinHandle<()>>,
}

impl PlaybackSession {
    /// The per-item part of `resetIdentityStateIfNeeded`. The add-on target stays until a STOP is sent.
    pub(super) fn reset_scrobble_state(&self) {
        let mut events = self.events.lock();
        events.pending_seek_scrobble = false;
        events.start_requested = false;
        events.sent_completion = false;
        events.sent_start_above_bar = false;
        events.opened_session = false;
        events.start_percent = None;
        events.media = None;
    }

    pub(super) fn set_pending_seek_scrobble(&self, pending: bool) {
        self.events.lock().pending_seek_scrobble = pending;
    }

    /// `currentPlaybackProgressPercent`
    fn current_progress_percent(&self) -> f32 {
        let snapshot = self.snapshot();
        if snapshot.duration_ms <= 0 {
            return 0.0;
        }
        ((snapshot.position_ms as f32 / snapshot.duration_ms as f32) * 100.0).clamp(0.0, 100.0)
    }

    /// `currentTrackingMedia()`: a media server item is named by its IMDb id, never by the server's id.
    fn build_current_media(&self) -> TrackingMediaReference {
        let active = self.active();
        let args = &self.args;
        let content_type = self.content_type();
        let mut parent_meta_id = args.parent_meta_id.clone();
        let mut video_id = Some(active.video_id.clone()).filter(|v| !v.is_empty());
        let mut title = args.title.clone();
        if crate::servers::ServerItemRef::is_server_id(Some(args.parent_meta_id.as_str())) {
            let imdb_id = self
                .app()
                .and_then(|app| app.content.meta_details_repository.peek(&args.parent_meta_type, &args.parent_meta_id))
                .and_then(|meta| meta.imdb_id)
                .filter(|id| id.starts_with("tt"));
            match imdb_id {
                Some(imdb_id) => {
                    parent_meta_id = imdb_id;
                    video_id = None;
                }
                None => title = String::new(),
            }
        }
        build_tracking_media_reference(
            &content_type,
            &parent_meta_id,
            video_id.as_deref(),
            Some(title.as_str()),
            None,
            active.season,
            active.episode,
            active.episode_title.as_deref(),
        )
    }

    /// Where the credits start (5 seconds early), as a percentage of this playback.
    fn content_end_percent(&self) -> Option<f64> {
        let duration_ms = self.snapshot().duration_ms;
        if duration_ms <= 0 {
            return None;
        }
        let start = self
            .current_skip_intervals()
            .iter()
            .filter(|i| i.r#type == "movie-credits" || OUTRO_SEGMENT_TYPES.contains(&i.r#type.as_str()))
            .map(|i| i.start_time)
            .min_by(f64::total_cmp)?;
        let start_ms = start * 1_000.0;
        if !start_ms.is_finite() || start_ms <= 0.0 || start_ms >= duration_ms as f64 {
            return None;
        }
        Some(((start_ms - 5_000.0) / duration_ms as f64 * 100.0).max(0.0))
    }

    /// Sends one scrobble after the previous one.
    fn send_scrobble(&self, action: TrackingScrobbleAction, media: TrackingMediaReference, percent: f32, seek: bool) {
        self.send_scrobble_event(action, TrackingScrobbleEvent::new(media, percent as f64), seek);
    }

    fn send_scrobble_event(&self, action: TrackingScrobbleAction, event: TrackingScrobbleEvent, seek: bool) {
        let Some(app) = self.app() else { return };
        let profile_id = self.args.profile_id;
        let mut events = self.events.lock();
        let previous = events.sending.take();
        events.sending = Some(tokio::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let coordinator = &app.tracking.tracking_scrobble_coordinator;
            if seek {
                coordinator.scrobble_seek(profile_id, action, &event).await;
            } else {
                coordinator.scrobble(profile_id, action, &event).await;
            }
        }));
    }

    /// `emitTrackingScrobbleStart`
    fn emit_scrobble_start(&self) {
        if is_short_placeholder_duration(self.snapshot().duration_ms) {
            return;
        }
        let percent = self.current_progress_percent();
        // Past the bar the start only says "watching now": it opens no session.
        let above_bar = percent >= 80.0;
        {
            let mut events = self.events.lock();
            if above_bar {
                if events.sent_start_above_bar {
                    return;
                }
            } else {
                events.sent_start_above_bar = false;
                events.opened_session = true;
                events.start_percent = Some(percent);
                if events.start_requested {
                    return;
                }
            }
        }
        let media = self.build_current_media();
        if !media.has_resolvable_identity() {
            return;
        }
        {
            let mut events = self.events.lock();
            events.sent_completion = false;
            if above_bar {
                events.sent_start_above_bar = true;
                events.start_percent = Some(percent);
            } else {
                events.start_requested = true;
            }
            events.media = Some(media.clone());
        }
        let mut event = TrackingScrobbleEvent::new(media, percent as f64);
        event.sessionless = above_bar;
        event.has_playback_session = !above_bar;
        self.send_scrobble_event(TrackingScrobbleAction::Start, event, false);
    }

    /// `emitTrackingScrobbleTerminal`
    fn emit_scrobble_terminal(&self, action: TrackingScrobbleAction, progress_percent: Option<f32>) {
        if is_short_placeholder_duration(self.snapshot().duration_ms) {
            return;
        }
        let percent = progress_percent.unwrap_or_else(|| self.current_progress_percent());
        let content_end_percent = self.content_end_percent();
        let (active, above, opened, start_percent) = {
            let events = self.events.lock();
            (events.start_requested, events.sent_start_above_bar, events.opened_session, events.start_percent)
        };
        let pause = action == TrackingScrobbleAction::Pause;
        let allowed = if pause { active || above } else { should_send_stop_scrobble(active || above, percent) };
        if !allowed {
            return;
        }
        // Trackers that record a watch on a stop must not hear about a playback no session owns.
        let sessionless = if pause {
            !active && above
        } else {
            !opened || (!active && above && percent < 80.0)
        };
        let remembered = self.events.lock().media.take();
        let media = remembered.unwrap_or_else(|| self.build_current_media());
        if media.has_resolvable_identity() {
            let mut event = TrackingScrobbleEvent::new(media, percent as f64);
            event.content_end_percent = content_end_percent;
            event.sessionless = sessionless;
            event.has_playback_session = opened;
            event.start_progress_percent = start_percent.map(f64::from);
            self.send_scrobble_event(action, event, false);
        }
        let mut events = self.events.lock();
        events.start_requested = false;
        events.sent_start_above_bar = false;
        events.pending_seek_scrobble = false;
    }

    /// `emitStopScrobbleForCurrentProgress`
    fn emit_stop_scrobble_for_current_progress(&self) {
        if is_short_placeholder_duration(self.snapshot().duration_ms) {
            return;
        }
        // A playback that reached its natural end counts as 100%.
        let percent = if self.snapshot().is_ended { 100.0 } else { self.current_progress_percent() };
        {
            let mut events = self.events.lock();
            if !should_send_stop_scrobble(events.start_requested || events.sent_start_above_bar, percent) {
                return;
            }
            if percent >= 80.0 {
                if events.sent_completion {
                    return;
                }
                events.sent_completion = true;
            }
        }
        self.emit_scrobble_terminal(TrackingScrobbleAction::Stop, Some(percent));
    }

    /// `emitBackgroundStopScrobble`: paused in the credits with the app in the background.
    pub(super) fn emit_background_stop_scrobble(&self) {
        if self.current_progress_percent() < 80.0 {
            return;
        }
        self.emit_stop_scrobble_for_current_progress();
    }

    /// The app left the foreground (`ON_STOP`).
    pub(super) fn on_app_hidden(&self) {
        let snapshot = self.snapshot();
        if !snapshot.is_playing && !snapshot.is_loading {
            self.emit_background_stop_scrobble();
        }
    }

    /// `emitTrackingSeekScrobbleStart`
    fn emit_seek_scrobble_start(&self) {
        if is_short_placeholder_duration(self.snapshot().duration_ms) {
            return;
        }
        let remembered = self.events.lock().media.clone();
        let media = remembered.unwrap_or_else(|| self.build_current_media());
        if !media.has_resolvable_identity() {
            return;
        }
        let percent = self.current_progress_percent();
        self.send_scrobble(TrackingScrobbleAction::Start, media, percent, true);
    }

    /// `emitAddonPlayerEvent`
    fn emit_addon_player_event(&self, app: &Arc<App>, action: AddonPlayerAction) {
        let snapshot = self.snapshot();
        let duration_ms = snapshot.duration_ms;
        if is_short_placeholder_duration(duration_ms) {
            return;
        }
        let position_ms = snapshot.position_ms;
        let session = self.playback_session();
        let target = AddonPlayerEventTarget { type_: session.content_type, video_id: session.video_id };
        let dispatcher = &app.content.addon_event_dispatcher;
        let mut events = self.events.lock();
        if action == AddonPlayerAction::Stop {
            let Some(active) = events.active_addon_target.take() else { return };
            events.last_addon_action = None;
            dispatcher.player(active, AddonPlayerAction::Stop, position_ms, duration_ms);
            return;
        }
        if let Some(active) = events.active_addon_target.clone().filter(|a| *a != target) {
            dispatcher.player(active, AddonPlayerAction::Stop, position_ms, duration_ms);
            events.active_addon_target = None;
            events.last_addon_action = None;
        }
        if action == AddonPlayerAction::Pause && events.active_addon_target.is_none() {
            return;
        }
        events.active_addon_target = Some(target.clone());
        events.last_addon_action = Some(action);
        dispatcher.player(target, action, position_ms, duration_ms);
    }

    /// The scrobble and add-on halves of `flushWatchProgress`.
    pub(super) fn emit_flush_events(&self, app: &Arc<App>, action: TrackingScrobbleAction) {
        match action {
            TrackingScrobbleAction::Pause => {
                self.emit_scrobble_terminal(TrackingScrobbleAction::Pause, None);
                self.emit_addon_player_event(app, AddonPlayerAction::Pause);
            }
            TrackingScrobbleAction::Stop => {
                self.emit_stop_scrobble_for_current_progress();
                self.emit_addon_player_event(app, AddonPlayerAction::Stop);
            }
            TrackingScrobbleAction::Start => {}
        }
    }

    /// The play-state half of the progress effect.
    pub(super) fn on_playing_changed(&self, previous_is_playing: bool, is_playing: bool) {
        let Some(app) = self.app() else { return };
        if !previous_is_playing && is_playing {
            self.emit_addon_player_event(&app, AddonPlayerAction::Start);
        }
        let pending = {
            let mut events = self.events.lock();
            let pending = is_playing && events.pending_seek_scrobble;
            if pending {
                events.pending_seek_scrobble = false;
            }
            pending
        };
        if pending {
            if self.events.lock().start_requested {
                self.emit_seek_scrobble_start();
            } else {
                self.emit_scrobble_start();
            }
        } else if !previous_is_playing && is_playing {
            self.emit_scrobble_start();
        }
    }

    /// The rest of `scheduleProgressSyncAfterSeek`, after the progress was saved.
    pub(super) fn after_seek_events(&self, restart_scrobble: bool) {
        let Some(app) = self.app() else { return };
        let last = self.events.lock().last_addon_action;
        if let Some(action) = last {
            self.emit_addon_player_event(&app, action);
        }
        let percent = self.current_progress_percent();
        if !should_update_tracking_scrobble_after_seek(self.events.lock().start_requested, percent) {
            return;
        }
        let remembered = self.events.lock().media.clone();
        let media = remembered.unwrap_or_else(|| self.build_current_media());
        if !media.has_resolvable_identity() || is_short_placeholder_duration(self.snapshot().duration_ms) {
            return;
        }
        self.send_scrobble(TrackingScrobbleAction::Stop, media.clone(), percent, true);
        let snapshot = self.snapshot();
        if !restart_scrobble || !self.should_play_now() || snapshot.is_ended {
            return;
        }
        if snapshot.is_playing {
            self.set_pending_seek_scrobble(false);
            self.send_scrobble(TrackingScrobbleAction::Start, media, self.current_progress_percent(), true);
        } else {
            self.set_pending_seek_scrobble(true);
        }
    }
}

#[cfg(test)]
mod tests {
    //! The scrobble cases of PlayerScreenRuntimeStateTest.kt.
    use super::*;
    use crate::player_runtime::session::PlaybackArgs;
    use crate::player_runtime::PlayerPlaybackSnapshot;

    #[test]
    fn a_seek_update_needs_active_incomplete_playback() {
        assert!(should_update_tracking_scrobble_after_seek(true, 50.0));
        assert!(!should_update_tracking_scrobble_after_seek(false, 50.0));
        assert!(!should_update_tracking_scrobble_after_seek(true, 80.0));
    }

    #[test]
    fn a_stop_closes_an_active_scrobble_or_records_a_completion() {
        assert!(should_send_stop_scrobble(true, 0.0));
        assert!(should_send_stop_scrobble(true, 0.5));
        assert!(!should_send_stop_scrobble(false, 0.5));
        assert!(!should_send_stop_scrobble(false, 79.99));
        assert!(should_send_stop_scrobble(false, 80.0));
        assert!(should_send_stop_scrobble(false, 100.0));
    }

    #[tokio::test]
    async fn short_error_clips_do_not_start_or_complete_a_scrobble() {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(&app, PlaybackArgs::default());
        session.set_snapshot_for_test(PlayerPlaybackSnapshot {
            is_loading: false,
            is_playing: true,
            position_ms: 29_000,
            duration_ms: 30_000,
            ..Default::default()
        });
        session.emit_scrobble_start();
        assert!(!session.events.lock().start_requested);
        session.emit_stop_scrobble_for_current_progress();
        assert!(!session.events.lock().sent_completion);
        session.events.lock().start_requested = true;
        session.emit_scrobble_terminal(TrackingScrobbleAction::Pause, None);
        session.emit_scrobble_terminal(TrackingScrobbleAction::Stop, None);
        assert!(session.events.lock().start_requested);
    }
}
