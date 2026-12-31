//! Still-watching prompt of the headless player runtime (PlayerStillWatching.kt runtime extensions:
//! `countEpisodeSwitch`, `enterStillWatchingPrompt`, `onStillWatchingPlaybackChanged`,
//! `onStillWatchingContinue`, `exitFromStillWatching`, `cancelStillWatchingPrompt`).
//!
//! The prompt is entered from the next-episode threshold and shown on the next-episode card
//! (session_next_episode.rs).

use std::sync::Arc;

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

impl PlaybackSession {
    /// Returns true when `kind` was a still-watching event.
    pub(super) fn handle_still_watching_control(self: &Arc<Self>, kind: &str, _value: f64) -> bool {
        let active = self.still_watching_countdown().is_some();
        match kind {
            "exitStillWatching" => self.exit_from_still_watching(),
            "playNextEpisode" if active => {
                if !self.party_blocks_control() {
                    self.on_still_watching_continue();
                }
            }
            _ => return false,
        }
        true
    }

    pub fn still_watching_countdown(&self) -> Option<i32> {
        self.still_watching.lock().countdown
    }

    /// `countEpisodeSwitch`
    pub fn count_episode_switch(&self, is_auto_play: bool) {
        let mut state = self.still_watching.lock();
        state.consecutive_auto_play_count = next_consecutive_auto_play_count(state.consecutive_auto_play_count, is_auto_play);
    }

    pub fn consecutive_auto_play_count(&self) -> i32 {
        self.still_watching.lock().consecutive_auto_play_count
    }

    /// `enterStillWatchingPrompt`
    pub fn enter_still_watching_prompt(self: &Arc<Self>) {
        if self.still_watching_countdown().is_some() {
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
                session.still_watching.lock().countdown = Some(remaining);
                session.publish_next_episode_fields();
                session.push_controls_now();
            }
            let Some(session) = weak.upgrade() else { return };
            // Dropped, not aborted: this task is the one running.
            session.still_watching.lock().job = None;
            session.exit_from_still_watching();
        });
        let previous = {
            let mut state = self.still_watching.lock();
            state.playback_paused = false;
            state.countdown = Some(STILL_WATCHING_COUNTDOWN_SECONDS);
            state.job.replace(job)
        };
        if let Some(previous) = previous {
            previous.abort();
        }
        self.publish_next_episode_fields();
        self.push_controls_now();
    }

    /// `onStillWatchingPlaybackChanged`: resuming playback while the prompt is open answers it.
    /// Called from the snapshot poll with the reported playing state.
    pub(super) fn on_still_watching_playback_changed(self: &Arc<Self>, is_playing: bool) {
        let answered = {
            let mut state = self.still_watching.lock();
            if state.countdown.is_none() {
                false
            } else if !is_playing {
                state.playback_paused = true;
                false
            } else {
                state.playback_paused
            }
        };
        if answered {
            self.cancel_still_watching_prompt();
            self.still_watching.lock().consecutive_auto_play_count = 0;
            self.set_should_play(true);
            self.dismiss_next_episode_card();
            self.push_controls_now();
        }
    }

    /// `onStillWatchingContinue`
    fn on_still_watching_continue(self: &Arc<Self>) {
        self.cancel_still_watching_prompt();
        self.still_watching.lock().consecutive_auto_play_count = 0;
        self.play_next_episode(false);
        self.publish_next_episode_fields();
        self.push_controls_now();
    }

    /// `exitFromStillWatching`
    pub(super) fn exit_from_still_watching(self: &Arc<Self>) {
        self.cancel_still_watching_prompt();
        self.still_watching.lock().consecutive_auto_play_count = 0;
        self.publish_next_episode_fields();
        self.request_back();
    }

    /// `cancelStillWatchingPrompt`
    pub(super) fn cancel_still_watching_prompt(&self) {
        let job = {
            let mut state = self.still_watching.lock();
            state.countdown = None;
            state.playback_paused = false;
            state.job.take()
        };
        if let Some(job) = job {
            job.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    //! The still-watching cases of PlayerScreenRuntimeStateTest.kt.
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::app::App;
    use crate::player_runtime::session::{PlaybackArgs, ReleaseFn};

    fn session() -> (Arc<App>, Arc<PlaybackSession>) {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(&app, PlaybackArgs::default());
        (app, session)
    }

    #[tokio::test]
    async fn the_prompt_pauses_like_a_manual_pause() {
        let (_app, session) = session();
        session.enter_still_watching_prompt();
        assert!(!session.should_play_now());
        assert_eq!(session.still_watching_countdown(), Some(STILL_WATCHING_COUNTDOWN_SECONDS));
        // The snapshot taken before the pause took hold does not answer it.
        session.on_still_watching_playback_changed(true);
        assert_eq!(session.still_watching_countdown(), Some(STILL_WATCHING_COUNTDOWN_SECONDS));
        session.cancel_still_watching_prompt();
    }

    #[tokio::test]
    async fn resuming_playback_answers_the_prompt() {
        let (_app, session) = session();
        for _ in 0..3 {
            session.count_episode_switch(true);
        }
        session.enter_still_watching_prompt();
        session.on_still_watching_playback_changed(false);
        session.on_still_watching_playback_changed(true);
        assert_eq!(session.still_watching_countdown(), None);
        assert_eq!(session.consecutive_auto_play_count(), 0);
        assert!(session.should_play_now());
    }

    #[tokio::test]
    async fn an_unanswered_prompt_closes_the_player() {
        let (_app, session) = session();
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        session.set_on_back(Arc::new(move |_release: ReleaseFn| flag.store(true, Ordering::SeqCst)));
        session.count_episode_switch(true);
        session.enter_still_watching_prompt();
        // What the end of the countdown runs.
        session.exit_from_still_watching();
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(session.still_watching_countdown(), None);
        assert_eq!(session.consecutive_auto_play_count(), 0);
    }

    #[tokio::test]
    async fn only_auto_played_switches_count() {
        let (_app, session) = session();
        session.count_episode_switch(true);
        session.count_episode_switch(true);
        assert_eq!(session.consecutive_auto_play_count(), 2);
        session.count_episode_switch(false);
        assert_eq!(session.consecutive_auto_play_count(), 0);
    }
}
