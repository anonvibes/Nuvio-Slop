//! Port of features/simkl/SimklRewatchRuns.kt: reads the running rewatch sessions as runs.
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::tracking::rewatch_run_position::RewatchRunPosition;
use crate::tracking::simkl::simkl_anime_id_preference::SimklAnimeIdPreference;
use crate::tracking::simkl::simkl_projections::{
    canonical_content_id_with, parse_simkl_utc_epoch_ms, to_tracking_external_ids,
};
use crate::tracking::simkl::simkl_scrobble_reconciliation::matches_target;
use crate::tracking::simkl::simkl_scrobble_result::to_simkl_media;
use crate::tracking::simkl::simkl_sync_models::{
    id_value, simkl_id_value, SimklEpisodeMapping, SimklLibraryEntry, SimklListStatus, SimklMedia, SimklMediaType,
    SimklSyncSnapshot,
};
use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};

/// True when the account reports this row as the session still running for its item.
pub fn is_running_rewatch_session(entry: &SimklLibraryEntry) -> bool {
    entry.rewatch_status.as_deref().is_some_and(|s| s.trim().eq_ignore_ascii_case("active"))
}

/// The rows of a read that are running rewatch sessions.
pub fn running_rewatch_sessions(entries: &[SimklLibraryEntry]) -> Vec<SimklLibraryEntry> {
    entries.iter().filter(|e| e.is_rewatch && is_running_rewatch_session(e)).cloned().collect()
}

/// Merges a sessions read into the stored ones: a mentioned item replaces its stored rows.
pub fn merge_rewatch_sessions(read: &[SimklLibraryEntry], stored: &[SimklLibraryEntry]) -> Vec<SimklLibraryEntry> {
    let changed: HashSet<String> = read.iter().filter_map(|e| e.stable_key()).collect();
    let mut merged: Vec<SimklLibraryEntry> = stored
        .iter()
        .filter(|e| !e.stable_key().is_some_and(|key| changed.contains(&key)))
        .cloned()
        .collect();
    merged.extend(running_rewatch_sessions(read));
    merged.sort_by_key(|e| (e.stable_key().unwrap_or_default(), e.rewatch_id.unwrap_or(0)));
    merged
}

fn content_id(entry: &SimklLibraryEntry, preference: SimklAnimeIdPreference) -> Option<String> {
    entry.media().and_then(|m| canonical_content_id_with(m, preference))
}

/// One episode of a session: its own numbering, and the catalogue's when the row maps it.
#[derive(Clone, Copy)]
struct Rewatched {
    row: (i32, i32),
    catalogue: (i32, i32),
    watched_at: Option<i64>,
}

fn complete_mapping(mapping: Option<&SimklEpisodeMapping>) -> Option<(i32, i32)> {
    let mapping = mapping?;
    Some((mapping.season?, mapping.episode.filter(|n| *n > 0)?))
}

fn rewatched_episodes(entry: &SimklLibraryEntry) -> Vec<Rewatched> {
    let row_watched_at = parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref());
    entry
        .seasons
        .iter()
        .flat_map(|season| {
            let season_number = season.number.unwrap_or(0);
            season.episodes.iter().filter_map(move |episode| {
                let number = episode.number.filter(|n| *n > 0)?;
                let mapped = complete_mapping(episode.tvdb.as_ref());
                Some(Rewatched {
                    row: (season_number, number),
                    catalogue: (
                        episode.tvdb.as_ref().filter(|_| mapped.is_some()).and_then(|m| m.season).unwrap_or(season_number),
                        mapped.map(|m| m.1).unwrap_or(number),
                    ),
                    watched_at: parse_simkl_utc_epoch_ms(episode.watched_at.as_deref()).or(row_watched_at),
                })
            })
        })
        .collect()
}

fn has_tvdb_mapping(entry: &SimklLibraryEntry) -> bool {
    entry.seasons.iter().any(|s| s.episodes.iter().any(|e| complete_mapping(e.tvdb.as_ref()).is_some()))
}

/// Reads the running sessions as runs, newest first. Nothing while rewatches are off.
pub fn derive_simkl_rewatch_runs(
    entries: &[SimklLibraryEntry],
    offer_runs: bool,
    preference: SimklAnimeIdPreference,
) -> Vec<RewatchRunPosition> {
    if !offer_runs {
        return Vec::new();
    }
    let mut groups: Vec<(String, Vec<&SimklLibraryEntry>)> = Vec::new();
    for entry in entries.iter().filter(|e| e.is_rewatch && is_running_rewatch_session(e)) {
        let Some(id) = content_id(entry, preference) else { continue };
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(group) => group.1.push(entry),
            None => groups.push((id, vec![entry])),
        }
    }
    let mut runs: Vec<RewatchRunPosition> =
        groups.into_iter().filter_map(|(id, rows)| build_run(id, &rows)).collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.marked_at_epoch_ms));
    runs
}

fn build_run(content_id: String, rows: &[&SimklLibraryEntry]) -> Option<RewatchRunPosition> {
    // One row per catalogue episode, dated with the latest rewatch across all sessions.
    let mut episodes: BTreeMap<(i32, i32), Option<i64>> = BTreeMap::new();
    for episode in rows.iter().flat_map(|row| rewatched_episodes(row)) {
        let latest = episodes.entry(episode.catalogue).or_insert(episode.watched_at);
        *latest = (*latest).max(episode.watched_at);
    }
    let (&newest, &newest_at) = episodes.iter().max_by_key(|(key, at)| (**at, **key))?;
    // The run is the chain of consecutive numbers, inside one season, that holds the newest episode.
    let mut position = newest.1;
    while episodes.contains_key(&(newest.0, position + 1)) {
        position += 1;
    }
    let mut match_keys: Vec<String> = Vec::new();
    for media in rows.iter().filter_map(|row| row.media()) {
        for key in rewatch_match_keys(media, &content_id) {
            if !match_keys.contains(&key) {
                match_keys.push(key);
            }
        }
    }
    Some(RewatchRunPosition {
        content_id,
        match_keys,
        season_number: newest.0,
        episode_number: position,
        marked_at_epoch_ms: newest_at.or_else(|| episodes.get(&(newest.0, position)).copied().flatten()).unwrap_or(0),
    })
}

pub fn rewatch_match_keys(media: &SimklMedia, content_id: &str) -> Vec<String> {
    let mut keys = vec![content_id.to_string()];
    if let Some(imdb) = id_value(&media.ids, "imdb") {
        keys.push(imdb.clone());
        keys.push(format!("imdb:{imdb}"));
    }
    for name in ["tmdb", "tvdb"] {
        keys.extend(id_value(&media.ids, name).map(|v| format!("{name}:{v}")));
    }
    keys.extend(simkl_id_value(&media.ids).map(|v| format!("simkl:{v}")));
    for name in ["mal", "kitsu", "anidb", "anilist"] {
        keys.extend(id_value(&media.ids, name).map(|v| format!("{name}:{v}")));
    }
    let mut seen = HashSet::new();
    keys.retain(|key| seen.insert(key.clone()));
    keys
}

/// The running sessions a run stands for, on every Simkl item of its series.
pub fn running_rewatch_sessions_of<'a>(
    sessions: &'a [SimklLibraryEntry],
    id: &str,
    preference: SimklAnimeIdPreference,
) -> Vec<&'a SimklLibraryEntry> {
    let id = id.to_lowercase();
    sessions
        .iter()
        .filter(|e| {
            e.is_rewatch
                && is_running_rewatch_session(e)
                && content_id(e, preference).is_some_and(|c| c.to_lowercase() == id)
        })
        .collect()
}

/// The covered episodes in the numbering the session rows (and so the writes) use.
pub fn rewatched_episodes_of(
    sessions: &[SimklLibraryEntry],
    id: &str,
    preference: SimklAnimeIdPreference,
) -> HashSet<(i32, i32)> {
    running_rewatch_sessions_of(sessions, id, preference)
        .into_iter()
        .flat_map(rewatched_episodes)
        .map(|e| e.row)
        .collect()
}

/// The covered episodes in the catalogue's numbering, which the screens use.
pub fn rewatched_catalogue_episodes_of(
    sessions: &[SimklLibraryEntry],
    id: &str,
    preference: SimklAnimeIdPreference,
) -> HashSet<(i32, i32)> {
    running_rewatch_sessions_of(sessions, id, preference)
        .into_iter()
        .flat_map(rewatched_episodes)
        .map(|e| e.catalogue)
        .collect()
}

/// Which catalogue seasons the account's Simkl items hold, by Simkl id.
struct RewatchItems(HashMap<String, HashSet<i32>>);

impl RewatchItems {
    fn new(library: &[SimklLibraryEntry]) -> Self {
        let mut seasons = HashMap::new();
        for entry in library.iter().filter(|e| !e.is_rewatch) {
            let Some(id) = entry.media().and_then(|m| simkl_id_value(&m.ids)) else { continue };
            seasons.entry(id).or_insert_with(|| {
                entry
                    .seasons
                    .iter()
                    .flat_map(|s| s.episodes.iter())
                    .filter_map(|e| complete_mapping(e.tvdb.as_ref()).map(|m| m.0))
                    .collect::<HashSet<i32>>()
            });
        }
        Self(seasons)
    }

    /// An item the library has no mapping for is not ruled out.
    fn covers(&self, session: &SimklLibraryEntry, season: i32) -> bool {
        session
            .media()
            .and_then(|m| simkl_id_value(&m.ids))
            .and_then(|id| self.0.get(&id))
            .is_none_or(|seasons| seasons.is_empty() || seasons.contains(&season))
    }
}

/// The running sessions of the item a write lands on.
fn running_sessions_for_write<'a>(
    sessions: &'a [SimklLibraryEntry],
    media: &TrackingMediaReference,
    library: &[SimklLibraryEntry],
    preference: SimklAnimeIdPreference,
) -> Vec<&'a SimklLibraryEntry> {
    let target = to_simkl_media(media);
    let running: Vec<&SimklLibraryEntry> =
        sessions.iter().filter(|e| e.is_rewatch && is_running_rewatch_session(e)).collect();
    let direct: Vec<&SimklLibraryEntry> =
        running.iter().copied().filter(|e| e.media().is_some_and(|m| matches_target(m, &target))).collect();
    // A write without a season names its item by its own ids.
    let season = media.episode.as_ref().and_then(|e| e.season).filter(|s| *s > 0);
    let Some(season) = season.filter(|_| !library.is_empty()) else { return direct };
    let items = RewatchItems::new(library);
    let series: HashSet<String> = library
        .iter()
        .filter(|row| !row.is_rewatch && row.media().is_some_and(|m| matches_target(m, &target)))
        .filter_map(|row| content_id(row, preference))
        .map(|id| id.to_lowercase())
        .collect();
    let mut found = direct;
    for session in running {
        let of_series = content_id(session, preference).is_some_and(|id| series.contains(&id.to_lowercase()));
        if of_series && !found.iter().any(|f| std::ptr::eq(*f, session)) {
            found.push(session);
        }
    }
    found.retain(|session| items.covers(session, season));
    found
}

fn last_watched(entry: &SimklLibraryEntry) -> Option<i64> {
    parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref())
}

/// The session a repeat viewing of this item joins, when the account already has one running.
pub fn active_rewatch_session_id(
    sessions: &[SimklLibraryEntry],
    media: &TrackingMediaReference,
    library: &[SimklLibraryEntry],
    preference: SimklAnimeIdPreference,
) -> Option<i64> {
    running_sessions_for_write(sessions, media, library, preference)
        .into_iter()
        .max_by_key(|e| last_watched(e))
        .and_then(|e| e.rewatch_id)
}

fn newest_holding(sessions: &[&SimklLibraryEntry], season: Option<i32>, number: i32) -> Option<i64> {
    sessions
        .iter()
        .filter(|entry| {
            rewatched_episodes(entry).iter().any(|e| {
                (e.row.1 == number && season.is_none_or(|s| e.row.0 == s))
                    // An anime season listed as its own item numbers itself 1.
                    || season.is_some_and(|s| e.catalogue == (s, number))
            })
        })
        .max_by_key(|e| last_watched(e))
        .and_then(|e| e.rewatch_id)
}

fn without_episode(media: &TrackingMediaReference) -> TrackingMediaReference {
    TrackingMediaReference { episode: None, ..media.clone() }
}

/// The session id a removal may name: the one that actually holds the episode.
pub fn active_rewatch_session_id_for_removal(
    sessions: &[SimklLibraryEntry],
    media: &TrackingMediaReference,
    season: Option<i32>,
    number: i32,
    anime_episode_number: Option<i32>,
    library: &[SimklLibraryEntry],
    preference: SimklAnimeIdPreference,
) -> Option<i64> {
    let anime = media.kind == TrackingMediaKind::Anime;
    if season.is_none() && !anime {
        return None;
    }
    let named = if season.is_none() { without_episode(media) } else { media.clone() };
    let found = running_sessions_for_write(sessions, &named, library, preference);
    if let Some(id) = newest_holding(&found, season, number) {
        return Some(id);
    }
    if !anime {
        return None;
    }
    // Simkl may list the anime flat: the anime-native number first, then the catalogue one.
    anime_episode_number
        .into_iter()
        .chain([number])
        .find_map(|n| newest_holding(&found, None, n))
}

/// Whether a running session of the item holds the episode a mark just wrote.
pub fn rewatch_session_holds(
    sessions: &[SimklLibraryEntry],
    id: &str,
    kind: TrackingMediaKind,
    season: Option<i32>,
    episode: i32,
    preference: SimklAnimeIdPreference,
) -> bool {
    let anime = kind == TrackingMediaKind::Anime;
    if anime
        && season.is_some_and(|s| s > 0)
        && running_rewatch_sessions_of(sessions, id, preference).into_iter().any(has_tvdb_mapping)
    {
        return season.is_some_and(|s| rewatched_catalogue_episodes_of(sessions, id, preference).contains(&(s, episode)));
    }
    let rewatched = rewatched_episodes_of(sessions, id, preference);
    let exact = rewatched.contains(&(season.unwrap_or(0), episode));
    if exact || !anime {
        return exact;
    }
    rewatched.iter().filter(|(_, n)| *n == episode).count() == 1
}

/// Whether the item a flat anime write named holds the episode in a running session.
pub fn flat_anime_write_holds(sessions: &[SimklLibraryEntry], media: &TrackingMediaReference, episode: i32) -> bool {
    let target = to_simkl_media(media);
    sessions.iter().any(|entry| {
        entry.is_rewatch
            && is_running_rewatch_session(entry)
            && entry.media().is_some_and(|m| matches_target(m, &target))
            && rewatched_episodes(entry).iter().any(|e| e.row.1 == episode)
    })
}

/// Whether a read shows the session a write was pinned to as ended.
pub fn rewatch_session_ended(sessions: &[SimklLibraryEntry], rewatch_id: i64) -> bool {
    sessions.iter().any(|entry| {
        entry.is_rewatch
            && entry.rewatch_id == Some(rewatch_id)
            && entry.rewatch_status.as_deref().is_some_and(|s| !s.trim().is_empty())
            && !is_running_rewatch_session(entry)
    })
}

/// Whether a mark is the next step of the running run, for an account that returned counts only.
pub fn mark_continues_running_rewatch(
    snapshot: &SimklSyncSnapshot,
    media: &TrackingMediaReference,
    preference: SimklAnimeIdPreference,
) -> bool {
    let Some(episode) = media.episode.as_ref() else { return false };
    let target = to_simkl_media(media);
    let Some(entry) = snapshot.entries.iter().find(|e| e.media().is_some_and(|m| matches_target(m, &target))) else {
        return false;
    };
    if entry.seasons.iter().any(|s| s.episodes.iter().any(|e| e.watched_at.is_some())) {
        return false;
    }
    let catalog = media.catalog.as_ref().map(|c| c.content_id.as_str());
    let canonical = canonical_content_id_with(&target, preference);
    let Some(run) = snapshot
        .rewatch_runs
        .iter()
        .find(|run| run.matches(catalog) || run.matches(canonical.as_deref()))
    else {
        return false;
    };
    let number = episode.number;
    let covered = rewatched_catalogue_episodes_of(&snapshot.rewatch_sessions, &run.content_id, preference);
    if covered.contains(&(episode.season.unwrap_or(0), number)) {
        return true;
    }
    if run.season_number == 0 {
        return episode.season.unwrap_or(0) == 0 && number == run.episode_number + 1;
    }
    episode.season == Some(run.season_number) && number == run.episode_number + 1
}

/// The item a session sits on, named by the session's own ids.
pub fn rewatch_session_media_reference(entry: &SimklLibraryEntry) -> Option<TrackingMediaReference> {
    let media = entry.media()?;
    let ids = to_tracking_external_ids(media);
    if !ids.has_any() {
        return None;
    }
    Some(TrackingMediaReference {
        kind: match entry.media_type {
            SimklMediaType::Anime => TrackingMediaKind::Anime,
            SimklMediaType::Movies => TrackingMediaKind::Movie,
            SimklMediaType::Shows => TrackingMediaKind::Show,
        },
        title: media.title.clone().filter(|t| !t.trim().is_empty()),
        year: media.year,
        ids,
        episode: None,
        catalog: None,
        poster_url: None,
    })
}

pub fn has_watched_title(entries: &[SimklLibraryEntry], reference: &TrackingMediaReference) -> bool {
    let target = to_simkl_media(reference);
    let Some(entry) = entries.iter().find(|e| e.media().is_some_and(|m| matches_target(m, &target))) else {
        return false;
    };
    entry.status == Some(SimklListStatus::Completed)
        || entry.last_watched_at.is_some()
        || entry.seasons.iter().any(|s| s.episodes.iter().any(|e| e.watched_at.is_some()))
}
