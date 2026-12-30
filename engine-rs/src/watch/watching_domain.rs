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
