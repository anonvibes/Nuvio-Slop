//! Port of PlexMapper.kt: turns Plex Media Server replies into the app's titles.

use regex::Regex;

use crate::content::{MetaDetails, MetaVideo};
use crate::home::MetaPreview;
use crate::servers::http_util::{new_details, new_person, new_preview, new_video};
use crate::servers::server_models::*;
use crate::servers::server_provider::{ServerIndexEntry, ServerResult};
use crate::tracking::TrackingExternalIds;

use super::plex_artwork::PlexArtworkLink;
use super::plex_models::*;

const POSTER: (i32, i32) = (400, 600);
const BACKDROP: (i32, i32) = (1920, 1080);
const LOGO: (i32, i32) = (800, 310);
const STILL: (i32, i32) = (640, 360);

pub(crate) fn plex_kind(kind: &str) -> Option<ServerMediaKind> {
    match kind.trim().to_lowercase().as_str() {
        "movie" => Some(ServerMediaKind::Movie),
        "show" => Some(ServerMediaKind::Series),
        _ => None,
    }
}

/// Plex's item type number for a library kind.
pub(crate) fn plex_type_number(kind: ServerMediaKind) -> Option<&'static str> {
    match kind {
        ServerMediaKind::Movie => Some("1"),
        ServerMediaKind::Series => Some("2"),
        _ => None,
    }
}

fn logo(item: &MetadataWire) -> Option<&String> {
    item.images.iter().find(|i| i.kind == "clearLogo").map(|i| &i.url)
}

fn rating(item: &MetadataWire) -> Option<String> {
    item.audience_rating.or(item.rating).map(|v| format!("{:?}", (v * 10.0).round() / 10.0))
}

fn tags(list: &[TagWire]) -> Vec<String> {
    list.iter().filter_map(|t| t.tag.clone()).collect()
}

fn minutes(duration: Option<i64>) -> Option<i32> {
    duration.filter(|d| *d > 0).map(|d| ((d / 60_000) as i32).max(1))
}

pub(crate) struct PlexMapper<'a> {
    pub address: &'a str,
    pub connection_id: &'a str,
}

impl PlexMapper<'_> {
    fn reference(&self, rating_key: &str) -> String {
        ServerItemRef { connection_id: self.connection_id.to_string(), item_id: rating_key.to_string() }.encode()
    }

    fn artwork(&self, path: Option<&String>, size: (i32, i32)) -> Option<String> {
        let value = path?.trim();
        if value.is_empty() {
            return None;
        }
        PlexArtworkLink::picture(self.address, self.connection_id, value, size.0, size.1)
    }

    pub fn preview(&self, item: &MetadataWire) -> Option<MetaPreview> {
        let kind = plex_kind(&item.kind)?;
        if item.rating_key.trim().is_empty() {
            return None;
        }
        let base = new_preview(self.reference(&item.rating_key), kind.content_type(), item.title.clone()).ok()?;
        Some(MetaPreview {
            poster: self.artwork(item.thumb.as_ref(), POSTER),
            banner: self.artwork(item.art.as_ref(), BACKDROP),
            logo: self.artwork(logo(item), LOGO),
            description: item.summary.clone(),
            release_info: item.year.map(|y| y.to_string()),
            raw_release_date: item.originally_available_at.as_ref().map(|d| d.chars().take(10).collect()),
            imdb_rating: rating(item),
            genres: tags(&item.genres),
            ..base
        })
    }

    pub fn title(&self, item: &MetadataWire) -> Option<ServerTitle> {
        self.preview(item).map(|preview| ServerTitle { preview, external_ids: external_ids(item) })
    }

    /// A Continue watching card: an episode shows its show, a movie itself.
    pub fn resume_title(&self, item: &MetadataWire) -> Option<ServerTitle> {
        if item.kind != "episode" {
            return self.title(item);
        }
        let show_key = item.grandparent_rating_key.as_ref().filter(|k| !k.trim().is_empty())?;
        let name = item.grandparent_title.clone().unwrap_or_else(|| item.title.clone());
        let base = new_preview(self.reference(show_key), ServerMediaKind::Series.content_type(), name).ok()?;
        let preview = MetaPreview {
            poster: self.artwork(item.grandparent_thumb.as_ref().or(item.thumb.as_ref()), POSTER),
            banner: self.artwork(item.grandparent_art.as_ref().or(item.art.as_ref()), BACKDROP),
            description: item.summary.clone(),
            ..base
        };
        Some(ServerTitle { preview, external_ids: TrackingExternalIds::default() })
    }

    pub fn details(&self, item: &MetadataWire, episodes: &[MetadataWire]) -> ServerResult<MetaDetails> {
        let kind = plex_kind(&item.kind).unwrap_or(ServerMediaKind::Movie);
        let base = new_details(self.reference(&item.rating_key), kind.content_type(), item.title.clone())?;
        let mut cast = Vec::new();
        for role in item.roles.iter().filter(|r| !r.tag.trim().is_empty()) {
            let mut person = new_person(role.tag.clone())?;
            person.role = role.role.clone();
            person.photo = role.thumb.clone().filter(|t| t.starts_with("http"));
            cast.push(person);
        }
        let mut videos = Vec::new();
        for episode in episodes {
            videos.extend(self.video(episode)?);
        }
        Ok(MetaDetails {
            imdb_id: external_ids(item).imdb,
            poster: self.artwork(item.thumb.as_ref(), POSTER),
            background: self.artwork(item.art.as_ref(), BACKDROP),
            logo: self.artwork(logo(item), LOGO),
            description: item.summary.clone(),
            release_info: item.year.map(|y| y.to_string()),
            imdb_rating: rating(item),
            age_rating: item.content_rating.clone(),
            runtime: minutes(item.duration).map(|m| format!("{m} min")),
            genres: tags(&item.genres),
            director: tags(&item.directors),
            writer: tags(&item.writers),
            cast,
            country: item.countries.first().and_then(|c| c.tag.clone()),
            videos,
            ..base
        })
    }

    fn video(&self, episode: &MetadataWire) -> ServerResult<Option<MetaVideo>> {
        if episode.rating_key.trim().is_empty() {
            return Ok(None);
        }
        let base = new_video(self.reference(&episode.rating_key), episode.title.clone())?;
        Ok(Some(MetaVideo {
            released: episode.originally_available_at.clone(),
            thumbnail: self.artwork(episode.thumb.as_ref(), STILL),
            season: episode.parent_index,
            episode: episode.index,
            overview: episode.summary.clone(),
            runtime: minutes(episode.duration),
            ..base
        }))
    }

    pub fn user_state(&self, item: &MetadataWire) -> ServerUserState {
        let duration = item.duration.or_else(|| item.media.first().and_then(|m| m.duration)).unwrap_or(0);
        let position = item.view_offset.unwrap_or(0).max(0);
        let episode = item.kind == "episode";
        ServerUserState {
            video_id: self.reference(&item.rating_key),
            position_ms: position,
            duration_ms: duration.max(0),
            played: item.view_count.unwrap_or(0) > 0 && position == 0,
            last_played_epoch_ms: item.last_viewed_at.filter(|v| *v > 0).map(|v| v * 1_000),
            season: item.parent_index.filter(|_| episode),
            episode: item.index.filter(|_| episode),
            title: Some(item.title.clone()),
        }
    }

    pub fn candidates(&self, item: &MetadataWire) -> Vec<ServerCandidate> {
        let item_ref =
            ServerItemRef { connection_id: self.connection_id.to_string(), item_id: item.rating_key.clone() };
        let several = item.media.len() > 1;
        item.media
            .iter()
            .filter_map(|media| {
                let part = media.parts.first()?;
                let present = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
                let version = present(&media.title).or_else(|| present(&item.edition_title));
                let video = part
                    .streams
                    .iter()
                    .find(|s| s.stream_type == STREAM_VIDEO)
                    .and_then(|s| present(&s.display_title))
                    .or_else(|| media.video_codec.as_ref().map(|c| c.to_uppercase()));
                let audio = media.audio_codec.as_deref().map(audio_codec_label).map(|codec| match media.audio_channels {
                    Some(channels) => format!("{codec} {}", channel_label(channels)),
                    None => codec,
                });
                let container = media.container.as_ref().map(|c| c.to_uppercase()).map(|c| {
                    if c == "MATROSKA" {
                        "MKV".to_string()
                    } else {
                        c
                    }
                });
                let description = [video, audio, container].into_iter().flatten().collect::<Vec<_>>().join(" \u{2022} ");
                Some(ServerCandidate {
                    target: ServerPlaybackTarget { item: item_ref.clone(), media_source_id: Some(part.id.to_string()) },
                    title: version.filter(|_| several).unwrap_or_else(|| media_label(media)),
                    description: Some(description).filter(|d| !d.trim().is_empty()),
                    filename: part.file.as_ref().map(|f| {
                        let name = f.rsplit('/').next().unwrap_or(f);
                        name.rsplit('\\').next().unwrap_or(name).to_string()
                    }),
                    size_bytes: part.size.filter(|s| *s > 0),
                })
            })
            .collect()
    }

    pub fn index_entry(&self, item: &MetadataWire) -> ServerIndexEntry {
        ServerIndexEntry { item_id: item.rating_key.clone(), ids: external_ids(item), year: item.year }
    }
}

fn media_label(media: &MediaWire) -> String {
    match (&media.video_resolution, &media.container) {
        (Some(resolution), _) if !resolution.trim().is_empty() => {
            let upper = resolution.to_uppercase();
            if upper.chars().all(|c| c.is_ascii_digit()) {
                format!("{upper}p")
            } else {
                upper
            }
        }
        (_, Some(container)) if !container.trim().is_empty() => container.to_uppercase(),
        _ => "Plex".to_string(),
    }
}

fn audio_codec_label(codec: &str) -> String {
    match codec.to_lowercase().as_str() {
        "dca" => "DTS".into(),
        "dca-ma" => "DTS-HD MA".into(),
        "truehd" => "TrueHD".into(),
        "eac3" => "E-AC-3".into(),
        "ac3" => "AC-3".into(),
        _ => codec.to_uppercase(),
    }
}

fn channel_label(channels: i32) -> String {
    match channels {
        1 => "1.0".into(),
        2 => "2.0".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        _ => format!("{channels}ch"),
    }
}

fn leading_digits(text: &str) -> Option<String> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

fn imdb_id(value: &str) -> Option<String> {
    let lower = value.to_lowercase();
    let rest = lower.strip_prefix("tt")?;
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())).then_some(lower)
}

/// imdb://, tmdb:// and tvdb:// from the Guid list; older agents only have the guid field.
pub(crate) fn external_ids(item: &MetadataWire) -> TrackingExternalIds {
    let id = |scheme: &str| {
        let prefix = format!("{scheme}://");
        item.guids.iter().find_map(|guid| {
            let value = guid.id.as_ref()?;
            if !value.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(&prefix)) {
                return None;
            }
            Some(value[prefix.len()..].trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    let from_list = TrackingExternalIds {
        imdb: id("imdb").and_then(|v| imdb_id(&v)),
        tmdb: id("tmdb").and_then(|v| leading_digits(&v)).and_then(|v| v.parse().ok()),
        tvdb: id("tvdb").and_then(|v| leading_digits(&v)),
        ..Default::default()
    };
    from_list.merge_missing(&legacy_guid_ids(item.guid.as_deref()))
}

pub(crate) fn legacy_guid_ids(guid: Option<&str>) -> TrackingExternalIds {
    let none = TrackingExternalIds::default();
    let Ok(pattern) = Regex::new(r"(?i)^com\.plexapp\.agents\.([a-z0-9]+)://([^/?]+)") else { return none };
    let Some(found) = pattern.captures(guid.unwrap_or("").trim()) else { return none };
    let agent = found[1].to_lowercase();
    let value = &found[2];
    let number = |text: &str| leading_digits(text).and_then(|v| v.parse::<i64>().ok());
    match agent.as_str() {
        "imdb" => TrackingExternalIds { imdb: imdb_id(value), ..none },
        "themoviedb" | "tmdb" => TrackingExternalIds { tmdb: number(value), ..none },
        "thetvdb" | "tvdb" | "thetvdbdvdorder" => TrackingExternalIds { tvdb: leading_digits(value), ..none },
        "hama" => {
            let (source, id) = value.split_once('-').unwrap_or((value, ""));
            let source = source.to_lowercase();
            if source == "anidb" || source == "anidb2" {
                TrackingExternalIds { anidb: number(id), ..none }
            } else if source.starts_with("tvdb") {
                TrackingExternalIds { tvdb: leading_digits(id), ..none }
            } else if source == "tmdb" {
                TrackingExternalIds { tmdb: number(id), ..none }
            } else if source == "imdb" {
                TrackingExternalIds { imdb: imdb_id(id), ..none }
            } else {
                none
            }
        }
        _ => none,
    }
}
