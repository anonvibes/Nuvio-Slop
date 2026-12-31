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

/// Kotlin `equals(ignoreCase = true)` compares letter by letter, so "ı" and "İ" both equal "i".
pub(crate) fn fold_ignore_case(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            let upper = match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => c,
            };
            upper.to_lowercase().next().unwrap_or(upper)
        })
        .collect()
}

pub fn matches_content_id(entry: &SimklLibraryEntry, content_id: &str, preference: SimklAnimeIdPreference) -> bool {
    let Some(media) = entry.media() else { return false };
    if canonical_content_id_with(media, preference).is_some_and(|c| fold_ignore_case(&c) == fold_ignore_case(content_id)) {
        return true;
    }
    shares_identity_with(&parse_tracking_external_ids(Some(content_id)), &to_tracking_external_ids(media))
}

fn shares_identity_with(a: &TrackingExternalIds, b: &TrackingExternalIds) -> bool {
    let text = |x: &Option<String>, y: &Option<String>| {
        x.as_ref().filter(|v| !v.trim().is_empty()).is_some_and(|v| y.as_ref().is_some_and(|w| fold_ignore_case(v) == fold_ignore_case(w)))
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

/// SimklProjectionsTest.kt.
#[cfg(test)]
mod projection_tests {
    use super::*;
    use crate::tracking::simkl::simkl_library_adapter::{membership_removal_confirmation, SimklTrackingLibraryProvider};
    use crate::tracking::tracking_library_membership::TrackingMembershipRemovalImpact;
    use crate::tracking::tracking_reads::TrackingLibraryProvider;
    use serde_json::json;

    fn preference() -> SimklAnimeIdPreference {
        SimklAnimeIdPreference::from_storage(None)
    }

    fn media(id: i64, imdb: &str, mal: Option<i64>, runtime: Option<i32>, slug: Option<&str>) -> SimklMedia {
        let mut ids = serde_json::Map::new();
        ids.insert("simkl".to_string(), json!(id));
        ids.insert("imdb".to_string(), json!(imdb));
        if let Some(mal) = mal {
            ids.insert("mal".to_string(), json!(mal));
        }
        if let Some(slug) = slug {
            ids.insert("slug".to_string(), json!(slug));
        }
        SimklMedia {
            title: Some(format!("Title {id}")),
            poster: Some("12/poster".to_string()),
            year: Some(2020),
            runtime,
            ids,
        }
    }

    fn entry(media_type: SimklMediaType, status: SimklListStatus, id: i64, imdb: &str) -> SimklLibraryEntry {
        let media = media(id, imdb, None, None, None);
        let movie = media_type == SimklMediaType::Movies;
        SimklLibraryEntry {
            media_type,
            status: Some(status),
            movie: movie.then(|| media.clone()),
            show: (!movie).then_some(media),
            ..Default::default()
        }
    }

    fn season(episodes: Vec<SimklEpisode>) -> Vec<SimklSeason> {
        vec![SimklSeason { number: Some(1), episodes }]
    }

    fn episode(number: i32, watched_at: Option<&str>) -> SimklEpisode {
        SimklEpisode { number: Some(number), watched_at: watched_at.map(str::to_string), tvdb: None }
    }

    fn snapshot(entries: Vec<SimklLibraryEntry>) -> SimklSyncSnapshot {
        SimklSyncSnapshot { entries, ..Default::default() }
    }

    fn definition(status: SimklListStatus) -> SimklLibraryStatusDefinition {
        simkl_library_status_definitions().into_iter().find(|d| d.status == status).expect("definition")
    }

    fn keys(key: String) -> BTreeSet<String> {
        BTreeSet::from([key])
    }

    #[test]
    fn library_presentation_uses_status_names_without_a_provider_prefix() {
        let titles: Vec<String> = simkl_library_status_definitions().into_iter().map(|d| d.title).collect();
        assert_eq!(titles, ["Watching", "Plan to Watch", "On Hold", "Completed", "Dropped"]);
    }

    #[test]
    fn library_projection_exposes_every_populated_status_with_attribution() {
        let mut plan = entry(SimklMediaType::Movies, SimklListStatus::PlanToWatch, 53536, "tt0181852");
        plan.movie = Some(media(53536, "tt0181852", None, None, Some("terminator-3-rise-of-the-machines")));
        plan.added_to_watchlist_at = Some("2023-11-14T22:13:20Z".to_string());
        let completed = entry(SimklMediaType::Movies, SimklListStatus::Completed, 53434, "tt0068646");
        let watching = entry(SimklMediaType::Shows, SimklListStatus::Watching, 2090, "tt1520211");

        let projection = to_simkl_library_projection(&snapshot(vec![plan, completed, watching]), preference());
        let watching_definition = definition(SimklListStatus::Watching);
        let plan_definition = definition(SimklListStatus::PlanToWatch);
        let completed_definition = definition(SimklListStatus::Completed);

        let sections: Vec<String> = projection.sections.iter().map(|s| s.r#type.clone()).collect();
        assert_eq!(
            sections,
            vec![watching_definition.key.clone(), plan_definition.key.clone(), completed_definition.key.clone()]
        );
        assert_eq!(projection.items.len(), 3);
        let find = |id: &str| projection.items.iter().find(|i| i.id == id).expect("item");
        let item = find("tt0181852");
        assert_eq!(item.list_keys, keys(plan_definition.key.clone()));
        assert_eq!(item.tracking_provider_id.as_deref(), Some("simkl"));
        assert_eq!(item.tracking_provider_item_id.as_deref(), Some("simkl:53536"));
        assert_eq!(
            item.tracking_source_url.as_deref(),
            Some("https://simkl.com/movies/53536/terminator-3-rise-of-the-machines")
        );
        let poster = item.poster.clone().unwrap_or_default();
        assert!(poster.contains("simkl.in/posters/12/poster_m.webp"), "{poster}");
        assert!(!poster.contains("_w.webp"), "{poster}");
        assert_eq!(item.saved_at_epoch_ms, 1_700_000_000_000);
        assert_eq!(find("tt0068646").list_keys, keys(completed_definition.key.clone()));
        assert_eq!(find("tt1520211").list_keys, keys(watching_definition.key.clone()));
        assert!(watching_definition.is_membership_destination);
        assert!(plan_definition.is_membership_destination);
        assert!(!completed_definition.is_membership_destination);
    }

    #[test]
    fn watched_projection_includes_movie_events_rich_episodes_and_completed_series_marker() {
        let mut movie = entry(SimklMediaType::Movies, SimklListStatus::Completed, 53536, "tt0181852");
        movie.last_watched_at = Some("2023-11-14T22:13:20Z".to_string());
        let mut rich_show = entry(SimklMediaType::Shows, SimklListStatus::Watching, 2090, "tt1520211");
        rich_show.seasons = season(vec![episode(1, Some("2023-11-14T23:13:20Z")), episode(2, None)]);
        let mut summary_only = entry(SimklMediaType::Anime, SimklListStatus::Completed, 39687, "tt2560140");
        summary_only.last_watched_at = Some("2023-11-15T00:13:20Z".to_string());

        let projection = to_simkl_watched_projection(&snapshot(vec![movie, rich_show, summary_only]), preference());

        assert_eq!(projection.items.len(), 3);
        let movies: Vec<&WatchedItem> = projection.items.iter().filter(|i| i.r#type == "movie").collect();
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].tracking_provider_id.as_deref(), Some("simkl"));
        assert_eq!(movies[0].tracking_provider_item_id.as_deref(), Some("simkl:53536"));
        assert_eq!(movies[0].tracking_source_url.as_deref(), Some("https://simkl.com/movies/53536"));
        let first = projection.items.iter().find(|i| i.season == Some(1) && i.episode == Some(1)).expect("episode");
        assert_eq!(first.id, "tt1520211");
        assert!(!projection.items.iter().any(|i| i.episode == Some(2)));
        assert!(projection.items.iter().any(|i| i.id == "tt2560140" && i.season.is_none()));
        assert!(projection.fully_watched_series_keys.iter().any(|k| k.contains("tt2560140")));
    }

    #[test]
    fn summary_counters_do_not_fabricate_exact_episode_markers() {
        let mut summary = entry(SimklMediaType::Shows, SimklListStatus::Watching, 2090, "tt1520211");
        summary.last_watched_at = Some("2023-11-14T23:13:20Z".to_string());
        summary.watched_episodes_count = 3;
        let projection = to_simkl_watched_projection(&snapshot(vec![summary]), preference());
        assert!(projection.items.is_empty());
        assert!(projection.fully_watched_series_keys.is_empty());
    }

    #[test]
    fn anime_watched_projection_prefers_mapped_tvdb_coordinates() {
        let mut anime = entry(SimklMediaType::Anime, SimklListStatus::Watching, 439744, "tt2560140");
        anime.seasons = season(vec![SimklEpisode {
            number: Some(4),
            watched_at: Some("2023-11-14T23:13:20Z".to_string()),
            tvdb: Some(SimklEpisodeMapping { season: Some(2), episode: Some(4) }),
        }]);
        let items = to_simkl_watched_projection(&snapshot(vec![anime]), preference()).items;
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].season, items[0].episode), (Some(2), Some(4)));
    }

    #[test]
    fn playback_projection_preserves_simkl_session_identity_and_percentage() {
        let session = SimklPlaybackSession {
            id: Some(12345),
            progress: 42.2,
            paused_at: Some("2024-04-30T22:13:00.250Z".to_string()),
            r#type: Some("episode".to_string()),
            episode: Some(SimklPlaybackEpisode {
                season: Some(1),
                number: Some(3),
                title: Some("Chapter Three".to_string()),
                ..Default::default()
            }),
            show: Some(media(39687, "tt4574334", None, Some(50), None)),
            ..Default::default()
        };
        let playback = SimklSyncSnapshot { playback: vec![session], ..Default::default() };
        let entries = to_simkl_progress_entries(&playback, preference());
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.parent_meta_id, "tt4574334");
        assert_eq!((entry.season_number, entry.episode_number), (Some(1), Some(3)));
        assert_eq!(entry.progress_percent, Some(42.2));
        // No duration is invented from the show runtime, so the resume goes through the percentage.
        assert_eq!(entry.duration_ms, 0);
        assert_eq!(entry.last_position_ms, 0);
        assert!((entry.progress_fraction() - 0.422).abs() < 0.0005);
        assert_eq!(entry.progress_key.as_deref(), Some("simkl-playback:12345"));
        assert_eq!(entry.source, WATCH_PROGRESS_SOURCE_SIMKL_PLAYBACK);
        assert_eq!(entry.tracking_provider_id.as_deref(), Some("simkl"));
        assert_eq!(entry.tracking_provider_item_id.as_deref(), Some("simkl:39687"));
        assert_eq!(entry.tracking_source_url.as_deref(), Some("https://simkl.com/tv/39687"));
        assert!(entry.poster.clone().unwrap_or_default().contains("simkl.in/posters/12/poster_m.webp"));
        assert!(!entry.is_completed);
        assert_eq!(entry.last_updated_epoch_ms, 1_714_515_180_250);
    }

    #[test]
    fn media_reference_retains_anime_catalog_and_all_accepted_ids() {
        let mut anime = entry(SimklMediaType::Anime, SimklListStatus::Watching, 39687, "tt2560140");
        anime.show = Some(media(39687, "tt2560140", Some(16498), None, None));
        let reference = media_reference(
            &snapshot(vec![anime]),
            "tt2560140",
            "series",
            MediaReferenceFields {
                season: Some(2),
                episode: Some(4),
                poster_url: Some("https://catalog.example/anime.webp"),
                ..Default::default()
            },
            preference(),
        );
        assert!(reference.kind == TrackingMediaKind::Anime);
        assert_eq!(reference.ids.simkl, Some(39687));
        assert_eq!(reference.ids.mal, Some(16498));
        let episode = reference.episode.expect("episode");
        assert_eq!((episode.season, episode.number), (Some(2), 4));
        assert_eq!(reference.poster_url.as_deref(), Some("https://catalog.example/anime.webp"));
    }

    #[test]
    fn clean_plan_to_watch_removal_needs_no_destructive_confirmation() {
        let plan = entry(SimklMediaType::Movies, SimklListStatus::PlanToWatch, 53536, "tt0181852");
        assert!(membership_removal_confirmation(&snapshot(vec![plan]), "tt0181852", preference()).is_none());
    }

    #[test]
    fn watched_or_rated_simkl_removal_requires_destructive_confirmation() {
        let mut watched_plan = entry(SimklMediaType::Movies, SimklListStatus::PlanToWatch, 53536, "tt0181852");
        watched_plan.last_watched_at = Some("2023-11-14T22:13:20Z".to_string());
        let mut rated_plan = entry(SimklMediaType::Movies, SimklListStatus::PlanToWatch, 53434, "tt0068646");
        rated_plan.user_rating = Some(9);
        let mut episode_plan = entry(SimklMediaType::Shows, SimklListStatus::PlanToWatch, 2090, "tt1520211");
        episode_plan.seasons = season(vec![episode(1, Some("2023-11-14T22:13:20Z"))]);
        let library = snapshot(vec![watched_plan, rated_plan, episode_plan]);

        let confirmation = membership_removal_confirmation(&library, "tt0181852", preference()).expect("watched");
        assert!(membership_removal_confirmation(&library, "tt0068646", preference()).is_some());
        assert!(membership_removal_confirmation(&library, "tt1520211", preference()).is_some());
        assert_eq!(
            confirmation.impacts,
            std::collections::HashSet::from([
                TrackingMembershipRemovalImpact::WatchedHistory,
                TrackingMembershipRemovalImpact::Rating,
            ])
        );
    }

    #[test]
    fn simkl_default_membership_toggles_only_its_mutually_exclusive_status() {
        let plan = definition(SimklListStatus::PlanToWatch).key;
        let watching = definition(SimklListStatus::Watching).key;
        let empty: BTreeMap<String, bool> =
            simkl_library_status_definitions().into_iter().map(|d| (d.key, false)).collect();
        let provider = SimklTrackingLibraryProvider::new(crate::core::Core::for_tests(None));

        let added = provider.toggled_default_membership(&empty);
        let mut already = empty.clone();
        already.insert(watching, true);
        let removed = provider.toggled_default_membership(&already);

        assert_eq!(added.get(&plan), Some(&true));
        assert!(added.iter().filter(|(key, _)| **key != plan).all(|(_, on)| !*on));
        assert!(removed.values().all(|on| !*on));
    }

    #[test]
    fn timestamp_parser_accepts_utc_fractions_and_rejects_invalid_calendar_values() {
        assert_eq!(parse_simkl_utc_epoch_ms(Some("1970-01-01T00:00:00Z")), Some(0));
        assert_eq!(parse_simkl_utc_epoch_ms(Some("2000-02-29T00:00:00.123Z")), Some(951_782_400_123));
        assert_eq!(parse_simkl_utc_epoch_ms(Some("2023-02-29T00:00:00Z")), None);
        assert_eq!(parse_simkl_utc_epoch_ms(Some("2024-01-01T00:00:00+01:00")), None);
    }
}

/// SimklAnimeWatchedResolutionTest.kt.
#[cfg(test)]
mod anime_resolution_tests {
    use super::*;
    use serde_json::json;

    fn preference() -> SimklAnimeIdPreference {
        SimklAnimeIdPreference::from_storage(None)
    }

    fn episode(number: i32, watched_at: Option<&str>, season: i32, mapped: i32) -> SimklEpisode {
        SimklEpisode {
            number: Some(number),
            watched_at: watched_at.map(str::to_string),
            tvdb: Some(SimklEpisodeMapping { season: Some(season), episode: Some(mapped) }),
        }
    }

    fn season(episodes: Vec<SimklEpisode>) -> Vec<SimklSeason> {
        vec![SimklSeason { number: Some(1), episodes }]
    }

    fn anime_entry(simkl: i64, imdb: &str, mal: Option<i64>, kitsu: Option<i64>, seasons: Vec<SimklSeason>) -> SimklLibraryEntry {
        let mut ids = serde_json::Map::new();
        ids.insert("simkl".to_string(), json!(simkl));
        ids.insert("imdb".to_string(), json!(imdb));
        if let Some(mal) = mal {
            ids.insert("mal".to_string(), json!(mal));
        }
        if let Some(kitsu) = kitsu {
            ids.insert("kitsu".to_string(), json!(kitsu));
        }
        SimklLibraryEntry {
            media_type: SimklMediaType::Anime,
            status: Some(SimklListStatus::Watching),
            last_watched_at: Some("2023-12-01T20:00:00Z".to_string()),
            seasons,
            show: Some(SimklMedia {
                title: Some(format!("Anime {simkl}")),
                poster: Some(format!("poster/{simkl}")),
                year: Some(2020),
                runtime: None,
                ids,
            }),
            ..Default::default()
        }
    }

    fn snapshot(entries: Vec<SimklLibraryEntry>) -> SimklSyncSnapshot {
        SimklSyncSnapshot { entries, ..Default::default() }
    }

    /// mal:123 is TVDB season 1 (episodes 1-3 watched), mal:4372 is season 2 (1-2 watched).
    fn multi_season() -> SimklSyncSnapshot {
        let first = season(vec![
            episode(1, Some("2023-11-14T23:00:00Z"), 1, 1),
            episode(2, Some("2023-11-14T23:10:00Z"), 1, 2),
            episode(3, Some("2023-11-14T23:20:00Z"), 1, 3),
        ]);
        let second = season(vec![
            episode(1, Some("2023-12-01T20:00:00Z"), 2, 1),
            episode(2, Some("2023-12-01T20:30:00Z"), 2, 2),
        ]);
        snapshot(vec![
            anime_entry(39687, "tt2560140", Some(123), None, first),
            anime_entry(39688, "tt2560140", Some(4372), None, second),
        ])
    }

    /// One TVDB season spread across mal:11757 (episodes 1-14) and mal:11759 (15-19 watched).
    fn split_season() -> SimklSyncSnapshot {
        let first = (1..=14)
            .map(|n| episode(n, Some(&format!("2023-11-14T23:{n:02}:00Z")), 1, n))
            .collect();
        let second = (1..=11)
            .map(|n| {
                let at = format!("2023-11-15T{n:02}:00:00Z");
                episode(n, (n <= 5).then_some(at.as_str()), 1, 14 + n)
            })
            .collect();
        snapshot(vec![
            anime_entry(50001, "tt2250192", Some(11757), None, season(first)),
            anime_entry(50002, "tt2250192", Some(11759), None, season(second)),
        ])
    }

    fn items(snapshot: &SimklSyncSnapshot) -> Vec<WatchedItem> {
        to_simkl_watched_projection(snapshot, preference()).items
    }

    fn has(items: &[WatchedItem], id: &str, season: i32, episode: i32) -> bool {
        items.iter().any(|i| i.id == id && i.season == Some(season) && i.episode == Some(episode))
    }

    fn canonical(snapshot: &SimklSyncSnapshot, content_id: &str) -> Option<String> {
        resolve_canonical_content_id(snapshot, content_id, preference())
    }

    fn matches(snapshot: &SimklSyncSnapshot, content_id: &str) -> bool {
        snapshot.entries.iter().any(|e| matches_content_id(e, content_id, preference()))
    }

    fn key(id: &str, season: Option<i32>, episode: Option<i32>) -> String {
        watched_item_key("series", id, season, episode)
    }

    #[test]
    fn multiple_mal_entries_with_same_imdb_produce_watched_items_for_all_seasons() {
        let items = items(&multi_season());
        let count = |season: i32| items.iter().filter(|i| i.id == "tt2560140" && i.season == Some(season)).count();
        assert_eq!(count(1), 3);
        assert_eq!(count(2), 2);
        assert!(has(&items, "tt2560140", 1, 1));
        assert!(has(&items, "tt2560140", 1, 3));
        assert!(has(&items, "tt2560140", 2, 1));
        assert!(has(&items, "tt2560140", 2, 2));
    }

    #[test]
    fn mal_content_id_resolves_to_matching_entry() {
        let snapshot = multi_season();
        let entry = snapshot.entries.iter().find(|e| matches_content_id(e, "mal:123", preference())).expect("entry");
        let id = canonical_content_id_with(entry.media().expect("media"), preference());
        assert_eq!(id.as_deref(), Some("tt2560140"));
    }

    #[test]
    fn resolve_canonical_content_id_maps_mal_id_to_imdb_canonical() {
        let snapshot = multi_season();
        assert_eq!(canonical(&snapshot, "mal:123").as_deref(), Some("tt2560140"));
        assert_eq!(canonical(&snapshot, "mal:4372").as_deref(), Some("tt2560140"));
    }

    #[test]
    fn anime_watched_items_are_only_emitted_under_canonical_id_not_duplicated() {
        let items = items(&multi_season());
        assert!(items.iter().all(|i| i.id == "tt2560140"));
        assert!(!items.iter().any(|i| i.id == "mal:123"));
        assert!(!items.iter().any(|i| i.id == "mal:4372"));
    }

    #[test]
    fn anime_alternate_watched_keys_produces_keys_for_alternate_ids() {
        let keys = anime_alternate_watched_keys(&multi_season(), preference());
        for episode in 1..=3 {
            assert!(keys.contains(&key("mal:123", Some(1), Some(episode))));
        }
        assert!(keys.contains(&key("mal:4372", Some(2), Some(1))));
        assert!(keys.contains(&key("mal:4372", Some(2), Some(2))));
        assert!(keys.contains(&key("simkl:39687", Some(1), Some(1))));
        assert!(keys.contains(&key("simkl:39688", Some(2), Some(1))));
    }

    #[test]
    fn non_anime_show_entries_do_not_produce_alternate_watched_keys() {
        let show = SimklLibraryEntry {
            media_type: SimklMediaType::Shows,
            status: Some(SimklListStatus::Watching),
            last_watched_at: Some("2023-11-14T23:00:00Z".to_string()),
            seasons: season(vec![episode(1, Some("2023-11-14T23:00:00Z"), 1, 1)]),
            show: Some(SimklMedia {
                title: Some("Regular Show".to_string()),
                year: Some(2020),
                ids: json!({ "simkl": 99999, "imdb": "tt9999999", "mal": 88888 }).as_object().cloned().expect("ids"),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(anime_alternate_watched_keys(&snapshot(vec![show]), preference()).is_empty());
    }

    #[test]
    fn franchise_parent_not_in_snapshot_cannot_be_resolved() {
        assert_eq!(canonical(&multi_season(), "mal:42423"), None);
    }

    #[test]
    fn anime_video_id_resolves_watched_episode() {
        let snapshot = multi_season();
        assert!(is_watched_by_anime_video_id(&snapshot, "mal:123:3", 3));
        assert!(is_watched_by_anime_video_id(&snapshot, "mal:4372:1", 1));
        assert!(!is_watched_by_anime_video_id(&snapshot, "mal:4372:99", 99));
        assert!(!is_watched_by_anime_video_id(&snapshot, "mal:42423:5", 5));
    }

    #[test]
    fn split_season_entries_produce_watched_items_with_correct_tvdb_mapping() {
        let items = items(&split_season());
        for episode in [1, 14, 15, 19] {
            assert!(has(&items, "tt2250192", 1, episode), "{episode}");
        }
        assert!(!has(&items, "tt2250192", 1, 20));
    }

    #[test]
    fn split_season_resolves_watched_via_anime_video_id() {
        let snapshot = split_season();
        assert!(is_watched_by_anime_video_id(&snapshot, "mal:11757:14", 14));
        assert!(is_watched_by_anime_video_id(&snapshot, "mal:11759:1", 1));
        assert!(!is_watched_by_anime_video_id(&snapshot, "mal:11759:6", 6));
    }

    fn reference(
        kind: TrackingMediaKind,
        ids: TrackingExternalIds,
        season: i32,
        number: i32,
        catalog: Option<(&str, &str)>,
    ) -> TrackingMediaReference {
        serde_json::from_value::<TrackingMediaReference>(json!({
            "kind": serde_json::to_value(kind).expect("kind"),
            "title": "Some Anime",
            "ids": ids,
            "episode": { "season": season, "number": number },
            "catalog": catalog.map(|(content_id, video_id)| {
                json!({ "contentId": content_id, "contentType": "series", "videoId": video_id })
            })
        }))
        .expect("reference")
    }

    #[test]
    fn resolve_anime_episode_overrides_mal_id_and_episode_from_video_id() {
        let ids = TrackingExternalIds {
            imdb: Some("tt2560140".to_string()),
            mal: Some(31240),
            simkl: Some(39687),
            ..Default::default()
        };
        let resolved = resolve_anime_episode_for_simkl(&reference(
            TrackingMediaKind::Anime, ids, 2, 20, Some(("mal:31240", "mal:42203:7")),
        ));
        assert_eq!(resolved.ids.mal, Some(42203));
        assert_eq!(resolved.ids.imdb, None);
        assert_eq!(resolved.ids.simkl, None);
        let episode = resolved.episode.expect("episode");
        assert_eq!((episode.season, episode.number), (None, 7));
    }

    #[test]
    fn resolve_anime_episode_with_kitsu_video_id() {
        let ids = TrackingExternalIds { imdb: Some("tt5311514".to_string()), kitsu: Some(99999), ..Default::default() };
        let resolved = resolve_anime_episode_for_simkl(&reference(
            TrackingMediaKind::Anime, ids, 1, 5, Some(("kitsu:99999", "kitsu:12268:3")),
        ));
        assert_eq!(resolved.ids.kitsu, Some(12268));
        assert_eq!(resolved.ids.imdb, None);
        let episode = resolved.episode.expect("episode");
        assert_eq!((episode.season, episode.number), (None, 3));
    }

    #[test]
    fn resolve_anime_episode_returns_unchanged_for_non_anime() {
        let ids = TrackingExternalIds { imdb: Some("tt1234567".to_string()), ..Default::default() };
        let show = reference(TrackingMediaKind::Show, ids, 2, 5, Some(("tt1234567", "mal:123:5")));
        assert_eq!(resolve_anime_episode_for_simkl(&show), show);
    }

    #[test]
    fn resolve_anime_episode_strips_anime_ids_for_imdb_season_coordinates() {
        let ids = TrackingExternalIds { imdb: Some("tt2560140".to_string()), mal: Some(16498), ..Default::default() };
        let anime = reference(TrackingMediaKind::Anime, ids, 1, 5, Some(("tt2560140", "tt2560140:1:5")));
        let mut expected = anime.clone();
        expected.ids.mal = None;
        assert_eq!(resolve_anime_episode_for_simkl(&anime), expected);
    }

    #[test]
    fn resolve_anime_episode_strips_anime_ids_without_catalog_video_id() {
        let ids = TrackingExternalIds { mal: Some(16498), ..Default::default() };
        let anime = reference(TrackingMediaKind::Anime, ids, 1, 5, None);
        let mut expected = anime.clone();
        expected.ids.mal = None;
        assert_eq!(resolve_anime_episode_for_simkl(&anime), expected);
    }

    fn kitsu_snapshot() -> SimklSyncSnapshot {
        let episodes = season(vec![
            episode(1, Some("2024-01-01T10:00:00Z"), 1, 1),
            episode(2, Some("2024-01-01T10:30:00Z"), 1, 2),
            episode(3, None, 1, 3),
        ]);
        snapshot(vec![anime_entry(60001, "tt5311514", None, Some(12268), episodes)])
    }

    #[test]
    fn kitsu_content_id_resolves_to_canonical_imdb() {
        let snapshot = kitsu_snapshot();
        assert!(matches(&snapshot, "kitsu:12268"));
        assert!(matches(&snapshot, "tt5311514"));
        assert_eq!(canonical(&snapshot, "kitsu:12268").as_deref(), Some("tt5311514"));
    }

    #[test]
    fn kitsu_video_id_resolves_watched_episode() {
        let snapshot = kitsu_snapshot();
        assert!(is_watched_by_anime_video_id(&snapshot, "kitsu:12268:2", 2));
        assert!(!is_watched_by_anime_video_id(&snapshot, "kitsu:12268:3", 3));
    }

    #[test]
    fn kitsu_multi_season_with_same_imdb_merges_correctly() {
        let first = season(vec![
            episode(1, Some("2024-01-01T10:00:00Z"), 1, 1),
            episode(12, Some("2024-01-12T10:00:00Z"), 1, 12),
        ]);
        let second = season(vec![
            episode(1, Some("2024-04-01T10:00:00Z"), 2, 1),
            episode(13, Some("2024-04-13T10:00:00Z"), 2, 13),
        ]);
        let items = items(&snapshot(vec![
            anime_entry(60001, "tt5311514", None, Some(12268), first),
            anime_entry(60002, "tt5311514", None, Some(42422), second),
        ]));
        assert_eq!(items.iter().filter(|i| i.id == "tt5311514").count(), 4);
        for (season, episode) in [(1, 1), (1, 12), (2, 1), (2, 13)] {
            assert!(has(&items, "tt5311514", season, episode), "{season}x{episode}");
        }
    }

    #[test]
    fn completed_anime_entry_marks_fully_watched_series_keys_for_canonical_id() {
        let mut entry = anime_entry(
            39687,
            "tt2560140",
            Some(123),
            None,
            season(vec![episode(1, Some("2023-11-14T23:00:00Z"), 1, 1)]),
        );
        entry.status = Some(SimklListStatus::Completed);
        let library = snapshot(vec![entry]);
        let projection = to_simkl_watched_projection(&library, preference());
        assert!(projection.fully_watched_series_keys.iter().any(|k| k.contains("tt2560140")));
        let keys = anime_alternate_watched_keys(&library, preference());
        assert!(keys.contains(&key("mal:123", None, None)));
        assert!(keys.contains(&key("simkl:39687", None, None)));
    }

    #[test]
    fn library_projection_uses_series_type_for_episodic_anime_entries() {
        let library = snapshot(vec![anime_entry(39687, "tt2560140", Some(16498), None, Vec::new())]);
        let projection = to_simkl_library_projection(&library, preference());
        let found: Vec<&LibraryItem> = projection.items.iter().filter(|i| i.id == "tt2560140").collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].r#type, "series");
    }

    #[test]
    fn library_status_definitions_include_anime_in_supported_content_types() {
        for definition in simkl_library_status_definitions() {
            assert!(
                definition.supported_content_types.iter().any(|t| t == "anime"),
                "{:?}",
                definition.status
            );
        }
    }
}
