//! features/calendar/*.kt (desktop) (stage 1: types and signatures). Bodies come in stage 2.
#![allow(dead_code, unused_variables)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::Core;

pub const CALENDAR_PAST_DAYS: i64 = 7;
pub const CALENDAR_FUTURE_DAYS: i64 = 120;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalendarEpisode {
    #[serde(rename = "video_id")] pub video_id: String,
    pub season: i32,
    pub episode: i32,
    #[serde(default)] pub title: Option<String>,
    pub released: String,
    #[serde(default)] pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalendarSeries {
    #[serde(rename = "content_id")] pub content_id: String,
    #[serde(rename = "content_type")] pub content_type: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub background: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub episodes: Vec<CalendarEpisode>,
    #[serde(rename = "fetched_at")] pub fetched_at: i64,
    #[serde(rename = "next_refresh_at")] pub next_refresh_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarTarget {
    pub content_id: String,
    pub content_type: String,
    pub name: String,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EpisodeSchedule {
    pub name: Option<String>,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
    pub episodes: Vec<CalendarEpisode>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EpisodeScheduleResult { Found(EpisodeSchedule), Failed }

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarEntry {
    pub content_id: String,
    pub content_type: String,
    pub name: String,
    pub poster: Option<String>,
    pub episode: CalendarEpisode,
    pub released_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarDay {
    pub epoch_day: i64,
    pub entries: Vec<CalendarEntry>,
}
impl CalendarDay {
    pub fn date(&self) -> String { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalendarRetry {
    pub failures: i32,
    #[serde(rename = "retry_at")] pub retry_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CalendarSnapshot {
    #[serde(default)] pub series: Vec<CalendarSeries>,
    #[serde(default)] pub retries: BTreeMap<String, CalendarRetry>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarWatched {
    pub watched_keys: BTreeSet<String>,
    pub completed_episodes: BTreeSet<String>,
}
impl CalendarWatched {
    pub fn contains(&self, entry: &CalendarEntry) -> bool { todo!() }
}

/// Kotlin's `isWatched` lambda is replaced by the `watched` set it closes over.
#[derive(Clone, Debug, PartialEq)]
pub struct CalendarView {
    pub today: i64,
    pub days: Vec<CalendarDay>,
    pub is_refreshing: bool,
    pub has_refreshed: bool,
    pub watched: CalendarWatched,
}

pub struct CalendarStorage {
    core: Arc<Core>,
}
impl CalendarStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_payload(&self, profile_id: i32) -> Option<String> { todo!() }
    pub fn save_payload(&self, profile_id: i32, payload: &str) { todo!() }
}

pub struct CalendarRepository {
    core: Arc<Core>,
    /// Kotlin `changes: SharedFlow<Unit>`; a counter bumped on every change.
    pub changes: crate::core::StateFlow<u64>,
}
impl CalendarRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, changes: crate::core::StateFlow::new(0) } }
    pub fn open(&self) { todo!() }
    pub fn view(&self) -> CalendarView { todo!() }
}

pub fn calendar_today(now_ms: i64) -> i64 { todo!() }
pub fn build_calendar_days(series: &[CalendarSeries], from: i64, to: i64) -> Vec<CalendarDay> { todo!() }
pub fn trim_calendar_episodes(episodes: &[CalendarEpisode], now_ms: i64) -> Vec<CalendarEpisode> { todo!() }
pub fn calendar_retry_at(failures: i32, now_ms: i64) -> i64 { todo!() }
pub fn is_calendar_due(series: Option<&CalendarSeries>, retry_at: Option<i64>, now_ms: i64) -> bool { todo!() }
pub fn is_calendar_stale(series: &CalendarSeries, now_ms: i64) -> bool { todo!() }
pub fn release_start_year(release_info: Option<&str>) -> Option<i32> { todo!() }
pub fn video_series_id(video_id: &str) -> Option<String> { todo!() }
pub fn completed_calendar_episodes(entries: &[crate::watch::WatchProgressEntry]) -> BTreeSet<String> { todo!() }
