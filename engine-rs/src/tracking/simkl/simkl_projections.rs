//! SimklProjections.kt and SimklLibraryProjection.kt. Kotlin reads the anime ID preference from
//! a global; here it is passed in.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use once_cell::sync::Lazy;
use regex::Regex;

use crate::home::PosterShape;
use crate::library::{LibraryItem, LibrarySection};
use crate::tracking::tracking_media::*;
use crate::watch::watch_progress_models::build_playback_video_id;
use crate::watch::{watched_item_key, WatchProgressEntry, WatchedItem, WATCH_PROGRESS_SOURCE_SIMKL_PLAYBACK};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_sync_models::*;

pub const SIMKL_STATUS_SELECTION_GROUP: &str = "simkl:status";
const SIMKL_WATCHED_THRESHOLD_PERCENT: f64 = 80.0;

fn filled(value: &Option<String>) -> Option<String> {
    value.clone().filter(|s| !s.trim().is_empty())
}

/// Kotlin `groupBy` + `maxByOrNull`: first-seen key order, first of equal maxima.
fn newest_by_key<T>(items: Vec<T>, key: impl Fn(&T) -> String, stamp: impl Fn(&T) -> i64) -> Vec<T> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<T> = Vec::new();
    for item in items {
        match index.get(&key(&item)) {
            Some(&at) => {
                if stamp(&item) > stamp(&out[at]) {
                    out[at] = item;
                }
            }
            None => {
                index.insert(key(&item), out.len());
                out.push(item);
            }
        }
    }
    out.sort_by_key(|item| std::cmp::Reverse(stamp(item)));
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimklWatchedProjection {
    pub items: Vec<WatchedItem>,
    pub fully_watched_series_keys: BTreeSet<String>,
}

pub fn to_simkl_watched_projection(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> SimklWatchedProjection {
    let mut items: Vec<WatchedItem> = Vec::new();
    let mut fully_watched = BTreeSet::new();
    for entry in &snapshot.entries {
        let Some(media) = entry.media() else { continue };
        let Some(content_id) = canonical_content_id_with(media, preference) else { continue };
        let content_type = if entry.is_movie_entry() { "movie" } else { "series" };
        let title = filled(&media.title).unwrap_or_else(|| content_id.clone());
        let poster = resolved_poster_url(entry);
        let provider_item_id = simkl_tracking_provider_item_id(media);
        let source_url = build_simkl_source_url(entry.media_type, media);
        let last_watched_at = parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref())
            .or_else(|| parse_simkl_utc_epoch_ms(entry.added_to_watchlist_at.as_deref()))
            .unwrap_or(0);
        let watched_item = |watched_at: i64, season: Option<i32>, episode: Option<i32>| WatchedItem {
            id: content_id.clone(),
            r#type: content_type.to_string(),
            name: title.clone(),
            poster: poster.clone(),
            release_info: media.year.map(|y| y.to_string()),
            season,
            episode,
            video_id: None,
            tracking_provider_id: Some("simkl".to_string()),
            tracking_provider_item_id: provider_item_id.clone(),
            tracking_source_url: source_url.clone(),
            marked_at_epoch_ms: watched_at,
        };
        if entry.is_movie_entry() {
            if entry.last_watched_at.is_some() || entry.status == Some(SimklListStatus::Completed) {
                items.push(watched_item(last_watched_at, None, None));
            }
            continue;
        }
        let mut has_episode_history = false;
        for season in &entry.seasons {
            for episode in &season.episodes {
                let Some(season_number) = episode.tvdb.as_ref().and_then(|t| t.season).or(season.number) else { continue };
                let Some(episode_number) = episode.tvdb.as_ref().and_then(|t| t.episode).or(episode.number) else { continue };
                let Some(watched_at) = parse_simkl_utc_epoch_ms(episode.watched_at.as_deref()) else { continue };
                has_episode_history = true;
                items.push(watched_item(watched_at, Some(season_number), Some(episode_number)));
            }
        }
        if entry.status == Some(SimklListStatus::Completed) {
            fully_watched.insert(watched_item_key(content_type, &content_id, None, None));
            if !has_episode_history {
                items.push(watched_item(last_watched_at, None, None));
            }
        }
    }
    SimklWatchedProjection {
        items: newest_by_key(items, |i| watched_item_key(&i.r#type, &i.id, i.season, i.episode), |i| i.marked_at_epoch_ms),
        fully_watched_series_keys: fully_watched,
    }
}

/// Extra watched keys under all alternate content IDs for anime entries. Not items, so Continue
/// Watching gets no duplicates.
pub fn anime_alternate_watched_keys(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for entry in &snapshot.entries {
        if entry.media_type != SimklMediaType::Anime || entry.is_movie_entry() {
            continue;
        }
        let Some(media) = entry.media() else { continue };
        let Some(content_id) = canonical_content_id_with(media, preference) else { continue };
        let alternates: Vec<String> = alternate_content_ids(media, preference).into_iter().filter(|a| *a != content_id).collect();
        if alternates.is_empty() {
            continue;
        }
        for season in &entry.seasons {
            for episode in &season.episodes {
                let Some(season_number) = episode.tvdb.as_ref().and_then(|t| t.season).or(season.number) else { continue };
                let Some(episode_number) = episode.tvdb.as_ref().and_then(|t| t.episode).or(episode.number) else { continue };
                if episode.watched_at.is_none() {
                    continue;
                }
                for alt in &alternates {
                    keys.insert(watched_item_key("series", alt, Some(season_number), Some(episode_number)));
                }
            }
        }
        if entry.status == Some(SimklListStatus::Completed) {
            for alt in &alternates {
                keys.insert(watched_item_key("series", alt, None, None));
            }
        }
    }
    keys
}

/// Watched keys under alternate IDs for watched movies (so tmdb: listings show the badge).
pub fn movie_alternate_watched_keys(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for entry in &snapshot.entries {
        if !entry.is_movie_entry() || (entry.last_watched_at.is_none() && entry.status != Some(SimklListStatus::Completed)) {
            continue;
        }
        let Some(media) = entry.media() else { continue };
        let Some(content_id) = canonical_content_id_with(media, preference) else { continue };
        for alt in alternate_content_ids(media, preference) {
            if alt != content_id {
                keys.insert(watched_item_key("movie", &alt, None, None));
            }
        }
    }
    keys
}

pub fn to_simkl_progress_entries(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> Vec<WatchProgressEntry> {
    let entries: Vec<_> =
        snapshot.playback.iter().filter_map(|s| to_watch_progress_entry(s, &snapshot.entries, preference)).collect();
    newest_by_key(entries, |e| e.progress_key.clone().unwrap_or_default(), |e| e.last_updated_epoch_ms)
}

pub fn to_simkl_show_id_siblings(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> HashMap<String, HashSet<String>> {
    let mut siblings: HashMap<String, HashSet<String>> = HashMap::new();
    for entry in &snapshot.entries {
        let Some(media) = entry.media() else { continue };
        if entry.media_type == SimklMediaType::Movies {
            continue;
        }
        let keys = alternate_content_ids(media, preference);
        if keys.len() <= 1 {
            continue;
        }
        for key in &keys {
            siblings.entry(key.clone()).or_default().extend(keys.iter().filter(|k| *k != key).cloned());
        }
    }
    siblings
}

#[derive(Default)]
pub struct MediaReferenceFields<'a> {
    pub title: Option<&'a str>,
    pub release_info: Option<&'a str>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_title: Option<&'a str>,
    pub video_id: Option<&'a str>,
    pub poster_url: Option<&'a str>,
}

pub fn media_reference(
    snapshot: &SimklSyncSnapshot,
    content_id: &str,
    content_type: &str,
    fields: MediaReferenceFields<'_>,
    preference: SimklAnimeIdPreference,
) -> TrackingMediaReference {
    let entry = snapshot.entries.iter().find(|e| matches_content_id(e, content_id, preference));
    let media = entry.and_then(|e| e.media());
    let parsed = parse_tracking_external_ids(Some(content_id));
    let ids = media.map(|m| to_tracking_external_ids(m).merge_missing(&parsed)).unwrap_or(parsed);
    let kind = match entry.map(|e| e.media_type) {
        Some(SimklMediaType::Movies) => TrackingMediaKind::Movie,
        Some(SimklMediaType::Anime) => TrackingMediaKind::Anime,
        Some(SimklMediaType::Shows) => TrackingMediaKind::Show,
        None => tracking_media_kind(content_type, &ids),
    };
    let trimmed = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    TrackingMediaReference {
        kind,
        title: media
            .and_then(|m| filled(&m.title))
            .or_else(|| fields.title.filter(|t| !t.trim().is_empty()).map(str::to_string)),
        year: media.and_then(|m| m.year).or_else(|| extract_tracking_year(fields.release_info)),
        ids,
        episode: fields.episode.map(|number| TrackingEpisode {
            season: fields.season,
            number,
            title: fields.episode_title.map(str::to_string),
            tmdb_id: None,
            tvdb_id: None,
            uses_tvdb_season_mapping: false,
        }),
        catalog: Some(TrackingCatalogReference {
            content_id: content_id.to_string(),
            content_type: content_type.to_string(),
            video_id: trimmed(fields.video_id),
        }),
        poster_url: trimmed(fields.poster_url),
    }
}

pub fn enrich_media_reference(snapshot: &SimklSyncSnapshot, reference: &TrackingMediaReference) -> TrackingMediaReference {
    let Some(entry) = snapshot
        .entries
        .iter()
        .find(|e| e.media().is_some_and(|m| shares_identity_with(&to_tracking_external_ids(m), &reference.ids)))
    else {
        return reference.clone();
    };
    let Some(media) = entry.media() else { return reference.clone() };
    let kind = if entry.is_movie_entry() {
        TrackingMediaKind::Movie
    } else if entry.media_type == SimklMediaType::Anime {
        TrackingMediaKind::Anime
    } else {
        TrackingMediaKind::Show
    };
    TrackingMediaReference {
        kind,
        title: filled(&media.title).or_else(|| reference.title.clone()),
        year: media.year.or(reference.year),
        ids: to_tracking_external_ids(media).merge_missing(&reference.ids),
        ..reference.clone()
    }
}

pub fn to_tracking_external_ids(media: &SimklMedia) -> TrackingExternalIds {
    let text = |key: &str| id_value(&media.ids, key);
    let number = |key: &str| id_value(&media.ids, key).and_then(|v| v.parse::<i64>().ok());
    TrackingExternalIds {
        simkl: simkl_id_value(&media.ids).and_then(|v| v.parse().ok()),
        imdb: text("imdb"),
        tmdb: number("tmdb"),
        tvdb: text("tvdb"),
        mal: number("mal"),
        anidb: number("anidb"),
        anilist: number("anilist"),
        kitsu: number("kitsu"),
        ..Default::default()
    }
}

fn prefixed_id(media: &SimklMedia, name: &str) -> Option<String> {
    id_value(&media.ids, name).map(|v| format!("{name}:{v}"))
}

fn has_anime_ids(media: &SimklMedia) -> bool {
    ["mal", "kitsu", "anidb"].iter().any(|k| id_value(&media.ids, k).is_some())
}

/// Non-anime: IMDB, TMDB, TVDB, then the rest. For anime the preference picks which system wins.
pub fn canonical_content_id_with(media: &SimklMedia, preference: SimklAnimeIdPreference) -> Option<String> {
    let first = |names: &[&str]| names.iter().find_map(|n| prefixed_id(media, n));
    if has_anime_ids(media) {
        let preferred = match preference {
            SimklAnimeIdPreference::Mal => first(&["mal", "kitsu", "anidb"]),
            SimklAnimeIdPreference::Kitsu => first(&["kitsu", "mal", "anidb"]),
            SimklAnimeIdPreference::Tvdb => first(&["tvdb"]),
            SimklAnimeIdPreference::Imdb => None,
        };
        if preferred.is_some() {
            return preferred;
        }
    }
    id_value(&media.ids, "imdb")
        .or_else(|| first(&["tmdb", "tvdb", "kitsu", "mal", "anidb", "anilist"]))
        .or_else(|| simkl_id_value(&media.ids).map(|v| format!("simkl:{v}")))
}

/// All content IDs this media is known under (insertion order kept).
fn alternate_content_ids(media: &SimklMedia, preference: SimklAnimeIdPreference) -> Vec<String> {
    let preference = if has_anime_ids(media) { preference } else { SimklAnimeIdPreference::Imdb };
    let all = || {
        let mut ids: Vec<String> = id_value(&media.ids, "imdb").into_iter().collect();
        ids.extend(["tmdb", "tvdb", "mal", "anidb", "anilist", "kitsu"].iter().filter_map(|n| prefixed_id(media, n)));
        ids.extend(simkl_id_value(&media.ids).map(|v| format!("simkl:{v}")));
        ids
    };
    let ids: Vec<String> = match preference {
        SimklAnimeIdPreference::Imdb => all(),
        SimklAnimeIdPreference::Mal => ["mal", "kitsu", "anidb"].iter().filter_map(|n| prefixed_id(media, n)).collect(),
        SimklAnimeIdPreference::Kitsu => ["kitsu", "mal", "anidb"].iter().filter_map(|n| prefixed_id(media, n)).collect(),
        SimklAnimeIdPreference::Tvdb => prefixed_id(media, "tvdb").into_iter().chain(all()).collect(),
    };
    let mut seen = HashSet::new();
    ids.into_iter().filter(|id| seen.insert(id.clone())).collect()
}

pub fn simkl_poster_url(path: Option<&str>) -> Option<String> {
    let normalized = path?.trim().trim_matches('/');
    (!normalized.trim().is_empty())
        .then(|| format!("https://wsrv.nl/?url=https://simkl.in/posters/{normalized}_m.webp&q=90"))
}

pub fn resolved_poster_url(entry: &SimklLibraryEntry) -> Option<String> {
    simkl_poster_url(entry.media().and_then(|m| m.poster.as_deref()))
        .or_else(|| entry.local_poster_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}

pub fn build_simkl_source_url(media_type: SimklMediaType, media: &SimklMedia) -> Option<String> {
    let id = simkl_id_value(&media.ids)?.parse::<i64>().ok().filter(|id| *id > 0)?;
    let category = match media_type {
        SimklMediaType::Movies => "movies",
        SimklMediaType::Shows => "tv",
        SimklMediaType::Anime => "anime",
    };
    let slug = id_value(&media.ids, "slug")
        .map(|v| v.trim().trim_matches('/').to_string())
        .filter(|v| !v.trim().is_empty() && v.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)));
    Some(match slug {
        Some(slug) => format!("https://simkl.com/{category}/{id}/{slug}"),
        None => format!("https://simkl.com/{category}/{id}"),
    })
}

static SIMKL_UTC_PATTERN: Lazy<Option<Regex>> = Lazy::new(|| {
    Regex::new(r"(?i)^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]{1,9}))?Z$").ok()
});

pub fn parse_simkl_utc_epoch_ms(value: Option<&str>) -> Option<i64> {
    let captures = SIMKL_UTC_PATTERN.as_ref()?.captures(value?.trim())?;
    let number = |i: usize| captures.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let (year, month, day) = (number(1)?, number(2)?, number(3)?);
    let (hour, minute, second) = (number(4)?, number(5)?, number(6)?);
    let millis = captures
        .get(7)
        .and_then(|m| format!("{:0<3}", m.as_str())[..3].parse::<u32>().ok())
        .unwrap_or(0);
    if year < 1970 {
        return None;
    }
    let time = chrono::NaiveDate::from_ymd_opt(year as i32, month, day)?.and_hms_milli_opt(hour, minute, second, millis)?;
    Some(time.and_utc().timestamp_millis())
}

pub fn to_watch_progress_entry(
    session: &SimklPlaybackSession,
    library_entries: &[SimklLibraryEntry],
    preference: SimklAnimeIdPreference,
) -> Option<WatchProgressEntry> {
    let media = session.media()?;
    let parent_id = canonical_content_id_with(media, preference)?;
    let media_type = session.media_type();
    let is_anime_movie = media_type == SimklMediaType::Anime
        && (session.r#type.as_deref() == Some("movie")
            || library_entries.iter().any(|entry| {
                entry.media_type == SimklMediaType::Anime
                    && entry.anime_type.as_deref() == Some("movie")
                    && entry.media().is_some_and(|m| {
                        shares_identity_with(&to_tracking_external_ids(m), &to_tracking_external_ids(media))
                    })
            }));
    let is_movie = media_type == SimklMediaType::Movies
        || (media_type == SimklMediaType::Anime && session.episode.is_none())
        || is_anime_movie;
    let episode = session.episode.as_ref();
    let season = episode.and_then(|e| e.tvdb_season.or(e.season));
    let episode_number = episode.and_then(|e| e.tvdb_number.or(e.number));
    if !is_movie && episode_number.is_none() {
        return None;
    }
    let video_id = if is_movie {
        parent_id.clone()
    } else {
        build_playback_video_id(&parent_id, season, episode_number, None)
    };
    let progress = session.progress.clamp(0.0, 100.0);
    // A series reports the runtime of the show, not of the episode, so scaling the percentage by it
    // invents a timecode. Without a duration the player scales by the one it really has.
    let duration_ms = if is_movie { media.runtime.filter(|r| *r > 0).map_or(0, |r| i64::from(r) * 60_000) } else { 0 };
    let position_ms = if duration_ms > 0 { (duration_ms as f64 * progress / 100.0) as i64 } else { 0 };
    let updated_at = parse_simkl_utc_epoch_ms(session.paused_at.as_deref())
        .or_else(|| parse_simkl_utc_epoch_ms(session.watched_at.as_deref()))
        .unwrap_or(0);
    let content_type = if is_movie { "movie" } else { "series" };
    let progress_key = session.id.map(|id| format!("simkl-playback:{id}")).unwrap_or_else(|| {
        format!("simkl-playback:{parent_id}:{}:{}", season.unwrap_or(-1), episode_number.unwrap_or(-1))
    });
    Some(WatchProgressEntry {
        content_type: content_type.to_string(),
        parent_meta_id: parent_id.clone(),
        parent_meta_type: content_type.to_string(),
        video_id,
        title: filled(&media.title).unwrap_or_else(|| parent_id.clone()),
        logo: None,
        poster: simkl_poster_url(media.poster.as_deref()),
        background: None,
        season_number: season,
        episode_number,
        episode_title: episode.and_then(|e| e.title.clone()),
        episode_thumbnail: None,
        last_position_ms: position_ms,
        duration_ms,
        last_updated_epoch_ms: updated_at,
        provider_name: None,
        provider_addon_id: None,
        last_stream_title: None,
        last_stream_subtitle: None,
        pause_description: None,
        last_source_url: None,
        is_completed: progress >= SIMKL_WATCHED_THRESHOLD_PERCENT,
        progress_percent: Some(progress as f32),
        source: WATCH_PROGRESS_SOURCE_SIMKL_PLAYBACK.to_string(),
        tracking_provider_id: Some("simkl".to_string()),
        tracking_provider_item_id: simkl_tracking_provider_item_id(media),
        tracking_source_url: build_simkl_source_url(media_type, media),
        progress_key: Some(progress_key),
        excluded_next_up_seasons: BTreeSet::new(),
    })
}

pub fn simkl_tracking_provider_item_id(media: &SimklMedia) -> Option<String> {
    simkl_id_value(&media.ids)?.parse::<i64>().ok().filter(|id| *id > 0).map(|id| format!("simkl:{id}"))
}

pub fn matches_content_id(entry: &SimklLibraryEntry, content_id: &str, preference: SimklAnimeIdPreference) -> bool {
    let Some(media) = entry.media() else { return false };
    if canonical_content_id_with(media, preference).is_some_and(|c| c.to_lowercase() == content_id.to_lowercase()) {
        return true;
    }
    shares_identity_with(&parse_tracking_external_ids(Some(content_id)), &to_tracking_external_ids(media))
}

fn shares_identity_with(a: &TrackingExternalIds, b: &TrackingExternalIds) -> bool {
    let text = |x: &Option<String>, y: &Option<String>| {
        x.as_ref().filter(|v| !v.trim().is_empty()).is_some_and(|v| y.as_ref().is_some_and(|w| v.to_lowercase() == w.to_lowercase()))
    };
    let number = |x: Option<i64>, y: Option<i64>| x.is_some() && x == y;
    number(a.simkl, b.simkl)
        || text(&a.imdb, &b.imdb)
        || number(a.tmdb, b.tmdb)
        || text(&a.tvdb, &b.tvdb)
        || number(a.mal, b.mal)
        || number(a.anidb, b.anidb)
        || number(a.anilist, b.anilist)
        || number(a.kitsu, b.kitsu)
}

/// For anime with per-season MAL/Kitsu/AniDB/AniList video IDs ("mal:42203:7"), use that ID and the
/// absolute episode number with no season, which is how Simkl numbers anime.
pub fn resolve_anime_episode_for_simkl(reference: &TrackingMediaReference) -> TrackingMediaReference {
    if reference.kind != TrackingMediaKind::Anime {
        return reference.clone();
    }
    let video_id = reference.catalog.as_ref().and_then(|c| c.video_id.as_deref());
    let flat = |number: i32| TrackingEpisode {
        season: None,
        number,
        title: None,
        tmdb_id: None,
        tvdb_id: None,
        uses_tvdb_season_mapping: false,
    };
    if reference.episode.is_none() && video_id.and_then(parse_simkl_anime_video_id).and_then(|p| p.2).is_none() {
        return TrackingMediaReference { episode: Some(flat(1)), ..reference.clone() };
    }
    let Some((prefix, id, Some(number))) = video_id.and_then(parse_simkl_anime_video_id) else {
        return strip_anime_ids_if_seasoned(reference);
    };
    // Only the anime-specific ID: other IDs (shared anidb/anilist from the parent) could match a wrong entry.
    TrackingMediaReference {
        ids: parse_tracking_external_ids(Some(&format!("{prefix}:{id}"))),
        episode: Some(match &reference.episode {
            Some(episode) => TrackingEpisode { season: None, number, ..episode.clone() },
            None => flat(number),
        }),
        ..reference.clone()
    }
}

/// With TVDB-style season coordinates the parent IMDB/TMDB is the right identifier.
fn strip_anime_ids_if_seasoned(reference: &TrackingMediaReference) -> TrackingMediaReference {
    let ids = &reference.ids;
    if !reference.episode.as_ref().and_then(|e| e.season).is_some_and(|s| s > 0)
        || (ids.mal.is_none() && ids.kitsu.is_none() && ids.anidb.is_none() && ids.anilist.is_none() && ids.simkl.is_none())
    {
        return reference.clone();
    }
    TrackingMediaReference {
        ids: TrackingExternalIds { mal: None, kitsu: None, anidb: None, anilist: None, simkl: None, ..ids.clone() },
        ..reference.clone()
    }
}

/// "mal:123" -> the matching entry's canonical ID.
pub fn resolve_canonical_content_id(snapshot: &SimklSyncSnapshot, content_id: &str, preference: SimklAnimeIdPreference) -> Option<String> {
    snapshot
        .entries
        .iter()
        .find(|e| matches_content_id(e, content_id, preference))
        .and_then(|e| e.media())
        .and_then(|m| canonical_content_id_with(m, preference))
}

pub fn is_watched_by_anime_video_id(snapshot: &SimklSyncSnapshot, video_id: &str, episode: i32) -> bool {
    let Some((prefix, id, episode_number)) = parse_simkl_anime_video_id(video_id) else { return false };
    let parsed = parse_tracking_external_ids(Some(&format!("{prefix}:{id}")));
    let Some(entry) = snapshot.entries.iter().find(|e| {
        e.media_type == SimklMediaType::Anime && e.media().is_some_and(|m| shares_identity_with(&to_tracking_external_ids(m), &parsed))
    }) else {
        return false;
    };
    let target = episode_number.unwrap_or(episode);
    entry.seasons.iter().flat_map(|s| &s.episodes).any(|e| e.number == Some(target) && e.watched_at.is_some())
}

/// (prefix, id, episode number)
fn parse_simkl_anime_video_id(video_id: &str) -> Option<(String, i64, Option<i32>)> {
    let mut parts = video_id.trim().split(':');
    let prefix = parts.next()?.to_lowercase();
    if !["mal", "anidb", "anilist", "kitsu"].contains(&prefix.as_str()) {
        return None;
    }
    let id = parts.next()?.parse::<i64>().ok()?;
    let episode = parts.next().and_then(|p| p.parse::<i32>().ok());
    Some((prefix, id, episode))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimklLibraryProjection {
    pub items: Vec<LibraryItem>,
    pub sections: Vec<LibrarySection>,
}

fn distinct_newest_first(items: impl Iterator<Item = LibraryItem>) -> Vec<LibraryItem> {
    let mut seen = HashSet::new();
    let mut out: Vec<LibraryItem> = items.filter(|i| seen.insert(format!("{}:{}", i.r#type, i.id))).collect();
    out.sort_by_key(|i| std::cmp::Reverse(i.saved_at_epoch_ms));
    out
}

pub fn to_simkl_library_projection(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> SimklLibraryProjection {
    let sections: Vec<LibrarySection> = simkl_library_status_definitions()
        .into_iter()
        .filter_map(|definition| {
            let items = distinct_newest_first(
                snapshot
                    .entries
                    .iter()
                    .filter(|e| e.status == Some(definition.status))
                    .filter_map(|e| to_library_item(e, &definition.key, snapshot.last_synced_at_epoch_ms, preference)),
            );
            (!items.is_empty()).then(|| LibrarySection { r#type: definition.key, display_title: definition.title, items })
        })
        .collect();
    SimklLibraryProjection { items: distinct_newest_first(sections.iter().flat_map(|s| s.items.iter().cloned())), sections }
}

pub fn simkl_library_status_definition_for_key(key: &str) -> Option<SimklLibraryStatusDefinition> {
    simkl_library_status_definitions().into_iter().find(|d| d.key == key)
}

pub fn simkl_library_status_definition_for_status(
    status: crate::tracking::tracking_writes::TrackingListStatus,
) -> Option<SimklLibraryStatusDefinition> {
    simkl_library_status_definitions().into_iter().find(|d| d.tracking_status == status)
}

fn to_library_item(
    entry: &SimklLibraryEntry,
    list_key: &str,
    last_synced_at_epoch_ms: Option<i64>,
    preference: SimklAnimeIdPreference,
) -> Option<LibraryItem> {
    let media = entry.media()?;
    let content_id = canonical_content_id_with(media, preference)?;
    let simkl_id = simkl_id_value(&media.ids).and_then(|v| v.parse::<i64>().ok());
    Some(LibraryItem {
        id: content_id.clone(),
        r#type: if entry.is_movie_entry() { "movie" } else { "series" }.to_string(),
        name: filled(&media.title).unwrap_or(content_id),
        poster: resolved_poster_url(entry),
        banner: None,
        logo: None,
        description: None,
        release_info: media.year.map(|y| y.to_string()),
        imdb_rating: None,
        genres: Vec::new(),
        poster_shape: PosterShape::Poster,
        addon_base_url: None,
        list_keys: BTreeSet::from([list_key.to_string()]),
        list_ranks: BTreeMap::new(),
        imdb_id: id_value(&media.ids, "imdb"),
        tmdb_id: id_value(&media.ids, "tmdb").and_then(|v| v.parse().ok()),
        trakt_id: None,
        media_category: (entry.media_type == SimklMediaType::Anime).then(|| "anime".to_string()),
        raw_poster_url: None,
        landscape_poster: None,
        tracking_provider_id: Some("simkl".to_string()),
        tracking_provider_item_id: simkl_id.map(|id| format!("simkl:{id}")),
        tracking_source_url: build_simkl_source_url(entry.media_type, media),
        saved_at_epoch_ms: parse_simkl_utc_epoch_ms(entry.added_to_watchlist_at.as_deref())
            .or_else(|| parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref()))
            .or(last_synced_at_epoch_ms)
            .unwrap_or(0),
    })
}
