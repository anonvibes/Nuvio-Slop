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
        todo!()
    }

    pub fn duration_ms(&self) -> Option<i64> {
        todo!()
    }
}

pub fn sleep_timer_option_from_control(value: f64) -> Option<SleepTimerOption> {
    let _ = value;
    todo!()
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
        let _ = (option, now_epoch_ms);
        todo!()
    }

    pub fn toggle_stop_after_episode(&self) -> SleepTimerState {
        todo!()
    }

    pub fn on_episode_changed(&self) -> SleepTimerState {
        todo!()
    }

    pub fn blocks_automatic_next_episode(&self) -> bool {
        todo!()
    }

    pub fn step(&self, now_epoch_ms: i64, position_ms: i64, duration_ms: i64, is_playing: bool, is_ended: bool) -> SleepTimerStep {
        let _ = (now_epoch_ms, position_ms, duration_ms, is_playing, is_ended);
        todo!()
    }
}

pub fn sleep_timer_fade_fraction(elapsed_ms: i64, fade_duration_ms: i64) -> f32 {
    let _ = (elapsed_ms, fade_duration_ms);
    todo!()
}

pub fn format_sleep_timer_clock(remaining_ms: i64) -> String {
    let _ = remaining_ms;
    todo!()
}
