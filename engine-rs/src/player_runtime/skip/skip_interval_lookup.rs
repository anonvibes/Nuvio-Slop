//! Port of `features/player/skip/SkipIntervalLookup.kt`.

#[derive(Clone, Debug, PartialEq)]
pub enum SkipIntervalLookup {
    Imdb { imdb_id: String, season: i32, episode: i32 },
    Mal { mal_id: String, episode: i32 },
    Kitsu { kitsu_id: String, episode: i32 },
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value.len() >= prefix.len() && value.is_char_boundary(prefix.len()) && value[..prefix.len()].eq_ignore_ascii_case(prefix)
}

pub fn resolve_skip_interval_lookup(video_id: Option<&str>, season: Option<i32>, episode: Option<i32>) -> Option<SkipIntervalLookup> {
    let normalized_id = video_id.map(str::trim).filter(|s| !s.is_empty())?;
    let parts: Vec<&str> = normalized_id.split(':').collect();

    if starts_with_ignore_case(normalized_id, "mal:") {
        let mal_id = parts.get(1).filter(|s| !s.trim().is_empty())?;
        let embedded_episode = if parts.len() >= 3 { parts.last().and_then(|s| s.parse::<i32>().ok()) } else { None };
        let resolved_episode = episode.or(embedded_episode)?;
        return Some(SkipIntervalLookup::Mal { mal_id: mal_id.to_string(), episode: resolved_episode });
    }
    if starts_with_ignore_case(normalized_id, "kitsu:") {
        let kitsu_id = parts.get(1).filter(|s| !s.trim().is_empty())?;
        let embedded_episode = if parts.len() >= 3 { parts.last().and_then(|s| s.parse::<i32>().ok()) } else { None };
        let resolved_episode = episode.or(embedded_episode)?;
        return Some(SkipIntervalLookup::Kitsu { kitsu_id: kitsu_id.to_string(), episode: resolved_episode });
    }
    if parts.first().map(|p| starts_with_ignore_case(p, "tt")).unwrap_or(false) {
        let resolved_season = season.or_else(|| parts.get(1).and_then(|s| s.parse::<i32>().ok()))?;
        let resolved_episode = episode.or_else(|| parts.get(2).and_then(|s| s.parse::<i32>().ok()))?;
        return Some(SkipIntervalLookup::Imdb { imdb_id: parts[0].to_string(), season: resolved_season, episode: resolved_episode });
    }
    None
}

#[cfg(test)]
mod tests {
    //! SkipIntervalLookupTest.kt
    use super::*;

    #[test]
    fn resolves_imdb_episode_from_player_metadata() {
        assert_eq!(
            resolve_skip_interval_lookup(Some("tt1234567:2:4"), Some(2), Some(4)),
            Some(SkipIntervalLookup::Imdb { imdb_id: "tt1234567".to_string(), season: 2, episode: 4 })
        );
    }

    #[test]
    fn resolves_mal_and_kitsu_episodes() {
        assert_eq!(
            resolve_skip_interval_lookup(Some("mal:62322:4"), Some(1), None),
            Some(SkipIntervalLookup::Mal { mal_id: "62322".to_string(), episode: 4 })
        );
        assert_eq!(
            resolve_skip_interval_lookup(Some("mal:63375:1:5"), Some(1), Some(5)),
            Some(SkipIntervalLookup::Mal { mal_id: "63375".to_string(), episode: 5 })
        );
        assert_eq!(
            resolve_skip_interval_lookup(Some("kitsu:12345:8"), None, None),
            Some(SkipIntervalLookup::Kitsu { kitsu_id: "12345".to_string(), episode: 8 })
        );
    }

    #[test]
    fn rejects_unsupported_or_incomplete_ids() {
        assert_eq!(resolve_skip_interval_lookup(Some("tmdb:123"), Some(1), Some(2)), None);
        assert_eq!(resolve_skip_interval_lookup(Some("mal:62322"), Some(1), None), None);
    }
}
