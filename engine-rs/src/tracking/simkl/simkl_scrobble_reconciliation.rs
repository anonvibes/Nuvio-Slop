//! SimklScrobbleReconciliation.kt.
use crate::tracking::tracking_media::{TrackingExternalIds, TrackingMediaReference};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_mutation_repository::epoch_ms_to_utc_iso;
use super::simkl_playback_reconciliation::reconcile_watched_playback;
use super::simkl_rewatch_mode::SimklPriorWatch;
use super::simkl_projections::{parse_simkl_utc_epoch_ms, to_tracking_external_ids};
use super::simkl_scrobble_result::{
    merge_missing, to_simkl_media, to_simkl_media_type, SimklScrobbleOutcome, SimklScrobbleResult,
};
use super::simkl_sync_models::*;

pub fn apply_scrobble_result(
    snapshot: &SimklSyncSnapshot,
    result: &SimklScrobbleResult,
    committed_at_epoch_ms: i64,
    preference: SimklAnimeIdPreference,
) -> SimklSyncSnapshot {
    let Some(local) = epoch_ms_to_utc_iso(committed_at_epoch_ms) else { return snapshot.clone() };
    let updated = match result.outcome {
        SimklScrobbleOutcome::Start => snapshot.clone(),
        SimklScrobbleOutcome::Pause => with_paused_scrobble(snapshot, result, local),
        SimklScrobbleOutcome::Scrobble => {
            let committed_at =
                result.watched_at.clone().filter(|v| parse_simkl_utc_epoch_ms(Some(v)).is_some()).unwrap_or(local);
            with_completed_scrobble(snapshot, result, &committed_at)
        }
    };
    reconcile_watched_playback(preference, updated)
}

fn session_matches(session: &SimklPlaybackSession, target: &SimklMedia) -> bool {
    session.media().is_some_and(|m| matches_target(m, target))
}

fn with_paused_scrobble(snapshot: &SimklSyncSnapshot, result: &SimklScrobbleResult, committed_at: String) -> SimklSyncSnapshot {
    let existing_entry = index_of_matching_entry(&snapshot.entries, result).map(|i| &snapshot.entries[i]);
    let existing_session = snapshot.playback.iter().find(|s| session_matches(s, &result.media));
    let media = merge_missing(
        &merge_missing(&result.media, existing_entry.and_then(|e| e.media())),
        existing_session.and_then(|s| s.media()),
    );
    let media_type = existing_entry.map_or(result.media_type, |e| e.media_type);
    let is_anime_movie = media_type == SimklMediaType::Anime
        && (existing_entry.and_then(|e| e.anime_type.as_deref()) == Some("movie") || result.episode.is_none());
    let session = SimklPlaybackSession {
        id: result.playback_id.or_else(|| existing_session.and_then(|s| s.id)),
        progress: result.progress,
        paused_at: Some(committed_at),
        watched_at: None,
        r#type: Some(if media_type == SimklMediaType::Movies || is_anime_movie { "movie" } else { "episode" }.to_string()),
        episode: result.episode.as_ref().map(|episode| {
            merge_missing_episode(
                episode,
                existing_session.and_then(|s| s.episode.as_ref()).filter(|held| {
                    held.number == episode.number && (episode.season.is_none() || held.season == episode.season)
                }),
            )
        }),
        show: (media_type == SimklMediaType::Shows).then(|| media.clone()),
        anime: (media_type == SimklMediaType::Anime && !is_anime_movie).then(|| media.clone()),
        movie: (media_type == SimklMediaType::Movies || is_anime_movie).then(|| media.clone()),
    };
    let mut playback: Vec<_> = snapshot.playback.iter().filter(|s| !session_matches(s, &result.media)).cloned().collect();
    playback.push(session);
    SimklSyncSnapshot { playback, ..snapshot.clone() }
}

fn with_completed_scrobble(snapshot: &SimklSyncSnapshot, result: &SimklScrobbleResult, committed_at: &str) -> SimklSyncSnapshot {
    let mut entries = snapshot.entries.clone();
    let index = index_of_matching_entry(&entries, result);
    let existing = index.map(|i| &entries[i]);
    let is_movie = result.media_type == SimklMediaType::Movies
        || (result.media_type == SimklMediaType::Anime
            && (existing.and_then(|e| e.anime_type.as_deref()) == Some("movie") || result.episode.is_none()));
    let updated = if is_movie {
        let base = existing.cloned().unwrap_or(SimklLibraryEntry { media_type: result.media_type, ..Default::default() });
        with_watched_movie(base, result, committed_at)
    } else {
        match existing {
            Some(entry) => with_watched_episode_entry(entry.clone(), result, committed_at),
            None => to_watched_series_entry(result, committed_at),
        }
    };
    match index {
        Some(index) => entries[index] = updated,
        None => entries.push(updated),
    }
    let playback = snapshot.playback.iter().filter(|s| !session_matches(s, &result.media)).cloned().collect();
    SimklSyncSnapshot { entries, playback, ..snapshot.clone() }
}

fn with_watched_movie(entry: SimklLibraryEntry, result: &SimklScrobbleResult, committed_at: &str) -> SimklLibraryEntry {
    let movie = merge_missing(&result.media, entry.media());
    SimklLibraryEntry {
        media_type: result.media_type,
        anime_type: if result.media_type == SimklMediaType::Anime { Some("movie".into()) } else { entry.anime_type.clone() },
        last_watched_at: Some(committed_at.to_string()),
        status: Some(SimklListStatus::Completed),
        movie: Some(movie),
        show: None,
        ..entry
    }
}

fn with_watched_episode_entry(entry: SimklLibraryEntry, result: &SimklScrobbleResult, committed_at: &str) -> SimklLibraryEntry {
    let Some(target) = &result.episode else { return entry };
    let (seasons, was_watched) = with_watched_episode(&entry.seasons, target, committed_at);
    let show = merge_missing(&result.media, entry.media());
    SimklLibraryEntry {
        last_watched_at: Some(committed_at.to_string()),
        watched_episodes_count: entry.watched_episodes_count + i32::from(!was_watched),
        show: Some(show),
        movie: None,
        seasons,
        ..entry
    }
}

fn to_watched_series_entry(result: &SimklScrobbleResult, committed_at: &str) -> SimklLibraryEntry {
    SimklLibraryEntry {
        media_type: result.media_type,
        last_watched_at: Some(committed_at.to_string()),
        status: Some(SimklListStatus::Watching),
        watched_episodes_count: i32::from(result.episode.is_some()),
        show: Some(result.media.clone()),
        seasons: result.episode.as_ref().map(|t| with_watched_episode(&[], t, committed_at).0).unwrap_or_default(),
        ..Default::default()
    }
}

/// Returns the seasons and whether the episode was already watched.
fn with_watched_episode(seasons: &[SimklSeason], target: &SimklPlaybackEpisode, committed_at: &str) -> (Vec<SimklSeason>, bool) {
    let Some(number) = target.number else { return (seasons.to_vec(), false) };
    let target_season = target.season.unwrap_or(1);
    let mapping = match (target.tvdb_season, target.tvdb_number) {
        (Some(season), Some(episode)) => Some(SimklEpisodeMapping { season: Some(season), episode: Some(episode) }),
        _ => None,
    };
    let new_episode = || SimklEpisode { number: Some(number), watched_at: Some(committed_at.to_string()), tvdb: mapping.clone() };
    let mut matched = false;
    let mut already = false;
    let mut updated: Vec<SimklSeason> = Vec::new();
    for season in seasons {
        let mut episodes = Vec::new();
        for episode in &season.episodes {
            let by_mapping = mapping.as_ref().is_some_and(|m| {
                episode.tvdb.as_ref().is_some_and(|t| t.season == m.season && t.episode == m.episode)
            });
            if by_mapping || (season.number == Some(target_season) && episode.number == Some(number)) {
                matched = true;
                already = episode.watched_at.is_some();
                episodes.push(SimklEpisode {
                    watched_at: Some(committed_at.to_string()),
                    tvdb: mapping.clone().or_else(|| episode.tvdb.clone()),
                    ..episode.clone()
                });
            } else {
                episodes.push(episode.clone());
            }
        }
        if !matched && season.number == Some(target_season) {
            matched = true;
            episodes.push(new_episode());
        }
        updated.push(SimklSeason { number: season.number, episodes });
    }
    if !matched {
        updated.push(SimklSeason { number: Some(target_season), episodes: vec![new_episode()] });
    }
    (updated, already)
}

fn merge_missing_episode(episode: &SimklPlaybackEpisode, fallback: Option<&SimklPlaybackEpisode>) -> SimklPlaybackEpisode {
    let Some(fallback) = fallback else { return episode.clone() };
    SimklPlaybackEpisode {
        season: episode.season.or(fallback.season),
        number: episode.number.or(fallback.number),
        title: episode.title.clone().filter(|t| !t.trim().is_empty()).or_else(|| fallback.title.clone()),
        tvdb_season: episode.tvdb_season.or(fallback.tvdb_season),
        tvdb_number: episode.tvdb_number.or(fallback.tvdb_number),
    }
}

fn index_of_matching_entry(entries: &[SimklLibraryEntry], result: &SimklScrobbleResult) -> Option<usize> {
    let matches = |e: &SimklLibraryEntry| e.media().is_some_and(|m| matches_target(m, &result.media));
    entries
        .iter()
        .position(|e| e.media_type == result.media_type && matches(e))
        .or_else(|| entries.iter().position(matches))
}

pub fn matches_target(media: &SimklMedia, target: &SimklMedia) -> bool {
    if let Some(matched) = comparable_match(&to_tracking_external_ids(media), &to_tracking_external_ids(target)) {
        return matched;
    }
    let lower = |m: &SimklMedia| m.title.as_deref().map(|t| t.trim().to_lowercase());
    lower(media).is_some_and(|title| Some(title) == lower(target))
        && (media.year.is_none() || target.year.is_none() || media.year == target.year)
}

fn comparable_match(a: &TrackingExternalIds, b: &TrackingExternalIds) -> Option<bool> {
    let number = |x: Option<i64>, y: Option<i64>| x.zip(y).map(|(x, y)| x == y);
    let text = |x: &Option<String>, y: &Option<String>| {
        let filled = |v: &Option<String>| v.as_ref().filter(|s| !s.trim().is_empty()).map(|s| s.to_lowercase());
        filled(x).zip(filled(y)).map(|(x, y)| x == y)
    };
    // Most trustworthy first: sibling anime of one show share the anime-side ids, so they come last.
    number(a.simkl, b.simkl)
        .or_else(|| text(&a.imdb, &b.imdb))
        .or_else(|| number(a.tmdb, b.tmdb))
        .or_else(|| text(&a.tvdb, &b.tvdb))
        .or_else(|| number(a.mal, b.mal))
        .or_else(|| number(a.anidb, b.anidb))
        .or_else(|| number(a.anilist, b.anilist))
        .or_else(|| number(a.kitsu, b.kitsu))
}

/// Kotlin `priorWatchForScrobble`: was this item watched before, and when.
fn prior_watch(snapshot: &SimklSyncSnapshot, result: &SimklScrobbleResult) -> SimklPriorWatch {
    let Some(entry) = index_of_matching_entry(&snapshot.entries, result).map(|i| &snapshot.entries[i]) else {
        return SimklPriorWatch::NONE;
    };
    let is_movie = result.media_type == SimklMediaType::Movies
        || (result.media_type == SimklMediaType::Anime
            && (entry.anime_type.as_deref() == Some("movie") || result.episode.is_none()));
    let watched = |at: Option<&str>| SimklPriorWatch { was_watched: true, watched_at_epoch_ms: parse_simkl_utc_epoch_ms(at) };
    if is_movie {
        if entry.status == Some(SimklListStatus::PlanToWatch) {
            return SimklPriorWatch::NONE;
        }
        return watched(entry.last_watched_at.as_deref());
    }
    let Some(target) = &result.episode else { return SimklPriorWatch::NONE };
    let Some(number) = target.number else { return SimklPriorWatch::NONE };
    let season = target.season.unwrap_or(1);
    // A flat anime row carries the catalogue's TVDB mapping, so a seasoned catalogue episode
    // can still be found in it.
    let mapping = target.tvdb_season.zip(target.tvdb_number).or_else(|| {
        target.season.filter(|_| result.media_type == SimklMediaType::Anime).map(|s| (s, number))
    });
    let found = entry
        .seasons
        .iter()
        .flat_map(|s| s.episodes.iter().map(|e| (s.number, e)))
        .find(|(season_number, episode)| {
            let mapped = mapping.is_some_and(|(s, e)| {
                episode.tvdb.as_ref().is_some_and(|t| t.season == Some(s) && t.episode == Some(e))
            });
            mapped || (*season_number == Some(season) && episode.number == Some(number))
        })
        .and_then(|(_, episode)| episode.watched_at.as_deref());
    // A flat anime without season numbers: only a unique episode number decides.
    let flat = || {
        if result.media_type != SimklMediaType::Anime || target.season.is_some() {
            return None;
        }
        let mut same = entry.seasons.iter().flat_map(|s| &s.episodes).filter(|e| e.number == Some(number));
        let first = same.next()?;
        same.next().is_none().then_some(first)?.watched_at.as_deref()
    };
    match found.or_else(flat) {
        Some(at) => watched(Some(at)),
        None => SimklPriorWatch::NONE,
    }
}

/// A reference in the shape the matcher reads.
fn as_result(media: &TrackingMediaReference) -> SimklScrobbleResult {
    SimklScrobbleResult {
        outcome: SimklScrobbleOutcome::Start,
        playback_id: None,
        progress: 0.0,
        media_type: to_simkl_media_type(media.kind),
        media: to_simkl_media(media),
        episode: media.episode.as_ref().map(|e| SimklPlaybackEpisode {
            season: e.season,
            number: Some(e.number),
            title: e.title.clone(),
            ..Default::default()
        }),
        watched_at: None,
        rewatch_id: None,
        rewatch_status: None,
    }
}

/// The prior watch of an item, from the Simkl-native reference (flat anime numbering) or the
/// catalogue one, or from the title's summary when the account returned no episode rows.
pub fn prior_watch_for_mark(
    snapshot: &SimklSyncSnapshot,
    catalogue: &TrackingMediaReference,
    resolved: &TrackingMediaReference,
) -> SimklPriorWatch {
    let native = prior_watch(snapshot, &as_result(resolved));
    if native.was_watched {
        return native;
    }
    if resolved != catalogue {
        let listed = prior_watch(snapshot, &as_result(catalogue));
        if listed.was_watched {
            return listed;
        }
    }
    let summary = summary_prior_watch(snapshot, resolved);
    if summary.was_watched || resolved == catalogue {
        return summary;
    }
    summary_prior_watch(snapshot, catalogue)
}

/// The summary names the last watched and the next episode as `SxxEyy`.
fn summary_prior_watch(snapshot: &SimklSyncSnapshot, media: &TrackingMediaReference) -> SimklPriorWatch {
    let Some(entry) = index_of_matching_entry(&snapshot.entries, &as_result(media)).map(|i| &snapshot.entries[i]) else {
        return SimklPriorWatch::NONE;
    };
    if entry.seasons.iter().any(|s| s.episodes.iter().any(|e| e.watched_at.is_some())) {
        return SimklPriorWatch::NONE;
    }
    let Some(target) = &media.episode else { return SimklPriorWatch::NONE };
    if target.season.is_some_and(|s| s <= 0) {
        return SimklPriorWatch::NONE;
    }
    // Seasons are only comparable when both sides name one, or neither does.
    let compare = |marker: (Option<i32>, i32)| match (target.season, marker.0) {
        (Some(a), Some(b)) => Some((a, target.number).cmp(&(b, marker.1))),
        (None, None) => Some(target.number.cmp(&marker.1)),
        _ => None,
    };
    let watched = match (
        parse_summary_episode(entry.next_to_watch.as_deref()),
        parse_summary_episode(entry.last_watched.as_deref()),
    ) {
        (Some(next), _) => compare(next).is_some_and(|o| o.is_lt()),
        (None, Some(last)) => compare(last).is_some_and(|o| o.is_le()),
        _ => false,
    };
    if !watched {
        return SimklPriorWatch::NONE;
    }
    SimklPriorWatch { was_watched: true, watched_at_epoch_ms: parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref()) }
}

/// `S02E07` or `E7`.
fn parse_summary_episode(value: Option<&str>) -> Option<(Option<i32>, i32)> {
    let value = value?.trim().to_ascii_uppercase();
    let (season, episode) = value.split_once('E')?;
    let digits = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i32>().ok()).flatten();
    let season = match season {
        "" => None,
        s => Some(digits(s.strip_prefix('S')?)?),
    };
    Some((season, digits(episode)?))
}
