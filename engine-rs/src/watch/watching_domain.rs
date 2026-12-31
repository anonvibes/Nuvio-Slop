//! Port of watching/domain/{WatchingModels,WatchingPolicies,SeriesContinuity}.kt (interfaces).

pub const DEFAULT_CONTINUE_WATCHING_LIMIT: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WatchingContentRef { pub r#type: String, pub id: String }

#[derive(Clone, Debug, PartialEq)]
pub struct WatchingWatchedRecord { pub content: WatchingContentRef, pub season_number: Option<i32>, pub episode_number: Option<i32>, pub marked_at_epoch_ms: i64 }

#[derive(Clone, Debug, PartialEq)]
pub struct WatchingProgressRecord {
    pub content: WatchingContentRef,
    pub video_id: String,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub last_updated_epoch_ms: i64,
    pub last_position_ms: i64,
    pub is_completed: bool,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    /// Kotlin default = videoId.
    pub identity_key: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchingReleasedEpisode {
    pub video_id: String,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub released_date: Option<String>,
    /// Kotlin default true.
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchingCompletedEpisode { pub season_number: i32, pub episode_number: i32, pub marked_at_epoch_ms: i64 }

#[derive(Clone, Debug, PartialEq)]
pub struct WatchingSeriesPrimaryAction {
    pub label: String,
    pub video_id: String,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub resume_position_ms: Option<i64>,
}

// WatchingPolicies.kt
use super::release_date::{
    days_until_episode_release, is_episode_release_aired, localized_play_label, localized_resume_label,
    localized_up_next_label,
};

const COMPLETION_THRESHOLD_FRACTION: f64 = 0.90;
const PROGRESS_STORE_THRESHOLD_MS: i64 = 1_000;
const UPCOMING_NEXT_SEASON_WINDOW_DAYS: i32 = 7;
/// Streams shorter than this are treated as error/placeholder clips.
const MIN_REAL_CONTENT_DURATION_MS: i64 = 121_000;

pub fn watched_key(content: &WatchingContentRef, season_number: Option<i32>, episode_number: Option<i32>) -> String {
    format!(
        "{}:{}:{}:{}",
        content.r#type.trim(),
        content.id.trim(),
        season_number.unwrap_or(-1),
        episode_number.unwrap_or(-1)
    )
}

pub fn should_store_progress(position_ms: i64, duration_ms: i64) -> bool {
    !is_short_placeholder_duration(duration_ms) && position_ms >= PROGRESS_STORE_THRESHOLD_MS
}

pub fn is_progress_complete(position_ms: i64, duration_ms: i64, is_ended: bool) -> bool {
    if is_short_placeholder_duration(duration_ms) {
        return false;
    }
    if is_ended {
        return true;
    }
    if duration_ms <= 0 {
        return false;
    }
    (position_ms as f64 / duration_ms as f64) >= COMPLETION_THRESHOLD_FRACTION
}

pub fn is_short_placeholder_duration(duration_ms: i64) -> bool {
    (1..MIN_REAL_CONTENT_DURATION_MS).contains(&duration_ms)
}

/// Kotlin defaults: available = true, now_epoch_ms = now.
pub fn is_released_by(today_iso_date: &str, released_date: Option<&str>, available: bool, now_epoch_ms: i64) -> bool {
    let _ = today_iso_date;
    if !available {
        return false;
    }
    is_episode_release_aired(released_date, now_epoch_ms).unwrap_or(true)
}

#[allow(clippy::too_many_arguments)]
pub fn should_surface_next_episode(watched_season_number: Option<i32>, candidate_season_number: Option<i32>, today_iso_date: &str, released_date: Option<&str>, show_unaired_next_up: bool, available: bool, now_epoch_ms: i64) -> bool {
    let is_season_rollover = normalize_season_number(candidate_season_number) != normalize_season_number(watched_season_number);
    if !available {
        let Some(days) = days_until_explicit_release(today_iso_date, released_date) else { return false };
        if days <= 0 {
            return true;
        }
        if !show_unaired_next_up {
            return false;
        }
        return !is_season_rollover || days <= UPCOMING_NEXT_SEASON_WINDOW_DAYS;
    }
    if !is_season_rollover {
        if show_unaired_next_up {
            return true;
        }
        return is_released_by(today_iso_date, released_date, true, now_epoch_ms);
    }
    if is_episode_release_aired(released_date, now_epoch_ms) == Some(true) {
        return true;
    }
    if !show_unaired_next_up {
        return false;
    }
    let Some(days) = days_until_explicit_release(today_iso_date, released_date) else { return false };
    (0..=UPCOMING_NEXT_SEASON_WINDOW_DAYS).contains(&days)
}

pub fn days_until_explicit_release(today_iso_date: &str, released_date: Option<&str>) -> Option<i32> {
    days_until_episode_release(today_iso_date, released_date)
}

pub fn iso_epoch_day(date: &str) -> i64 { super::release_date::iso_epoch_day(date) }

pub fn released_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64) -> Vec<WatchingReleasedEpisode> {
    episodes
        .iter()
        .filter(|e| is_released_by(today_iso_date, e.released_date.as_deref(), e.available, now_epoch_ms))
        .cloned()
        .collect()
}

pub fn released_main_season_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64) -> Vec<WatchingReleasedEpisode> {
    released_episodes(episodes, today_iso_date, now_epoch_ms)
        .into_iter()
        .filter(|e| normalize_season_number(e.season_number) > 0)
        .collect()
}

pub fn has_watched_all_main_season_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64, is_episode_watched: &dyn Fn(&WatchingReleasedEpisode) -> bool) -> bool {
    let main = released_main_season_episodes(episodes, today_iso_date, now_epoch_ms);
    !main.is_empty() && main.iter().all(is_episode_watched)
}

/// Kotlin `maxWithOrNull`: the first maximum wins on ties.
fn max_with<T, F: Fn(&T, &T) -> std::cmp::Ordering>(items: impl IntoIterator<Item = T>, cmp: F) -> Option<T> {
    let mut best: Option<T> = None;
    for item in items {
        best = match best {
            None => Some(item),
            Some(b) => {
                if cmp(&item, &b) == std::cmp::Ordering::Greater { Some(item) } else { Some(b) }
            }
        };
    }
    best
}

pub fn latest_completed_series_episode(content: &WatchingContentRef, progress_records: &[WatchingProgressRecord], watched_records: &[WatchingWatchedRecord], prefer_furthest_episode: bool) -> Option<WatchingCompletedEpisode> {
    let mut markers = Vec::new();
    for r in progress_records.iter().filter(|r| &r.content == content && r.is_completed) {
        if let (Some(s), Some(e)) = (r.season_number, r.episode_number) {
            markers.push(WatchingCompletedEpisode { season_number: s, episode_number: e, marked_at_epoch_ms: r.last_updated_epoch_ms });
        }
    }
    for r in watched_records.iter().filter(|r| &r.content == content) {
        if let (Some(s), Some(e)) = (r.season_number, r.episode_number) {
            markers.push(WatchingCompletedEpisode { season_number: s, episode_number: e, marked_at_epoch_ms: r.marked_at_epoch_ms });
        }
    }
    max_with(markers, |a, b| {
        if prefer_furthest_episode {
            (normalize_season_number(Some(a.season_number)), a.episode_number, a.marked_at_epoch_ms)
                .cmp(&(normalize_season_number(Some(b.season_number)), b.episode_number, b.marked_at_epoch_ms))
        } else {
            (a.marked_at_epoch_ms, normalize_season_number(Some(a.season_number)), a.episode_number)
                .cmp(&(b.marked_at_epoch_ms, normalize_season_number(Some(b.season_number)), b.episode_number))
        }
    })
}

pub fn normalize_season_number(season_number: Option<i32>) -> i32 { season_number.map(|s| s.max(0)).unwrap_or(0) }

// SeriesContinuity.kt
fn recency_cmp(a: &WatchingProgressRecord, b: &WatchingProgressRecord) -> std::cmp::Ordering {
    a.last_updated_epoch_ms
        .cmp(&b.last_updated_epoch_ms)
        .then(a.season_number.unwrap_or(0).cmp(&b.season_number.unwrap_or(0)))
        .then(a.episode_number.unwrap_or(0).cmp(&b.episode_number.unwrap_or(0)))
        .then(a.last_position_ms.cmp(&b.last_position_ms))
        .then(a.is_completed.cmp(&b.is_completed))
        .then(a.identity_key.cmp(&b.identity_key))
        .then(a.video_id.cmp(&b.video_id))
}

/// Kotlin `String?.isSeriesLikeWatchingContentType(includeAnime = false)`.
pub fn is_series_like_watching_content_type(r#type: Option<&str>, include_anime: bool) -> bool {
    let Some(t) = r#type.map(str::trim) else { return false };
    t.eq_ignore_ascii_case("series")
        || t.eq_ignore_ascii_case("tv")
        || t.eq_ignore_ascii_case("show")
        || t.eq_ignore_ascii_case("tvshow")
        || (include_anime && t.eq_ignore_ascii_case("anime"))
}

fn matches_watching_content(this: &WatchingContentRef, content: &WatchingContentRef) -> bool {
    let both = is_series_like_watching_content_type(Some(&this.r#type), false)
        && is_series_like_watching_content_type(Some(&content.r#type), false);
    if both { this.id.trim() == content.id.trim() } else { this == content }
}

pub fn resume_progress_for_series(content: &WatchingContentRef, progress_records: &[WatchingProgressRecord]) -> Option<WatchingProgressRecord> {
    max_with(progress_records.iter().filter(|r| matches_watching_content(&r.content, content)), |a, b| recency_cmp(a, b))
        .filter(|r| !r.is_completed)
        .cloned()
}

pub fn continue_watching_progress_entries(progress_records: &[WatchingProgressRecord], limit: usize, prefer_furthest_episode: bool) -> Vec<WatchingProgressRecord> {
    let (series, non_series): (Vec<&WatchingProgressRecord>, Vec<&WatchingProgressRecord>) = progress_records
        .iter()
        .partition(|r| is_series_like_watching_content_type(Some(&r.content.r#type), false) || (r.season_number.is_some() && r.episode_number.is_some()));
    // groupBy keeps first-seen key order.
    let mut groups: Vec<(String, Vec<WatchingProgressRecord>)> = Vec::new();
    for r in series {
        let key = r.content.id.trim().to_string();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(r.clone()),
            None => groups.push((key, vec![r.clone()])),
        }
    }
    let latest: Vec<WatchingProgressRecord> = groups
        .into_iter()
        .filter_map(|(_, entries)| select_series_resume_for_continue_watching(&entries, prefer_furthest_episode))
        .collect();
    let mut all: Vec<WatchingProgressRecord> = non_series.into_iter().cloned().chain(latest).filter(|r| !r.is_completed).collect();
    // sortedByDescending is stable.
    all.sort_by(|a, b| b.last_updated_epoch_ms.cmp(&a.last_updated_epoch_ms));
    all.truncate(limit);
    all
}

fn select_series_resume_for_continue_watching(entries: &[WatchingProgressRecord], prefer_furthest_episode: bool) -> Option<WatchingProgressRecord> {
    if !prefer_furthest_episode {
        return max_with(entries.iter(), |a, b| recency_cmp(a, b)).cloned();
    }
    let Some(best) = max_with(
        entries.iter().filter(|r| !r.is_completed && r.season_number.is_some() && r.episode_number.is_some()),
        |a, b| recency_cmp(a, b),
    ) else {
        return max_with(entries.iter(), |a, b| recency_cmp(a, b)).cloned();
    };
    let resume_season = normalize_season_number(best.season_number);
    let resume_ep = best.episode_number.unwrap_or(0);
    let resume_time = best.last_updated_epoch_ms;
    let stale = entries.iter().any(|c| {
        if !c.is_completed || c.season_number.is_none() || c.episode_number.is_none() {
            return false;
        }
        let cs = normalize_season_number(c.season_number);
        let ce = c.episode_number.unwrap_or(0);
        let at_or_after = cs > resume_season || (cs == resume_season && ce >= resume_ep);
        at_or_after && c.last_updated_epoch_ms > resume_time
    });
    if stale { max_with(entries.iter(), |a, b| recency_cmp(a, b)).cloned() } else { Some(best.clone()) }
}

pub fn should_prefer_resume(resume_record: Option<&WatchingProgressRecord>, latest_completed_episode: Option<&WatchingCompletedEpisode>, prefer_furthest_episode: bool) -> bool {
    let Some(resume) = resume_record else { return false };
    let Some(completed) = latest_completed_episode else { return true };
    if prefer_furthest_episode {
        let rs = normalize_season_number(resume.season_number);
        let re = resume.episode_number.unwrap_or(0);
        let cs = normalize_season_number(Some(completed.season_number));
        let ce = completed.episode_number;
        let at_or_after = cs > rs || (cs == rs && ce >= re);
        if !at_or_after {
            return true;
        }
    }
    resume.last_updated_epoch_ms > completed.marked_at_epoch_ms
}

fn sort_episodes(episodes: &[WatchingReleasedEpisode]) -> Vec<WatchingReleasedEpisode> {
    let mut sorted = episodes.to_vec();
    sorted.sort_by(|a, b| {
        (normalize_season_number(a.season_number), a.episode_number.unwrap_or(0))
            .cmp(&(normalize_season_number(b.season_number), b.episode_number.unwrap_or(0)))
    });
    sorted
}

pub fn next_released_episode_after(content: &WatchingContentRef, episodes: &[WatchingReleasedEpisode], season_number: Option<i32>, episode_number: Option<i32>, today_iso_date: &str, show_unaired_next_up: bool) -> Option<WatchingReleasedEpisode> {
    let sorted = sort_episodes(episodes);
    let watched_video_id = build_playback_video_id(content, season_number, episode_number, None);
    let mut watched_index: isize = sorted
        .iter()
        .position(|e| build_playback_video_id(content, e.season_number, e.episode_number, Some(&e.video_id)) == watched_video_id)
        .map(|i| i as isize)
        .unwrap_or(-1);
    if watched_index < 0 {
        if let (Some(s), Some(ep)) = (season_number, episode_number) {
            let main: Vec<&WatchingReleasedEpisode> = sorted.iter().filter(|e| normalize_season_number(e.season_number) > 0).collect();
            let seasons: std::collections::HashSet<i32> = main.iter().map(|e| normalize_season_number(e.season_number)).collect();
            if s == 1 && seasons.len() > 1 && ep > 0 {
                let global = (ep - 1) as usize;
                if global < main.len() {
                    let target = main[global];
                    watched_index = sorted.iter().position(|e| e == target).map(|i| i as isize).unwrap_or(-1);
                }
            }
        }
    }
    if watched_index < 0 {
        return None;
    }
    let idx = watched_index as usize;
    let watched_season = sorted[idx].season_number;
    let now = super::release_date::now_epoch_ms();
    sorted
        .iter()
        .skip(idx + 1)
        .filter(|e| should_surface_next_episode(watched_season, e.season_number, today_iso_date, e.released_date.as_deref(), show_unaired_next_up, e.available, now))
        .find(|e| normalize_season_number(e.season_number) > 0)
        .cloned()
}

#[allow(clippy::too_many_arguments)]
pub fn decide_series_primary_action(content: &WatchingContentRef, episodes: &[WatchingReleasedEpisode], progress_records: &[WatchingProgressRecord], watched_records: &[WatchingWatchedRecord], today_iso_date: &str, prefer_furthest_episode: bool, show_unaired_next_up: bool, default_video_id: Option<&str>, allow_rewatch: bool) -> Option<WatchingSeriesPrimaryAction> {
    let resume = resume_progress_for_series(content, progress_records);
    let latest = latest_completed_series_episode(content, progress_records, watched_records, prefer_furthest_episode);
    if should_prefer_resume(resume.as_ref(), latest.as_ref(), prefer_furthest_episode) {
        return resume.map(|r| to_resume_action(&r));
    }
    let next = latest.as_ref().and_then(|l| {
        next_released_episode_after(content, episodes, Some(l.season_number), Some(l.episode_number), today_iso_date, show_unaired_next_up)
    });
    if latest.is_some() && next.is_none() && !allow_rewatch {
        return None;
    }
    let playback = match next.clone() {
        Some(n) => Some(n),
        None => {
            let now = super::release_date::now_epoch_ms();
            let released: Vec<WatchingReleasedEpisode> = sort_episodes(episodes)
                .into_iter()
                .filter(|e| is_released_by(today_iso_date, e.released_date.as_deref(), e.available, now))
                .collect();
            default_video_id
                .filter(|_| latest.is_none())
                .and_then(|vid| released.iter().find(|e| e.video_id == vid).cloned())
                .or_else(|| released.iter().find(|e| normalize_season_number(e.season_number) > 0).cloned())
                .or_else(|| released.first().cloned())
        }
    };
    playback.map(|e| WatchingSeriesPrimaryAction {
        label: if next.is_some() {
            localized_up_next_label(e.season_number, e.episode_number)
        } else {
            play_label(e.season_number, e.episode_number)
        },
        video_id: build_playback_video_id(content, e.season_number, e.episode_number, Some(&e.video_id)),
        season_number: e.season_number,
        episode_number: e.episode_number,
        episode_title: e.title.clone(),
        episode_thumbnail: e.thumbnail.clone(),
        resume_position_ms: None,
    })
}

pub fn build_playback_video_id(content: &WatchingContentRef, season_number: Option<i32>, episode_number: Option<i32>, fallback_video_id: Option<&str>) -> String {
    match (season_number, episode_number) {
        (Some(s), Some(e)) => format!("{}:{}:{}", content.id, s, e),
        _ => fallback_video_id.filter(|v| !v.trim().is_empty()).map(str::to_string).unwrap_or_else(|| content.id.clone()),
    }
}

pub fn play_label(season_number: Option<i32>, episode_number: Option<i32>) -> String { localized_play_label(season_number, episode_number) }
pub fn resume_label(season_number: Option<i32>, episode_number: Option<i32>) -> String { localized_resume_label(season_number, episode_number) }

fn to_resume_action(r: &WatchingProgressRecord) -> WatchingSeriesPrimaryAction {
    WatchingSeriesPrimaryAction {
        label: resume_label(r.season_number, r.episode_number),
        video_id: r.video_id.clone(),
        season_number: r.season_number,
        episode_number: r.episode_number,
        episode_title: r.episode_title.clone(),
        episode_thumbnail: r.episode_thumbnail.clone(),
        resume_position_ms: Some(r.last_position_ms),
    }
}

/// Kotlin `SeriesContinuityTest` and `WatchingPoliciesTest`.
#[cfg(test)]
mod tests {
    use super::*;

    fn content(r#type: &str, id: &str) -> WatchingContentRef {
        WatchingContentRef { r#type: r#type.to_string(), id: id.to_string() }
    }
    fn show() -> WatchingContentRef { content("series", "show") }
    fn episode(video_id: &str, season: i32, number: i32, date: Option<&str>, available: bool) -> WatchingReleasedEpisode {
        WatchingReleasedEpisode {
            video_id: video_id.to_string(),
            season_number: Some(season),
            episode_number: Some(number),
            title: Some(video_id.to_string()),
            thumbnail: None,
            released_date: date.map(str::to_string),
            available,
        }
    }
    fn episodes() -> Vec<WatchingReleasedEpisode> {
        vec![
            episode("ep1", 1, 1, Some("2026-03-01"), true),
            episode("ep2", 1, 2, Some("2026-03-08"), true),
            episode("ep3", 1, 3, Some("2026-03-15"), true),
        ]
    }
    fn progress(content: &WatchingContentRef, video_id: &str, numbers: Option<(i32, i32)>, updated: i64, position: i64, completed: bool) -> WatchingProgressRecord {
        WatchingProgressRecord {
            content: content.clone(),
            video_id: video_id.to_string(),
            season_number: numbers.map(|n| n.0),
            episode_number: numbers.map(|n| n.1),
            last_updated_epoch_ms: updated,
            last_position_ms: position,
            is_completed: completed,
            episode_title: None,
            episode_thumbnail: None,
            identity_key: video_id.to_string(),
        }
    }
    fn watched(season: i32, number: i32, marked: i64) -> WatchingWatchedRecord {
        WatchingWatchedRecord { content: show(), season_number: Some(season), episode_number: Some(number), marked_at_epoch_ms: marked }
    }
    fn action(episodes: &[WatchingReleasedEpisode], progress: &[WatchingProgressRecord], watched: &[WatchingWatchedRecord], today: &str, allow_rewatch: bool) -> Option<WatchingSeriesPrimaryAction> {
        decide_series_primary_action(&show(), episodes, progress, watched, today, true, false, None, allow_rewatch)
    }
    fn ids(records: &[WatchingProgressRecord]) -> Vec<&str> { records.iter().map(|r| r.video_id.as_str()).collect() }

    #[test]
    fn series_like_types_include_anime_only_when_requested() {
        assert!(is_series_like_watching_content_type(Some(" TvShow "), false));
        assert!(!is_series_like_watching_content_type(Some("anime"), false));
        assert!(is_series_like_watching_content_type(Some(" ANIME "), true));
    }

    #[test]
    fn primary_action_after_the_final_episode() {
        let done = [progress(&show(), "show:1:3", Some((1, 3)), 100, 0, true)];
        let restart = decide_series_primary_action(&show(), &episodes(), &done, &[], "2026-03-30", true, false, Some("ep2"), true).expect("rewatch");
        assert_eq!(restart.video_id, "show:1:1");
        assert_eq!(restart.label, "Play S1 E1");
        assert_eq!(restart.resume_position_ms, None);
        assert_eq!(action(&episodes(), &[], &[watched(1, 3, 100)], "2026-03-30", false), None);
        let unavailable: Vec<_> = episodes().into_iter().map(|e| WatchingReleasedEpisode { available: false, released_date: None, ..e }).collect();
        assert_eq!(action(&unavailable, &[], &[watched(1, 3, 100)], "2026-03-30", true), None);
    }

    #[test]
    fn primary_action_resume_specials_and_rewatch() {
        let resume = [progress(&show(), "show:1:2", Some((1, 2)), 300, 1_500, false)];
        let found = action(&episodes(), &resume, &[watched(1, 1, 200)], "2026-03-30", true).expect("resume");
        assert_eq!(found.label, "Resume S1 E2");
        assert_eq!(found.video_id, "show:1:2");
        assert_eq!(found.resume_position_ms, Some(1_500));

        let with_specials = [
            episode("sp1", 0, 1, Some("2026-01-01"), true),
            episode("ep1", 1, 1, Some("2026-01-15"), true),
            episode("ep3", 2, 1, Some("2026-03-01"), true),
        ];
        let first = action(&with_specials, &[], &[], "2026-03-30", false).expect("first");
        assert_eq!((first.label.as_str(), first.video_id.as_str()), ("Play S1 E1", "show:1:1"));

        let specials_only = [episode("sp1", 0, 1, Some("2026-01-01"), true), episode("sp2", 0, 2, Some("2026-01-15"), true)];
        assert_eq!(action(&specials_only, &[], &[], "2026-03-30", false).expect("special").label, "Play S0 E1");

        let two_seasons = [
            episode("ep1", 1, 1, Some("2026-01-01"), true),
            episode("ep2", 1, 2, Some("2026-01-08"), true),
            episode("ep3", 1, 3, Some("2026-01-15"), true),
            episode("ep4", 2, 1, Some("2026-03-01"), true),
            episode("ep5", 2, 2, Some("2026-03-08"), true),
        ];
        let rows: Vec<_> = [((1, 1), 100), ((1, 2), 200), ((1, 3), 300), ((2, 1), 400), ((1, 1), 900)]
            .into_iter()
            .map(|((s, e), at)| progress(&show(), &format!("show:{s}:{e}"), Some((s, e)), at, 0, true))
            .collect();
        let next = action(&two_seasons, &rows, &[], "2026-03-30", false).expect("next up");
        assert_eq!(next.label, "Next Up \u{2022} S2 E2");
        assert_eq!(next.video_id, "show:2:2");
    }

    #[test]
    fn continue_watching_drops_stale_resumes_and_keeps_movies() {
        let stale = [
            progress(&show(), "show:1:4", Some((1, 4)), 100, 10_000, false),
            progress(&show(), "show:1:5", Some((1, 5)), 200, 0, true),
        ];
        assert!(continue_watching_progress_entries(&stale, 20, true).is_empty());

        let mixed = [
            progress(&show(), "show:1:4", Some((1, 4)), 100, 0, true),
            progress(&show(), "show:1:5", Some((1, 5)), 400, 10_000, false),
            progress(&content("movie", "movie-a"), "movie-a", None, 300, 10_000, false),
            progress(&content("movie", "movie-b"), "movie-b", None, 200, 10_000, false),
        ];
        assert_eq!(ids(&continue_watching_progress_entries(&mixed, 20, true)), ["show:1:5", "movie-a", "movie-b"]);

        let behind = [
            progress(&show(), "show:2:4", Some((2, 4)), 100, 15_000, false),
            progress(&show(), "show:2:2", Some((2, 2)), 200, 0, true),
        ];
        assert_eq!(ids(&continue_watching_progress_entries(&behind, 20, true)), ["show:2:4"]);
        assert!(continue_watching_progress_entries(&behind, 20, false).is_empty());

        let same = [
            progress(&show(), "show:2:4", Some((2, 4)), 100, 15_000, false),
            progress(&show(), "show:2:4", Some((2, 4)), 200, 0, true),
        ];
        assert!(continue_watching_progress_entries(&same, 20, true).is_empty());
        assert!(continue_watching_progress_entries(&same, 20, false).is_empty());
    }

    #[test]
    fn resume_for_series_matches_type_variants_but_not_movie_casing() {
        let stale = progress(&content("SeRiEs", "show"), "show:1:4", Some((1, 4)), 100, 10_000, false);
        let done = progress(&content("tV", "show"), "show:1:5", Some((1, 5)), 200, 0, true);
        for requested in ["series", "TV", "Show", "TvShow"] {
            let wanted = content(requested, "show");
            assert_eq!(resume_progress_for_series(&wanted, &[stale.clone(), done.clone()]), None);
            assert_eq!(resume_progress_for_series(&wanted, &[done.clone(), stale.clone()]), None);
        }
        let movie = progress(&content("movie", "shared"), "shared", None, 100, 10_000, false);
        let other_case = progress(&content("Movie", "shared"), "shared", None, 200, 10_000, true);
        assert_eq!(resume_progress_for_series(&content("movie", "shared"), &[other_case, movie.clone()]), Some(movie));
    }

    #[test]
    fn prefer_resume_looks_at_episode_position_and_time() {
        let resume = progress(&show(), "show:2:4", Some((2, 4)), 100, 15_000, false);
        let completed = |season, number, at| WatchingCompletedEpisode { season_number: season, episode_number: number, marked_at_epoch_ms: at };
        assert!(should_prefer_resume(Some(&resume), Some(&completed(2, 2, 300)), true));
        assert!(!should_prefer_resume(Some(&resume), Some(&completed(2, 2, 300)), false));
        assert!(!should_prefer_resume(Some(&resume), Some(&completed(2, 4, 200)), true));
        assert!(!should_prefer_resume(Some(&resume), Some(&completed(2, 5, 200)), true));
        assert!(!should_prefer_resume(Some(&resume), Some(&completed(2, 5, 200)), false));
        let newer = progress(&show(), "show:2:4", Some((2, 4)), 300, 15_000, false);
        assert!(should_prefer_resume(Some(&newer), Some(&completed(3, 1, 100)), true));
    }

    #[test]
    fn next_released_episode_rules() {
        let split = [
            episode("sp1", 0, 1, Some("2026-01-01"), true),
            episode("s1e1", 1, 1, Some("2026-01-08"), true),
            episode("s1e2", 1, 2, Some("2026-01-15"), true),
            episode("s2e1", 2, 1, Some("2026-01-22"), true),
            episode("s2e2", 2, 2, Some("2026-01-29"), true),
        ];
        let found = next_released_episode_after(&show(), &split, Some(1), Some(3), "2026-02-01", false).expect("global index");
        assert_eq!(found.video_id, "s2e2");

        let phantom = [episode("s1e1", 1, 1, Some("2026-01-01"), true), episode("s3e1", 3, 1, None, false)];
        assert_eq!(next_released_episode_after(&show(), &phantom, Some(1), Some(1), "2026-07-05", true), None);

        for (date, today) in [("2026-07-12", "2026-07-05"), ("2026-07-12T20:00:00", "2026-07-12")] {
            let dated = [episode("s1e1", 1, 1, Some("2026-07-01"), true), episode("s1e2", 1, 2, Some(date), false)];
            let next = next_released_episode_after(&show(), &dated, Some(1), Some(1), today, true).expect("upcoming");
            assert_eq!(next.video_id, "s1e2");
        }
    }

    #[test]
    fn release_checks_use_the_exact_instant() {
        let exact = 1_768_489_200_000_i64;
        assert!(!is_released_by("2026-01-15", Some("2026-01-15T15:00:00Z"), true, exact - 1));
        assert!(is_released_by("2026-01-15", Some("2026-01-15T15:00:00Z"), true, exact));
        let midnight = 1_768_435_200_000_i64;
        assert!(!is_released_by("2026-01-14", Some("2026-01-15"), true, midnight - 1));
        assert!(is_released_by("2026-01-14", Some("2026-01-15"), true, midnight));
        assert!(should_surface_next_episode(Some(1), Some(1), "2026-07-05", Some("2026-07-12"), true, false, 0));
        assert!(!should_surface_next_episode(Some(1), Some(1), "2026-07-05", Some("2026-07-12"), false, false, 0));
    }

    #[test]
    fn latest_completed_episode_prefers_the_furthest_one() {
        let latest = |progress_rows: &[WatchingProgressRecord], watched_rows: &[WatchingWatchedRecord]| {
            latest_completed_series_episode(&show(), progress_rows, watched_rows, true)
                .map(|e| (e.season_number, e.episode_number, e.marked_at_epoch_ms))
        };
        let row = |season, number, at| progress(&show(), "v", Some((season, number)), at, 0, true);
        assert_eq!(latest(&[row(1, 2, 100)], &[watched(1, 3, 200)]), Some((1, 3, 200)));
        assert_eq!(latest(&[row(1, 3, 300)], &[watched(1, 2, 200)]), Some((1, 3, 300)));
        assert_eq!(latest(&[row(1, 5, 100), row(1, 1, 600)], &[]), Some((1, 5, 100)));
        assert_eq!(latest(&[row(2, 3, 200)], &[watched(1, 1, 500)]), Some((2, 3, 200)));
    }

    #[test]
    fn release_day_arithmetic() {
        assert_eq!(days_until_explicit_release("2026-05-23", Some("2026-05-23")), Some(0));
        assert_eq!(days_until_explicit_release("2026-05-23", Some("2026-05-30")), Some(7));
        assert_eq!(days_until_explicit_release("2026-05-23", Some("2026-05-20")), Some(-3));
        assert_eq!(days_until_explicit_release("invalid", Some("2026-05-23")), None);
        assert_eq!(days_until_explicit_release("2026-05-23", None), None);
        assert_eq!(iso_epoch_day("1970-01-01"), 0);
        assert_eq!(iso_epoch_day("2026-05-23"), 20596);
        assert_eq!(iso_epoch_day("2024-02-29"), 19782);
        assert_eq!(iso_epoch_day("2023-03-01"), 19417);
    }
}
