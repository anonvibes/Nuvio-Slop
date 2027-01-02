//! Port of features/simkl/SimklRewatchMode.kt: the rules that decide when a viewing is a rewatch.
use serde::{Deserialize, Serialize};

use crate::tracking::tracking_writes::TrackingScrobbleAction;

/// Off until the user asks. Semi-automatic asks once before a run opens; automatic records every
/// finished replay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimklRewatchMode {
    #[default]
    Off,
    SemiAutomatic,
    Automatic,
}

impl SimklRewatchMode {
    pub fn is_enabled(self) -> bool {
        self != Self::Off
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::SemiAutomatic => "SEMI_AUTOMATIC",
            Self::Automatic => "AUTOMATIC",
        }
    }
    pub fn from_storage(value: Option<&str>) -> Self {
        let value = value.unwrap_or("").trim();
        [Self::Off, Self::SemiAutomatic, Self::Automatic]
            .into_iter()
            .find(|mode| mode.name().eq_ignore_ascii_case(value))
            .unwrap_or_default()
    }
}

/// Simkl marks a title watched at this progress, and rewatches can only exist where a watch does.
pub const SIMKL_REWATCH_MIN_PROGRESS_PERCENT: f64 = 80.0;
/// Simkl folds two watches of the same item this close together.
pub const SIMKL_REWATCH_MIN_GAP_MS: i64 = 48 * 60 * 60 * 1_000;
/// How long to wait before each read of the sessions after a write.
pub const SIMKL_REWATCH_SESSION_READ_DELAYS_MS: [u64; 3] = [3_000, 10_000, 25_000];
/// The plan Simkl reports for an account without rewatches.
pub const SIMKL_FREE_PLAN: &str = "free";

pub fn allow_rewatch_query() -> Vec<(String, String)> {
    vec![("allow_rewatch".to_string(), "yes".to_string())]
}

/// Where a playback counts as finished: the credits marker when there is a usable one, else the
/// user's own percentage.
pub fn resolved_simkl_completion_percent(user_threshold_percent: f64, content_end_percent: Option<f64>) -> f64 {
    let user = if user_threshold_percent.is_finite() {
        user_threshold_percent.max(SIMKL_REWATCH_MIN_PROGRESS_PERCENT)
    } else {
        SIMKL_REWATCH_MIN_PROGRESS_PERCENT
    };
    match content_end_percent.filter(|v| v.is_finite()) {
        Some(marker) if marker >= SIMKL_REWATCH_MIN_PROGRESS_PERCENT => marker,
        _ => user,
    }
}

/// The whole number Simkl reads as `min_progress` (50 to 100, decimals dropped).
pub fn simkl_min_progress_percent(completion_threshold_percent: f64) -> i32 {
    if !completion_threshold_percent.is_finite() {
        return SIMKL_REWATCH_MIN_PROGRESS_PERCENT as i32;
    }
    (completion_threshold_percent as i32).clamp(50, 100)
}

pub fn simkl_completion_threshold_percent(user_threshold_percent: i32, content_end_percent: Option<f64>) -> f64 {
    f64::from(simkl_min_progress_percent(resolved_simkl_completion_percent(
        f64::from(user_threshold_percent),
        content_end_percent,
    )))
}

pub fn simkl_scrobble_query(completion_threshold_percent: f64, record_rewatch: bool) -> Vec<(String, String)> {
    let mut query = vec![(
        "min_progress".to_string(),
        simkl_min_progress_percent(completion_threshold_percent).to_string(),
    )];
    if record_rewatch {
        query.extend(allow_rewatch_query());
    }
    query
}

/// Simkl Pro / VIP only. An unknown plan stays ineligible.
pub fn is_simkl_rewatch_plan_eligible(account_type: Option<&str>) -> bool {
    let normalized = account_type.unwrap_or("").trim().to_lowercase();
    normalized == "pro" || normalized == "vip"
}

pub fn is_simkl_rewatch_mode_selectable(mode: SimklRewatchMode, account_type: Option<&str>) -> bool {
    mode == SimklRewatchMode::Off || is_simkl_rewatch_plan_eligible(account_type)
}

/// Whether a scrobble stop may record a rewatch.
#[derive(Clone, Copy, Debug)]
pub struct SimklRewatchStop<'a> {
    pub mode: SimklRewatchMode,
    pub account_type: Option<&'a str>,
    pub action: TrackingScrobbleAction,
    pub progress_percent: f64,
    pub completion_threshold_percent: f64,
    pub has_running_session: bool,
    pub consented: bool,
    pub has_playback_session: bool,
}

pub fn should_record_simkl_rewatch_on_stop(stop: SimklRewatchStop) -> bool {
    if stop.mode == SimklRewatchMode::Off
        || !is_simkl_rewatch_plan_eligible(stop.account_type)
        || stop.action != TrackingScrobbleAction::Stop
        || !stop.has_playback_session
        || stop.progress_percent < stop.completion_threshold_percent
    {
        return false;
    }
    // Semi-automatic writes only where the user said so.
    stop.mode == SimklRewatchMode::Automatic || stop.has_running_session || stop.consented
}

/// Whether a manual mark travels as a rewatch.
pub fn should_record_simkl_rewatch_on_mark(
    mode: SimklRewatchMode,
    account_type: Option<&str>,
    is_repeat_viewing: bool,
    explicit_rewatch: bool,
) -> bool {
    (explicit_rewatch || is_repeat_viewing) && mode.is_enabled() && is_simkl_rewatch_plan_eligible(account_type)
}

/// Whether a history write booked an episode into a rewatch session. A repeat folded into the
/// original watch can still be answered with the session's name, but adds no episode.
pub fn simkl_history_rewatch_was_recorded(status: Option<&str>, added_count: i32) -> bool {
    added_count > 0
        && status.is_some_and(|s| matches!(s.trim().to_lowercase().as_str(), "active" | "completed" | "closed"))
}

pub fn simkl_playback_had_session(
    has_playback_session: bool,
    start_progress_percent: Option<f64>,
    completion_threshold_percent: f64,
) -> bool {
    has_playback_session || start_progress_percent.is_some_and(|start| start < completion_threshold_percent)
}

/// What the local Simkl snapshot knew about an item before this playback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimklPriorWatch {
    pub was_watched: bool,
    pub watched_at_epoch_ms: Option<i64>,
}

impl SimklPriorWatch {
    pub const NONE: SimklPriorWatch = SimklPriorWatch { was_watched: false, watched_at_epoch_ms: None };
}

/// Whether a playback that is about to start should ask about opening a run.
pub fn should_ask_to_start_simkl_rewatch(
    mode: SimklRewatchMode,
    account_type: Option<&str>,
    prior_watch: SimklPriorWatch,
    now_epoch_ms: i64,
    progress_percent: f64,
) -> bool {
    mode == SimklRewatchMode::SemiAutomatic
        && is_simkl_rewatch_plan_eligible(account_type)
        // A start above the bar is a playback that was already asked about when it began.
        && progress_percent < SIMKL_REWATCH_MIN_PROGRESS_PERCENT
        && prior_watch.was_watched
        && prior_watch.watched_at_epoch_ms.is_none_or(|at| now_epoch_ms - at >= SIMKL_REWATCH_MIN_GAP_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(mode: SimklRewatchMode, account: Option<&str>) -> SimklRewatchStop<'_> {
        SimklRewatchStop {
            mode,
            account_type: account,
            action: TrackingScrobbleAction::Stop,
            progress_percent: 95.0,
            completion_threshold_percent: 80.0,
            has_running_session: false,
            consented: false,
            has_playback_session: true,
        }
    }

    #[test]
    fn rewatch_bookkeeping_is_off_until_the_user_asks() {
        assert_eq!(SimklRewatchMode::default(), SimklRewatchMode::Off);
        assert_eq!(SimklRewatchMode::from_storage(Some(" semi_automatic ")), SimklRewatchMode::SemiAutomatic);
        assert_eq!(SimklRewatchMode::from_storage(Some("sometimes")), SimklRewatchMode::Off);
    }

    #[test]
    fn only_automatic_mode_on_an_eligible_plan_records_a_finished_stop() {
        use SimklRewatchMode::*;
        let go = should_record_simkl_rewatch_on_stop;
        assert!(go(record(Automatic, Some("pro"))));
        assert!(go(record(Automatic, Some(" VIP "))));
        for account in [Some("free"), None, Some("unconfirmed")] {
            assert!(!go(record(Automatic, account)));
        }
        assert!(!go(record(SemiAutomatic, Some("pro"))));
        assert!(!go(record(Off, Some("pro"))));
        assert!(go(SimklRewatchStop { consented: true, ..record(SemiAutomatic, Some("pro")) }));
        assert!(go(SimklRewatchStop { has_running_session: true, ..record(SemiAutomatic, Some("pro")) }));
    }

    #[test]
    fn only_a_finished_stop_with_a_playback_session_carries_the_flag() {
        let go = should_record_simkl_rewatch_on_stop;
        let base = record(SimklRewatchMode::Automatic, Some("pro"));
        assert!(!go(SimklRewatchStop { action: TrackingScrobbleAction::Pause, ..base }));
        assert!(!go(SimklRewatchStop { action: TrackingScrobbleAction::Start, ..base }));
        assert!(!go(SimklRewatchStop { progress_percent: 79.0, ..base }));
        assert!(go(SimklRewatchStop { progress_percent: 80.0, ..base }));
        assert!(!go(SimklRewatchStop { has_playback_session: false, ..base }));
        // Credits at 93 mean a stop at 85 has not finished, whatever the user's bar.
        let completion = resolved_simkl_completion_percent(80.0, Some(93.0));
        assert_eq!(completion, 93.0);
        let late = SimklRewatchStop { completion_threshold_percent: completion, ..base };
        assert!(!go(SimklRewatchStop { progress_percent: 85.0, ..late }));
        assert!(go(SimklRewatchStop { progress_percent: 93.0, ..late }));
    }

    #[test]
    fn the_completion_bar_is_the_whole_number_a_stop_is_sent_with() {
        assert_eq!(simkl_completion_threshold_percent(85, Some(96.5)), 96.0);
        assert_eq!(simkl_completion_threshold_percent(95, None), 95.0);
        assert_eq!(simkl_completion_threshold_percent(88, Some(70.0)), 88.0);
        assert_eq!(
            simkl_scrobble_query(92.7, true),
            vec![("min_progress".into(), "92".into()), ("allow_rewatch".into(), "yes".into())],
        );
    }

    #[test]
    fn a_mark_is_a_repeat_only_while_mode_and_plan_allow_it() {
        use SimklRewatchMode::*;
        let go = should_record_simkl_rewatch_on_mark;
        assert!(!go(Off, Some("pro"), true, false));
        assert!(!go(Automatic, Some("free"), true, false));
        assert!(!go(Automatic, None, true, false));
        assert!(go(Automatic, Some("pro"), true, false));
        assert!(go(SemiAutomatic, Some("vip"), true, false));
        assert!(!go(Automatic, Some("pro"), false, false));
        assert!(go(Automatic, Some("pro"), false, true));
    }

    #[test]
    fn only_semi_automatic_asks_and_only_for_an_old_enough_watch() {
        use SimklRewatchMode::*;
        let now = 10_000_000_000;
        let old = SimklPriorWatch { was_watched: true, watched_at_epoch_ms: Some(now - SIMKL_REWATCH_MIN_GAP_MS - 1) };
        let recent = SimklPriorWatch { watched_at_epoch_ms: Some(now - SIMKL_REWATCH_MIN_GAP_MS + 1), ..old };
        let undated = SimklPriorWatch { watched_at_epoch_ms: None, ..old };
        let ask = |mode, account, prior, progress| should_ask_to_start_simkl_rewatch(mode, account, prior, now, progress);
        assert!(ask(SemiAutomatic, Some("pro"), old, 0.0));
        assert!(!ask(SemiAutomatic, Some("pro"), old, 90.0));
        assert!(!ask(Off, Some("pro"), old, 0.0));
        assert!(!ask(Automatic, Some("pro"), old, 0.0));
        assert!(!ask(SemiAutomatic, Some("free"), old, 0.0));
        assert!(!ask(SemiAutomatic, None, old, 0.0));
        assert!(!ask(SemiAutomatic, Some("pro"), SimklPriorWatch::NONE, 0.0));
        assert!(!ask(SemiAutomatic, Some("pro"), recent, 0.0));
        assert!(ask(SemiAutomatic, Some("pro"), undated, 0.0));
    }

    #[test]
    fn a_free_account_keeps_the_picker_on_off() {
        use SimklRewatchMode::*;
        assert!(is_simkl_rewatch_mode_selectable(Off, None));
        assert!(!is_simkl_rewatch_mode_selectable(SemiAutomatic, Some("free")));
        assert!(!is_simkl_rewatch_mode_selectable(Automatic, None));
        assert!(is_simkl_rewatch_mode_selectable(Automatic, Some("vip")));
    }
}
