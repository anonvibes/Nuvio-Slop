//! Kotlin `core/format`. Month names are English; the short date and time forms follow the US layout when
//! Windows is set to en-US and the day-first 24-hour layout otherwise.

use chrono::{Datelike, Local, NaiveDate, TimeZone};

use super::time::episode_release::parse_episode_release_local_date;

fn us_locale() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultLocaleName(name: *mut u16, length: i32) -> i32;
        }
        let mut name = [0u16; 85];
        // SAFETY: the buffer is LOCALE_NAME_MAX_LENGTH long and its length is passed.
        let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
        length > 1 && String::from_utf16_lossy(&name[..(length - 1) as usize]) == "en-US"
    }
    #[cfg(not(windows))]
    {
        std::env::var("LANG").is_ok_and(|v| v.starts_with("en_US"))
    }
}

fn local(epoch_ms: i64) -> chrono::DateTime<Local> {
    Local.timestamp_millis_opt(epoch_ms).single().unwrap_or_default()
}

/// Kotlin `formatLocalTime` (`FormatStyle.SHORT`).
pub fn format_local_time(epoch_ms: i64) -> String {
    let pattern = if us_locale() { "%-I:%M\u{202f}%p" } else { "%H:%M" };
    local(epoch_ms).format(pattern).to_string()
}

/// Kotlin `formatReleaseDateForDisplay`: the text unchanged when it holds no date.
pub fn format_release_date_for_display(raw: &str) -> String {
    let Some(iso_date) = parse_episode_release_local_date(Some(raw)) else { return raw.to_string() };
    let Ok(date) = NaiveDate::parse_from_str(&iso_date, "%Y-%m-%d") else { return iso_date };
    format!("{} {} {}", date.day(), date.format("%B"), date.year())
}
