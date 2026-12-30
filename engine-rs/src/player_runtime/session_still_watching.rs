//! Still-watching prompt of the headless player runtime (PlayerStillWatching.kt runtime extensions:
//! `countEpisodeSwitch`, `enterStillWatchingPrompt`, `onStillWatchingPlaybackChanged`,
//! `onStillWatchingContinue`, `exitFromStillWatching`, `cancelStillWatchingPrompt`).
//!
//! The prompt is entered from the next-episode threshold (session_next_episode.rs). Switching episode in
//! place is not ported yet, so "Continue" (`playNextEpisode`) only answers the prompt and resumes playback.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;
use tokio::task::JoinHandle;

use crate::player_runtime::{next_consecutive_auto_play_count, STILL_WATCHING_COUNTDOWN_SECONDS, STILL_WATCHING_COUNTDOWN_TICK_MS};

use super::session::PlaybackSession;

#[derive(Default)]
pub struct StillWatchingState {
    pub countdown: Option<i32>,
    pub playback_paused: bool,
    pub consecutive_auto_play_count: i32,
    job: Option<JoinHandle<()>>,
}

/// Kept outside `PlaybackSession` so the session struct needs no new field: keyed by session address.
static STATES: Mutex<Vec<(usize, StillWatchingState)>> = Mutex::new(Vec::new());

fn key(session: &PlaybackSession) -> usize {
    session as *const PlaybackSession as usize
}

fn with_state<R>(session: &PlaybackSession, f: impl FnOnce(&mut StillWatchingState) -> R) -> R {
    let k = key(session);
    let mut states = STATES.lock();
    if let Some(pos) = states.iter().position(|(id, _)| *id == k) {
        return f(&mut states[pos].1);
    }
    states.push((k, StillWatchingState::default()));
    let last = states.len() - 1;
    f(&mut states[last].1)
}

impl PlaybackSession {
    /// Returns true when `kind` was a still-watching event.
    pub(super) fn handle_still_watching_control(self: &Arc<Self>, kind: &str, _value: f64) -> bool {
        let active = with_state(self, |s| s.countdown.is_some());
        match kind {
            "exitStillWatching" => self.exit_from_still_watching(),
            "playNextEpisode" if active => self.on_still_watching_continue(),
            _ => return false,
        }
        true
    }

    pub fn still_watching_countdown(&self) -> Option<i32> {
        with_state(self, |s| s.countdown)
    }

    /// `countEpisodeSwitch`
    pub fn count_episode_switch(&self, is_auto_play: bool) {
        with_state(self, |s| s.consecutive_auto_play_count = next_consecutive_auto_play_count(s.consecutive_auto_play_count, is_auto_play));
    }

    pub fn consecutive_auto_play_count(&self) -> i32 {
        with_state(self, |s| s.consecutive_auto_play_count)
    }

    /// `enterStillWatchingPrompt`
    pub fn enter_still_watching_prompt(self: &Arc<Self>) {
        if with_state(self, |s| s.countdown.is_some()) {
            return;
        }
        self.set_should_play(false);
        if let Some(player) = self.player() {
            player.pause();
        }
        let weak = Arc::downgrade(self);
        let job = tokio::spawn(async move {
            for remaining in (0..STILL_WATCHING_COUNTDOWN_SECONDS).rev() {
                tokio::time::sleep(std::time::Duration::from_millis(STILL_WATCHING_COUNTDOWN_TICK_MS)).await;
                let Some(session) = weak.upgrade() else { return };
                with_state(&session, |s| s.countdown = Some(remaining));
                session.publish_still_watching_fields();
            }
            let Some(session) = weak.upgrade() else { return };
            with_state(&session, |s| s.job = None);
            session.exit_from_still_watching();
        });
        let previous = with_state(self, |s| {
            s.playback_paused = false;
            s.countdown = Some(STILL_WATCHING_COUNTDOWN_SECONDS);
            s.job.replace(job)
        });
        if let Some(previous) = previous {
            previous.abort();
        }
        self.publish_still_watching_fields();
    }

    /// `onStillWatchingPlaybackChanged`: resuming playback while the prompt is open answers it.
    /// Called from the snapshot poll with the reported playing state.
    pub(super) fn on_still_watching_playback_changed(self: &Arc<Self>, is_playing: bool) {
        let answer = with_state(self, |s| {
            if s.countdown.is_none() {
                return false;
            }
            if !is_playing {
                s.playback_paused = true;
                false
            } else {
                s.playback_paused
            }
        });
        if answer {
            self.cancel_still_watching_prompt();
            with_state(self, |s| s.consecutive_auto_play_count = 0);
            self.set_should_play(true);
            self.publish_still_watching_fields();
        }
    }

    /// `onStillWatchingContinue` (next-episode play not ported: resumes the current playback).
    fn on_still_watching_continue(self: &Arc<Self>) {
        self.cancel_still_watching_prompt();
        with_state(self, |s| s.consecutive_auto_play_count = 0);
        crate::core::log::line("PlayerRuntime", "still watching: continue (next-episode play not ported; resuming)");
        self.set_should_play(true);
        if let Some(player) = self.player() {
            player.play();
        }
        self.publish_still_watching_fields();
        // Kotlin: onStillWatchingContinue -> playNextEpisode(automatic = false).
        self.play_next_episode(false);
    }

    /// `exitFromStillWatching`
    pub(super) fn exit_from_still_watching(self: &Arc<Self>) {
        self.cancel_still_watching_prompt();
        with_state(self, |s| s.consecutive_auto_play_count = 0);
        self.publish_still_watching_fields();
        self.request_back();
    }

    /// `cancelStillWatchingPrompt`
    pub(super) fn cancel_still_watching_prompt(&self) {
        let job = with_state(self, |s| {
            s.countdown = None;
            s.playback_paused = false;
            s.job.take()
        });
        if let Some(job) = job {
            job.abort();
        }
    }

    /// Drops this session's entry (call on dispose).
    pub(super) fn drop_still_watching_state(&self) {
        self.cancel_still_watching_prompt();
        let k = key(self);
        STATES.lock().retain(|(id, _)| *id != k);
    }

    /// The controls fields PlayerScreenRuntimeUi derives from `stillWatchingCountdown`.
    fn publish_still_watching_fields(&self) {
        match self.still_watching_countdown() {
            Some(remaining) => {
                self.set_control_scalar("nextEpisodeVisible", json!(true));
                self.set_control_scalar("nextEpisodeHeaderLabel", json!("Are you still watching?"));
                self.set_control_scalar("nextEpisodeStatus", json!(format!("Stopping in {remaining}")));
                self.set_control_scalar("nextEpisodeExitLabel", json!("Exit"));
            }
            None => {
                self.set_control_scalar("nextEpisodeVisible", json!(false));
                self.set_control_scalar("nextEpisodeHeaderLabel", json!("Next episode"));
                self.set_control_scalar("nextEpisodeStatus", json!(""));
                self.set_control_scalar("nextEpisodeExitLabel", json!(""));
            }
        }
        self.push_controls_now();
    }
}
