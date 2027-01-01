//! Port of SiloMapper.kt: turns Silo's catalog answers into the app's titles, with links to the address's artwork.

use regex::Regex;

use crate::content::{MetaDetails, MetaVideo};
use crate::core::time::iso_to_millis;
use crate::home::MetaPreview;
use crate::servers::http_util::{new_details, new_person, new_preview, new_video, origin, web_url};
use crate::servers::server_models::*;
use crate::servers::server_provider::{ServerIndexEntry, ServerResult};
use crate::tracking::TrackingExternalIds;

use super::silo_artwork::{SiloArtworkKind, SiloArtworkLink};
use super::silo_models::*;
use super::silo_playback::{audio_label, video_label, WatchVersionWire};

/// Keeps a full web link; puts `base` in front of a root-relative one; drops anything else.
pub(crate) fn absolute_url(base: &str, url: Option<&str>) -> Option<String> {
    let value = url.map(str::trim).filter(|v| !v.is_empty())?;
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(value.to_string())
    } else if value.starts_with('/') {
        Some(format!("{base}{value}"))
    } else {
        None
    }
}

pub(crate) fn silo_kind(kind: &str) -> Option<ServerMediaKind> {
    match kind.trim().to_lowercase().as_str() {
        "movie" => Some(ServerMediaKind::Movie),
        "series" => Some(ServerMediaKind::Series),
        _ => None,
    }
}

pub(crate) fn imdb_id(value: &str) -> Option<String> {
    let lower = value.trim().to_lowercase();
    let digits = lower.strip_prefix("tt")?;
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())).then(|| lower.clone())
}

pub(crate) fn leading_digits(value: &str) -> Option<String> {
    Some(value.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|d| !d.is_empty())
}

pub(crate) fn item_external_ids(item: &CatalogItemWire) -> TrackingExternalIds {
    let detail = TrackingExternalIds {
        imdb: item.imdb_id.as_deref().and_then(imdb_id),
        tmdb: item.tmdb_id.as_deref().and_then(leading_digits).and_then(|v| v.parse().ok()),
        tvdb: item.tvdb_id.as_deref().and_then(leading_digits),
        ..Default::default()
    };
    detail.merge_missing(&content_id_external_ids(&item.content_id))
}

fn content_id_parts(content_id: &str) -> Option<(String, String)> {
    let pattern = Regex::new(r"^(movie|series)-(tmdb|tvdb|imdb)-([A-Za-z0-9]+)$").ok()?;
    let found = pattern.captures(content_id)?;
    Some((found[2].to_string(), found[3].to_string()))
}

/// Silo names items after the id they were first matched with, e.g. movie-tmdb-603 or series-tvdb-121361.
pub(crate) fn content_id_external_ids(content_id: &str) -> TrackingExternalIds {
    let none = TrackingExternalIds::default();
    let Some((source, id)) = content_id_parts(content_id.trim()) else { return none };
    match source.as_str() {
        "tmdb" => TrackingExternalIds { tmdb: id.parse().ok(), ..none },
        "tvdb" => TrackingExternalIds { tvdb: Some(id), ..none },
        _ => TrackingExternalIds { imdb: Some(id).filter(|v| v.starts_with("tt") && imdb_id(v).is_some()), ..none },
    }
}

/// The content ids Silo would have given a title with `ids`, most likely first.
pub(crate) fn content_id_candidates(kind: ServerMediaKind, ids: &TrackingExternalIds) -> Vec<String> {
    let tmdb = ids.tmdb.map(|v| format!("tmdb-{v}"));
    let imdb = ids.imdb.as_deref().and_then(imdb_id).map(|v| format!("imdb-{v}"));
    let tvdb = ids
        .tvdb
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
        .map(|v| format!("tvdb-{v}"));
    let (prefix, order) = match kind {
        ServerMediaKind::Movie => ("movie", [tmdb, imdb, tvdb]),
        ServerMediaKind::Series => ("series", [tvdb, tmdb, imdb]),
        _ => return Vec::new(),
    };
    order.into_iter().flatten().map(|id| format!("{prefix}-{id}")).collect()
}

/// An episode's content id under a series id such as series-tvdb-121361.
pub(crate) fn episode_content_id(series_id: &str, season: i32, episode: i32) -> Option<String> {
    let rest = series_id.strip_prefix("series-")?;
    content_id_parts(series_id)?;
    Some(format!("episode-{rest}-{season}-{episode}"))
}

fn one_decimal(value: f64) -> String {
    format!("{:?}", (value * 10.0).round() / 10.0)
}

fn seconds(value: Option<f64>) -> i64 {
    value.filter(|v| *v > 0.0).map(|v| (v * 1_000.0) as i64).unwrap_or(0)
}

fn release_info(item: &CatalogItemWire, kind: ServerMediaKind) -> Option<String> {
    let year_of = |d: &str| d.chars().take(4).collect::<String>().parse::<i32>().ok();
    let start = item.year.or_else(|| item.release_date.as_deref().or(item.first_air_date.as_deref()).and_then(year_of))?;
    if kind != ServerMediaKind::Series {
        return Some(start.to_string());
    }
    let end = item.last_air_date.as_deref().and_then(year_of);
    let running = item
        .show_status
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("Continuing") || s.eq_ignore_ascii_case("Returning Series"));
    Some(match end {
        _ if running => format!("{start}\u{2013}"),
        Some(end) if end != start => format!("{start}\u{2013}{end}"),
        _ => start.to_string(),
    })
}

pub(crate) struct SiloMapper {
    origin: String,
    connection_id: String,
}

impl SiloMapper {
    pub fn new(address: &str, connection_id: &str) -> Self {
        let origin = web_url(address).map(|u| origin(&u)).unwrap_or_else(|| address.trim_end_matches('/').to_string());
        Self { origin, connection_id: connection_id.to_string() }
    }

    pub fn reference(&self, content_id: &str) -> String {
        ServerItemRef { connection_id: self.connection_id.clone(), item_id: content_id.to_string() }.encode()
    }

    pub fn artwork(&self, url: Option<&str>) -> Option<String> {
        absolute_url(&self.origin, url)
    }

    /// Silo signs artwork for a few hours; the link names its title so it can be renewed later.
    fn marked(&self, url: Option<&str>, content_id: &str, kind: SiloArtworkKind) -> Option<String> {
        self.artwork(url).map(|u| SiloArtworkLink::mark(&u, &self.connection_id, content_id, kind))
    }

    pub fn preview(&self, item: &CatalogItemWire) -> Option<MetaPreview> {
        let kind = silo_kind(&item.kind)?;
        if item.content_id.trim().is_empty() {
            return None;
        }
        let id = &item.content_id;
        let base = new_preview(self.reference(id), kind.content_type(), item.title.clone()).ok()?;
        Some(MetaPreview {
            poster: self.marked(item.poster_url.as_deref(), id, SiloArtworkKind::Poster),
            banner: self.marked(item.backdrop_url.as_deref(), id, SiloArtworkKind::Backdrop),
            logo: self.marked(item.logo_url.as_deref(), id, SiloArtworkKind::Logo),
            description: item.overview.clone(),
            release_info: item.year.map(|y| y.to_string()),
            raw_release_date: item
                .release_date
                .as_ref()
                .or(item.first_air_date.as_ref())
                .map(|d| d.chars().take(10).collect()),
            imdb_rating: item.rating_imdb.map(one_decimal),
            genres: item.genres.clone(),
            ..base
        })
    }

    pub fn title(&self, item: &CatalogItemWire) -> Option<ServerTitle> {
        self.preview(item).map(|preview| ServerTitle { preview, external_ids: item_external_ids(item) })
    }

    pub fn details(&self, item: &CatalogItemWire, episodes: &[EpisodeWire]) -> ServerResult<MetaDetails> {
        let kind = silo_kind(&item.kind).unwrap_or(ServerMediaKind::Movie);
        let id = &item.content_id;
        let base = new_details(self.reference(id), kind.content_type(), item.title.clone())?;
        let mut cast = Vec::new();
        for person in item.cast.iter().filter(|p| !p.name.trim().is_empty()) {
            let mut entry = new_person(person.name.clone())?;
            entry.role = person.character.clone();
            entry.photo = self.artwork(person.photo_url.as_deref());
            cast.push(entry);
        }
        let job = |p: &PersonWire| p.job.as_deref().unwrap_or("").to_lowercase();
        let mut writers: Vec<String> = Vec::new();
        for person in item.crew.iter().filter(|p| job(p).contains("writ")) {
            if !writers.contains(&person.name) {
                writers.push(person.name.clone());
            }
        }
        let mut videos = Vec::new();
        for episode in episodes {
            videos.push(self.video(episode)?);
        }
        Ok(MetaDetails {
            imdb_id: item_external_ids(item).imdb,
            poster: self.marked(item.poster_url.as_deref(), id, SiloArtworkKind::Poster),
            background: self.marked(item.backdrop_url.as_deref(), id, SiloArtworkKind::Backdrop),
            logo: self.marked(item.logo_url.as_deref(), id, SiloArtworkKind::Logo),
            description: item.overview.clone(),
            release_info: release_info(item, kind),
            last_air_date: item.last_air_date.clone(),
            status: item.show_status.clone(),
            imdb_rating: item.rating_imdb.map(one_decimal),
            age_rating: item.content_rating.clone(),
            runtime: item.runtime.filter(|r| *r > 0).map(|r| format!("{r} min")),
            genres: item.genres.clone(),
            director: item.crew.iter().filter(|p| job(p) == "director").map(|p| p.name.clone()).collect(),
            writer: writers,
            cast,
            country: item.countries.first().cloned(),
            videos,
            ..base
        })
    }

    pub fn video(&self, episode: &EpisodeWire) -> ServerResult<MetaVideo> {
        let base = new_video(self.reference(&episode.content_id), episode.title.clone())?;
        Ok(MetaVideo {
            released: episode.air_date.clone(),
            thumbnail: self.artwork(episode.still_url.as_deref()),
            season: Some(episode.season_number),
            episode: Some(episode.episode_number),
            overview: episode.overview.clone(),
            runtime: episode.runtime.filter(|r| *r > 0),
            ..base
        })
    }

    pub fn user_state(&self, item: &CatalogItemWire) -> Option<ServerUserState> {
        let data = item.user_data.as_ref();
        let played = match data.map(|d| d.played).or_else(|| item.user_state.as_ref().map(|s| s.played)) {
            Some(played) => played,
            None => {
                item.position_seconds?;
                false
            }
        };
        let runtime_ms = item.runtime.map(|r| i64::from(r) * 60_000);
        let duration = seconds(data.and_then(|d| d.duration_seconds).or(item.duration_seconds));
        Some(ServerUserState {
            video_id: self.reference(&item.content_id),
            position_ms: seconds(data.and_then(|d| d.position_seconds).or(item.position_seconds)),
            duration_ms: if duration > 0 { duration } else { runtime_ms.unwrap_or(0) },
            played,
            last_played_epoch_ms: item.progress_updated_at.as_deref().and_then(iso_to_millis),
            season: item.season_number,
            episode: item.episode_number,
            title: Some(item.title.clone()),
        })
    }

    pub fn episode_state(&self, episode: &EpisodeWire) -> Option<ServerUserState> {
        let data = episode.user_data.as_ref()?;
        let duration = seconds(data.duration_seconds);
        Some(ServerUserState {
            video_id: self.reference(&episode.content_id),
            position_ms: seconds(data.position_seconds),
            duration_ms: if duration > 0 {
                duration
            } else {
                episode.runtime.map(|r| i64::from(r) * 60_000).unwrap_or(0)
            },
            played: data.played,
            last_played_epoch_ms: None,
            season: Some(episode.season_number),
            episode: Some(episode.episode_number),
            title: Some(episode.title.clone()),
        })
    }

    /// A continue watching card: an episode (or season) shows its series, a movie itself.
    pub fn resume_title(&self, item: &CatalogItemWire) -> Option<ServerTitle> {
        if !item.kind.eq_ignore_ascii_case("episode") && !item.kind.eq_ignore_ascii_case("season") {
            return self.title(item);
        }
        let series_id = item.series_id.as_deref().filter(|v| !v.trim().is_empty())?;
        let name = item.series_title.clone().unwrap_or_else(|| item.title.clone());
        let base = new_preview(self.reference(series_id), ServerMediaKind::Series.content_type(), name).ok()?;
        let poster = item.series_poster_url.as_deref().or(item.poster_url.as_deref());
        let backdrop = item.series_backdrop_url.as_deref().or(item.backdrop_url.as_deref());
        let preview = MetaPreview {
            poster: self.marked(poster, series_id, SiloArtworkKind::Poster),
            banner: self.marked(backdrop, series_id, SiloArtworkKind::Backdrop),
            logo: self.marked(item.logo_url.as_deref(), series_id, SiloArtworkKind::Logo),
            description: item.overview.clone(),
            ..base
        };
        Some(ServerTitle { preview, external_ids: content_id_external_ids(series_id) })
    }

    pub fn candidates(&self, content_id: &str, versions: &[WatchVersionWire]) -> Vec<ServerCandidate> {
        let item = ServerItemRef { connection_id: self.connection_id.clone(), item_id: content_id.to_string() };
        let usable: Vec<&WatchVersionWire> = versions.iter().filter(|v| !v.file_id.trim().is_empty()).collect();
        usable
            .iter()
            .map(|version| {
                let edition = version.edition_raw.as_deref().map(str::trim).filter(|v| !v.is_empty());
                let audio = version.audio_tracks.iter().find(|t| t.is_default).or_else(|| version.audio_tracks.first());
                let container = Some(&version.container).filter(|c| !c.trim().is_empty()).map(|c| {
                    let upper = c.to_uppercase();
                    if upper == "MATROSKA" {
                        "MKV".to_string()
                    } else {
                        upper
                    }
                });
                let description = [video_label(version), audio.map(audio_label), container]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" \u{2022} ");
                ServerCandidate {
                    target: ServerPlaybackTarget { item: item.clone(), media_source_id: Some(version.file_id.clone()) },
                    title: edition.filter(|_| usable.len() > 1).map(str::to_string).unwrap_or_else(|| {
                        if version.resolution.trim().is_empty() {
                            version.container.to_uppercase()
                        } else {
                            version.resolution.clone()
                        }
                    }),
                    description: Some(description).filter(|d| !d.trim().is_empty()),
                    filename: version.file_name.clone(),
                    size_bytes: version.file_size.filter(|s| *s > 0),
                }
            })
            .collect()
    }

    pub fn index_entry(&self, item: &CatalogItemWire) -> ServerIndexEntry {
        ServerIndexEntry { item_id: item.content_id.clone(), ids: item_external_ids(item), year: item.year }
    }
}
