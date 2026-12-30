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
