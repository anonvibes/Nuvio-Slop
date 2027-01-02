//! HomeBridge.kt, CatalogBridge.kt, CollectionsBridge.kt, BridgeHomeCatalogLifecycle.kt,
//! BridgeHomeLoadingState.kt, features/ProgressiveHomeVisibility.kt.
//! Bridge methods are registered in `home::register`; these are the parts other areas call.

use crate::tracking::RewatchRunPosition;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use crate::app::App;
use crate::bridge::BridgeError;
use crate::content::{AddonsUiState, ManagedAddon, MetaVideo, ShuffleSurface};
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::home::{
    AvailableCatalog, CatalogTarget, Collection, CollectionSource, FolderViewMode, PosterShape, TmdbBuilderMode,
    TmdbCollectionFilters, TmdbCollectionMediaType,
};
use crate::runtime::{int, optional_int, optional_str, str, BridgeBackgroundValue};
use crate::watch::{ContinueWatchingItem, WatchProgressEntry, WatchedItem};

type BridgeReply = Result<Value, BridgeError>;

/// Kotlin prints a Float in its shortest form; a plain f32 -> f64 widening would add digits.
fn float_json(value: f32) -> Value {
    json!(value.to_string().parse::<f64>().unwrap_or(0.0))
}

fn text(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn not_blank(value: &str) -> Option<&str> {
    Some(value).filter(|v| !v.trim().is_empty())
}

fn episode_line(season: i32, episode: i32, title: Option<&str>) -> String {
    let title = title.and_then(not_blank).map(|t| format!(" \u{b7} {t}")).unwrap_or_default();
    format!("S{season} \u{b7} E{episode}{title}")
}

fn flag(params: &Map<String, Value>, key: &str, default: bool) -> bool {
    match params.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) if s == "true" => true,
        Some(Value::String(s)) if s == "false" => false,
        _ => default,
    }
}

// HomeBridge.kt

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UpNextSeed {
    pub id: String,
    pub r#type: String,
    pub season: i32,
    pub episode: i32,
    pub updated: i64,
}

/// The finished episode each show's Up Next card follows, newest first.
pub(crate) fn up_next_seeds(
    entries: &[WatchProgressEntry],
    watched: &[WatchedItem],
    provider_owns_completed_history: bool,
    prefer_furthest: bool,
    is_excluded: &dyn Fn(&str) -> bool,
) -> Vec<UpNextSeed> {
    let mut rows: Vec<UpNextSeed> = entries
        .iter()
        .filter(|e| e.is_effectively_completed())
        .filter_map(|e| {
            let (season, episode) = (e.season_number?, e.episode_number?);
            (season != 0).then(|| UpNextSeed {
                id: e.parent_meta_id.clone(),
                r#type: e.parent_meta_type.clone(),
                season,
                episode,
                updated: e.last_updated_epoch_ms,
            })
        })
        .collect();
    // MDBList sends its own completed history with the progress entries.
    if !provider_owns_completed_history {
        rows.extend(watched.iter().filter_map(|w| {
            let (season, episode) = (w.season?, w.episode?);
            (season != 0).then(|| UpNextSeed {
                id: w.id.clone(),
                r#type: w.r#type.clone(),
                season,
                episode,
                updated: w.marked_at_epoch_ms,
            })
        }));
    }
    // One row per show, in first-seen order; among equals the first wins (Kotlin maxBy).
    let mut best: Vec<UpNextSeed> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for row in rows {
        if is_excluded(&row.id) {
            continue;
        }
        match index.get(&row.id) {
            None => {
                index.insert(row.id.clone(), best.len());
                best.push(row);
            }
            Some(&i) => {
                let current = &best[i];
                let better = if prefer_furthest {
                    (row.season, row.episode, row.updated) > (current.season, current.episode, current.updated)
                } else {
                    row.updated > current.updated
                };
                if better {
                    best[i] = row;
                }
            }
        }
    }
    best.sort_by(|a, b| b.updated.cmp(&a.updated));
    best.truncate(16);
    best
}

fn rewatch_runs(app: &App) -> Vec<RewatchRunPosition> {
    app.tracking.simkl_sync_repository.ensure_loaded();
    app.tracking.simkl_sync_repository.state.with(|s| s.snapshot.rewatch_runs.clone())
}

/// Moves a series being rewatched onto its run, while the run is newer than the watch position.
fn apply_rewatch_runs(seeds: &mut Vec<UpNextSeed>, runs: &[RewatchRunPosition]) {
    if runs.is_empty() {
        return;
    }
    for seed in seeds.iter_mut() {
        let Some(run) = runs.iter().filter(|r| r.matches(Some(seed.id.as_str()))).max_by_key(|r| r.marked_at_epoch_ms)
        else {
            continue;
        };
        if run.marked_at_epoch_ms >= seed.updated && (run.season_number, run.episode_number) != (seed.season, seed.episode) {
            (seed.season, seed.episode, seed.updated) = (run.season_number, run.episode_number, run.marked_at_epoch_ms);
        }
    }
    // A run can be the only reason a series belongs in the row.
    for run in runs {
        if !seeds.iter().any(|seed| run.matches(Some(seed.id.as_str()))) {
            seeds.push(UpNextSeed {
                id: run.content_id.clone(),
                r#type: "series".into(),
                season: run.season_number,
                episode: run.episode_number,
                updated: run.marked_at_epoch_ms,
            });
        }
    }
    seeds.sort_by(|a, b| b.updated.cmp(&a.updated));
}

/// The run a card stands for: one that sits exactly where the card's seed does.
fn run_for_seed<'a>(runs: &'a [RewatchRunPosition], seed: &UpNextSeed) -> Option<&'a RewatchRunPosition> {
    runs.iter()
        .find(|r| r.matches(Some(seed.id.as_str())) && (r.season_number, r.episode_number) == (seed.season, seed.episode))
}

/// The first step after the run that may be shown: aired ones always, unaired ones only when allowed
/// and, for a new season, within seven days.
fn offerable_episode_after_run<'a>(
    videos: &'a [MetaVideo],
    run: &RewatchRunPosition,
    show_unaired: bool,
    today: &str,
) -> Option<&'a MetaVideo> {
    videos
        .iter()
        .filter(|v| v.season.is_some() && v.episode.is_some())
        .filter(|v| compare_episode(v, run.season_number, run.episode_number).is_gt())
        .filter(|v| {
            crate::watch::watching_domain::should_surface_next_episode(
                Some(run.season_number),
                v.season,
                today,
                v.released.as_deref(),
                show_unaired,
                v.available,
                now_millis(),
            )
        })
        .min_by_key(|v| (v.season, v.episode))
}

fn compare_episode(video: &MetaVideo, season: i32, episode: i32) -> std::cmp::Ordering {
    video.season.unwrap_or(0).cmp(&season).then_with(|| video.episode.unwrap_or(0).cmp(&episode))
}

fn is_hidden(app: &App, content_id: &str) -> bool {
    app.watch.watch_progress_repository.ui_state.with(|s| s.hidden_content_ids.contains(content_id))
        || app.watch.watch_progress_repository.is_dropped_show(content_id)
}

fn current_seeds(
    app: &App,
    entries: &[WatchProgressEntry],
    dismissed: &std::collections::BTreeSet<String>,
    prefer_furthest: bool,
) -> Vec<UpNextSeed> {
    let watched = app.watch.watched_repository.ui_state.with(|s| s.items.clone());
    let runs = rewatch_runs(app);
    let mut seeds = up_next_seeds(
        entries,
        &watched,
        app.watch.watch_progress_repository.active_provider_owns_completed_history_projection(),
        prefer_furthest,
        // A running rewatch outranks a saved dismissal, so those are filtered after the runs.
        &|id| (runs.is_empty() && dismissed.contains(id.trim())) || is_hidden(app, id),
    );
    apply_rewatch_runs(&mut seeds, &runs);
    seeds.retain(|seed| {
        !is_hidden(app, &seed.id) && (run_for_seed(&runs, seed).is_some() || !dismissed.contains(seed.id.trim()))
    });
    seeds.truncate(16);
    seeds
}

fn ensure_watch_loaded(app: &App) {
    app.watch.watch_progress_repository.ensure_loaded();
    app.watch.watched_repository.ensure_loaded();
    app.watch.continue_watching_preferences_repository.ensure_loaded();
}

fn progress_json(entry: &WatchProgressEntry) -> Value {
    let subtitle = match (entry.season_number, entry.episode_number) {
        (Some(s), Some(e)) => episode_line(s, e, entry.episode_title.as_deref()),
        _ => entry.title.clone(),
    };
    let fraction = entry.progress_fraction();
    json!({
        "parentMetaId": entry.parent_meta_id, "parentMetaType": entry.parent_meta_type,
        "videoId": entry.video_id, "title": entry.title,
        "subtitle": subtitle,
        "imageUrl": entry.episode_thumbnail.as_ref().or(entry.background.as_ref()).or(entry.poster.as_ref()),
        "logo": entry.logo, "poster": entry.poster, "background": entry.background,
        "seasonNumber": entry.season_number, "episodeNumber": entry.episode_number,
        "episodeTitle": entry.episode_title, "episodeThumbnail": entry.episode_thumbnail,
        "pauseDescription": entry.pause_description, "isNextUp": false,
        "resumePositionMs": entry.last_position_ms, "durationMs": entry.duration_ms,
        "progressFraction": float_json(fraction), "progressPercent": float_json(fraction * 100.0),
        "lastUpdatedEpochMs": entry.last_updated_epoch_ms, "isWatched": entry.is_effectively_completed(),
        "providerName": entry.provider_name,
        "canMarkWatched": entry.to_continue_watching_item().can_mark_watched(),
    })
}

async fn resolve_up_next(
    app: Arc<App>,
    entries: Vec<WatchProgressEntry>,
    dismissed: std::collections::BTreeSet<String>,
    show_unaired: bool,
    prefer_furthest: bool,
) -> Vec<Value> {
    let seeds = current_seeds(&app, &entries, &dismissed, prefer_furthest);
    app.content.episode_shuffle_repository.ensure_loaded();
    let shuffle_profile = app.content.episode_shuffle_repository.ui_state.value();
    let released = |date: Option<&str>| crate::watch::watching_domain::is_released_by(date, true, now_millis());
    let mut out = Vec::new();
    let runs = rewatch_runs(&app);
    let today = crate::watch::CurrentDateProvider::today_iso_date();
    for stored in seeds {
        let Some(meta) = app.content.meta_details_repository.fetch(&stored.r#type, &stored.id, true).await else {
            continue;
        };
        // MDBList numbers episodes as TMDB does; move them to the add-on's numbering first.
        let tracked: Vec<WatchProgressEntry> = entries
            .iter()
            .filter(|e| e.parent_meta_id == stored.id && e.tracking_provider_id.as_deref() == Some("mdblist"))
            .cloned()
            .collect();
        let mut seed = stored.clone();
        if !tracked.is_empty() {
            let prepared =
                app.watch.watch_progress_repository.prepare_next_up_progress_entries(tracked, &stored.id).await;
            let mut adjusted = up_next_seeds(&prepared, &[], true, prefer_furthest, &|_| false);
            if adjusted.len() == 1 {
                seed = adjusted.remove(0);
            }
        }
        let run = run_for_seed(&runs, &seed);
        let run_step = run.and_then(|run| offerable_episode_after_run(&meta.videos, run, show_unaired, &today));
        // Steps follow the run but none may be shown yet: the run's card waits.
        if run_step.is_none()
            && run.is_some()
            && meta.videos.iter().any(|v| v.season.is_some() && v.episode.is_some() && compare_episode(v, seed.season, seed.episode).is_gt())
        {
            continue;
        }
        let next = run_step.or_else(|| meta
            .videos
            .iter()
            .filter(|v| v.season.is_some() && v.episode.is_some() && v.season != Some(0))
            .filter(|v| compare_episode(v, seed.season, seed.episode).is_gt())
            .filter(|v| show_unaired || released(v.released.as_deref()))
            .min_by_key(|v| (v.season, v.episode))
            // A finished series stays on Home while shuffle is on (Kotlin's completed-series
            // shuffle seeds); apply_episode_shuffle replaces this placeholder with a random pick.
            .or_else(|| {
                meta.videos
                    .iter()
                    .find(|v| v.season.is_some() && v.episode.is_some())
                    .filter(|_| shuffle_profile.settings(&seed.id, &seed.r#type).enabled)
            }));
        let Some(next) = next else { continue };
        let (Some(season), Some(episode)) = (next.season, next.episode) else { continue };
        // An episode that aired after the seed was watched (within 60 days) is a "New Episode"/"New Season"
        // alert and sorts by its release time. The shuffle placeholder is never an alert.
        let release_epoch_ms = crate::watch::release_date::parse_episode_release_epoch_ms(next.released.as_deref());
        let alert = compare_episode(next, seed.season, seed.episode).is_gt().then(|| {
            crate::watch::continue_watching::calculate_release_alert_state(
                seed.updated,
                Some(seed.season),
                next.season,
                release_epoch_ms,
                now_millis(),
            )
        });
        let is_alert = alert.as_ref().is_some_and(|a| a.is_release_alert);
        let is_new_season = is_alert && alert.as_ref().is_some_and(|a| a.is_new_season_release);
        out.push(json!({
            "parentMetaId": seed.id, "parentMetaType": seed.r#type,
            "videoId": next.id, "title": meta.name,
            "subtitle": episode_line(season, episode, Some(&next.title)),
            "imageUrl": next.thumbnail.as_ref().or(meta.background.as_ref()).or(meta.poster.as_ref()),
            "logo": meta.logo, "poster": meta.poster, "background": meta.background,
            "seasonNumber": season, "episodeNumber": episode,
            "episodeTitle": next.title, "episodeThumbnail": next.thumbnail,
            "pauseDescription": next.overview, "released": next.released,
            "isNextUp": true, "nextUpSeedSeasonNumber": seed.season,
            "nextUpSeedEpisodeNumber": seed.episode,
            "nextUpSeedUpdatedEpochMs": seed.updated,
            "lastUpdatedEpochMs": if is_alert { release_epoch_ms.unwrap_or(seed.updated) } else { seed.updated },
            "resumePositionMs": 0, "durationMs": 0, "progressFraction": 0,
            "isReleaseAlert": is_alert, "isNewSeasonRelease": is_new_season,
            "canMarkWatched": released(next.released.as_deref()),
        }));
    }
    out
}

/// Kotlin `object HomeBridge` (topic "homeExtras").
pub struct HomeBridge {
    core: Arc<Core>,
    upcoming: BridgeBackgroundValue<Vec<Value>>,
    resolved_seeds: Mutex<Option<Vec<UpNextSeed>>>,
    shuffle_visit: AtomicI64,
}

impl HomeBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            upcoming: BridgeBackgroundValue::new(Vec::new()),
            resolved_seeds: Mutex::new(None),
            shuffle_visit: AtomicI64::new(now_millis()),
        }
    }

    pub(crate) fn updates(&self) -> &StateFlow<Vec<Value>> {
        &self.upcoming.state
    }

    pub fn snapshot(&self) -> Value {
        let app = self.core.app();
        ensure_watch_loaded(&app);
        let prefs = app.watch.continue_watching_preferences_repository.ui_state.value();
        let mut progress = app.watch.watch_progress_repository.continue_watching();
        progress.retain(|e| !is_hidden(&app, &e.parent_meta_id));
        progress.sort_by(|a, b| b.last_updated_epoch_ms.cmp(&a.last_updated_epoch_ms));
        progress.truncate(30);
        let runs = rewatch_runs(&app);
        let upcoming: Vec<Value> = self
            .upcoming
            .state
            .value()
            .into_iter()
            .filter(|item| {
                let id = text(item, "parentMetaId");
                let live_run = runs.iter().any(|r| {
                    r.matches(Some(id.as_str()))
                        && item.get("nextUpSeedSeasonNumber").and_then(Value::as_i64) == Some(r.season_number.into())
                        && item.get("nextUpSeedEpisodeNumber").and_then(Value::as_i64) == Some(r.episode_number.into())
                });
                !((!live_run && prefs.dismissed_next_up_keys.contains(id.trim())) || is_hidden(&app, &id))
            })
            .collect();
        let (continue_watching, up_next) =
            self.apply_episode_shuffle(progress.iter().map(progress_json).collect(), upcoming);
        let source = app.watch.watch_progress_repository.ui_state.with(|s| s.source.name());
        json!({
            "continueWatching": continue_watching,
            "upcoming": up_next,
            "preferences": {
                "isVisible": prefs.is_visible,
                "style": to_json(&prefs.style),
                "upNextFromFurthestEpisode": prefs.up_next_from_furthest_episode,
                "useEpisodeThumbnails": prefs.use_episode_thumbnails,
                "showUnairedNextUp": prefs.show_unaired_next_up,
                "blurNextUp": prefs.blur_next_up,
                "showResumePromptOnLaunch": prefs.show_resume_prompt_on_launch,
                "sortMode": to_json(&prefs.sort_mode),
                "clickAction": to_json(&prefs.click_action),
            },
            "source": source,
        })
    }

    pub async fn refresh_snapshot(&self) -> Value {
        let app = self.core.app();
        ensure_watch_loaded(&app);
        let prefs = app.watch.continue_watching_preferences_repository.ui_state.value();
        let entries = app.watch.watch_progress_repository.ui_state.with(|s| s.entries.clone());
        // Return local progress now; cold Next Up metadata may need many remote requests and must not
        // block add-on lifecycle observers, profile selection or other snapshots.
        let seeds = current_seeds(&app, &entries, &prefs.dismissed_next_up_keys, prefs.up_next_from_furthest_episode);
        *self.resolved_seeds.lock() = Some(seeds);
        let inner = app.clone();
        self.upcoming.refresh(move || async move {
            Ok(resolve_up_next(
                inner,
                entries,
                prefs.dismissed_next_up_keys,
                prefs.show_unaired_next_up,
                prefs.up_next_from_furthest_episode,
            )
            .await)
        });
        self.snapshot()
    }

    /// Synced history can arrive after Home asked for Up Next, which then follows the wrong episodes.
    pub async fn rebuild_up_next_if_history_changed(&self) {
        let Some(resolved) = self.resolved_seeds.lock().clone() else { return };
        let app = self.core.app();
        let prefs = app.watch.continue_watching_preferences_repository.ui_state.value();
        let entries = app.watch.watch_progress_repository.ui_state.with(|s| s.entries.clone());
        let current = current_seeds(&app, &entries, &prefs.dismissed_next_up_keys, prefs.up_next_from_furthest_episode);
        // The time is left out: it moves on every save while a finished episode's credits play.
        let untimed = |seeds: &[UpNextSeed]| -> Vec<UpNextSeed> {
            seeds.iter().map(|s| UpNextSeed { updated: 0, ..s.clone() }).collect()
        };
        if untimed(&current) != untimed(&resolved) {
            self.refresh_snapshot().await;
        }
    }

    /// Kotlin's applyHomeShuffle for the bridge's JSON rows: a shuffle-enabled series keeps only its
    /// most recent in-progress episode, otherwise its Up Next row becomes a randomly picked episode.
    /// Both are marked `shufflePlayback` for the card badge. Picks need the series' episode list,
    /// which resolve_up_next has already cached; until it has, the series has no shuffled row.
    pub(crate) fn apply_episode_shuffle(
        &self,
        continue_watching: Vec<Value>,
        up_next: Vec<Value>,
    ) -> (Vec<Value>, Vec<Value>) {
        let app = self.core.app();
        let repository = &app.content.episode_shuffle_repository;
        repository.ensure_loaded();
        let profile = repository.ui_state.value();
        let enabled =
            |item: &Value| profile.settings(&text(item, "parentMetaId"), &text(item, "parentMetaType")).enabled;
        if !continue_watching.iter().chain(up_next.iter()).any(|i| enabled(i)) {
            return (continue_watching, up_next);
        }
        let updated = |item: &Value| item.get("lastUpdatedEpochMs").and_then(Value::as_i64).unwrap_or(0);
        let mut resumable: HashMap<String, usize> = HashMap::new();
        for (index, item) in continue_watching.iter().enumerate().filter(|(_, i)| enabled(i)) {
            let slot = resumable.entry(text(item, "parentMetaId")).or_insert(index);
            if updated(item) > updated(&continue_watching[*slot]) {
                *slot = index;
            }
        }
        let shuffled_progress: Vec<Value> = continue_watching
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                if !enabled(item) {
                    Some(item.clone())
                } else if resumable.get(&text(item, "parentMetaId")) == Some(&index) {
                    let mut item = item.clone();
                    item["shufflePlayback"] = Value::Bool(true);
                    Some(item)
                } else {
                    None
                }
            })
            .collect();

        let profile_id = app.account.profile_repository.active_profile_id();
        let entries = app.watch.watch_progress_repository.ui_state.with(|s| s.entries.clone());
        let watched_keys = app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone());
        let visit = self.shuffle_visit.load(Ordering::SeqCst);
        let mut seen = HashSet::new();
        let shuffled_up_next: Vec<Value> = up_next
            .into_iter()
            .filter_map(|item| {
                if !enabled(&item) {
                    return Some(item);
                }
                let id = text(&item, "parentMetaId");
                let content_type = text(&item, "parentMetaType");
                if resumable.contains_key(&id) {
                    return None;
                }
                let videos = app.content.meta_details_repository.peek(&content_type, &id)?.videos;
                let watched = crate::content::watched_shuffle_episodes(&id, &content_type, &videos, &watched_keys);
                let progress = crate::content::shuffle_episode_progress(&id, &entries);
                let selected = repository.shuffle.select(
                    profile_id,
                    &id,
                    &videos,
                    profile.settings(&id, &content_type).include_watched,
                    &watched,
                    &progress,
                    ShuffleSurface::Home,
                    None,
                    visit,
                )?;
                let (season, episode) = (selected.season, selected.episode);
                let artwork = selected.thumbnail.clone().or_else(|| {
                    let background = text(&item, "background");
                    let poster = text(&item, "poster");
                    not_blank(&background).or_else(|| not_blank(&poster)).map(str::to_string)
                });
                let subtitle = match (season, episode) {
                    (Some(s), Some(e)) => episode_line(s, e, Some(&selected.title)),
                    _ => selected.title.clone(),
                };
                let is_watched = match (season, episode) {
                    (Some(s), Some(e)) => {
                        watched.contains(&(s, e)) || progress.get(&(s, e)).is_some_and(|p| p.is_effectively_completed())
                    }
                    _ => false,
                };
                let can_mark =
                    crate::watch::watching_domain::is_released_by(selected.released.as_deref(), true, now_millis());
                let mut item = item;
                for (key, value) in [
                    ("videoId", json!(selected.id)),
                    ("seasonNumber", json!(season)),
                    ("episodeNumber", json!(episode)),
                    ("episodeTitle", json!(selected.title)),
                    ("episodeThumbnail", json!(selected.thumbnail)),
                    ("pauseDescription", json!(selected.overview)),
                    ("imageUrl", json!(artwork)),
                    ("subtitle", json!(subtitle)),
                    ("released", json!(selected.released)),
                    ("isWatched", json!(is_watched)),
                    ("isReleaseAlert", json!(false)),
                    ("isNewSeasonRelease", json!(false)),
                    ("canMarkWatched", json!(can_mark)),
                    ("shufflePlayback", json!(true)),
                ] {
                    item[key] = value;
                }
                Some(item)
            })
            .filter(|item| {
                let id = text(item, "parentMetaId");
                seen.insert(if enabled(item) { id } else { format!("{id}:{}", text(item, "videoId")) })
            })
            .collect();
        (shuffled_progress, shuffled_up_next)
    }

    pub fn reset(&self) {
        *self.resolved_seeds.lock() = None;
        self.upcoming.reset();
    }

    pub(crate) async fn dispatch(&self, method: &str, params: &Map<String, Value>) -> BridgeReply {
        let app = self.core.app();
        Ok(match method {
            "home.resumePrompt.consume" => {
                let preferences = &app.watch.continue_watching_preferences_repository;
                preferences.ensure_loaded();
                if !preferences.ui_state.with(|s| s.show_resume_prompt_on_launch) {
                    app.watch.resume_prompt_repository.mark_player_exited_normally();
                    Value::Null
                } else {
                    match app.watch.resume_prompt_repository.consume_resume_prompt().await {
                        Some(item) => json!({
                            "parentMetaId": item.parent_meta_id, "parentMetaType": item.parent_meta_type,
                            "videoId": item.video_id, "title": item.title, "subtitle": item.subtitle,
                            "poster": item.poster, "background": item.background,
                            "logo": item.logo, "imageUrl": item.image_url,
                            "seasonNumber": item.season_number, "episodeNumber": item.episode_number,
                            "episodeTitle": item.episode_title, "episodeThumbnail": item.episode_thumbnail,
                            "resumePositionMs": item.resume_position_ms,
                            "progressFraction": float_json(item.progress_fraction),
                            "resumeProgressFraction": item.resume_progress_fraction.map(float_json),
                        }),
                        None => Value::Null,
                    }
                }
            }
            // Continue Watching comes from the local progress snapshot and should not wait for the slow
            // Next Up lookups; the screens ask for `home.extras.refresh` separately.
            "home.extras.snapshot" => self.snapshot(),
            // Each Home activation is a new shuffle visit, so shuffled series pick a fresh episode.
            "home.extras.refresh" => {
                self.shuffle_visit.fetch_add(1, Ordering::SeqCst);
                self.refresh_snapshot().await
            }
            "home.continueWatching.remove" => {
                app.watch.watch_progress_repository.remove_progress(
                    &str(params, "contentId")?,
                    optional_int(params, "seasonNumber"),
                    optional_int(params, "episodeNumber"),
                );
                self.refresh_snapshot().await
            }
            "home.continueWatching.reset" => {
                let id = str(params, "parentMetaId")?;
                app.watch.watch_progress_repository.clear_progress(&[str(params, "videoId")?], Some(&id));
                app.watch.continue_watching_preferences_repository.remove_dismissed_next_up_keys_for_content(&id);
                self.refresh_snapshot().await
            }
            "home.continueWatching.markWatched" => {
                let parent_meta_id = str(params, "parentMetaId")?;
                let video_id = str(params, "videoId")?;
                let saved = app.watch.watch_progress_repository.ui_state.with(|s| {
                    s.entries
                        .iter()
                        .find(|e| e.parent_meta_id == parent_meta_id && e.video_id == video_id)
                        .cloned()
                });
                let item = match saved {
                    Some(entry) => entry.to_continue_watching_item(),
                    None => ContinueWatchingItem {
                        parent_meta_type: str(params, "parentMetaType")?,
                        title: str(params, "title")?,
                        parent_meta_id,
                        video_id,
                        season_number: optional_int(params, "seasonNumber"),
                        episode_number: optional_int(params, "episodeNumber"),
                        episode_title: optional_str(params, "episodeTitle"),
                        released: optional_str(params, "released"),
                        is_next_up: true,
                        ..Default::default()
                    },
                };
                if !item.can_mark_watched() {
                    return Err(BridgeError::failed("This item cannot be marked as watched yet."));
                }
                app.watch.watching_actions.mark_continue_watching_watched(&item);
                self.refresh_snapshot().await
            }
            "home.continueWatching.dismissUpNext" => {
                app.watch
                    .continue_watching_preferences_repository
                    .add_dismissed_next_up_key(&str(params, "contentId")?);
                self.refresh_snapshot().await
            }
            _ => return Err(BridgeError::failed(format!("Unknown method: {method}"))),
        })
    }
}

// CatalogBridge.kt

#[derive(Clone)]
struct ActiveCatalog {
    key: String,
    source: String,
    title: String,
    subtitle: String,
    target: CatalogTarget,
}

pub struct CatalogBridge {
    core: Arc<Core>,
    active: Mutex<Option<ActiveCatalog>>,
}

impl CatalogBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, active: Mutex::new(None) }
    }

    /// Clears in-memory selections and cached feature requests when the active profile changes.
    pub fn reset(&self) {
        *self.active.lock() = None;
        let app = self.core.app();
        app.home.catalog_repository.clear();
        app.home.search_repository.reset();
        app.home.search_history_repository.on_profile_changed();
    }

    /// None when the topic is not one of this bridge's.
    pub fn snapshot(&self, topic: &str) -> Option<Value> {
        match topic {
            "catalog" => Some(self.catalog_snapshot()),
            "discover" => Some(self.discover_snapshot()),
            "searchHistory" => Some(self.search_history_snapshot()),
            _ => None,
        }
    }

    pub(crate) fn dispatch(&self, method: &str, params: &Map<String, Value>) -> BridgeReply {
        let app = self.core.app();
        let search = &app.home.search_repository;
        let history = &app.home.search_history_repository;
        Ok(match method {
            "search.clear" => {
                search.clear();
                json!({ "cleared": true })
            }
            "catalog.open" => self.open_catalog(params)?,
            "catalog.snapshot" => self.catalog_snapshot(),
            "catalog.loadMore" => {
                app.home.catalog_repository.load_more();
                self.catalog_snapshot()
            }
            "catalog.refresh" => {
                let active = self.active.lock().clone();
                if let Some(active) = active {
                    app.home.catalog_repository.load(active.target, true);
                }
                self.catalog_snapshot()
            }
            "discover.snapshot" => self.discover_snapshot(),
            "discover.refresh" => {
                let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
                search.refresh_discover(&addons, flag(params, "force", false));
                self.discover_snapshot()
            }
            "discover.selectType" => {
                search.select_discover_type(&str(params, "type")?);
                self.discover_snapshot()
            }
            "discover.selectCatalog" => {
                search.select_discover_catalog(&str(params, "catalogKey")?);
                self.discover_snapshot()
            }
            "discover.selectGenre" => {
                search.select_discover_genre(optional_str(params, "genre").as_deref());
                self.discover_snapshot()
            }
            "discover.loadMore" => {
                search.load_more_discover();
                self.discover_snapshot()
            }
            "search.historySnapshot" => self.search_history_snapshot(),
            "search.historyRemove" => {
                history.remove_search(&str(params, "query")?);
                self.search_history_snapshot()
            }
            "search.historyUse" => {
                history.record_search(str(params, "query")?.trim());
                self.search_history_snapshot()
            }
            "search.historyEnabled" => {
                history.set_enabled(flag(params, "enabled", true));
                self.search_history_snapshot()
            }
            "search.historyRecord" => {
                history.record_search(&str(params, "query")?);
                self.search_history_snapshot()
            }
            _ => return Err(BridgeError::failed(format!("Unknown method: {method}"))),
        })
    }

    fn open_catalog(&self, params: &Map<String, Value>) -> BridgeReply {
        let app = self.core.app();
        let key = str(params, "key")?;
        let source = str(params, "source")?;
        if source == "watched" {
            return self.open_watched(&key, optional_str(params, "title"), optional_str(params, "subtitle"));
        }
        let section = match source.as_str() {
            "home" => app.home.home_repository.ui_state.with(|s| s.sections.iter().find(|s| s.key == key).cloned()),
            "search" => app.home.search_repository.ui_state.with(|s| s.sections.iter().find(|s| s.key == key).cloned()),
            _ => return Err(BridgeError::failed("source must be home, search or watched")),
        }
        .ok_or_else(|| BridgeError::failed("Catalog is no longer available"))?;
        *self.active.lock() = Some(ActiveCatalog {
            key: section.key,
            source,
            title: section.title,
            subtitle: section.subtitle,
            target: section.target.clone(),
        });
        app.home.catalog_repository.load(section.target, false);
        Ok(self.catalog_snapshot())
    }

    /// A Library Watched-tab row opened full screen ("watched:movie" or "watched:series"),
    /// in the tab's current watched sort. The UI supplies the localized title/subtitle.
    fn open_watched(&self, key: &str, title: Option<String>, subtitle: Option<String>) -> BridgeReply {
        let content_type = match key {
            "watched:movie" => "movie",
            "watched:series" => "series",
            _ => return Err(BridgeError::failed("Catalog is no longer available")),
        };
        let app = self.core.app();
        let display = &app.library.library_display_settings_repository;
        display.ensure_loaded();
        // Artwork comes from WatchedBridge, for the cards on screen only.
        let target = CatalogTarget::Watched {
            content_type: content_type.to_string(),
            sort_option: display.ui_state.with(|s| s.watched_sort_option),
        };
        *self.active.lock() = Some(ActiveCatalog {
            key: key.to_string(),
            source: "watched".to_string(),
            title: title.unwrap_or_else(|| if content_type == "movie" { "Movies" } else { "Series" }.to_string()),
            subtitle: subtitle.unwrap_or_else(|| "Watched".to_string()),
            target: target.clone(),
        });
        app.home.catalog_repository.load(target, false);
        Ok(self.catalog_snapshot())
    }

    fn catalog_snapshot(&self) -> Value {
        let app = self.core.app();
        let active = self.active.lock().clone();
        let active = active.as_ref();
        let state = app.home.catalog_repository.ui_state.value();
        let watched = active.is_some_and(|a| a.source == "watched");
        let can_load_more = state.can_load_more();
        let items: Vec<Value> = state
            .items
            .into_iter()
            .map(|item| {
                let bridge = &app.watch.watched_bridge;
                let item = if watched { bridge.with_saved_artwork(item) } else { item };
                bridge.media_json(&item)
            })
            .collect();
        json!({
            "key": active.map(|a| a.key.clone()),
            "source": active.map(|a| a.source.clone()),
            "title": active.map(|a| a.title.clone()).unwrap_or_else(|| "Catalog".to_string()),
            "subtitle": active.map(|a| a.subtitle.clone()).unwrap_or_default(),
            "contentType": active.map(|a| a.target.content_type().to_string()).unwrap_or_default(),
            "loading": state.is_loading,
            "hasMore": can_load_more,
            "error": state.error_message,
            "items": items,
        })
    }

    fn discover_snapshot(&self) -> Value {
        let app = self.core.app();
        let state = app.home.search_repository.discover_ui_state.value();
        let options: Vec<Value> = state
            .catalog_options
            .iter()
            .map(|o| {
                json!({
                    "key": o.key, "addonName": o.addon_name, "type": o.r#type, "catalogId": o.catalog_id,
                    "catalogName": o.catalog_name, "genreOptions": o.genre_options,
                    "genreRequired": o.genre_required,
                })
            })
            .collect();
        let empty_reason = state.empty_state_reason.map(|r| {
            let name = format!("{r:?}");
            let mut chars = name.chars();
            chars.next().map(|c| c.to_ascii_lowercase().to_string() + chars.as_str()).unwrap_or_default()
        });
        let items: Vec<Value> = state.items.iter().map(|i| app.watch.watched_bridge.media_json(i)).collect();
        json!({
            "loading": state.is_loading,
            "typeOptions": state.type_options,
            "selectedType": state.selected_type,
            "catalogOptions": options,
            "selectedCatalogKey": state.selected_catalog_key,
            "selectedGenre": state.selected_genre,
            "genreOptions": state.genre_options(),
            "items": items,
            "hasMore": state.can_load_more(),
            "emptyStateReason": empty_reason,
            "error": state.error_message,
        })
    }

    fn search_history_snapshot(&self) -> Value {
        let app = self.core.app();
        let history = &app.home.search_history_repository;
        history.ensure_loaded();
        json!({ "enabled": history.enabled.value(), "items": history.ui_state.value() })
    }
}

// CollectionsBridge.kt

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn available_catalog(params: &Map<String, Value>) -> Result<AvailableCatalog, BridgeError> {
    Ok(AvailableCatalog {
        addon_id: str(params, "addonId")?,
        addon_name: str(params, "addonName")?,
        r#type: str(params, "type")?,
        catalog_id: str(params, "catalogId")?,
        catalog_name: str(params, "catalogName")?,
        genre_options: params
            .get("genreOptions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(crate::home::home_models::primitive).collect())
            .unwrap_or_default(),
        genre_required: flag(params, "genreRequired", false),
        default_genre: optional_str(params, "defaultGenre"),
    })
}

fn object<'a>(params: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, BridgeError> {
    params.get(key).and_then(Value::as_object).ok_or_else(|| BridgeError::failed(format!("{key} is required")))
}

fn enum_value<T: Copy>(kind: &str, value: &str, values: &[(&str, T)]) -> Result<T, BridgeError> {
    values
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, v)| *v)
        .ok_or_else(|| BridgeError::failed(format!("Unknown {kind}: {value}")))
}

pub struct CollectionsBridge {
    core: Arc<Core>,
}

impl CollectionsBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn reset(&self) {
        let app = self.core.app();
        app.home.folder_detail_repository.clear();
        app.home.collection_editor_repository.clear();
    }

    pub fn snapshot(&self, topic: &str) -> Option<Value> {
        match topic {
            "collections" => Some(self.collections_snapshot()),
            "collectionEditor" => Some(self.editor_snapshot()),
            "folderDetail" => Some(self.folder_snapshot()),
            _ => None,
        }
    }

    pub(crate) fn dispatch(&self, method: &str, p: &Map<String, Value>) -> BridgeReply {
        let app = self.core.app();
        let repository = &app.home.collection_repository;
        let editor = &app.home.collection_editor_repository;
        let folders = &app.home.folder_detail_repository;
        repository.initialize();
        Ok(match method {
            "collections.snapshot" => self.collections_snapshot(),
            "collections.export" => json!({ "json": repository.export_to_json() }),
            "collections.validateImport" => {
                let v = repository.validate_json(&str(p, "json")?);
                json!({ "valid": v.valid, "error": v.error })
            }
            "collections.import" => {
                if !flag(p, "confirmed", false) {
                    return Err(BridgeError::failed("Confirm replacing collections before importing"));
                }
                repository.import_from_json(&str(p, "json")?)?;
                self.collections_snapshot()
            }
            "collections.remove" => {
                repository.remove_collection(&str(p, "id")?);
                self.collections_snapshot()
            }
            "collections.move" => {
                repository.move_by_index(int(p, "from")?, int(p, "to")?);
                self.collections_snapshot()
            }
            "collections.folder.snapshot" => self.folder_snapshot(),
            "collections.folder.open" => {
                folders.initialize(&str(p, "collectionId")?, &str(p, "folderId")?);
                self.folder_snapshot()
            }
            "collections.folder.selectTab" => {
                folders.select_tab(int(p, "index")?);
                self.folder_snapshot()
            }
            "collections.folder.loadMore" => {
                folders.load_more_selected_tab();
                self.folder_snapshot()
            }
            "collections.folder.refresh" => {
                folders.clear();
                folders.initialize(&str(p, "collectionId")?, &str(p, "folderId")?);
                self.folder_snapshot()
            }
            "collections.editor.save" => {
                if !editor.save() {
                    return Err(BridgeError::failed("Enter a collection name before saving"));
                }
                editor.clear();
                self.collections_snapshot()
            }
            _ => {
                match method {
                    "collections.editor.snapshot" => {}
                    "collections.editor.open" => editor.initialize(optional_str(p, "collectionId").as_deref()),
                    "collections.editor.setTitle" => editor.set_title(&str(p, "title")?),
                    "collections.editor.setBackdrop" => editor.set_backdrop_image_url(&str(p, "url")?),
                    "collections.editor.setPinToTop" => editor.set_pin_to_top(flag(p, "enabled", false)),
                    "collections.editor.setViewMode" => editor.set_view_mode(enum_value(
                        "FolderViewMode",
                        &str(p, "mode")?,
                        &[
                            ("TABBED_GRID", FolderViewMode::TabbedGrid),
                            ("ROWS", FolderViewMode::Rows),
                            ("FOLLOW_LAYOUT", FolderViewMode::FollowLayout),
                        ],
                    )?),
                    "collections.editor.setShowAllTab" => editor.set_show_all_tab(flag(p, "enabled", false)),
                    "collections.editor.addFolder" => editor.add_folder(&str(p, "title")?),
                    "collections.editor.editFolder" => editor.edit_folder(&str(p, "id")?),
                    "collections.editor.removeFolder" => editor.remove_folder(&str(p, "id")?),
                    "collections.editor.moveFolder" => editor.move_folder_by_index(int(p, "from")?, int(p, "to")?),
                    "collections.editor.cancelFolder" => editor.cancel_folder_edit(),
                    "collections.editor.saveFolder" => editor.save_folder_edit(),
                    "collections.editor.cancel" => editor.clear(),
                    "collections.editor.updateFolder" => self.update_folder(p)?,
                    "collections.editor.showCatalogPicker" => editor.show_catalog_picker(),
                    "collections.editor.hideCatalogPicker" => editor.hide_catalog_picker(),
                    "collections.editor.toggleCatalog" => {
                        editor.toggle_catalog_source(&available_catalog(object(p, "catalog")?)?)
                    }
                    "collections.editor.removeSource" => editor.remove_catalog_source(int(p, "index")?),
                    "collections.editor.setCatalogGenre" => {
                        editor.update_catalog_source_genre(int(p, "index")?, optional_str(p, "genre").as_deref())
                    }
                    "collections.editor.showTmdbPicker" => editor.show_tmdb_source_picker(),
                    "collections.editor.hideTmdbPicker" => editor.hide_tmdb_source_picker(),
                    "collections.editor.tmdb.setMode" => editor.set_tmdb_builder_mode(enum_value(
                        "TmdbBuilderMode",
                        &str(p, "mode")?,
                        &[
                            ("PRESETS", TmdbBuilderMode::Presets),
                            ("LIST", TmdbBuilderMode::List),
                            ("PRODUCTION", TmdbBuilderMode::Production),
                            ("NETWORK", TmdbBuilderMode::Network),
                            ("COLLECTION", TmdbBuilderMode::Collection),
                            ("PERSON", TmdbBuilderMode::Person),
                            ("DIRECTOR", TmdbBuilderMode::Director),
                            ("DISCOVER", TmdbBuilderMode::Discover),
                        ],
                    )?),
                    "collections.editor.tmdb.setInput" => editor.set_tmdb_input(&str(p, "value")?),
                    "collections.editor.tmdb.setTitle" => editor.set_tmdb_title_input(&str(p, "value")?),
                    "collections.editor.tmdb.setMediaType" => editor.set_tmdb_media_type(enum_value(
                        "TmdbCollectionMediaType",
                        &str(p, "value")?,
                        &[("MOVIE", TmdbCollectionMediaType::Movie), ("TV", TmdbCollectionMediaType::Tv)],
                    )?),
                    "collections.editor.tmdb.setMediaBoth" => editor.set_tmdb_media_both(flag(p, "enabled", false)),
                    "collections.editor.tmdb.setSort" => editor.set_tmdb_sort_by(&str(p, "value")?),
                    "collections.editor.tmdb.setFilters" => {
                        let filters: TmdbCollectionFilters =
                            serde_json::from_value(Value::Object(object(p, "filters")?.clone()))?;
                        editor.update_tmdb_filters(|_| filters);
                    }
                    "collections.editor.tmdb.searchCompanies" => editor.search_tmdb_companies(),
                    "collections.editor.tmdb.searchCollections" => editor.search_tmdb_collections(),
                    "collections.editor.tmdb.addInput" => editor.add_tmdb_source_from_input(),
                    "collections.editor.tmdb.addSource" => {
                        let source: CollectionSource =
                            serde_json::from_value(Value::Object(object(p, "source")?.clone()))?;
                        editor.add_tmdb_search_result(source);
                    }
                    "collections.editor.tmdb.addPreset" => {
                        let index = int(p, "index")?;
                        let preset = usize::try_from(index)
                            .ok()
                            .and_then(|i| app.home.tmdb_collection_source_resolver.presets().into_iter().nth(i))
                            .ok_or_else(|| BridgeError::failed("Unknown preset"))?;
                        editor.add_tmdb_source(preset.source);
                    }
                    _ => return Err(BridgeError::failed(format!("Unknown method: {method}"))),
                }
                self.editor_snapshot()
            }
        })
    }

    fn update_folder(&self, p: &Map<String, Value>) -> Result<(), BridgeError> {
        let app = self.core.app();
        let editor = &app.home.collection_editor_repository;
        match str(p, "field")?.as_str() {
            "title" => editor.update_folder_title(&str(p, "value")?),
            "coverImageUrl" => editor.update_folder_cover_image(&str(p, "value")?),
            "focusGifUrl" => editor.update_folder_focus_gif_url(&str(p, "value")?),
            "mobileFocusGifEnabled" => editor.update_folder_mobile_focus_gif_enabled(flag(p, "enabled", false)),
            "coverEmoji" => editor.update_folder_cover_emoji(&str(p, "value")?),
            "clearCover" => editor.clear_folder_cover(),
            "tileShape" => editor.update_folder_tile_shape(enum_value(
                "PosterShape",
                &str(p, "value")?,
                &[("Poster", PosterShape::Poster), ("Square", PosterShape::Square), ("Landscape", PosterShape::Landscape)],
            )?),
            "hideTitle" => editor.update_folder_hide_title(flag(p, "enabled", false)),
            _ => return Err(BridgeError::failed("Unknown folder field")),
        }
        Ok(())
    }

    fn collections_snapshot(&self) -> Value {
        let app = self.core.app();
        let items: Vec<Collection> = app.home.collection_repository.collections.value();
        json!({ "items": to_json(&items) })
    }

    fn editor_snapshot(&self) -> Value {
        let app = self.core.app();
        let state = app.home.collection_editor_repository.ui_state.value();
        // mobileFocusGifEnabled is not part of the stored folder, so the editor needs it added.
        let editing = state.editing_folder.as_ref().map(|folder| {
            let mut value = to_json(folder);
            value["mobileFocusGifEnabled"] = json!(folder.mobile_focus_gif_enabled);
            value
        });
        let catalogs: Vec<Value> = state
            .available_catalogs
            .iter()
            .map(|c| {
                json!({
                    "addonId": c.addon_id, "addonName": c.addon_name, "type": c.r#type, "catalogId": c.catalog_id,
                    "catalogName": c.catalog_name, "genreOptions": c.genre_options,
                    "genreRequired": c.genre_required, "defaultGenre": c.default_genre,
                })
            })
            .collect();
        let companies: Vec<Value> = state
            .tmdb_company_results
            .iter()
            .map(|c| json!({ "id": c.id, "name": c.name, "originCountry": c.origin_country }))
            .collect();
        let presets: Vec<Value> = app
            .home
            .tmdb_collection_source_resolver
            .presets()
            .iter()
            .map(|preset| json!({ "label": preset.label, "source": to_json(&preset.source) }))
            .collect();
        let found: Vec<Value> = state
            .tmdb_collection_results
            .iter()
            .map(|c| json!({ "id": c.id, "name": c.name }))
            .collect();
        let builder_mode = format!("{:?}", state.tmdb_builder_mode).to_uppercase();
        let mut out = json!({
            "isNew": state.is_new, "collectionId": state.collection_id, "title": state.title,
            "backdropImageUrl": state.backdrop_image_url, "pinToTop": state.pin_to_top,
            "viewMode": state.view_mode.name(), "showAllTab": state.show_all_tab,
            "folders": to_json(&state.folders), "isLoading": state.is_loading,
            "availableCatalogs": catalogs,
            "editingFolder": editing,
            "showFolderEditor": state.show_folder_editor, "showCatalogPicker": state.show_catalog_picker,
            "showTmdbSourcePicker": state.show_tmdb_source_picker,
            "tmdbBuilderMode": builder_mode,
        });
        // Split in two: one `json!` this size exceeds the macro recursion limit.
        let rest = json!({
            "tmdbInput": state.tmdb_input, "tmdbTitleInput": state.tmdb_title_input,
            "tmdbMediaType": to_json(&state.tmdb_media_type), "tmdbMediaBoth": state.tmdb_media_both,
            "tmdbSortBy": state.tmdb_sort_by,
            "tmdbFilters": to_json(&state.tmdb_filters), "tmdbCompanyResults": companies,
            "tmdbPresets": presets,
            "tmdbCollectionResults": found,
            "tmdbSearchError": state.tmdb_search_error,
        });
        if let (Some(out), Value::Object(rest)) = (out.as_object_mut(), rest) {
            out.extend(rest);
        }
        out
    }

    fn folder_snapshot(&self) -> Value {
        let app = self.core.app();
        let state = app.home.folder_detail_repository.ui_state.value();
        let tabs: Vec<Value> = state
            .tabs
            .iter()
            .map(|tab| {
                let items: Vec<Value> = tab.items.iter().map(|i| app.watch.watched_bridge.media_json(i)).collect();
                json!({
                    "label": tab.label, "typeLabel": tab.type_label, "source": tab.source.as_ref().map(to_json),
                    "type": tab.r#type, "catalogId": tab.catalog_id, "genre": tab.genre,
                    "items": items,
                    "isLoading": tab.is_loading, "isLoadingMore": tab.is_loading_more, "canLoadMore": tab.can_load_more(),
                    "error": tab.error, "isAllTab": tab.is_all_tab,
                })
            })
            .collect();
        json!({
            "folder": state.folder.as_ref().map(to_json), "collectionTitle": state.collection_title,
            "viewMode": state.view_mode.name(), "selectedTabIndex": state.selected_tab_index,
            "isLoading": state.is_loading, "showAllTab": state.show_all_tab,
            "tabs": tabs,
        })
    }
}

// BridgeHomeCatalogLifecycle.kt

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LifecycleInput {
    generation: u64,
    addons: Vec<String>,
    collections: Vec<Collection>,
    server_revision: i32,
}

/// Mirrors MainAppContent and SettingsScreen's catalog/collection effects.
#[derive(Default)]
pub(crate) struct BridgeHomeCatalogLifecycle {
    last_input: Option<LifecycleInput>,
}

impl BridgeHomeCatalogLifecycle {
    /// `enabled` = enabled add-ons after the Kids filter. None when there is nothing new to do.
    pub(crate) fn plan(
        &self,
        generation: u64,
        enabled: &[ManagedAddon],
        collections: &[Collection],
        server_revision: i32,
    ) -> Option<LifecycleInput> {
        if crate::content::is_waiting_for_first_enabled_manifest(enabled) {
            return None;
        }
        let input = LifecycleInput {
            generation,
            addons: crate::home::build_addon_catalog_refresh_signature(enabled),
            collections: collections.to_vec(),
            server_revision,
        };
        (self.last_input.as_ref() != Some(&input)).then_some(input)
    }

    pub(crate) async fn update(&mut self, app: &Arc<App>) {
        let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
        let profile = app.account.profile_repository.state.value().active_profile;
        let enabled = crate::account::for_kids_catalogs(&crate::content::enabled_addons(&addons), profile.as_ref());
        let collections = app.home.collection_repository.collections.value();
        let revision = app.servers.server_repository.ui_state.value().revision;
        let Some(input) = self.plan(app.core.bridge.epoch(), &enabled, &collections, revision) else { return };
        app.home.home_catalog_settings_repository.sync_catalogs(&enabled).await;
        app.home.home_catalog_settings_repository.sync_collections(&collections, &enabled).await;
        app.home.home_repository.refresh(&enabled, false);
        self.last_input = Some(input);
    }
}

// BridgeHomeLoadingState.kt. `for_kids` is `addons.addons` after the Kids filter.

/// An empty catalog snapshot is provisional while profile sources are unresolved.
pub(crate) fn is_home_content_loading(catalogs_loading: bool, addons: &AddonsUiState, for_kids: &[ManagedAddon]) -> bool {
    catalogs_loading || addons.profile_load_pending || crate::content::has_pending_enabled_manifests(for_kids)
}

pub(crate) fn home_content_error(
    catalog_error: Option<String>,
    addons: &AddonsUiState,
    for_kids: &[ManagedAddon],
    has_content: bool,
) -> Option<String> {
    catalog_error.or_else(|| addons.profile_load_error.clone()).or_else(|| {
        if has_content {
            None
        } else {
            crate::content::first_enabled_manifest_error(for_kids)
        }
    })
}

/// Port of BridgeHomeCatalogLifecycleTest.
#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    const URL: &str = "https://example.test/manifest.json";

    fn pending() -> ManagedAddon {
        ManagedAddon {
            manifest_url: URL.into(),
            manifest: None,
            user_set_name: None,
            enabled: true,
            is_refreshing: true,
            error_message: None,
        }
    }

    fn loaded() -> ManagedAddon {
        let manifest = serde_json::from_value(json!({
            "id": "addon", "name": "Addon", "description": "", "version": "1", "resources": [], "types": ["movie"],
            "catalogs": [{"type": "movie", "id": "popular", "name": "Popular"}], "transportUrl": URL,
        }))
        .expect("manifest");
        ManagedAddon { manifest: Some(manifest), is_refreshing: false, ..pending() }
    }

    /// `update` without the repositories: (add-ons, collections) it would have handed on, None when skipped.
    fn update(
        lifecycle: &mut BridgeHomeCatalogLifecycle,
        generation: u64,
        addons: &[ManagedAddon],
        collections: &[Collection],
        server_revision: i32,
    ) -> Option<(usize, usize)> {
        let enabled = crate::content::enabled_addons(addons);
        let input = lifecycle.plan(generation, &enabled, collections, server_revision)?;
        lifecycle.last_input = Some(input);
        Some((enabled.len(), collections.len()))
    }

    #[test]
    fn server_changes_refresh_home_without_addon_changes() {
        let mut lifecycle = BridgeHomeCatalogLifecycle::default();
        update(&mut lifecycle, 1, &[loaded()], &[], 1);
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[], 2), Some((1, 0)));
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[], 2), None);
    }

    #[test]
    fn late_manifests_populate_settings_before_refreshing_home() {
        let mut lifecycle = BridgeHomeCatalogLifecycle::default();
        assert_eq!(update(&mut lifecycle, 1, &[pending()], &[], 0), None);
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[], 0), Some((1, 0)));
    }

    #[test]
    fn addon_and_collection_cloud_changes_refresh_without_an_rpc() {
        let mut lifecycle = BridgeHomeCatalogLifecycle::default();
        let saved: Collection =
            serde_json::from_value(json!({"id": "saved", "title": "Saved", "pinToTop": true})).expect("collection");
        update(&mut lifecycle, 1, &[loaded()], &[], 0);
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[saved], 0), Some((1, 1)));
        let disabled = ManagedAddon { enabled: false, ..loaded() };
        assert_eq!(update(&mut lifecycle, 1, &[disabled], &[], 0), Some((0, 0)));
    }

    #[test]
    fn unchanged_inputs_are_skipped_but_new_profiles_resynchronize() {
        let mut lifecycle = BridgeHomeCatalogLifecycle::default();
        update(&mut lifecycle, 1, &[loaded()], &[], 0);
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[], 0), None);
        assert_eq!(update(&mut lifecycle, 2, &[loaded()], &[], 0), Some((1, 0)));
    }

    #[test]
    fn a_failed_first_manifest_settles_and_a_successful_retry_repopulates() {
        let mut lifecycle = BridgeHomeCatalogLifecycle::default();
        let failed = ManagedAddon { is_refreshing: false, error_message: Some("Unavailable".into()), ..pending() };
        assert_eq!(update(&mut lifecycle, 1, &[failed], &[], 0), Some((1, 0)));
        assert_eq!(update(&mut lifecycle, 1, &[loaded()], &[], 0), Some((1, 0)));
    }
}
