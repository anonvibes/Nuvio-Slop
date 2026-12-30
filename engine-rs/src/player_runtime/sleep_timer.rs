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
