//! Port of `features/player/SleepTimer.kt`.

pub const SLEEP_TIMER_FADE_DURATION_MS: i64 = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SleepTimerOption {
    #[default]
    Off,
    Minutes15,
    Minutes30,
    Minutes45,
    Minutes60,
    Minutes90,
    EndOfEpisode,
}

impl SleepTimerOption {
    pub const ENTRIES: [SleepTimerOption; 7] = [
        Self::Off, Self::Minutes15, Self::Minutes30, Self::Minutes45, Self::Minutes60, Self::Minutes90, Self::EndOfEpisode,
    ];

    /// "off", "15", ..., "end".
    pub fn wire(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Minutes15 => "15",
            Self::Minutes30 => "30",
            Self::Minutes45 => "45",
            Self::Minutes60 => "60",
            Self::Minutes90 => "90",
            Self::EndOfEpisode => "end",
        }
    }

    pub fn duration_ms(&self) -> Option<i64> {
        match self {
            Self::Off | Self::EndOfEpisode => None,
            Self::Minutes15 => Some(15 * 60_000),
            Self::Minutes30 => Some(30 * 60_000),
            Self::Minutes45 => Some(45 * 60_000),
            Self::Minutes60 => Some(60 * 60_000),
            Self::Minutes90 => Some(90 * 60_000),
        }
    }
}

pub fn sleep_timer_option_from_control(value: f64) -> Option<SleepTimerOption> {
    match value as i32 {
        0 => Some(SleepTimerOption::Off),
        -1 => Some(SleepTimerOption::EndOfEpisode),
        control => SleepTimerOption::ENTRIES.iter().copied().find(|it| it.duration_ms() == Some(control as i64 * 60_000)),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SleepTimerPhase {
    #[default]
    Idle,
    Armed,
    Fading,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SleepTimerState {
    pub option: SleepTimerOption,
    pub phase: SleepTimerPhase,
    pub deadline_epoch_ms: Option<i64>,
    pub fade_started_epoch_ms: Option<i64>,
    pub fade_duration_ms: i64,
    pub stop_after_episode: bool,
}

impl Default for SleepTimerState {
    fn default() -> Self {
        Self {
            option: SleepTimerOption::Off,
            phase: SleepTimerPhase::Idle,
            deadline_epoch_ms: None,
            fade_started_epoch_ms: None,
            fade_duration_ms: SLEEP_TIMER_FADE_DURATION_MS,
            stop_after_episode: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SleepTimerStep {
    pub state: SleepTimerState,
    /// 1 is the listener's own volume. None leaves the volume alone.
    pub volume_fraction: Option<f32>,
    pub pause: bool,
    pub save_progress: bool,
    pub remaining_ms: Option<i64>,
}

impl SleepTimerState {
    pub fn select_option(&self, option: SleepTimerOption, now_epoch_ms: i64) -> SleepTimerState {
        if option == SleepTimerOption::Off || option == self.option {
            return SleepTimerState {
                option: SleepTimerOption::Off,
                phase: if self.phase == SleepTimerPhase::Stopped { SleepTimerPhase::Stopped } else { SleepTimerPhase::Idle },
                deadline_epoch_ms: None,
                fade_started_epoch_ms: None,
                ..self.clone()
            };
        }
        SleepTimerState {
            option,
            phase: SleepTimerPhase::Armed,
            deadline_epoch_ms: option.duration_ms().map(|it| now_epoch_ms + it),
            fade_started_epoch_ms: None,
            fade_duration_ms: SLEEP_TIMER_FADE_DURATION_MS,
            ..self.clone()
        }
    }

    pub fn toggle_stop_after_episode(&self) -> SleepTimerState {
        SleepTimerState { stop_after_episode: !self.stop_after_episode, ..self.clone() }
    }

    /// A fired timer and "stop after this episode" apply to one episode.
    pub fn on_episode_changed(&self) -> SleepTimerState {
        let fired = self.phase == SleepTimerPhase::Fading || self.phase == SleepTimerPhase::Stopped;
        SleepTimerState {
            stop_after_episode: false,
            option: if fired { SleepTimerOption::Off } else { self.option },
            phase: if fired { SleepTimerPhase::Idle } else { self.phase },
            deadline_epoch_ms: if fired { None } else { self.deadline_epoch_ms },
            fade_started_epoch_ms: None,
            ..self.clone()
        }
    }

    pub fn blocks_automatic_next_episode(&self) -> bool {
        self.stop_after_episode
            || self.option == SleepTimerOption::EndOfEpisode
            || self.phase == SleepTimerPhase::Fading
            || self.phase == SleepTimerPhase::Stopped
    }

    pub fn step(&self, now_epoch_ms: i64, position_ms: i64, duration_ms: i64, is_playing: bool, is_ended: bool) -> SleepTimerStep {
        if self.phase == SleepTimerPhase::Fading {
            return self.step_fade(now_epoch_ms, position_ms, duration_ms, is_ended);
        }
        if self.phase != SleepTimerPhase::Armed {
            return self.unchanged(None);
        }
        match self.option {
            SleepTimerOption::EndOfEpisode => self.step_end_of_episode(now_epoch_ms, position_ms, duration_ms, is_playing, is_ended),
            _ => self.step_deadline(now_epoch_ms, is_playing),
        }
    }

    fn unchanged(&self, remaining_ms: Option<i64>) -> SleepTimerStep {
        SleepTimerStep { state: self.clone(), volume_fraction: None, pause: false, save_progress: false, remaining_ms }
    }

    fn start_fade(&self, now_epoch_ms: i64, fade_for: i64) -> SleepTimerStep {
        SleepTimerStep {
            state: SleepTimerState {
                phase: SleepTimerPhase::Fading,
                fade_started_epoch_ms: Some(now_epoch_ms),
                fade_duration_ms: fade_for,
                ..self.clone()
            },
            volume_fraction: Some(1.0),
            pause: false,
            save_progress: false,
            remaining_ms: Some(fade_for),
        }
    }

    fn step_end_of_episode(&self, now_epoch_ms: i64, position_ms: i64, duration_ms: i64, is_playing: bool, is_ended: bool) -> SleepTimerStep {
        if is_ended {
            return self.stop_now();
        }
        let remaining = if duration_ms > 0 { Some((duration_ms - position_ms).max(0)) } else { None };
        if let Some(remaining) = remaining {
            if remaining <= SLEEP_TIMER_FADE_DURATION_MS && is_playing {
                return self.start_fade(now_epoch_ms, remaining.max(1));
            }
        }
        self.unchanged(remaining)
    }

    fn step_deadline(&self, now_epoch_ms: i64, is_playing: bool) -> SleepTimerStep {
        let Some(deadline) = self.deadline_epoch_ms else { return self.unchanged(None) };
        let fade_start = deadline - SLEEP_TIMER_FADE_DURATION_MS;
        if now_epoch_ms >= deadline || (now_epoch_ms >= fade_start && !is_playing) {
            return self.stop_now();
        }
        if now_epoch_ms >= fade_start && is_playing {
            return self.start_fade(now_epoch_ms, (deadline - now_epoch_ms).max(1));
        }
        self.unchanged(Some((deadline - now_epoch_ms).max(0)))
    }

    fn step_fade(&self, now_epoch_ms: i64, position_ms: i64, duration_ms: i64, is_ended: bool) -> SleepTimerStep {
        if self.option == SleepTimerOption::EndOfEpisode {
            return self.step_end_of_episode_fade(position_ms, duration_ms, is_ended);
        }
        let started = self.fade_started_epoch_ms.unwrap_or(now_epoch_ms);
        let duration = self.fade_duration_ms.max(1);
        let elapsed = (now_epoch_ms - started).max(0);
        if is_ended || elapsed >= duration {
            return self.stop_now();
        }
        SleepTimerStep {
            state: self.clone(),
            volume_fraction: Some(sleep_timer_fade_fraction(elapsed, duration)),
            pause: false,
            save_progress: false,
            remaining_ms: Some(duration - elapsed),
        }
    }

    /// The end-of-episode fade follows the time left in the file. A seek backward, a stall,
    /// or slow playback must not pause on the wall clock.
    fn step_end_of_episode_fade(&self, position_ms: i64, duration_ms: i64, is_ended: bool) -> SleepTimerStep {
        if is_ended {
            return self.stop_now();
        }
        let Some(remaining) = (if duration_ms > 0 { Some((duration_ms - position_ms).max(0)) } else { None }) else {
            return self.unchanged(None);
        };
        if remaining > SLEEP_TIMER_FADE_DURATION_MS {
            return SleepTimerStep {
                state: SleepTimerState {
                    phase: SleepTimerPhase::Armed,
                    fade_started_epoch_ms: None,
                    fade_duration_ms: SLEEP_TIMER_FADE_DURATION_MS,
                    ..self.clone()
                },
                volume_fraction: Some(1.0),
                pause: false,
                save_progress: false,
                remaining_ms: Some(remaining),
            };
        }
        if remaining == 0 {
            return self.stop_now();
        }
        let span = self.fade_duration_ms.max(1);
        let covered = (span - remaining).clamp(0, span);
        SleepTimerStep {
            state: self.clone(),
            volume_fraction: Some(sleep_timer_fade_fraction(covered, span)),
            pause: false,
            save_progress: false,
            remaining_ms: Some(remaining),
        }
    }

    fn stop_now(&self) -> SleepTimerStep {
        let stopped = SleepTimerState {
            option: SleepTimerOption::Off,
            phase: SleepTimerPhase::Stopped,
            deadline_epoch_ms: None,
            fade_started_epoch_ms: None,
            ..self.clone()
        };
        SleepTimerStep { state: stopped, volume_fraction: Some(1.0), pause: true, save_progress: true, remaining_ms: Some(0) }
    }
}

pub fn sleep_timer_fade_fraction(elapsed_ms: i64, fade_duration_ms: i64) -> f32 {
    if fade_duration_ms <= 0 {
        return 0.0;
    }
    let elapsed = elapsed_ms.clamp(0, fade_duration_ms);
    (1.0f32 - elapsed as f32 / fade_duration_ms as f32).clamp(0.0, 1.0)
}

pub fn format_sleep_timer_clock(remaining_ms: i64) -> String {
    let total_seconds = (remaining_ms.max(0) + 999) / 1_000;
    let hours = total_seconds / 3_600;
    let minutes = (total_seconds % 3_600) / 60;
    let seconds = total_seconds % 60;
    let minute_text = if hours > 0 { format!("{minutes:02}") } else { format!("{minutes}") };
    let second_text = format!("{seconds:02}");
    if hours > 0 {
        format!("{hours}:{minute_text}:{second_text}")
    } else {
        format!("{minute_text}:{second_text}")
    }
}

#[cfg(test)]
mod tests {
    //! The sleep timer rules of SleepTimerTest.kt (the runtime half is in session_sleep.rs).
    use super::*;

    const DURATION: i64 = 1_000_000;

    fn armed(option: SleepTimerOption, now: i64) -> SleepTimerState {
        SleepTimerState::default().select_option(option, now)
    }

    #[test]
    fn a_fifteen_minute_timer_fades_then_pauses_and_saves() {
        let now = 1_700_000_000_000;
        let state = armed(SleepTimerOption::Minutes15, now);
        assert_eq!(state.phase, SleepTimerPhase::Armed);
        assert_eq!(state.deadline_epoch_ms, Some(now + 15 * 60_000));
        assert!(!state.blocks_automatic_next_episode());

        let early = state.step(now + 1_000, 120_000, DURATION, true, false);
        assert_eq!(early.remaining_ms, Some(15 * 60_000 - 1_000));
        assert!(!early.pause && !early.save_progress);
        assert_eq!(early.volume_fraction, None);

        let fade_start = now + 15 * 60_000 - SLEEP_TIMER_FADE_DURATION_MS;
        let entered = state.step(fade_start, 120_000, DURATION, true, false);
        assert_eq!(entered.state.phase, SleepTimerPhase::Fading);
        assert_eq!(entered.volume_fraction, Some(1.0));
        assert!(!entered.pause && !entered.save_progress);
        assert!(entered.state.blocks_automatic_next_episode());

        let midway = entered.state.step(fade_start + 5_000, 120_000, DURATION, true, false);
        assert_eq!(midway.volume_fraction, Some(0.5));
        assert_eq!(midway.remaining_ms, Some(5_000));
        assert!(!midway.pause);

        let done = entered.state.step(fade_start + SLEEP_TIMER_FADE_DURATION_MS, 120_000, DURATION, true, false);
        assert!(done.pause && done.save_progress);
        assert_eq!(done.volume_fraction, Some(1.0));
        assert_eq!(done.remaining_ms, Some(0));
        assert_eq!(done.state.phase, SleepTimerPhase::Stopped);
        assert_eq!(done.state.option, SleepTimerOption::Off);
        assert!(done.state.blocks_automatic_next_episode());
    }

    #[test]
    fn a_due_or_paused_timer_stops_without_a_fade() {
        let state = armed(SleepTimerOption::Minutes15, 5_000);
        let deadline = 5_000 + 15 * 60_000;
        let late = state.step(deadline + 1, 40_000, DURATION, true, false);
        assert!(late.pause && late.save_progress);
        assert_eq!(late.state.phase, SleepTimerPhase::Stopped);
        let paused = state.step(deadline - 5_000, 40_000, DURATION, false, false);
        assert!(paused.pause && paused.save_progress);
        assert_eq!(paused.volume_fraction, Some(1.0));
    }

    #[test]
    fn end_of_episode_fades_across_the_time_that_is_left() {
        let now = 20_000;
        let state = armed(SleepTimerOption::EndOfEpisode, now);
        assert!(state.blocks_automatic_next_episode());

        let early = state.step(now, 100_000, DURATION, true, false);
        assert_eq!(early.remaining_ms, Some(900_000));
        assert_eq!(early.state.phase, SleepTimerPhase::Armed);
        assert!(!early.pause);

        let entered = state.step(now, DURATION - 8_000, DURATION, true, false);
        assert_eq!(entered.state.phase, SleepTimerPhase::Fading);
        assert_eq!(entered.state.fade_duration_ms, 8_000);
        assert_eq!(entered.volume_fraction, Some(1.0));
        assert!(!entered.save_progress);

        let ended = entered.state.step(now + 1_000, DURATION - 1_000, DURATION, true, true);
        assert!(ended.pause && ended.save_progress);
        assert_eq!(ended.state.phase, SleepTimerPhase::Stopped);
        assert_eq!(ended.volume_fraction, Some(1.0));
    }

    #[test]
    fn the_same_choice_turns_the_timer_off_and_a_fade_can_be_replaced() {
        let now = 1_000;
        let state = armed(SleepTimerOption::Minutes30, now);
        let off = state.select_option(SleepTimerOption::Minutes30, now + 10);
        assert_eq!(off.option, SleepTimerOption::Off);
        assert_eq!(off.phase, SleepTimerPhase::Idle);

        let fading = state.step(now + 30 * 60_000 - 4_000, 10_000, DURATION, true, false);
        assert_eq!(fading.state.phase, SleepTimerPhase::Fading);
        let cancelled = fading.state.select_option(SleepTimerOption::Off, now);
        assert_eq!(cancelled.phase, SleepTimerPhase::Idle);
        assert!(!cancelled.blocks_automatic_next_episode());

        let switched = fading.state.select_option(SleepTimerOption::Minutes15, now);
        assert_eq!(switched.option, SleepTimerOption::Minutes15);
        assert_eq!(switched.phase, SleepTimerPhase::Armed);
        assert_eq!(switched.deadline_epoch_ms, Some(now + 15 * 60_000));
    }

    #[test]
    fn seeking_backward_during_an_end_of_episode_fade_keeps_playing() {
        let now = 50_000;
        let duration = 20 * 60_000;
        let state = armed(SleepTimerOption::EndOfEpisode, now);
        let entered = state.step(now, duration - 8_000, duration, true, false);
        assert_eq!(entered.state.phase, SleepTimerPhase::Fading);
        assert_eq!(entered.state.fade_duration_ms, 8_000);

        let position = duration - 8_000 - 5 * 60_000;
        let back = entered.state.step(now + 8_000, position, duration, true, false);
        assert!(!back.pause && !back.save_progress);
        assert_eq!(back.state.phase, SleepTimerPhase::Armed);
        assert_eq!(back.state.option, SleepTimerOption::EndOfEpisode);
        assert_eq!(back.volume_fraction, Some(1.0));

        let later = back.state.step(now + 16_000, position, duration, true, false);
        assert!(!later.pause);
        assert_eq!(later.state.phase, SleepTimerPhase::Armed);
    }

    #[test]
    fn an_end_of_episode_fade_follows_playback_time_when_the_picture_stalls() {
        let now = 50_000;
        let duration = 20 * 60_000;
        let state = armed(SleepTimerOption::EndOfEpisode, now);
        let entered = state.step(now, duration - 8_000, duration, true, false);
        assert_eq!(entered.state.phase, SleepTimerPhase::Fading);

        let stalled = entered.state.step(now + 30_000, duration - 8_000, duration, true, false);
        assert!(!stalled.pause && !stalled.save_progress);
        assert_eq!(stalled.state.phase, SleepTimerPhase::Fading);
        assert_eq!(stalled.volume_fraction, Some(1.0));
        assert_eq!(stalled.remaining_ms, Some(8_000));

        let slow = stalled.state.step(now + 38_000, duration - 5_000, duration, true, false);
        assert!(!slow.pause);
        assert_eq!(slow.volume_fraction, Some(0.625));
        assert_eq!(slow.remaining_ms, Some(5_000));

        let finished = slow.state.step(now + 39_000, duration, duration, true, false);
        assert!(finished.pause && finished.save_progress);
        assert_eq!(finished.state.phase, SleepTimerPhase::Stopped);
    }

    #[test]
    fn stop_after_this_episode_applies_once_and_a_minute_timer_survives() {
        let stop_after = SleepTimerState { stop_after_episode: true, ..Default::default() };
        assert!(stop_after.blocks_automatic_next_episode());
        let cleared = stop_after.on_episode_changed();
        assert!(!cleared.stop_after_episode);
        assert!(!cleared.blocks_automatic_next_episode());

        let minutes = armed(SleepTimerOption::Minutes45, 0);
        let kept = SleepTimerState { stop_after_episode: true, ..minutes.clone() }.on_episode_changed();
        assert_eq!(kept.option, SleepTimerOption::Minutes45);
        assert_eq!(kept.deadline_epoch_ms, minutes.deadline_epoch_ms);
        assert!(!kept.stop_after_episode);
        assert!(!kept.blocks_automatic_next_episode());

        let fading = SleepTimerState {
            option: SleepTimerOption::EndOfEpisode,
            phase: SleepTimerPhase::Fading,
            ..Default::default()
        };
        let reset = fading.on_episode_changed();
        assert_eq!(reset.option, SleepTimerOption::Off);
        assert_eq!(reset.phase, SleepTimerPhase::Idle);
        assert!(!reset.blocks_automatic_next_episode());
    }

    #[test]
    fn the_quiet_clock_uses_hours_only_when_needed() {
        assert_eq!(format_sleep_timer_clock(15 * 60_000), "15:00");
        assert_eq!(format_sleep_timer_clock(65_000), "1:05");
        assert_eq!(format_sleep_timer_clock(500), "0:01");
        assert_eq!(format_sleep_timer_clock(90 * 60_000), "1:30:00");
        assert_eq!(format_sleep_timer_clock(61 * 60_000), "1:01:00");
    }

    #[test]
    fn control_values_map_onto_the_choices() {
        assert_eq!(sleep_timer_option_from_control(0.0), Some(SleepTimerOption::Off));
        assert_eq!(sleep_timer_option_from_control(15.0), Some(SleepTimerOption::Minutes15));
        assert_eq!(sleep_timer_option_from_control(90.0), Some(SleepTimerOption::Minutes90));
        assert_eq!(sleep_timer_option_from_control(-1.0), Some(SleepTimerOption::EndOfEpisode));
        assert_eq!(sleep_timer_option_from_control(12.0), None);
    }
}
