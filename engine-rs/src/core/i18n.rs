//! Kotlin `core/i18n/LocalizedUiText.kt` with the English strings (`values/strings.xml`).

/// Kotlin `localizedMediaTypeLabel`.
pub fn localized_media_type_label(r#type: &str) -> String {
    match r#type.trim().to_lowercase().as_str() {
        "movie" => "Movies".into(),
        "series" => "Series".into(),
        "anime" => "Anime".into(),
        "channel" => "Channels".into(),
        "tv" => "TV".into(),
        _ => {
            let mut chars = r#type.chars();
            match chars.next() {
                Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
                _ => r#type.to_string(),
            }
        }
    }
}

/// "Episode 12" -> the localized word and the number; other titles pass through.
pub fn localized_episode_title(episode_title: Option<&str>, episode_number: Option<i32>) -> Option<String> {
    let title = episode_title?.trim();
    if title.is_empty() {
        return None;
    }
    let digits = title.get(..7).filter(|p| p.eq_ignore_ascii_case("episode")).map(|_| &title[7..]).and_then(|rest| {
        let number = rest.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
        (number.len() < rest.len() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(number)
    });
    let Some(digits) = digits else { return Some(title.to_string()) };
    let Some(number) = digits.parse::<i32>().ok().or(episode_number) else { return Some(title.to_string()) };
    Some(format!("Episode {number}"))
}

pub fn localized_season_episode_code(season_number: Option<i32>, episode_number: Option<i32>) -> Option<String> {
    match (season_number, episode_number) {
        (Some(season), Some(episode)) => Some(format!("S{season} E{episode}")),
        (None, Some(episode)) => Some(format!("E{episode}")),
        _ => None,
    }
}

pub fn localized_play_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Play {code}"),
        None => "Play".into(),
    }
}

pub fn localized_resume_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Resume {code}"),
        None => "Resume".into(),
    }
}

pub fn localized_up_next_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match (season_number, episode_number) {
        (Some(season), Some(episode)) => format!("Next Up \u{2022} S{season} E{episode}"),
        _ => "Next Up".into(),
    }
}

pub fn localized_no_subtitle_lines_found() -> String {
    "No subtitle lines found".into()
}

pub fn localized_subtitle_lines_load_error() -> String {
    "Unable to load subtitle lines".into()
}

pub fn localized_badge_import_failed() -> String {
    "Badge import failed.".into()
}

pub fn localized_badge_enter_url() -> String {
    "Enter a badge JSON URL.".into()
}

pub fn localized_badge_url_scheme_invalid() -> String {
    "Badge URL must start with http:// or https://.".into()
}

pub fn localized_badge_import_limit(limit: i32) -> String {
    format!("You can import up to {limit} badge URLs.")
}

pub fn localized_p2p_unknown_torrent_error() -> String {
    "Unknown torrent error".into()
}

pub fn localized_byte_unit(unit: &str) -> String {
    match unit {
        "GB" | "MB" | "KB" => unit.into(),
        _ => "B".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(localized_episode_title(Some(" episode  12 "), None).as_deref(), Some("Episode 12"));
        assert_eq!(localized_episode_title(Some("Episode12"), None).as_deref(), Some("Episode12"));
        assert_eq!(localized_play_label(None, Some(3)), "Play E3");
        assert_eq!(localized_media_type_label("other"), "Other");
    }
}
