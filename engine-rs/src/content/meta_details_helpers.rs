//! MetaDetailsParser.kt, MetaDetailsReleaseStatus.kt, HeroTrailerSelector.kt, RuntimeFormat.kt,
//! SeriesPlaybackResolver.kt, SeriesSeasonSupport.kt, components/RatingSheet.kt.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use anyhow::anyhow;
use regex::Regex;
use serde_json::{Map, Value};

use crate::streams::{StreamBehaviorHints, StreamItem, StreamSubtitle};
use crate::watch::release_date::{is_episode_release_aired, now_epoch_ms, parse_episode_release_epoch_ms};
use crate::watch::watching_domain::{self as domain, WatchingContentRef};
use crate::watch::{WatchProgressEntry, WatchedItem};

use super::json::*;
use super::meta_details_models::*;

pub const CINEMA_ONLY_WINDOW_MS: i64 = 120 * 24 * 60 * 60 * 1000;
pub const SPECIALS_SEASON_NUMBER: i32 = 0;

pub struct MetaDetailsParser;
impl MetaDetailsParser {
    pub fn parse(payload: &str) -> anyhow::Result<MetaDetails> {
        let root: Value = serde_json::from_str(payload)?;
        let root = root.as_object().ok_or_else(|| anyhow!("Expected top-level JSON object in response"))?;
        let meta = extract_meta_object(root).ok_or_else(|| anyhow!("Response did not contain a valid meta object"))?;
        let links = links(meta);
        let videos = videos(meta);
        let required = |name: &str| string(meta, name).ok_or_else(|| anyhow!("Missing required field '{name}'"));
        let hints = object(meta, "behaviorHints");

        Ok(MetaDetails {
            id: required("id")?,
            type_: required("type")?,
            name: required("name")?,
            imdb_id: string(meta, "imdb_id"),
            poster: string(meta, "poster"),
            background: string(meta, "background")
                .or_else(|| string(meta, "landscapePoster").filter(|v| !v.trim().is_empty())),
            logo: string(meta, "logo"),
            description: string(meta, "description"),
            release_info: string(meta, "releaseInfo"),
            last_air_date: string(meta, "lastAirDate"),
            released: string(meta, "released").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
            tmdb_release_window: None,
            status: string(meta, "status"),
            imdb_rating: string(meta, "imdbRating"),
            age_rating: age_rating(meta),
            runtime: string(meta, "runtime"),
            external_ratings: Vec::new(),
            genres: string_list(meta, "genres"),
            director: crew_names(meta, &links, "director", "directors", &["director", "directors"]),
            writer: crew_names(meta, &links, "writer", "writers", &["writer", "writers", "screenplay"]),
            cast: cast(meta, &links),
            production_companies: Vec::new(),
            networks: Vec::new(),
            country: string(meta, "country"),
            awards: string(meta, "awards"),
            language: string(meta, "language"),
            website: string(meta, "website"),
            has_scheduled_videos: hints.and_then(|h| boolean(h, "hasScheduledVideos")) == Some(true),
            default_video_id: hints.and_then(|h| string(h, "defaultVideoId")),
            more_like_this: Vec::new(),
            more_like_this_source: None,
            collection_name: None,
            collection_items: Vec::new(),
            trailers: trailers(meta),
            season_posters: season_posters(meta, &videos),
            links,
            videos,
        })
    }
}

fn extract_meta_object(root: &Map<String, Value>) -> Option<&Map<String, Value>> {
    let data = object(root, "data");
    let looks_like_meta = |o: &Map<String, Value>| {
        string(o, "id").is_some() && string(o, "type").is_some() && string(o, "name").is_some()
    };
    object(root, "meta")
        .or_else(|| data.and_then(|d| object(d, "meta")))
        .or_else(|| data.filter(|d| looks_like_meta(d)))
        .or_else(|| Some(root).filter(|r| looks_like_meta(r)))
}

fn split_csv(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect()
}

fn string_list_or_csv(obj: &Map<String, Value>, name: &str) -> Vec<String> {
    match obj.get(name) {
        Some(Value::Array(items)) => items.iter().filter_map(content).filter(|v| !v.trim().is_empty()).collect(),
        Some(value) => content(value).map(|v| split_csv(&v)).unwrap_or_default(),
        None => Vec::new(),
    }
}

fn links(meta: &Map<String, Value>) -> Vec<MetaLink> {
    array(meta, "links")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|link| {
            Some(MetaLink { name: string(link, "name")?, category: string(link, "category")?, url: string(link, "url")? })
        })
        .collect()
}

fn age_rating(meta: &Map<String, Value>) -> Option<String> {
    let extras = object(meta, "app_extras");
    let value = [
        string(meta, "ageRating"),
        extras.and_then(|e| string(e, "certificationLocal")),
        extras.and_then(|e| string(e, "certification")),
    ]
    .into_iter()
    .flatten()
    .map(|v| v.trim().to_string())
    .find(|v| !v.is_empty())?;
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+/\s+").expect("regex"));
    let mut seen = HashSet::new();
    Some(
        SEPARATOR
            .split(&value)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .filter(|p| seen.insert(p.to_uppercase()))
            .collect::<Vec<_>>()
            .join(" / "),
    )
}

fn plain_person(name: String) -> MetaPerson {
    MetaPerson { name, role: None, photo: None, tmdb_id: None }
}

fn people(obj: Option<&Map<String, Value>>, name: &str) -> Vec<MetaPerson> {
    let trimmed = |o: &Map<String, Value>, key: &str| {
        string(o, key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    match obj.and_then(|o| o.get(name)) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|element| match element {
                Value::Object(o) => Some(MetaPerson {
                    name: trimmed(o, "name")?,
                    role: trimmed(o, "character"),
                    photo: trimmed(o, "photo"),
                    tmdb_id: None,
                }),
                primitive => content(primitive).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).map(plain_person),
            })
            .collect(),
        Some(value) => content(value).map(|v| split_csv(&v).into_iter().map(plain_person).collect()).unwrap_or_default(),
        None => Vec::new(),
    }
}

fn cast(meta: &Map<String, Value>, links: &[MetaLink]) -> Vec<MetaPerson> {
    let extra = people(object(meta, "app_extras"), "cast");
    let top: Vec<MetaPerson> = string_list_or_csv(meta, "cast").into_iter().map(plain_person).collect();
    let linked: Vec<MetaPerson> = links
        .iter()
        .filter(|l| ["cast", "actor", "actors"].iter().any(|c| l.category.eq_ignore_ascii_case(c)))
        .map(|l| plain_person(l.name.clone()))
        .collect();

    let mut merged: Vec<MetaPerson> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for p in extra.into_iter().chain(top).chain(linked) {
        let name = p.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        match index.get(&name.to_lowercase()) {
            Some(&i) => {
                let existing = &mut merged[i];
                existing.role = existing.role.take().or(p.role);
                existing.photo = existing.photo.take().or(p.photo);
            }
            None => {
                index.insert(name.to_lowercase(), merged.len());
                merged.push(MetaPerson { name, ..p });
            }
        }
    }
    merged
}

fn crew_names(
    meta: &Map<String, Value>,
    links: &[MetaLink],
    field: &str,
    extras_key: &str,
    categories: &[&str],
) -> Vec<String> {
    let top = string_list_or_csv(meta, field);
    let extra = people(object(meta, "app_extras"), extras_key).into_iter().map(|p| p.name);
    let linked = links
        .iter()
        .filter(|l| categories.iter().any(|c| l.category.eq_ignore_ascii_case(c)))
        .map(|l| l.name.clone());
    let mut seen = HashSet::new();
    top.into_iter()
        .chain(extra)
        .chain(linked)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && seen.insert(v.clone()))
        .collect()
}

/// A whole number sent as a number or as text; None for anything else.
fn whole_number(obj: &Map<String, Value>, name: &str) -> Option<i32> {
    let value = obj.get(name)?;
    let text = content(value)?;
    let text = text.trim();
    if value.is_string() {
        return text.parse::<i32>().ok().filter(|v| *v >= 0);
    }
    text.parse::<f64>().ok().filter(|v| v % 1.0 == 0.0 && *v >= 0.0 && *v <= i32::MAX as f64).map(|v| v as i32)
}

fn is_imdb_id(value: &str) -> bool {
    value.strip_prefix("tt").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn videos(meta: &Map<String, Value>) -> Vec<MetaVideo> {
    array(meta, "videos")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|video| {
            let id = string(video, "id")?;
            let title = string(video, "title").or_else(|| string(video, "name"))?;
            Some(MetaVideo {
                id,
                title,
                released: string(video, "released"),
                available: boolean(video, "available").unwrap_or(true),
                thumbnail: string(video, "thumbnail"),
                season_poster: string(video, "seasonPoster").or_else(|| string(video, "season_poster_path")),
                season: int(video, "season"),
                episode: int(video, "episode"),
                overview: string(video, "overview").or_else(|| string(video, "description")),
                runtime: parse_runtime_minutes(string(video, "runtime").as_deref()),
                rating: string(video, "rating").and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v > 0.0),
                streams: embedded_streams(video),
                // Read leniently, so one add-on's unusual form cannot fail the whole meta.
                imdb_id: video
                    .get("imdb_id")
                    .and_then(Value::as_str)
                    .map(|v| v.trim().to_string())
                    .filter(|v| is_imdb_id(v)),
                imdb_season: whole_number(video, "imdbSeason"),
                imdb_episode: whole_number(video, "imdbEpisode"),
            })
        })
        .collect()
}

fn season_posters(meta: &Map<String, Value>, videos: &[MetaVideo]) -> BTreeMap<i32, String> {
    let Some(extras) = object(meta, "app_extras") else { return BTreeMap::new() };
    let mut keyed = keyed_season_posters(extras.get("seasonPosters"));
    if keyed.is_empty() {
        keyed = keyed_season_posters(extras.get("seasonPosterByNumber"));
    }
    if !keyed.is_empty() {
        return keyed;
    }
    let Some(posters) = extras.get("seasonPosters").and_then(Value::as_array) else { return BTreeMap::new() };
    let seasons: Vec<i32> = videos
        .iter()
        .filter_map(|v| v.season)
        .filter(|s| *s >= SPECIALS_SEASON_NUMBER)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let positive: Vec<i32> = seasons.iter().copied().filter(|s| *s > SPECIALS_SEASON_NUMBER).collect();
    let poster_seasons: Vec<i32> = if seasons.len() == posters.len() {
        seasons
    } else if positive.len() == posters.len() {
        positive
    } else if !positive.is_empty() && posters.len() == positive.len() + 1 && posters.first() == Some(&Value::Null) {
        std::iter::once(SPECIALS_SEASON_NUMBER).chain(positive).collect()
    } else {
        (1..=posters.len() as i32).collect()
    };
    posters
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let poster = content(element)?.trim().to_string();
            (!poster.is_empty()).then(|| (poster_seasons[index], poster))
        })
        .collect()
}

fn keyed_season_posters(element: Option<&Value>) -> BTreeMap<i32, String> {
    let Some(posters) = element.and_then(Value::as_object) else { return BTreeMap::new() };
    posters
        .iter()
        .filter_map(|(key, value)| {
            let season: i32 = key.parse().ok()?;
            let poster = content(value)?.trim().to_string();
            (!poster.is_empty()).then_some((season, poster))
        })
        .collect()
}

fn trailers(meta: &Map<String, Value>) -> Vec<MetaTrailer> {
    let non_blank = |o: &Map<String, Value>, key: &str| string(o, key).filter(|v| !v.trim().is_empty());
    array(meta, "trailers")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|trailer| {
            let key = string(trailer, "key")
                .or_else(|| string(trailer, "source"))
                .or_else(|| string(trailer, "ytId"))
                .or_else(|| string(trailer, "ytid"))?;
            let key = key.trim().to_string();
            if key.is_empty() {
                return None;
            }
            Some(MetaTrailer {
                id: non_blank(trailer, "id").unwrap_or_else(|| key.clone()),
                name: non_blank(trailer, "name").unwrap_or_else(|| "Trailer".to_string()),
                site: non_blank(trailer, "site").unwrap_or_else(|| "YouTube".to_string()),
                size: int(trailer, "size"),
                type_: non_blank(trailer, "type").unwrap_or_else(|| "Trailer".to_string()),
                official: boolean(trailer, "official") == Some(true),
                published_at: string(trailer, "published_at").or_else(|| string(trailer, "publishedAt")),
                season_number: int(trailer, "seasonNumber").or_else(|| int(trailer, "season_number")),
                display_name: non_blank(trailer, "displayName"),
                iso6391: None,
                key,
            })
        })
        .collect()
}

/// StreamParser.kt `JsonObject.subtitles()`.
fn subtitles(obj: &Map<String, Value>) -> Vec<StreamSubtitle> {
    let text = |o: &Map<String, Value>, key: &str| {
        o.get(key).and_then(Value::as_str).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    array(obj, "subtitles")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|s| {
            Some(StreamSubtitle {
                url: text(s, "url")?,
                language: text(s, "lang").or_else(|| text(s, "language")).unwrap_or_else(|| "und".to_string()),
                name: text(s, "label").or_else(|| text(s, "name")),
                headers: None,
            })
        })
        .collect()
}

fn embedded_streams(video: &Map<String, Value>) -> Vec<StreamItem> {
    array(video, "streams")
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|obj| {
            let url = string(obj, "url");
            let info_hash = string(obj, "infoHash");
            let external_url = string(obj, "externalUrl");
            let yt_id = string(obj, "ytId").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            if url.is_none() && info_hash.is_none() && external_url.is_none() && yt_id.is_none() {
                return None;
            }
            let hints = object(obj, "behaviorHints");
            let proxy_headers =
                hints.and_then(|h| object(h, "proxyHeaders")).and_then(crate::streams::to_proxy_headers);
            let addon_name = object(obj, "streamData")
                .and_then(|d| string(d, "addon"))
                .or_else(|| string(obj, "name"))
                .unwrap_or_else(|| "Embedded".to_string());
            Some(StreamItem {
                name: string(obj, "name"),
                description: string(obj, "description").or_else(|| string(obj, "title")),
                url,
                info_hash,
                file_idx: int(obj, "fileIdx"),
                external_url,
                yt_id,
                sources: string_list(obj, "sources"),
                external_subtitles: subtitles(obj),
                addon_name,
                addon_id: "embedded".to_string(),
                stream_type: crate::streams::normalize_stream_type(string(obj, "type").as_deref()),
                behavior_hints: StreamBehaviorHints {
                    binge_group: hints.and_then(|h| string(h, "bingeGroup")),
                    not_web_ready: hints.and_then(|h| boolean(h, "notWebReady")).unwrap_or(false)
                        || proxy_headers.is_some(),
                    video_size: hints.and_then(|h| long(h, "videoSize")),
                    filename: hints.and_then(|h| string(h, "filename")),
                    proxy_headers,
                    video_hash: None,
                    clear_keys: None,
                },
                title: None,
                source_name: None,
                addon_logo: None,
                client_resolve: None,
                debrid_cache_status: None,
                badges: Vec::new(),
                server_target: None,
                debrid_resolved: false,
                nzb_url: None,
                nzb_servers: Vec::new(),
                file_must_include: None,
                published_at: None,
                usenet_season: None,
                usenet_episode: None,
            })
        })
        .collect()
}

pub type SeriesPrimaryAction = crate::watch::WatchingSeriesPrimaryAction;

impl MetaDetails {
    /// `Some(true)` unreleased, `Some(false)` released, `None` when the loaded data cannot tell.
    pub fn is_unreleased(&self, today_iso_date: &str, now_epoch_ms: i64) -> Option<bool> {
        if let Some(aired) = is_episode_release_aired(self.released.as_deref(), now_epoch_ms) {
            return Some(!aired);
        }
        if self.videos.iter().any(|v| is_episode_release_aired(v.released.as_deref(), now_epoch_ms) == Some(true)) {
            return Some(false);
        }
        let status = self.status.as_deref().map(|s| s.trim().to_lowercase()).unwrap_or_default();
        if ["planned", "rumored", "in production", "post production", "pilot"].contains(&status.as_str()) {
            return Some(true);
        }
        if ["released", "returning series", "ended", "canceled", "cancelled"].contains(&status.as_str()) {
            return Some(false);
        }
        let info = self.release_info.as_deref().map(str::trim).filter(|v| !v.is_empty())?;
        if let Some(aired) = is_episode_release_aired(Some(info), now_epoch_ms) {
            return Some(!aired);
        }
        static YEAR: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?-u:\b)(19|20)[0-9]{2}(?-u:\b)").expect("regex"));
        let release_year: i32 = YEAR.find(info)?.as_str().parse().ok()?;
        let current_year: i32 = today_iso_date.chars().take(4).collect::<String>().parse().ok()?;
        match release_year.cmp(&current_year) {
            Ordering::Greater => Some(true),
            Ordering::Less => Some(false),
            Ordering::Equal => None,
        }
    }

    /// The release state for the details hero, only when TMDB details enrichment ran.
    pub fn release_state(&self, today_iso_date: &str, now_epoch_ms: i64) -> Option<MetaReleaseState> {
        let window = self.tmdb_release_window.as_ref()?;
        let is_movie = self.type_.trim().to_lowercase() == "movie";
        if is_movie && (window.theatrical.is_some() || window.digital.is_some()) {
            let at_home_aired = is_episode_release_aired(window.digital.as_deref(), now_epoch_ms);
            if at_home_aired == Some(true) {
                return Some(MetaReleaseState::Released);
            }
            let cinema_date = window.theatrical.as_deref().or(self.released.as_deref());
            let cinema = parse_episode_release_epoch_ms(cinema_date);
            if let Some(cinema) = cinema.filter(|c| *c <= now_epoch_ms) {
                return Some(if at_home_aired == Some(false) || now_epoch_ms - cinema < CINEMA_ONLY_WINDOW_MS {
                    MetaReleaseState::InCinemas
                } else {
                    MetaReleaseState::Released
                });
            }
            if cinema.is_some() || at_home_aired == Some(false) {
                return Some(MetaReleaseState::Unreleased);
            }
        }
        self.is_unreleased(today_iso_date, now_epoch_ms)
            .map(|u| if u { MetaReleaseState::Unreleased } else { MetaReleaseState::Released })
    }

    pub fn sorted_playable_episodes(&self) -> Vec<MetaVideo> {
        let mut out: Vec<MetaVideo> =
            self.videos.iter().filter(|v| v.season.is_some() || v.episode.is_some()).cloned().collect();
        out.sort_by(meta_video_season_episode_cmp);
        out
    }

    fn content_ref(&self) -> WatchingContentRef {
        WatchingContentRef { r#type: self.type_.clone(), id: self.id.clone() }
    }

    pub fn next_released_episode_after(
        &self,
        season_number: Option<i32>,
        episode_number: Option<i32>,
        today_iso_date: &str,
    ) -> Option<MetaVideo> {
        let sorted = self.sorted_playable_episodes();
        let content = self.content_ref();
        let watched_video_id = domain::build_playback_video_id(&content, season_number, episode_number, None);
        let mut watched_index = sorted.iter().position(|e| {
            domain::build_playback_video_id(&content, e.season, e.episode, Some(&e.id)) == watched_video_id
        });
        // Anime with absolute numbering on a tracking service against a multi-season add-on.
        if watched_index.is_none() {
            if let (Some(1), Some(episode_number)) = (season_number, episode_number) {
                let main: Vec<usize> =
                    (0..sorted.len()).filter(|i| normalize_season_number(sorted[*i].season) > 0).collect();
                let seasons: HashSet<i32> = main.iter().map(|i| normalize_season_number(sorted[*i].season)).collect();
                if seasons.len() > 1 && episode_number > 0 {
                    watched_index = main.get((episode_number - 1) as usize).copied();
                }
            }
        }
        let watched_index = watched_index?;
        let watched_season = sorted[watched_index].season;
        sorted
            .iter()
            .skip(watched_index + 1)
            .find(|e| {
                domain::should_surface_next_episode(
                    watched_season,
                    e.season,
                    today_iso_date,
                    e.released.as_deref(),
                    false,
                    e.available,
                    now_epoch_ms(),
                ) && normalize_season_number(e.season) > 0
            })
            .cloned()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn series_primary_action(
        &self,
        entries: &[WatchProgressEntry],
        watched_items: &[WatchedItem],
        today_iso_date: &str,
        prefer_furthest_episode: bool,
        show_unaired_next_up: bool,
        watched_keys: &BTreeSet<String>,
        allow_rewatch: bool,
    ) -> Option<SeriesPrimaryAction> {
        let mut effective: Vec<WatchedItem> = watched_items
            .iter()
            .filter(|w| w.r#type.eq_ignore_ascii_case(&self.type_) && w.id.eq_ignore_ascii_case(&self.id))
            .cloned()
            .collect();
        if !watched_keys.is_empty() {
            let existing: HashSet<String> = effective
                .iter()
                .map(|w| crate::watch::watched_item_key(&w.r#type, &w.id, w.season, w.episode))
                .collect();
            for video in &self.videos {
                let (Some(season), Some(episode)) = (video.season, video.episode) else { continue };
                let key = crate::watch::watched_item_key(&self.type_, &self.id, Some(season), Some(episode));
                if existing.contains(&key) {
                    continue;
                }
                if crate::watch::WatchingState::is_episode_watched(watched_keys, &self.type_, &self.id, video) {
                    effective.push(WatchedItem {
                        id: self.id.clone(),
                        r#type: self.type_.clone(),
                        season: Some(season),
                        episode: Some(episode),
                        name: String::new(),
                        marked_at_epoch_ms: 0,
                        poster: None,
                        release_info: None,
                        video_id: None,
                        tracking_provider_id: None,
                        tracking_provider_item_id: None,
                        tracking_source_url: None,
                    });
                }
            }
        }
        self.series_primary_action_for(
            self.content_ref(),
            entries,
            &effective,
            today_iso_date,
            prefer_furthest_episode,
            show_unaired_next_up,
            allow_rewatch,
        )
    }

    /// The overload that is told which content the entries belong to (an add-on may know the show under
    /// another id).
    #[allow(clippy::too_many_arguments)]
    fn series_primary_action_for(
        &self,
        content: WatchingContentRef,
        entries: &[WatchProgressEntry],
        effective: &[WatchedItem],
        today_iso_date: &str,
        prefer_furthest_episode: bool,
        show_unaired_next_up: bool,
        allow_rewatch: bool,
    ) -> Option<SeriesPrimaryAction> {
        let episodes: Vec<_> = self
            .videos
            .iter()
            .filter(|video| {
                !entries.iter().any(|e| {
                    e.parent_meta_id == content.id
                        && e.parent_meta_type.eq_ignore_ascii_case(&content.r#type)
                        && video.season.is_some_and(|s| e.excluded_next_up_seasons.contains(&s))
                })
            })
            .map(MetaVideo::to_domain_released_episode)
            .collect();
        let progress: Vec<_> = entries
            .iter()
            .map(|e| domain::WatchingProgressRecord {
                content: WatchingContentRef { r#type: e.parent_meta_type.clone(), id: e.parent_meta_id.clone() },
                video_id: e.video_id.clone(),
                season_number: e.season_number,
                episode_number: e.episode_number,
                last_updated_epoch_ms: e.last_updated_epoch_ms,
                last_position_ms: e.last_position_ms,
                is_completed: e.is_completed,
                episode_title: e.episode_title.clone(),
                episode_thumbnail: e.episode_thumbnail.clone(),
                identity_key: e.video_id.clone(),
            })
            .collect();
        let watched: Vec<_> = effective
            .iter()
            .map(|w| domain::WatchingWatchedRecord {
                content: WatchingContentRef { r#type: w.r#type.clone(), id: w.id.clone() },
                season_number: w.season,
                episode_number: w.episode,
                marked_at_epoch_ms: crate::watch::normalize_watched_marked_at_epoch_ms(w.marked_at_epoch_ms),
            })
            .collect();
        domain::decide_series_primary_action(
            &content,
            &episodes,
            &progress,
            &watched,
            today_iso_date,
            prefer_furthest_episode,
            show_unaired_next_up,
            self.default_video_id.as_deref(),
            allow_rewatch,
        )
    }

    pub fn grouped_episodes_for_display(&self) -> GroupedEpisodes {
        let numbered = self.sorted_playable_episodes();
        let mut out = GroupedEpisodes::default();
        if !numbered.is_empty() {
            for video in numbered {
                out.push(normalize_season_number(video.season), video);
            }
        } else if self.type_ != "series" && !self.videos.is_empty() {
            out.0.push((normalize_season_number(None), self.videos.clone()));
        }
        out
    }

    pub fn rating_reference(&self, episode: Option<&MetaVideo>) -> crate::tracking::TrackingMediaReference {
        let mut reference = crate::tracking::build_tracking_media_reference(
            &self.type_,
            &self.id,
            episode.map(|e| e.id.as_str()),
            Some(&self.name),
            self.release_info.as_deref(),
            episode.and_then(|e| e.season),
            episode.and_then(|e| e.episode),
            episode.map(|e| e.title.as_str()),
        );
        reference.ids = reference.ids.merge_missing(&crate::tracking::TrackingExternalIds {
            imdb: self.imdb_id.clone(),
            ..Default::default()
        });
        reference
    }
}

impl MetaVideo {
    pub fn play_label(&self) -> String {
        domain::play_label(self.season, self.episode)
    }

    pub fn is_released_by(&self, today_iso_date: &str) -> bool {
        domain::is_released_by(today_iso_date, self.released.as_deref(), self.available, now_epoch_ms())
    }

    pub fn to_domain_released_episode(&self) -> crate::watch::WatchingReleasedEpisode {
        crate::watch::WatchingReleasedEpisode {
            video_id: self.id.clone(),
            season_number: self.season,
            episode_number: self.episode,
            title: Some(self.title.clone()),
            thumbnail: self.thumbnail.clone(),
            released_date: self.released.clone(),
            available: self.available,
        }
    }
}

impl MetaTrailer {
    pub fn youtube_playback_url(&self) -> String {
        if self.key.starts_with("http://") || self.key.starts_with("https://") {
            self.key.clone()
        } else {
            format!("https://www.youtube.com/watch?v={}", self.key)
        }
    }
}

pub fn filter_unavailable_future_seasons(videos: &[MetaVideo], today_iso_date: &str) -> Vec<MetaVideo> {
    let mut seasons: BTreeMap<i32, Vec<&MetaVideo>> = BTreeMap::new();
    for video in videos {
        seasons.entry(normalize_season_number(video.season)).or_default().push(video);
    }
    let order = |v: &MetaVideo| (v.episode.unwrap_or(i32::MAX), v.released.clone().unwrap_or_default());
    let unavailable: HashSet<i32> = seasons
        .iter()
        .filter(|(season, episodes)| {
            **season > 0
                && episodes
                    .iter()
                    .min_by_key(|v| order(v))
                    .is_some_and(|first| !first.is_released_by(today_iso_date))
        })
        .map(|(season, _)| *season)
        .collect();
    videos.iter().filter(|v| !unavailable.contains(&normalize_season_number(v.season))).cloned().collect()
}

/// Numbered episodes in viewing order (specials last), each with its position in the original list.
pub fn numbered_episodes_in_viewing_order(videos: &[MetaVideo]) -> Vec<(usize, MetaVideo)> {
    let mut out: Vec<(usize, MetaVideo)> = videos
        .iter()
        .enumerate()
        .filter(|(_, v)| v.season.is_some() || v.episode.is_some())
        .map(|(i, v)| (i, v.clone()))
        .collect();
    out.sort_by(|a, b| meta_video_season_episode_cmp(&a.1, &b.1));
    out
}

pub fn meta_video_season_episode_cmp(a: &MetaVideo, b: &MetaVideo) -> Ordering {
    season_sort_key(a.season)
        .cmp(&season_sort_key(b.season))
        .then_with(|| a.episode.unwrap_or(i32::MAX).cmp(&b.episode.unwrap_or(i32::MAX)))
        .then_with(|| a.released.as_deref().unwrap_or("").cmp(b.released.as_deref().unwrap_or("")))
        .then_with(|| a.title.cmp(&b.title))
}

pub fn normalize_season_number(season_number: Option<i32>) -> i32 {
    season_number.filter(|s| *s > SPECIALS_SEASON_NUMBER).unwrap_or(SPECIALS_SEASON_NUMBER)
}

pub fn season_sort_key(season_number: Option<i32>) -> i32 {
    season_number.filter(|s| *s > SPECIALS_SEASON_NUMBER).unwrap_or(i32::MAX)
}

pub fn resume_label(entry: &WatchProgressEntry) -> String {
    domain::resume_label(entry.season_number, entry.episode_number)
}

fn is_playable_youtube(trailer: &MetaTrailer) -> bool {
    !trailer.key.trim().is_empty() && trailer.site.eq_ignore_ascii_case("YouTube")
}

fn hero_trailer_priority(t: &MetaTrailer) -> i32 {
    let series = t.season_number.is_some();
    let trailer = t.type_.eq_ignore_ascii_case("Trailer");
    match (series, trailer, t.official) {
        (false, true, true) => 70,
        (false, true, false) => 60,
        (false, false, true) => 50,
        (false, false, false) => 40,
        (true, true, true) => 30,
        (true, true, false) => 20,
        (true, false, true) => 10,
        (true, false, false) => 0,
    }
}

/// 3: "Official Trailer", 2: "Trailer", 1: unremarkable, 0: special cut/promo.
fn trailer_name_rank(t: &MetaTrailer) -> i32 {
    const NOT_TRAILERS: &[&str] = &[
        "first look", "comic-con", "comic con", "teaser", "remix", "soundtrack", "tv spot", "sneak peek", "featurette",
        "behind the scenes", "clip", "promo", "announcement", "recap", "reaction", "imax", "blitz", "dolby", "4dx",
        "screenx", "fan event", "interview", "music video",
    ];
    let label = t.display_name.as_deref().unwrap_or(&t.name).to_lowercase();
    if NOT_TRAILERS.iter().any(|m| label.contains(m)) {
        0
    } else if label.contains("official trailer") {
        3
    } else if label.contains("trailer") {
        2
    } else {
        1
    }
}

fn playable_candidates(trailers: &[MetaTrailer]) -> Vec<&MetaTrailer> {
    let mut seen = HashSet::new();
    trailers.iter().filter(|t| is_playable_youtube(t) && seen.insert(t.key.as_str())).collect()
}

pub fn select_hero_trailer(trailers: &[MetaTrailer]) -> Option<MetaTrailer> {
    let rank = |t: &MetaTrailer| {
        (hero_trailer_priority(t), t.published_at.clone().unwrap_or_default(), t.size.unwrap_or(0), t.name.clone())
    };
    // The first of equal maxima wins (Kotlin maxWithOrNull).
    playable_candidates(trailers)
        .into_iter()
        .reduce(|best, next| if rank(next) > rank(best) { next } else { best })
        .cloned()
}

/// Same candidates as the hero trailer, but the earliest-published one wins a tie.
pub fn select_original_trailer(trailers: &[MetaTrailer]) -> Option<MetaTrailer> {
    let mut candidates = playable_candidates(trailers);
    candidates.sort_by(|a, b| {
        hero_trailer_priority(b)
            .cmp(&hero_trailer_priority(a))
            .then_with(|| trailer_name_rank(b).cmp(&trailer_name_rank(a)))
            .then_with(|| original_trailer_first(a, b))
    });
    candidates.first().map(|t| (*t).clone())
}

/// Oldest first; undated trailers last; name as the stable final tie-break.
pub fn original_trailer_first(a: &MetaTrailer, b: &MetaTrailer) -> Ordering {
    let key = |t: &MetaTrailer| {
        let published = t.published_at.clone().unwrap_or_default();
        (published.trim().is_empty(), published, t.name.clone())
    };
    key(a).cmp(&key(b))
}

pub fn parse_runtime_minutes(raw_runtime: Option<&str>) -> Option<i32> {
    static HOURS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([0-9]+)\s*h(?:ours?)?").expect("regex"));
    static MINUTES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)([0-9]+)\s*m(?:in(?:ute)?s?)?").expect("regex"));
    static COLON: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*([0-9]+)\s*:\s*([0-9]{1,2})\s*$").expect("regex"));
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([0-9]+)\s*$").expect("regex"));

    let value = raw_runtime.map(str::trim).filter(|v| !v.is_empty())?;
    if let Some(m) = COLON.captures(value) {
        let hours: i32 = m[1].parse().ok()?;
        let minutes: i32 = m[2].parse().ok()?;
        return Some(hours.wrapping_mul(60).wrapping_add(minutes));
    }
    let token = |re: &Regex| re.captures(value).and_then(|m| m[1].parse::<i32>().ok());
    let (hours, minutes) = (token(&HOURS), token(&MINUTES));
    if hours.is_some() || minutes.is_some() {
        return Some(hours.unwrap_or(0).wrapping_mul(60).wrapping_add(minutes.unwrap_or(0)));
    }
    DIGITS.captures(value).and_then(|m| m[1].parse::<i32>().ok())
}

/// Kotlin `MetaDetailsParserTest`.
#[cfg(test)]
mod parser_tests {
    use super::*;
    use serde_json::{json, Value};

    fn parse(payload: Value) -> MetaDetails {
        MetaDetailsParser::parse(&payload.to_string()).expect("meta")
    }
    fn show(extra: Value) -> MetaDetails {
        let mut meta = json!({"id": "show", "type": "series", "name": "Show"});
        for (key, value) in extra.as_object().expect("object") {
            meta[key.as_str()] = value.clone();
        }
        parse(json!({ "meta": meta }))
    }

    #[test]
    fn episode_imdb_numbering_is_read_in_any_form() {
        let result = show(json!({"videos": [
            {"id": "kitsu:1:1", "title": "1", "season": 1, "episode": 1, "imdb_id": "tt123", "imdbSeason": 2, "imdbEpisode": 1},
            {"id": "kitsu:1:2", "title": "2", "season": 1, "episode": 2, "imdb_id": " tt123 ", "imdbSeason": "2", "imdbEpisode": "2"},
            {"id": "kitsu:1:3", "title": "3", "season": 1, "episode": 3, "imdb_id": 123, "imdbSeason": {"n": 2}, "imdbEpisode": 2.5},
            {"id": "kitsu:1:4", "title": "4", "season": 1, "episode": 4, "imdb_id": "nm123", "imdbSeason": "S2", "imdbEpisode": -1},
            {"id": "kitsu:1:5", "title": "5", "season": 1, "episode": 5},
        ]}));
        let ids: Vec<_> = result.videos.iter().map(|v| v.imdb_id.as_deref()).collect();
        assert_eq!(ids, [Some("tt123"), Some("tt123"), None, None, None]);
        assert_eq!(result.videos.iter().map(|v| v.imdb_season).collect::<Vec<_>>(), [Some(2), Some(2), None, None, None]);
        assert_eq!(result.videos.iter().map(|v| v.imdb_episode).collect::<Vec<_>>(), [Some(1), Some(2), None, None, None]);
    }

    #[test]
    fn null_meta_fails_and_a_bare_object_is_accepted() {
        assert!(MetaDetailsParser::parse(r#"{"meta":null}"#).is_err());
        let result = parse(json!({"id": "mal:62516", "type": "series", "name": "The Fragrant Flower Blooms with Dignity"}));
        assert_eq!(result.id, "mal:62516");
        assert_eq!(result.type_, "series");
        assert_eq!(result.name, "The Fragrant Flower Blooms with Dignity");
    }

    #[test]
    fn availability_and_default_video_are_read() {
        let result = show(json!({"videos": [
            {"id": "show:3:1", "title": "Episode 1", "season": 3, "episode": 1, "released": null, "available": false},
            {"id": "show:1:1", "title": "Episode 1", "season": 1, "episode": 1},
        ]}));
        let availability = |id: &str| result.videos.iter().find(|v| v.id == id).map(|v| v.available);
        assert_eq!(availability("show:3:1"), Some(false));
        assert_eq!(availability("show:1:1"), Some(true));
        let result = show(json!({"behaviorHints": {"defaultVideoId": "show:1:2"}}));
        assert_eq!(result.default_video_id.as_deref(), Some("show:1:2"));
    }

    #[test]
    fn episode_runtimes_become_minutes_and_bad_ones_keep_the_episode() {
        let episode = |runtime: Value| {
            let result = show(json!({"videos": [{"id": "show:1:1", "title": "Episode 1", "runtime": runtime}]}));
            assert_eq!(result.videos.len(), 1);
            result.videos[0].runtime
        };
        for (runtime, minutes) in [
            (json!(45), 45), (json!("45"), 45), (json!(" 45 min "), 45), (json!("45 minutes"), 45), (json!("2h 5m"), 125),
            (json!("1 hr 30 min"), 90), (json!("1 hour 30 minutes"), 90), (json!("2 HOURS"), 120), (json!("1:30"), 90),
        ] {
            assert_eq!(episode(runtime.clone()), Some(minutes), "{runtime}");
        }
        for runtime in [json!(null), json!(""), json!(" "), json!("unknown"), json!(true), json!({}), json!([])] {
            assert_eq!(episode(runtime.clone()), None, "{runtime}");
        }
    }

    #[test]
    fn season_posters_map_specials_to_season_zero() {
        let posters = |list: Value, videos: Value| {
            show(json!({"app_extras": {"seasonPosters": list}, "videos": videos})).season_posters.into_iter().collect::<Vec<_>>()
        };
        let (one, three) = ("https://example.invalid/season-1.jpg", "https://example.invalid/season-3.jpg");
        let specials = "https://example.invalid/specials.jpg";
        let videos = json!([
            {"id": "show:0:1", "title": "Special 1", "season": 0, "episode": 1},
            {"id": "show:1:1", "title": "Episode 1", "season": 1, "episode": 1},
        ]);
        assert_eq!(posters(json!([one, null, three]), json!([])), [(1, one.to_string()), (3, three.to_string())]);
        assert_eq!(posters(json!([specials, one]), videos.clone()), [(0, specials.to_string()), (1, one.to_string())]);
        assert_eq!(posters(json!([one]), videos), [(1, one.to_string())]);
    }

    #[test]
    fn a_null_placeholder_in_the_poster_list_is_read_by_the_episode_seasons() {
        let posters = |list: &[Option<&str>], seasons: &[i32]| {
            let videos: Vec<Value> = seasons
                .iter()
                .enumerate()
                .map(|(index, season)| {
                    json!({"id": format!("show:{season}:{index}"), "title": "Episode", "season": season, "episode": index})
                })
                .collect();
            show(json!({"app_extras": {"seasonPosters": list}, "videos": videos}))
                .season_posters
                .into_iter()
                .collect::<Vec<_>>()
        };
        let expect = |seasons: &[i32]| -> Vec<(i32, String)> {
            seasons.iter().map(|s| (*s, format!("season-{s}.jpg"))).collect()
        };
        let (one, two, three) = (Some("season-1.jpg"), Some("season-2.jpg"), Some("season-3.jpg"));
        assert_eq!(posters(&[None, one, two, three], &[1, 2, 3]), expect(&[1, 2, 3]));
        assert_eq!(posters(&[None, one, None, three], &[1, 2, 3]), expect(&[1, 3]));
        assert_eq!(posters(&[None, two, three], &[1, 2, 3]), expect(&[2, 3]));
        assert_eq!(posters(&[None, two], &[]), expect(&[2]));
        assert_eq!(posters(&[one, three], &[3, 1, 3]), expect(&[1, 3]));
        assert_eq!(posters(&[one, two, three], &[1, 2]), expect(&[1, 2, 3]));
    }

    #[test]
    fn certifications_are_deduplicated_and_fall_back() {
        for (raw, expected) in [
            ("PG / PG / PG / PG / PG", "PG"), ("PG / pg / PG-13 / PG / PG-13", "PG / PG-13"),
            ("TV-Y7-FV / TV-Y7-FV", "TV-Y7-FV"), ("N/A", "N/A"),
        ] {
            assert_eq!(show(json!({"ageRating": raw})).age_rating.as_deref(), Some(expected), "{raw}");
        }
        for (extras, expected) in [
            (json!({"certificationLocal": " PG / PG "}), "PG"),
            (json!({"certificationLocal": " 16 ", "certification": "TV-MA"}), "16"),
            (json!({"certificationLocal": " ", "certification": "PG-13"}), "PG-13"),
        ] {
            assert_eq!(show(json!({"app_extras": extras})).age_rating.as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_landscape_poster_stands_in_for_a_missing_background() {
        let result = show(json!({"landscapePoster": "https://img.invalid/landscape.jpg"}));
        assert_eq!(result.background.as_deref(), Some("https://img.invalid/landscape.jpg"));
    }
}

/// Kotlin `SeriesPlaybackResolverTest`.
#[cfg(test)]
mod series_resolver_tests {
    use super::*;
    use serde_json::{json, Value};

    const TODAY: &str = "2026-03-30";

    fn video(id: &str, season: i32, episode: i32, released: &str) -> Value {
        json!({"id": id, "title": id, "season": season, "episode": episode, "released": released})
    }
    fn show(videos: Vec<Value>, default_video_id: Option<&str>) -> MetaDetails {
        serde_json::from_value(json!({"id": "show", "type": "series", "name": "Show", "videos": videos,
            "defaultVideoId": default_video_id}))
        .expect("meta")
    }
    fn progress(video_id: &str, season: i32, episode: i32, position: i64, duration: i64) -> WatchProgressEntry {
        serde_json::from_value(json!({"contentType": "series", "parentMetaId": "show", "parentMetaType": "series",
            "videoId": video_id, "title": "Show", "seasonNumber": season, "episodeNumber": episode,
            "lastPositionMs": position, "durationMs": duration, "lastUpdatedEpochMs": 100}))
        .expect("entry")
    }
    fn watched(season: i32, episode: i32, at: i64) -> WatchedItem {
        serde_json::from_value(json!({"id": "show", "type": "series", "name": "Show", "season": season,
            "episode": episode, "markedAtEpochMs": at}))
        .expect("watched")
    }
    fn action(meta: &MetaDetails, entries: &[WatchProgressEntry], items: &[WatchedItem], furthest: bool, rewatch: bool)
        -> (String, String, Option<i64>) {
        let action = meta
            .series_primary_action(entries, items, TODAY, furthest, false, &BTreeSet::new(), rewatch)
            .expect("action");
        (action.label, action.video_id, action.resume_position_ms)
    }
    fn expect(label: &str, video_id: &str, resume: Option<i64>) -> (String, String, Option<i64>) {
        (label.to_string(), video_id.to_string(), resume)
    }
    fn three() -> Vec<Value> {
        vec![video("ep1", 1, 1, "2026-03-01"), video("ep2", 1, 2, "2026-03-08"), video("ep3", 1, 3, "2026-03-15")]
    }

    #[test]
    fn a_watched_series_restarts_at_the_first_episode() {
        let meta = show(vec![
            video("show:0:1", 0, 1, "2026-02-01"),
            video("show:1:1", 1, 1, "2026-03-01"),
            video("show:1:2", 1, 2, "2026-03-08"),
        ], None);
        let series: WatchedItem = serde_json::from_value(json!({"id": "show", "type": "series", "name": "Show", "markedAtEpochMs": 200})).expect("series");
        let items = [series, watched(1, 1, 200), watched(1, 2, 200)];
        assert_eq!(action(&meta, &[], &items, true, true), expect("Play S1 E1", "show:1:1", None));
    }

    #[test]
    fn explicit_content_is_used_when_the_meta_id_is_an_alias() {
        let meta = show(
            vec![video("s4e14", 4, 14, "2026-03-01"), video("s4e15", 4, 15, "2026-03-08")],
            None,
        );
        let mut entry = progress("tmdb:98765:4:14", 4, 14, 10_000, 10_000);
        entry.parent_meta_id = "tmdb:98765".to_string();
        entry.is_completed = true;
        entry.last_updated_epoch_ms = 100;
        let content = WatchingContentRef { r#type: "series".to_string(), id: "tmdb:98765".to_string() };
        let action = meta.series_primary_action_for(content, &[entry], &[], TODAY, true, false, false).expect("action");
        assert_eq!(action.label, "Next Up • S4 E15");
        assert_eq!(action.video_id, "tmdb:98765:4:15");
        assert_eq!((action.season_number, action.episode_number), (Some(4), Some(15)));
    }

    #[test]
    fn a_manual_mark_leads_to_the_next_episode() {
        let meta = show(three(), None);
        assert_eq!(action(&meta, &[], &[watched(1, 2, 123)], true, false), expect("Next Up • S1 E3", "show:1:3", None));
        let resume = [progress("show:1:2", 1, 2, 1_000, 10_000)];
        assert_eq!(action(&meta, &resume, &[watched(1, 2, 200)], true, true), expect("Next Up • S1 E3", "show:1:3", None));
    }

    #[test]
    fn the_default_video_counts_only_when_nothing_was_watched() {
        let meta = show(vec![
            video("show:1:1", 1, 1, "2026-03-01"),
            video("show:1:2", 1, 2, "2026-03-08"),
            video("show:1:3", 1, 3, "2026-03-15"),
        ], Some("show:1:2"));
        assert_eq!(action(&meta, &[], &[], true, true), expect("Play S1 E2", "show:1:2", None));
        let resume = [progress("show:1:1", 1, 1, 1_000, 10_000)];
        let (label, video_id, _) = action(&meta, &resume, &[], true, false);
        assert_eq!((label.as_str(), video_id.as_str()), ("Resume S1 E1", "show:1:1"));
    }

    #[test]
    fn the_index_fallback_ignores_specials_and_unavailable_seasons_are_hidden() {
        let meta = show(vec![
            video("sp1", 0, 1, "2026-01-01"),
            video("s1e1", 1, 1, "2026-01-08"),
            video("s1e2", 1, 2, "2026-01-15"),
            video("s2e1", 2, 1, "2026-01-22"),
            video("s2e2", 2, 2, "2026-01-29"),
        ], None);
        let next = meta.next_released_episode_after(Some(1), Some(3), "2026-02-01").expect("next");
        assert_eq!((next.id.as_str(), next.season, next.episode), ("s2e2", Some(2), Some(2)));

        let meta = show(vec![
            video("s1e1", 1, 1, "2026-01-01"),
            json!({"id": "s3e1", "title": "Episode 1", "season": 3, "episode": 1, "available": false}),
        ], None);
        let filtered = filter_unavailable_future_seasons(&meta.videos, "2026-07-05");
        assert_eq!(filtered.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["s1e1"]);
    }

    #[test]
    fn an_older_episode_mark_only_drops_resume_in_recency_mode() {
        let meta = show(
            (1..=5).map(|e| video(&format!("s2e{e}"), 2, e, &format!("2026-02-{:02}", 1 + 7 * (e - 1).min(3)))).collect(),
            None,
        );
        let resume = [progress("show:2:4", 2, 4, 15_000, 2_400_000)];
        let marks = [watched(2, 2, 300)];
        assert_eq!(action(&meta, &resume, &marks, true, false), expect("Resume S2 E4", "show:2:4", Some(15_000)));
        assert_eq!(action(&meta, &resume, &marks, false, false), expect("Next Up • S2 E3", "show:2:3", None));
    }
}

/// Seasons in the order they are first seen (Kotlin's `groupBy` map): viewing order, specials last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupedEpisodes(Vec<(i32, Vec<MetaVideo>)>);

impl GroupedEpisodes {
    fn push(&mut self, season: i32, video: MetaVideo) {
        match self.0.iter_mut().find(|(s, _)| *s == season) {
            Some((_, videos)) => videos.push(video),
            None => self.0.push((season, vec![video])),
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &i32> {
        self.0.iter().map(|(season, _)| season)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::ops::Index<&i32> for GroupedEpisodes {
    type Output = Vec<MetaVideo>;

    fn index(&self, season: &i32) -> &Vec<MetaVideo> {
        &self.0.iter().find(|(s, _)| s == season).expect("no such season").1
    }
}

#[cfg(test)]
mod grouped_episodes_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn specials_are_listed_after_the_numbered_seasons() {
        let meta: MetaDetails = serde_json::from_value(json!({ "id": "show", "type": "series", "name": "Show", "videos": [
            { "id": "special", "title": "Special", "season": 0, "episode": 1 },
            { "id": "s2", "title": "Two", "season": 2, "episode": 1 },
            { "id": "s1", "title": "One", "season": 1, "episode": 1 },
        ] }))
        .expect("meta");
        let grouped = meta.grouped_episodes_for_display();
        assert_eq!(grouped.keys().copied().collect::<Vec<_>>(), vec![1, 2, SPECIALS_SEASON_NUMBER]);
        assert_eq!(grouped[&SPECIALS_SEASON_NUMBER][0].id, "special");
    }
}
