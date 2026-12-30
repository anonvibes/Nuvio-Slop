//! features/calendar/*.kt (desktop).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::stream::StreamExt;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::account::AuthState;
use crate::app::App;
use crate::core::Core;
use crate::library::LibraryItem;
use crate::social::notifications::{is_series_library_type, normalize_series_type};
use crate::tracking::simkl::{simkl_library_status_definitions, SimklListStatus};
use crate::watch::release_date::{
    iso_epoch_day, local_iso_date_at_epoch_ms, now_epoch_ms, parse_episode_release_epoch_ms,
    parse_episode_release_local_date,
};
use crate::watch::{WatchProgressEntry, WatchedItem};

use super::meta_details_models::{MetaDetails, MetaVideo};

pub const CALENDAR_PAST_DAYS: i64 = 7;
pub const CALENDAR_FUTURE_DAYS: i64 = 120;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
pub const CALENDAR_MAX_EPISODES: usize = 60;
const PAST_WINDOW_MS: i64 = 62 * DAY_MS;
const STALE_MS: i64 = 60 * DAY_MS;
const AFTER_AIR_MS: i64 = 3 * HOUR_MS;
const MAX_WAIT_MS: i64 = 7 * DAY_MS;
const AIRING_RECHECK_MS: i64 = 2 * DAY_MS;
const RECENT_AIR_MS: i64 = 14 * DAY_MS;
const IDLE_RECHECK_MS: i64 = 14 * DAY_MS;
const ENDED_RECHECK_MS: i64 = 30 * DAY_MS;
const FIRST_RETRY_MS: i64 = 30 * 60_000;
const MAX_RETRY_MS: i64 = DAY_MS;
pub const CALENDAR_MAX_TARGETS: usize = 150;
const RECENT_PROGRESS_MS: i64 = 90 * DAY_MS;
pub const CALENDAR_MAX_PREMIERE_CANDIDATES: usize = 50;
const AMBIGUOUS_SIBLING: &str = "__ambiguous__";
const VIDEO_SERIES_NAMESPACES: [&str; 8] = ["kitsu", "mal", "anilist", "anidb", "tmdb", "tvdb", "trakt", "simkl"];
// Kotlin MdbListLibraryModels.kt list key prefixes that are read-only lists.
const READ_ONLY_MDBLIST_PREFIXES: [&str; 3] = ["mdblist:dynamic:", "mdblist:external:", "mdblist:liked:"];
const FETCH_CONCURRENCY: usize = 3;
const FETCH_BATCH_SIZE: usize = 6;
const REFRESH_DEBOUNCE: Duration = Duration::from_millis(500);

pub type Siblings = HashMap<String, BTreeSet<String>>;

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
    pub fn date(&self) -> String {
        chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
            .and_then(|epoch| epoch.checked_add_signed(chrono::TimeDelta::try_days(self.epoch_day)?))
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }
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
    /// The account's marks only; `CalendarRepository::is_watched` adds the Simkl anime fallback.
    pub fn contains(&self, entry: &CalendarEntry) -> bool {
        let episode = &entry.episode;
        crate::watch::watched_item_keys(&entry.content_type, &entry.content_id, Some(episode.season), Some(episode.episode))
            .iter()
            .any(|key| self.watched_keys.contains(key))
            || self.completed_episodes.contains(&episode_key(&entry.content_id, episode.season, episode.episode))
    }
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
    pub fn load_payload(&self, profile_id: i32) -> Option<String> {
        let key = crate::core::storage::profile_key("calendar_payload", profile_id);
        self.core.storage.store("nuvio_calendar").get_string(&key)
    }
    pub fn save_payload(&self, profile_id: i32, payload: &str) {
        let key = crate::core::storage::profile_key("calendar_payload", profile_id);
        self.core.storage.store("nuvio_calendar").put_string(&key, Some(payload));
    }
}

/// Whose schedule is loaded. A different account or profile never sees another's.
#[derive(Clone, Debug, PartialEq)]
struct Owner {
    user_id: Option<String>,
    profile_id: i32,
}

#[derive(Default)]
struct RepositoryState {
    loaded: Option<(Owner, CalendarSnapshot)>,
    started: bool,
    refreshed_for: Option<Owner>,
}

/// Which shows are followed and when their episodes air. It only reads the account: the schedule is stored on
/// this computer and never uploaded. The view is built when asked for, and `changes` says when to ask again.
pub struct CalendarRepository {
    core: Arc<Core>,
    /// Kotlin `changes: SharedFlow<Unit>`; a counter bumped on every change.
    pub changes: crate::core::StateFlow<u64>,
    state: Mutex<RepositoryState>,
    requests: Arc<tokio::sync::Notify>,
    refreshing: AtomicBool,
}
impl CalendarRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            changes: crate::core::StateFlow::new(0),
            state: Mutex::default(),
            requests: Arc::default(),
            refreshing: AtomicBool::new(false),
        }
    }

    /// Called when the screen opens: loads what the list is made from and fetches what is due.
    pub fn open(&self) {
        let app = self.core.app();
        app.library.library_repository.ensure_loaded();
        app.watch.watch_progress_repository.ensure_loaded();
        app.watch.watched_repository.ensure_loaded();
        app.watch.continue_watching_preferences_repository.ensure_loaded();
        self.start();
        self.requests.notify_one();
    }

    pub fn view(&self) -> CalendarView {
        let app = self.core.app();
        let owner = self.owner();
        let snapshot = self.load(&owner);
        let by_id: HashMap<&str, &CalendarSeries> = snapshot.series.iter().map(|s| (s.content_id.as_str(), s)).collect();
        let series: Vec<CalendarSeries> = self
            .targets(&snapshot)
            .iter()
            .filter_map(|t| by_id.get(t.content_id.as_str()).map(|s| (*s).clone()))
            .collect();
        let today = calendar_today(now_epoch_ms());
        let watched = CalendarWatched {
            watched_keys: app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone()),
            completed_episodes: app
                .watch
                .watch_progress_repository
                .ui_state
                .with(|s| completed_calendar_episodes(&s.entries)),
        };
        CalendarView {
            today,
            days: build_calendar_days(&series, today - CALENDAR_PAST_DAYS, today + CALENDAR_FUTURE_DAYS),
            is_refreshing: self.refreshing.load(Ordering::SeqCst),
            has_refreshed: self.state.lock().refreshed_for.as_ref() == Some(&owner),
            watched,
        }
    }

    /// Kotlin `CalendarView.isWatched`.
    pub fn is_watched(&self, watched: &CalendarWatched, entry: &CalendarEntry) -> bool {
        watched.contains(entry)
            || self
                .core
                .app()
                .tracking
                .simkl_anime_watched_fallback
                .is_watched(&entry.episode.video_id, entry.episode.episode)
    }

    fn notify_changed(&self) {
        self.changes.update(|n| n.wrapping_add(1));
    }

    fn start(&self) {
        {
            let mut state = self.state.lock();
            if state.started {
                return;
            }
            state.started = true;
        }
        let app = self.core.app();
        let requests = self.requests.clone();
        let worker = app.clone();
        tokio::spawn(async move {
            loop {
                requests.notified().await;
                let app = worker.clone();
                let run = tokio::spawn(async move { app.content.calendar_repository.run_refresh().await });
                let failed = run.await.is_err();
                let repository = &worker.content.calendar_repository;
                if failed {
                    crate::core::log::line("Calendar", "Calendar refresh failed");
                    // Show what is stored rather than loading for ever.
                    let owner = repository.owner();
                    repository.state.lock().refreshed_for = Some(owner);
                }
                repository.refreshing.store(false, Ordering::SeqCst);
                repository.notify_changed();
            }
        });
        tokio::spawn(watch_for_changes(app, self.requests.clone()));
    }

    async fn run_refresh(&self) {
        let owner = self.owner();
        let mut snapshot = self.load(&owner);
        let tracked = self.targets(&snapshot);
        let started_at = now_epoch_ms();
        let due: Vec<CalendarTarget> = {
            let by_id: HashMap<&str, &CalendarSeries> =
                snapshot.series.iter().map(|s| (s.content_id.as_str(), s)).collect();
            tracked
                .iter()
                .filter(|t| {
                    is_calendar_due(
                        by_id.get(t.content_id.as_str()).copied(),
                        snapshot.retries.get(&t.content_id).map(|r| r.retry_at),
                        started_at,
                    )
                })
                .cloned()
                .collect()
        };
        if !due.is_empty() {
            self.refreshing.store(true, Ordering::SeqCst);
            self.notify_changed();
        }
        for batch in due.chunks(FETCH_BATCH_SIZE) {
            let app = self.core.app();
            let results: Vec<(CalendarTarget, EpisodeScheduleResult)> = futures::stream::iter(batch.to_vec())
                .map(|target| {
                    let app = app.clone();
                    async move {
                        let result = fetch_episode_schedule(&app, &target).await;
                        (target, result)
                    }
                })
                .buffered(FETCH_CONCURRENCY)
                .collect()
                .await;
            // Schedules come from the active profile's add-ons, so stop if that changed meanwhile.
            if self.owner() != owner {
                return;
            }
            snapshot = snapshot_with_results(snapshot, &results, now_epoch_ms());
            self.save(&owner, &snapshot);
            self.notify_changed();
        }
        // Nothing followed can also mean the lists have not loaded yet; do not prune on that.
        if !tracked.is_empty() {
            let tracked_ids: HashSet<String> = tracked.iter().map(|t| t.content_id.clone()).collect();
            self.save(&owner, &snapshot_pruned(snapshot, &tracked_ids, now_epoch_ms()));
        }
        self.state.lock().refreshed_for = Some(owner);
    }

    /// Recently watched and saved shows, plus saved shows that are about to premiere.
    fn targets(&self, snapshot: &CalendarSnapshot) -> Vec<CalendarTarget> {
        let app = self.core.app();
        let library = app.library.library_repository.ui_state.with(|s| s.items.clone());
        let progress_repository = &app.watch.watch_progress_repository;
        let progress = progress_repository.ui_state.with(|s| s.entries.clone());
        let watched = app.watch.watched_repository.ui_state.with(|s| s.items.clone());
        let siblings = progress_repository.show_id_siblings();
        let now = now_epoch_ms();
        let mut upcoming_ids: HashSet<String> = snapshot
            .series
            .iter()
            .filter(|s| {
                s.episodes.iter().any(|e| parse_episode_release_epoch_ms(Some(&e.released)).unwrap_or(0) > now)
            })
            .map(|s| s.content_id.clone())
            .collect();
        let profile_id = app.account.profile_repository.active_profile_id();
        let source = progress_repository.active_source_state.value();
        upcoming_ids.extend(
            app.watch
                .continue_watching_enrichment_cache
                .get_next_up_snapshot(profile_id, &source)
                .into_iter()
                .filter(|item| !item.has_aired)
                .map(|item| item.content_id),
        );
        let is_dropped = |id: &str| progress_repository.is_dropped_show(id);
        let followed = calendar_targets(&library, &progress, now, &is_dropped, &watched, &siblings, &upcoming_ids);
        let followed_ids: HashSet<String> =
            followed.iter().flat_map(|t| valid_sibling_ids(&siblings, &t.content_id)).collect();
        let current_year = crate::watch::CurrentDateProvider::today_iso_date()
            .chars()
            .take(4)
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        let premieres = calendar_premiere_candidates(
            &library,
            &progress.iter().map(|e| e.parent_meta_id.clone()).collect(),
            &progress.iter().filter_map(|e| video_series_id(&e.video_id)).collect(),
            &watched.iter().filter(|w| w.season.is_some()).map(|w| w.id.clone()).collect(),
            &siblings,
            &is_dropped,
            current_year,
        );
        let mut out = followed;
        out.extend(
            premieres
                .into_iter()
                .filter(|p| !valid_sibling_ids(&siblings, &p.content_id).iter().any(|id| followed_ids.contains(id))),
        );
        out
    }

    fn owner(&self) -> Owner {
        let app = self.core.app();
        let user_id = match app.account.auth_repository.state.value() {
            AuthState::Authenticated { user_id, .. } => Some(user_id),
            _ => None,
        };
        Owner { user_id, profile_id: app.account.profile_repository.active_profile_id() }
    }

    fn load(&self, owner: &Owner) -> CalendarSnapshot {
        let mut state = self.state.lock();
        if let Some((_, snapshot)) = state.loaded.as_ref().filter(|(o, _)| o == owner) {
            return snapshot.clone();
        }
        let snapshot = match self.core.app().content.calendar_storage.load_payload(owner.profile_id) {
            Some(payload) => serde_json::from_str(&payload).unwrap_or_else(|_| {
                crate::core::log::line("Calendar", "Calendar snapshot unreadable");
                CalendarSnapshot::default()
            }),
            None => CalendarSnapshot::default(),
        };
        state.loaded = Some((owner.clone(), snapshot.clone()));
        snapshot
    }

    /// Signing out wipes the stores; a late result must not write the old account's shows back.
    fn save(&self, owner: &Owner, snapshot: &CalendarSnapshot) {
        let current = self.owner();
        let mut state = self.state.lock();
        let Some((loaded_owner, loaded)) = state.loaded.as_ref() else { return };
        if current != *owner || loaded_owner != owner || loaded == snapshot {
            return;
        }
        state.loaded = Some((owner.clone(), snapshot.clone()));
        if let Ok(payload) = serde_json::to_string(snapshot) {
            self.core.app().content.calendar_storage.save_payload(owner.profile_id, &payload);
        }
    }
}

/// Saving, watching or marking a title changes which shows are followed.
async fn watch_for_changes(app: Arc<App>, requests: Arc<tokio::sync::Notify>) {
    let library = &app.library.library_repository.ui_state;
    let progress = &app.watch.watch_progress_repository.ui_state;
    let watched = &app.watch.watched_repository.ui_state;
    let (mut library_changes, mut progress_changes, mut watched_changes) =
        (library.subscribe(), progress.subscribe(), watched.subscribe());
    let mut last = None;
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        let current = (
            library.with(|s| s.items.clone()),
            progress.with(|s| {
                s.entries
                    .iter()
                    .map(|e| (e.parent_meta_id.clone(), e.is_effectively_completed()))
                    .collect::<BTreeSet<_>>()
            }),
            watched.with(|s| s.watched_keys.clone()),
        );
        if last.as_ref() != Some(&current) {
            last = Some(current);
            deadline = Some(tokio::time::Instant::now() + REFRESH_DEBOUNCE);
        }
        let quiet = deadline.unwrap_or_else(tokio::time::Instant::now);
        tokio::select! {
            r = library_changes.changed() => if r.is_err() { return },
            r = progress_changes.changed() => if r.is_err() { return },
            r = watched_changes.changed() => if r.is_err() { return },
            _ = tokio::time::sleep_until(quiet), if deadline.is_some() => {
                deadline = None;
                requests.notify_one();
            }
        }
    }
}

async fn fetch_episode_schedule(app: &Arc<App>, target: &CalendarTarget) -> EpisodeScheduleResult {
    let type_ = normalize_series_type(&target.content_type);
    match app.content.meta_details_repository.fetch(&type_, &target.content_id, false).await {
        Some(meta) => EpisodeScheduleResult::Found(to_episode_schedule(&meta)),
        None => EpisodeScheduleResult::Failed,
    }
}

fn cleaned(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

pub fn to_episode_schedule(meta: &MetaDetails) -> EpisodeSchedule {
    EpisodeSchedule {
        name: cleaned(Some(&meta.name)),
        poster: cleaned(meta.poster.as_deref()),
        background: cleaned(meta.background.as_deref()),
        logo: cleaned(meta.logo.as_deref()),
        episodes: meta.videos.iter().filter_map(to_calendar_episode).collect(),
    }
}

fn to_calendar_episode(video: &MetaVideo) -> Option<CalendarEpisode> {
    Some(CalendarEpisode {
        video_id: cleaned(Some(&video.id))?,
        season: video.season.filter(|s| *s > 0)?,
        episode: video.episode.filter(|e| *e > 0)?,
        released: cleaned(video.released.as_deref())?,
        title: cleaned(Some(&video.title)),
        thumbnail: cleaned(video.thumbnail.as_deref()),
    })
}

pub fn snapshot_with_results(
    snapshot: CalendarSnapshot,
    results: &[(CalendarTarget, EpisodeScheduleResult)],
    now_ms: i64,
) -> CalendarSnapshot {
    if results.is_empty() {
        return snapshot;
    }
    let CalendarSnapshot { mut series, mut retries } = snapshot;
    for (target, result) in results {
        let id = target.content_id.clone();
        match result {
            EpisodeScheduleResult::Found(schedule) => {
                let episodes = trim_calendar_episodes(&schedule.episodes, now_ms);
                let has_older = episodes.is_empty()
                    && schedule.episodes.iter().any(|e| parse_episode_release_epoch_ms(Some(&e.released)).is_some());
                let next_refresh_at = next_calendar_refresh_at(&episodes, now_ms, has_older);
                let entry = CalendarSeries {
                    content_id: id.clone(),
                    content_type: target.content_type.clone(),
                    name: schedule.name.clone().unwrap_or_else(|| target.name.clone()),
                    poster: schedule.poster.clone().or_else(|| target.poster.clone()),
                    background: schedule.background.clone().or_else(|| target.background.clone()),
                    logo: schedule.logo.clone().or_else(|| target.logo.clone()),
                    episodes,
                    fetched_at: now_ms,
                    next_refresh_at,
                };
                match series.iter_mut().find(|s| s.content_id == id) {
                    Some(existing) => *existing = entry,
                    None => series.push(entry),
                }
                retries.remove(&id);
            }
            EpisodeScheduleResult::Failed => {
                let failures = retries.get(&id).map_or(0, |r| r.failures) + 1;
                retries.insert(id, CalendarRetry { failures, retry_at: calendar_retry_at(failures, now_ms) });
            }
        }
    }
    CalendarSnapshot { series, retries }
}

pub fn snapshot_pruned(mut snapshot: CalendarSnapshot, tracked_ids: &HashSet<String>, now_ms: i64) -> CalendarSnapshot {
    let kept = |s: &CalendarSeries| tracked_ids.contains(&s.content_id) || !is_calendar_stale(s, now_ms);
    if snapshot.series.iter().all(&kept) && snapshot.retries.keys().all(|k| tracked_ids.contains(k)) {
        return snapshot;
    }
    snapshot.series.retain(&kept);
    snapshot.retries.retain(|k, _| tracked_ids.contains(k));
    snapshot
}

pub fn calendar_today(now_ms: i64) -> i64 {
    local_iso_date_at_epoch_ms(now_ms).map(|d| iso_epoch_day(&d)).unwrap_or_else(|| now_ms.div_euclid(DAY_MS))
}

pub fn build_calendar_days(series: &[CalendarSeries], from: i64, to: i64) -> Vec<CalendarDay> {
    let mut buckets: BTreeMap<i64, Vec<CalendarEntry>> = BTreeMap::new();
    let mut seen = HashSet::new();
    for show in series {
        for episode in &show.episodes {
            let Some(date) = parse_episode_release_local_date(Some(&episode.released)) else { continue };
            let epoch_day = iso_epoch_day(&date);
            if epoch_day < from || epoch_day > to {
                continue;
            }
            let Some(released_at) = parse_episode_release_epoch_ms(Some(&episode.released)) else { continue };
            if !seen.insert(format!(
                "{}|{}|{}|{}",
                show.name.to_lowercase(),
                episode.season,
                episode.episode,
                episode.released
            )) {
                continue;
            }
            buckets.entry(epoch_day).or_default().push(CalendarEntry {
                content_id: show.content_id.clone(),
                content_type: show.content_type.clone(),
                name: if show.name.trim().is_empty() { show.content_id.clone() } else { show.name.clone() },
                poster: show.poster.clone(),
                episode: episode.clone(),
                released_at,
            });
        }
    }
    buckets
        .into_iter()
        .map(|(epoch_day, mut entries)| {
            entries.sort_by_cached_key(|e| (e.released_at, e.name.to_lowercase(), e.episode.season, e.episode.episode));
            CalendarDay { epoch_day, entries }
        })
        .collect()
}

fn is_iso_day_before(value: &str, day: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= day.len() && bytes[4] == b'-' && bytes[7] == b'-' && value < day
}

pub fn trim_calendar_episodes(episodes: &[CalendarEpisode], now_ms: i64) -> Vec<CalendarEpisode> {
    let cutoff = now_ms - PAST_WINDOW_MS;
    let skip_before = CalendarDay { epoch_day: (cutoff - DAY_MS).div_euclid(DAY_MS), entries: Vec::new() }.date();
    let mut dated: Vec<(i64, &CalendarEpisode)> = episodes
        .iter()
        .filter(|e| !is_iso_day_before(&e.released, &skip_before))
        .filter_map(|e| Some((parse_episode_release_epoch_ms(Some(&e.released))?, e)))
        .filter(|(released_at, _)| *released_at >= cutoff)
        .collect();
    dated.sort_by_key(|d| d.0);
    let mut seen = HashSet::new();
    dated.retain(|(_, e)| seen.insert((e.season, e.episode)));
    let split = dated.iter().position(|d| d.0 > now_ms).unwrap_or(dated.len());
    let upcoming = (dated.len() - split)
        .min((CALENDAR_MAX_EPISODES / 2).max(CALENDAR_MAX_EPISODES.saturating_sub(split)));
    let aired = split.min(CALENDAR_MAX_EPISODES - upcoming);
    dated[split - aired..split + upcoming].iter().map(|d| d.1.clone()).collect()
}

pub fn next_calendar_refresh_at(episodes: &[CalendarEpisode], now_ms: i64, has_older_episodes: bool) -> i64 {
    let mut upcoming: Option<i64> = None;
    let mut latest_aired: Option<i64> = None;
    for released_at in episodes.iter().filter_map(|e| parse_episode_release_epoch_ms(Some(&e.released))) {
        if released_at > now_ms {
            upcoming = Some(upcoming.map_or(released_at, |u| u.min(released_at)));
        } else {
            latest_aired = Some(latest_aired.map_or(released_at, |l| l.max(released_at)));
        }
    }
    match (upcoming, latest_aired) {
        (Some(upcoming), _) => (upcoming + AFTER_AIR_MS).min(now_ms + MAX_WAIT_MS),
        (None, Some(latest)) if latest >= now_ms - RECENT_AIR_MS => now_ms + AIRING_RECHECK_MS,
        (None, Some(_)) => now_ms + MAX_WAIT_MS,
        (None, None) if has_older_episodes => now_ms + ENDED_RECHECK_MS,
        (None, None) => now_ms + IDLE_RECHECK_MS,
    }
}

pub fn calendar_retry_at(failures: i32, now_ms: i64) -> i64 {
    let shift = (failures - 1).clamp(0, 6);
    now_ms + (FIRST_RETRY_MS << shift).min(MAX_RETRY_MS)
}

pub fn is_calendar_due(series: Option<&CalendarSeries>, retry_at: Option<i64>, now_ms: i64) -> bool {
    if retry_at.is_some_and(|r| r > now_ms) {
        return false;
    }
    series.map_or(true, |s| s.next_refresh_at <= now_ms)
}

pub fn is_calendar_stale(series: &CalendarSeries, now_ms: i64) -> bool {
    series.fetched_at < now_ms - STALE_MS
}

pub fn release_start_year(release_info: Option<&str>) -> Option<i32> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new("[0-9]{4}").expect("regex"));
    YEAR.find(release_info?)?.as_str().parse().ok()
}

pub fn valid_sibling_ids(siblings: &Siblings, id: &str) -> BTreeSet<String> {
    let only = || BTreeSet::from([id.to_string()]);
    let Some(known) = siblings.get(id) else { return only() };
    if known.contains(AMBIGUOUS_SIBLING) {
        return only();
    }
    let mut out: BTreeSet<String> = known
        .iter()
        .filter(|s| !siblings.get(*s).is_some_and(|set| set.contains(AMBIGUOUS_SIBLING)))
        .cloned()
        .collect();
    out.insert(id.to_string());
    out
}

pub fn video_series_id(video_id: &str) -> Option<String> {
    let first = video_id.find(':').filter(|i| *i > 0)?;
    if video_id.starts_with("tt") && first > 2 && video_id[2..first].bytes().all(|b| b.is_ascii_digit()) {
        return Some(video_id[..first].to_string());
    }
    let second = video_id[first + 1..].find(':').map(|i| i + first + 1).filter(|s| *s > first + 1)?;
    VIDEO_SERIES_NAMESPACES
        .iter()
        .any(|n| video_id[..first].eq_ignore_ascii_case(n))
        .then(|| video_id[..second].to_string())
}

fn episode_key(content_id: &str, season: i32, episode: i32) -> String {
    format!("{content_id}|{season}|{episode}")
}

pub fn completed_calendar_episodes(entries: &[WatchProgressEntry]) -> BTreeSet<String> {
    entries
        .iter()
        .filter(|e| e.is_effectively_completed())
        .filter_map(|e| Some(episode_key(&e.parent_meta_id, e.season_number?, e.episode_number?)))
        .collect()
}

fn is_trackable(id: &str) -> bool {
    !id.trim().is_empty() && !crate::servers::ServerItemRef::is_server_id(Some(id))
}

fn is_followed_list(item: &LibraryItem) -> bool {
    item.list_keys.is_empty()
        || item.list_keys.iter().any(|key| !READ_ONLY_MDBLIST_PREFIXES.iter().any(|p| key.starts_with(p)))
}

fn simkl_status(item: &LibraryItem) -> Option<SimklListStatus> {
    static BY_KEY: LazyLock<HashMap<String, SimklListStatus>> =
        LazyLock::new(|| simkl_library_status_definitions().into_iter().map(|d| (d.key, d.status)).collect());
    item.list_keys.iter().find_map(|key| BY_KEY.get(key).cloned())
}

fn is_paused_or_dropped(item: &LibraryItem) -> bool {
    matches!(simkl_status(item), Some(SimklListStatus::Dropped | SimklListStatus::OnHold))
}

fn follow_rank(item: &LibraryItem) -> i32 {
    match simkl_status(item) {
        Some(SimklListStatus::Watching) => 0,
        None => 1,
        Some(SimklListStatus::PlanToWatch) => 2,
        _ => 3,
    }
}

fn library_target(item: &LibraryItem) -> CalendarTarget {
    CalendarTarget {
        content_id: item.id.clone(),
        content_type: item.r#type.clone(),
        name: item.name.clone(),
        poster: item.poster.clone(),
        background: item.banner.clone(),
        logo: item.logo.clone(),
    }
}

pub fn calendar_targets(
    library: &[LibraryItem],
    progress: &[WatchProgressEntry],
    now_ms: i64,
    is_dropped: &dyn Fn(&str) -> bool,
    watched: &[WatchedItem],
    siblings: &Siblings,
    upcoming_ids: &HashSet<String>,
) -> Vec<CalendarTarget> {
    let mut targets: Vec<CalendarTarget> = Vec::new();
    let mut followed_ids: HashSet<String> = HashSet::new();
    let mut follow = |target: CalendarTarget| {
        let ids = valid_sibling_ids(siblings, &target.content_id);
        if ids.iter().any(|id| followed_ids.contains(id)) {
            return;
        }
        followed_ids.extend(ids);
        targets.push(target);
    };
    let recent_cutoff = now_ms - RECENT_PROGRESS_MS;
    let dropped_in_library: HashSet<&str> =
        library.iter().filter(|i| is_paused_or_dropped(i)).map(|i| i.id.as_str()).collect();
    let is_left_out = |id: &str| is_dropped(id) || dropped_in_library.contains(id);

    let progress_history = progress
        .iter()
        .filter(|e| is_series_library_type(&e.parent_meta_type) && is_trackable(&e.parent_meta_id))
        .map(|e| {
            (e.last_updated_epoch_ms, CalendarTarget {
                content_id: e.parent_meta_id.clone(),
                content_type: e.parent_meta_type.clone(),
                name: e.title.clone(),
                poster: e.poster.clone(),
                background: e.background.clone(),
                logo: e.logo.clone(),
            })
        });
    let watch_history = watched
        .iter()
        .filter(|w| is_series_library_type(&w.r#type) && is_trackable(&w.id))
        .map(|w| {
            (w.marked_at_epoch_ms, CalendarTarget {
                content_id: w.id.clone(),
                content_type: w.r#type.clone(),
                name: w.name.clone(),
                poster: w.poster.clone(),
                background: None,
                logo: None,
            })
        });
    let mut history: Vec<(i64, CalendarTarget)> =
        progress_history.chain(watch_history).filter(|(_, t)| !is_left_out(&t.content_id)).collect();
    history.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, target) in history.iter().filter(|(at, _)| *at >= recent_cutoff) {
        follow(target.clone());
    }

    let mut saved: Vec<&LibraryItem> = library
        .iter()
        .filter(|i| is_series_library_type(&i.r#type) && is_trackable(&i.id) && is_followed_list(i))
        .filter(|i| !(is_dropped(&i.id) || is_paused_or_dropped(i)))
        .collect();
    saved.sort_by(|a, b| {
        follow_rank(a).cmp(&follow_rank(b)).then_with(|| b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms))
    });
    let (completed, active): (Vec<&LibraryItem>, Vec<&LibraryItem>) =
        saved.into_iter().partition(|i| simkl_status(i) == Some(SimklListStatus::Completed));
    for item in active {
        follow(library_target(item));
    }
    for (_, target) in &history {
        follow(target.clone());
    }
    for item in completed {
        follow(library_target(item));
    }

    if targets.len() > CALENDAR_MAX_TARGETS {
        let past_limit = targets.split_off(CALENDAR_MAX_TARGETS);
        targets.extend(past_limit.into_iter().filter(|t| {
            valid_sibling_ids(siblings, &t.content_id).iter().any(|id| upcoming_ids.contains(id))
        }));
    }
    targets
}

pub fn calendar_premiere_candidates(
    library: &[LibraryItem],
    progress_content_ids: &HashSet<String>,
    progress_series_ids: &HashSet<String>,
    watched_content_ids: &HashSet<String>,
    siblings: &Siblings,
    is_dropped: &dyn Fn(&str) -> bool,
    current_year: i32,
) -> Vec<CalendarTarget> {
    let mut seen = HashSet::new();
    let mut items: Vec<&LibraryItem> = library
        .iter()
        .filter(|i| {
            is_series_library_type(&i.r#type)
                && !i.id.trim().is_empty()
                && !crate::servers::ServerItemRef::is_server_id(Some(&i.id))
                && is_followed_list(i)
        })
        .filter(|i| release_start_year(i.release_info.as_deref()).map_or(true, |y| y >= current_year - 1))
        .filter(|i| {
            !(progress_series_ids.contains(&i.id)
                || valid_sibling_ids(siblings, &i.id)
                    .iter()
                    .any(|id| progress_content_ids.contains(id) || watched_content_ids.contains(id)))
        })
        .filter(|i| !(is_dropped(&i.id) || is_paused_or_dropped(i)))
        .filter(|i| seen.insert(i.id.as_str()))
        .collect();
    items.sort_by(|a, b| b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms));
    items.into_iter().take(CALENDAR_MAX_PREMIERE_CANDIDATES).map(library_target).collect()
}
