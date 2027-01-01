//! Release dates (from `core::time::episode_release`) and the English text of core/i18n localized*Label,
//! which the watch logic needs.
use once_cell::sync::Lazy;
use regex::Regex;

pub use crate::core::time::episode_release::{
    days_until_episode_release, is_episode_release_aired_at as is_episode_release_aired, iso_epoch_day,
    local_iso_date_at_epoch_ms, now_epoch_ms, parse_episode_release_epoch_ms, parse_episode_release_local_date,
    parse_zoned_iso_date_time_to_epoch_ms,
};

// core/i18n/LocalizedUiText.kt (English strings).
pub fn localized_season_episode_code(season_number: Option<i32>, episode_number: Option<i32>) -> Option<String> {
    match (season_number, episode_number) {
        (Some(s), Some(e)) => Some(format!("S{s} E{e}")),
        (_, Some(e)) => Some(format!("E{e}")),
        _ => None,
    }
}

pub fn localized_play_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Play {code}"),
        None => "Play".to_string(),
    }
}

pub fn localized_resume_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Resume {code}"),
        None => "Resume".to_string(),
    }
}

pub fn localized_up_next_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match (season_number, episode_number) {
        (Some(s), Some(e)) => format!("Next Up \u{2022} S{s} E{e}"),
        _ => "Next Up".to_string(),
    }
}

static GENERIC_EPISODE_TITLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^Episode\s+(\d+)$").unwrap());

/// LocalizedUiText.kt `localizedEpisodeTitle` (English).
pub fn localized_episode_title(episode_title: Option<&str>, episode_number: Option<i32>) -> Option<String> {
    let title = episode_title.map(str::trim).filter(|t| !t.is_empty())?;
    let Some(caps) = GENERIC_EPISODE_TITLE.captures(title) else { return Some(title.to_string()) };
    let n = caps.get(1).and_then(|m| m.as_str().parse::<i32>().ok()).or(episode_number);
    match n {
        Some(n) => Some(format!("Episode {n}")),
        None => Some(title.to_string()),
    }
}
