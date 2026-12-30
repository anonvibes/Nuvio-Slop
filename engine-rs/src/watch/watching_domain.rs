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
pub fn watched_key(content: &WatchingContentRef, season_number: Option<i32>, episode_number: Option<i32>) -> String { todo!() }
pub fn should_store_progress(position_ms: i64, duration_ms: i64) -> bool { todo!() }
pub fn is_progress_complete(position_ms: i64, duration_ms: i64, is_ended: bool) -> bool { todo!() }
pub fn is_short_placeholder_duration(duration_ms: i64) -> bool { todo!() }
/// Kotlin defaults: available = true, now_epoch_ms = now.
pub fn is_released_by(today_iso_date: &str, released_date: Option<&str>, available: bool, now_epoch_ms: i64) -> bool { todo!() }
#[allow(clippy::too_many_arguments)]
pub fn should_surface_next_episode(watched_season_number: Option<i32>, candidate_season_number: Option<i32>, today_iso_date: &str, released_date: Option<&str>, show_unaired_next_up: bool, available: bool, now_epoch_ms: i64) -> bool { todo!() }
pub fn days_until_explicit_release(today_iso_date: &str, released_date: Option<&str>) -> Option<i32> { todo!() }
pub fn iso_epoch_day(date: &str) -> i64 { todo!() }
pub fn released_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64) -> Vec<WatchingReleasedEpisode> { todo!() }
pub fn released_main_season_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64) -> Vec<WatchingReleasedEpisode> { todo!() }
pub fn has_watched_all_main_season_episodes(episodes: &[WatchingReleasedEpisode], today_iso_date: &str, now_epoch_ms: i64, is_episode_watched: &dyn Fn(&WatchingReleasedEpisode) -> bool) -> bool { todo!() }
pub fn latest_completed_series_episode(content: &WatchingContentRef, progress_records: &[WatchingProgressRecord], watched_records: &[WatchingWatchedRecord], prefer_furthest_episode: bool) -> Option<WatchingCompletedEpisode> { todo!() }
pub fn normalize_season_number(season_number: Option<i32>) -> i32 { season_number.map(|s| s.max(0)).unwrap_or(0) }

// SeriesContinuity.kt
/// Kotlin `String?.isSeriesLikeWatchingContentType(includeAnime = false)`.
pub fn is_series_like_watching_content_type(r#type: Option<&str>, include_anime: bool) -> bool { todo!() }
pub fn resume_progress_for_series(content: &WatchingContentRef, progress_records: &[WatchingProgressRecord]) -> Option<WatchingProgressRecord> { todo!() }
pub fn continue_watching_progress_entries(progress_records: &[WatchingProgressRecord], limit: usize, prefer_furthest_episode: bool) -> Vec<WatchingProgressRecord> { todo!() }
pub fn should_prefer_resume(resume_record: Option<&WatchingProgressRecord>, latest_completed_episode: Option<&WatchingCompletedEpisode>, prefer_furthest_episode: bool) -> bool { todo!() }
pub fn next_released_episode_after(content: &WatchingContentRef, episodes: &[WatchingReleasedEpisode], season_number: Option<i32>, episode_number: Option<i32>, today_iso_date: &str, show_unaired_next_up: bool) -> Option<WatchingReleasedEpisode> { todo!() }
#[allow(clippy::too_many_arguments)]
pub fn decide_series_primary_action(content: &WatchingContentRef, episodes: &[WatchingReleasedEpisode], progress_records: &[WatchingProgressRecord], watched_records: &[WatchingWatchedRecord], today_iso_date: &str, prefer_furthest_episode: bool, show_unaired_next_up: bool, default_video_id: Option<&str>, allow_rewatch: bool) -> Option<WatchingSeriesPrimaryAction> { todo!() }
pub fn build_playback_video_id(content: &WatchingContentRef, season_number: Option<i32>, episode_number: Option<i32>, fallback_video_id: Option<&str>) -> String { todo!() }
pub fn play_label(season_number: Option<i32>, episode_number: Option<i32>) -> String { todo!() }
pub fn resume_label(season_number: Option<i32>, episode_number: Option<i32>) -> String { todo!() }
