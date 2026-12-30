//! SimklScrobbleResult.kt.
use serde_json::{Map, Value};

use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};
use crate::tracking::tracking_writes::{TrackingScrobbleAction, TrackingScrobbleEvent};

use super::simkl_api_client::SimklApiResponse;
use super::simkl_mutation_receipt::{int_value, payload, string_value};
use super::simkl_mutation_repository::to_simkl_json_object;
use super::simkl_projections::parse_simkl_utc_epoch_ms;
use super::simkl_sync_models::{SimklMedia, SimklMediaType, SimklPlaybackEpisode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklScrobbleOutcome { Start, Pause, Scrobble }

#[derive(Clone, Debug, PartialEq)]
pub struct SimklScrobbleResult {
    pub outcome: SimklScrobbleOutcome,
    pub playback_id: Option<i64>,
    pub progress: f64,
    pub media_type: SimklMediaType,
    pub media: SimklMedia,
    pub episode: Option<SimklPlaybackEpisode>,
    pub watched_at: Option<String>,
}

pub fn to_simkl_scrobble_result(
    response: &SimklApiResponse,
    requested_action: TrackingScrobbleAction,
    event: &TrackingScrobbleEvent,
) -> SimklScrobbleResult {
    let payload = payload(&response.body);
    let response_type = response_media_type(&payload);
    let media_type = response_type.unwrap_or_else(|| to_simkl_media_type(event.media.kind));
    let response_media = response_type.and_then(|t| {
        let key = match t {
            SimklMediaType::Movies => "movie",
            SimklMediaType::Shows => "show",
            SimklMediaType::Anime => "anime",
        };
        payload.get(key).and_then(|v| serde_json::from_value::<SimklMedia>(v.clone()).ok())
    });
    let fallback = to_simkl_media(&event.media);
    let episode = scrobble_episode(&payload, event);
    let progress = string_value(&payload, "progress")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(event.progress_percent)
        .clamp(0.0, 100.0);
    let outcome = if response.is_soft_success && response.status == 409 {
        SimklScrobbleOutcome::Scrobble
    } else {
        string_value(&payload, "action")
            .and_then(|a| match a.to_lowercase().as_str() {
                "start" => Some(SimklScrobbleOutcome::Start),
                "pause" => Some(SimklScrobbleOutcome::Pause),
                "scrobble" => Some(SimklScrobbleOutcome::Scrobble),
                _ => None,
            })
            .unwrap_or_else(|| match requested_action {
                TrackingScrobbleAction::Start => SimklScrobbleOutcome::Start,
                TrackingScrobbleAction::Pause => SimklScrobbleOutcome::Pause,
                TrackingScrobbleAction::Stop if progress >= 80.0 => SimklScrobbleOutcome::Scrobble,
                TrackingScrobbleAction::Stop => SimklScrobbleOutcome::Pause,
            })
    };
    let long = |key: &str| string_value(&payload, key).and_then(|v| v.parse::<i64>().ok());
    SimklScrobbleResult {
        outcome,
        playback_id: long("id").or_else(|| long("sid")),
        progress,
        media_type,
        media: match response_media {
            Some(media) => merge_missing(&media, Some(&fallback)),
            None => fallback,
        },
        episode,
        watched_at: string_value(&payload, "watched_at").filter(|v| parse_simkl_utc_epoch_ms(Some(v)).is_some()),
    }
}

/// Fills blanks from `fallback`; the ids are merged with this media's values winning.
pub fn merge_missing(media: &SimklMedia, fallback: Option<&SimklMedia>) -> SimklMedia {
    let Some(fallback) = fallback else { return media.clone() };
    let text = |a: &Option<String>, b: &Option<String>| a.clone().filter(|s| !s.trim().is_empty()).or_else(|| b.clone());
    let mut ids = fallback.ids.clone();
    for (key, value) in &media.ids {
        ids.insert(key.clone(), value.clone());
    }
    SimklMedia {
        title: text(&media.title, &fallback.title),
        poster: text(&media.poster, &fallback.poster),
        year: media.year.or(fallback.year),
        runtime: media.runtime.or(fallback.runtime),
        ids,
    }
}

fn response_media_type(payload: &Map<String, Value>) -> Option<SimklMediaType> {
    let object = |key: &str| payload.get(key).is_some_and(Value::is_object);
    if object("movie") {
        Some(SimklMediaType::Movies)
    } else if object("anime") {
        Some(SimklMediaType::Anime)
    } else if object("show") {
        Some(SimklMediaType::Shows)
    } else {
        None
    }
}

fn scrobble_episode(payload: &Map<String, Value>, event: &TrackingScrobbleEvent) -> Option<SimklPlaybackEpisode> {
    let from_response = payload.get("episode").and_then(|v| serde_json::from_value::<SimklPlaybackEpisode>(v.clone()).ok());
    let base = from_response.or_else(|| {
        event.media.episode.as_ref().map(|e| SimklPlaybackEpisode {
            season: e.season,
            number: Some(e.number),
            title: e.title.clone(),
            ..Default::default()
        })
    })?;
    Some(SimklPlaybackEpisode {
        tvdb_season: base.tvdb_season.or_else(|| int_value(payload, "tvdb_season")),
        tvdb_number: base.tvdb_number.or_else(|| int_value(payload, "tvdb_number")),
        ..base
    })
}

pub fn to_simkl_media(reference: &TrackingMediaReference) -> SimklMedia {
    SimklMedia {
        title: reference.title.clone().filter(|t| !t.trim().is_empty()),
        year: reference.year,
        ids: to_simkl_json_object(&reference.ids).unwrap_or_default(),
        ..Default::default()
    }
}

pub fn to_simkl_media_type(kind: TrackingMediaKind) -> SimklMediaType {
    match kind {
        TrackingMediaKind::Movie => SimklMediaType::Movies,
        TrackingMediaKind::Show => SimklMediaType::Shows,
        TrackingMediaKind::Anime => SimklMediaType::Anime,
    }
}
