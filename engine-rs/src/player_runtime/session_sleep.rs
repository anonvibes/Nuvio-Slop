//! Sleep timer of the headless player runtime (SleepTimerRuntime.kt: `selectSleepTimerOption`,
//! `toggleStopAfterThisEpisode`, `advanceSleepTimer`, `applySleepTimerStep`), ticked by the snapshot poll.
//! `noteSleepTimerEpisode` runs when the source changes: a fired timer and "stop after this episode"
//! apply to one episode.

use std::sync::Arc;

use serde_json::json;

use crate::player_runtime::{format_sleep_timer_clock, sleep_timer_option_from_control, SleepTimerPhase, SleepTimerStep};
use crate::tracking::TrackingScrobbleAction;

use super::session::PlaybackSession;

impl PlaybackSession {
    /// Returns true when `kind` was a sleep timer event.
    pub(super) fn handle_sleep_timer_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "sleepTimerOption" => {
                let Some(option) = sleep_timer_option_from_control(value) else { return true };
                let now = crate::core::time::now_millis();
                let leaving_fade = {
                    let mut timer = self.sleep_timer.lock();
                    let leaving_fade = timer.phase == SleepTimerPhase::Fading;
                    *timer = timer.select_option(option, now);
                    leaving_fade
                };
                if leaving_fade {
                    if let Some(player) = self.player() {
                        player.set_volume_fade(1.0);
                    }
                }
                self.advance_sleep_timer(now);
            }
            "toggleStopAfterEpisode" => {
                {
                    let mut timer = self.sleep_timer.lock();
                    *timer = timer.toggle_stop_after_episode();
                }
                self.cancel_blocked_next_episode();
                self.publish_sleep_timer_fields(None);
                self.push_controls_now();
            }
            _ => return false,
        }
        true
    }

    /// `noteSleepTimerEpisode`
    pub(super) fn note_sleep_timer_episode(&self) {
        let episode = self.active().video_id.clone();
        let changed = {
            let mut last = self.sleep_timer_episode.lock();
            let changed = last.as_ref().is_some_and(|last| *last != episode);
            *last = Some(episode);
            changed
        };
        if !changed {
            return;
        }
        {
            let mut timer = self.sleep_timer.lock();
            *timer = timer.on_episode_changed();
        }
        self.publish_sleep_timer_fields(None);
    }

    fn cancel_blocked_next_episode(&self) {
        let blocked = self.sleep_timer.lock().blocks_automatic_next_episode();
        if blocked && self.next_episode_is_automatic() {
            self.cancel_next_episode_auto_play();
            self.publish_next_episode_fields();
        }
    }

    /// The snapshot poll's tick: nothing to do while the timer is off.
    pub(super) fn tick_sleep_timer(self: &Arc<Self>) {
        let idle = {
            let timer = self.sleep_timer.lock();
            timer.phase == SleepTimerPhase::Idle && !timer.stop_after_episode
        };
        if !idle {
            self.advance_sleep_timer(crate::core::time::now_millis());
        }
    }

    /// `advanceSleepTimer`
    pub(super) fn advance_sleep_timer(self: &Arc<Self>, now_epoch_ms: i64) {
        let snapshot = self.snapshot();
        let should_play = self.should_play_now();
        let step = {
            let timer = self.sleep_timer.lock();
            timer.step(now_epoch_ms, snapshot.position_ms, snapshot.duration_ms, should_play || snapshot.is_playing, snapshot.is_ended)
        };
        self.apply_sleep_timer_step(step);
    }

    /// `applySleepTimerStep`
    fn apply_sleep_timer_step(self: &Arc<Self>, step: SleepTimerStep) {
        let player = self.player();
        let was_fading = {
            let mut timer = self.sleep_timer.lock();
            let was_fading = timer.phase == SleepTimerPhase::Fading;
            *timer = step.state.clone();
            was_fading
        };
        if let Some(player) = player.as_ref() {
            if step.pause && was_fading {
                player.set_volume_fade(0.0);
            } else if !step.pause {
                if let Some(fraction) = step.volume_fraction {
                    player.set_volume_fade(fraction);
                }
            }
        }
        let remaining = step.remaining_ms.filter(|ms| *ms > 0).map(format_sleep_timer_clock).unwrap_or_default();
        self.publish_sleep_timer_fields(Some(remaining));
        if step.pause {
            self.set_should_play(false);
            if let Some(player) = player.as_ref() {
                player.pause();
                if was_fading {
                    player.set_volume_fade(1.0);
                }
            }
        }
        if step.save_progress {
            if let Some(app) = self.app() {
                self.flush_watch_progress(&app, TrackingScrobbleAction::Pause);
            }
        }
        self.cancel_blocked_next_episode();
        if step.pause {
            self.party_publish_current();
        }
    }

    /// The sleep timer fields of PlayerControlsState. `remaining` None keeps the clock text as it is.
    fn publish_sleep_timer_fields(&self, remaining: Option<String>) {
        let timer = self.sleep_timer.lock().clone();
        let remaining_label = match remaining {
            Some(label) => label,
            None if timer.phase == SleepTimerPhase::Idle => String::new(),
            None => self
                .control_scalar("sleepTimerRemainingLabel")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
        };
        let clock = if remaining_label.is_empty() && timer.stop_after_episode {
            self.control_scalar("sleepTimerStopAfterLabel")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        } else {
            remaining_label
        };
        self.set_control_scalar("sleepTimerOption", json!(timer.option.wire()));
        self.set_control_scalar("sleepTimerStopAfter", json!(timer.stop_after_episode));
        self.set_control_scalar("sleepTimerRemainingLabel", json!(clock));
        self.set_control_scalar("sleepTimerFading", json!(timer.phase == SleepTimerPhase::Fading));
        self.set_control_scalar(
            "sleepTimerActive",
            json!(timer.phase != SleepTimerPhase::Idle || timer.stop_after_episode),
        );
    }
}

#[cfg(test)]
mod tests {
    //! The runtime cases of SleepTimerTest.kt (the rules are tested in sleep_timer.rs).
    use super::*;
    use crate::app::App;
    use crate::player_runtime::session::PlaybackArgs;
    use crate::player_runtime::{PlayerPlaybackSnapshot, SleepTimerState};

    fn session() -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(
            &app,
            PlaybackArgs {
                title: "Show".to_string(),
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

    #[tokio::test]
    async fn choosing_a_timer_arms_it_without_pausing() {
        let (_app, session) = session();
        session.set_snapshot_for_test(PlayerPlaybackSnapshot {
            is_loading: false,
            is_playing: true,
            duration_ms: 1_000_000,
            position_ms: 10_000,
            ..Default::default()
        });
        assert!(session.handle_sleep_timer_control("sleepTimerOption", 15.0));
        assert_eq!(session.sleep_timer.lock().phase, SleepTimerPhase::Armed);
        assert_eq!(session.control_scalar("sleepTimerRemainingLabel"), Some(json!("15:00")));
        assert!(session.should_play_now());
    }

    #[tokio::test]
    async fn the_first_episode_leaves_an_armed_timer_alone() {
        let (_app, session) = session();
        *session.sleep_timer.lock() = SleepTimerState { stop_after_episode: true, ..Default::default() };
        session.note_sleep_timer_episode();
        session.note_sleep_timer_episode();
        assert!(session.sleep_timer.lock().stop_after_episode);
        session.active.lock().video_id = "tt123:1:3".to_string();
        session.note_sleep_timer_episode();
        assert!(!session.sleep_timer.lock().stop_after_episode);
    }
}
