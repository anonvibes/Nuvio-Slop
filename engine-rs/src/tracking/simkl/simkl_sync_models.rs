//! SimklSyncModels.kt (and the status definitions of SimklLibraryProjection.kt).
//! The snapshot JSON is Kotlin's: defaults written, nulls left out.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::tracking::tracking_writes::TrackingListStatus;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SimklMediaType {
    #[default]
    #[serde(rename = "shows")] Shows,
    #[serde(rename = "movies")] Movies,
    #[serde(rename = "anime")] Anime,
}
impl SimklMediaType {
    pub const ENTRIES: [SimklMediaType; 3] = [Self::Shows, Self::Movies, Self::Anime];
    pub fn api_value(&self) -> &'static str { match self { Self::Shows => "shows", Self::Movies => "movies", Self::Anime => "anime" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SimklListStatus {
    #[serde(rename = "watching")] Watching,
    #[serde(rename = "plantowatch")] PlanToWatch,
    #[serde(rename = "hold")] OnHold,
    #[serde(rename = "completed")] Completed,
    #[serde(rename = "dropped")] Dropped,
}
impl SimklListStatus {
    pub const ENTRIES: [SimklListStatus; 5] = [Self::Watching, Self::PlanToWatch, Self::OnHold, Self::Completed, Self::Dropped];
    pub fn api_value(&self) -> &'static str {
        match self {
            Self::Watching => "watching",
            Self::PlanToWatch => "plantowatch",
            Self::OnHold => "hold",
            Self::Completed => "completed",
            Self::Dropped => "dropped",
        }
    }
}

macro_rules! model {
    ($(#[$meta:meta])* pub struct $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name { $($body)* }
    };
}

model!(pub struct SimklMedia {
    #[serde(skip_serializing_if = "Option::is_none")] pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub poster: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub runtime: Option<i32>,
    pub ids: Map<String, Value>,
});

model!(pub struct SimklEpisodeMapping {
    #[serde(skip_serializing_if = "Option::is_none")] pub season: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub episode: Option<i32>,
});

model!(pub struct SimklEpisode {
    #[serde(skip_serializing_if = "Option::is_none")] pub number: Option<i32>,
    #[serde(rename = "watched_at", skip_serializing_if = "Option::is_none")] pub watched_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub tvdb: Option<SimklEpisodeMapping>,
});

model!(pub struct SimklSeason {
    #[serde(skip_serializing_if = "Option::is_none")] pub number: Option<i32>,
    pub episodes: Vec<SimklEpisode>,
});

model!(pub struct SimklLibraryEntry {
    #[serde(rename = "mediaType")] pub media_type: SimklMediaType,
    #[serde(rename = "localPosterUrl", skip_serializing_if = "Option::is_none")] pub local_poster_url: Option<String>,
    #[serde(rename = "added_to_watchlist_at", skip_serializing_if = "Option::is_none")] pub added_to_watchlist_at: Option<String>,
    #[serde(rename = "last_watched_at", skip_serializing_if = "Option::is_none")] pub last_watched_at: Option<String>,
    #[serde(rename = "user_rated_at", skip_serializing_if = "Option::is_none")] pub user_rated_at: Option<String>,
    #[serde(rename = "user_rating", skip_serializing_if = "Option::is_none")] pub user_rating: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub status: Option<SimklListStatus>,
    #[serde(rename = "watched_episodes_count")] pub watched_episodes_count: i32,
    #[serde(skip_serializing_if = "Option::is_none")] pub show: Option<SimklMedia>,
    #[serde(skip_serializing_if = "Option::is_none")] pub movie: Option<SimklMedia>,
    #[serde(rename = "anime_type", skip_serializing_if = "Option::is_none")] pub anime_type: Option<String>,
    pub seasons: Vec<SimklSeason>,
});

/// Kotlin `idValue`. A JSON null counts as absent.
pub fn id_value(ids: &Map<String, Value>, key: &str) -> Option<String> {
    let text = match ids.get(key)? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub fn simkl_id_value(ids: &Map<String, Value>) -> Option<String> {
    id_value(ids, "simkl").or_else(|| id_value(ids, "simkl_id"))
}

fn stable_media_id(ids: &Map<String, Value>) -> Option<String> {
    if let Some(id) = simkl_id_value(ids) {
        return Some(format!("simkl:{id}"));
    }
    ["imdb", "tmdb", "tvdb", "mal", "anidb", "anilist", "kitsu"]
        .into_iter()
        .find_map(|key| id_value(ids, key).map(|value| format!("{key}:{value}")))
}

impl SimklLibraryEntry {
    pub fn media(&self) -> Option<&SimklMedia> { self.movie.as_ref().or(self.show.as_ref()) }
    pub fn stable_key(&self) -> Option<String> {
        self.media().and_then(|m| stable_media_id(&m.ids)).map(|id| format!("{}:{id}", self.media_type.api_value()))
    }
    /// A regular movie or an anime movie.
    pub fn is_movie_entry(&self) -> bool {
        self.media_type == SimklMediaType::Movies
            || (self.media_type == SimklMediaType::Anime && self.anime_type.as_deref() == Some("movie"))
    }
}

model!(pub struct SimklAllItemsResponse {
    pub shows: Option<Vec<SimklLibraryEntry>>,
    pub movies: Option<Vec<SimklLibraryEntry>>,
    pub anime: Option<Vec<SimklLibraryEntry>>,
});

impl SimklAllItemsResponse {
    fn bucket(&self, media_type: SimklMediaType) -> Option<&Vec<SimklLibraryEntry>> {
        match media_type {
            SimklMediaType::Shows => self.shows.as_ref(),
            SimklMediaType::Movies => self.movies.as_ref(),
            SimklMediaType::Anime => self.anime.as_ref(),
        }
    }
    pub fn entries_for(&self, media_type: SimklMediaType) -> Vec<SimklLibraryEntry> {
        self.bucket(media_type)
            .map(|list| list.iter().map(|e| SimklLibraryEntry { media_type, ..e.clone() }).collect())
            .unwrap_or_default()
    }
    pub fn present_types(&self) -> Vec<SimklMediaType> {
        SimklMediaType::ENTRIES.into_iter().filter(|t| self.bucket(*t).is_some()).collect()
    }
}

model!(pub struct SimklActivitySettings {
    #[serde(skip_serializing_if = "Option::is_none")] pub all: Option<String>,
});

model!(pub struct SimklActivityDomain {
    #[serde(skip_serializing_if = "Option::is_none")] pub all: Option<String>,
    #[serde(rename = "rated_at", skip_serializing_if = "Option::is_none")] pub rated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub playback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub plantowatch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub watching: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub completed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub hold: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub dropped: Option<String>,
    #[serde(rename = "removed_from_list", skip_serializing_if = "Option::is_none")] pub removed_from_list: Option<String>,
});

model!(pub struct SimklActivities {
    #[serde(skip_serializing_if = "Option::is_none")] pub all: Option<String>,
    pub settings: SimklActivitySettings,
    #[serde(rename = "tv_shows")] pub tv_shows: SimklActivityDomain,
    pub movies: SimklActivityDomain,
    pub anime: SimklActivityDomain,
});

impl SimklActivities {
    pub fn domain(&self, media_type: SimklMediaType) -> &SimklActivityDomain {
        match media_type {
            SimklMediaType::Shows => &self.tv_shows,
            SimklMediaType::Movies => &self.movies,
            SimklMediaType::Anime => &self.anime,
        }
    }
}

model!(pub struct SimklPlaybackEpisode {
    #[serde(skip_serializing_if = "Option::is_none")] pub season: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub number: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub title: Option<String>,
    #[serde(rename = "tvdb_season", skip_serializing_if = "Option::is_none")] pub tvdb_season: Option<i32>,
    #[serde(rename = "tvdb_number", skip_serializing_if = "Option::is_none")] pub tvdb_number: Option<i32>,
});

model!(pub struct SimklPlaybackSession {
    #[serde(skip_serializing_if = "Option::is_none")] pub id: Option<i64>,
    pub progress: f64,
    #[serde(rename = "paused_at", skip_serializing_if = "Option::is_none")] pub paused_at: Option<String>,
    #[serde(rename = "watched_at", skip_serializing_if = "Option::is_none")] pub watched_at: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")] pub r#type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub episode: Option<SimklPlaybackEpisode>,
    #[serde(skip_serializing_if = "Option::is_none")] pub show: Option<SimklMedia>,
    #[serde(skip_serializing_if = "Option::is_none")] pub anime: Option<SimklMedia>,
    #[serde(skip_serializing_if = "Option::is_none")] pub movie: Option<SimklMedia>,
});

impl SimklPlaybackSession {
    pub fn media(&self) -> Option<&SimklMedia> { self.movie.as_ref().or(self.anime.as_ref()).or(self.show.as_ref()) }
    pub fn media_type(&self) -> SimklMediaType {
        if self.movie.is_some() {
            SimklMediaType::Movies
        } else if self.anime.is_some() {
            SimklMediaType::Anime
        } else {
            SimklMediaType::Shows
        }
    }
}

model!(pub struct SimklSyncSnapshot {
    #[serde(rename = "isInitialized")] pub is_initialized: bool,
    #[serde(skip_serializing_if = "Option::is_none")] pub watermark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub activities: Option<SimklActivities>,
    pub entries: Vec<SimklLibraryEntry>,
    pub playback: Vec<SimklPlaybackSession>,
    #[serde(rename = "lastSyncedAtEpochMs", skip_serializing_if = "Option::is_none")] pub last_synced_at_epoch_ms: Option<i64>,
    #[serde(rename = "lastCheckedAtEpochMs", skip_serializing_if = "Option::is_none")] pub last_checked_at_epoch_ms: Option<i64>,
});

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SimklSyncUiState {
    pub snapshot: SimklSyncSnapshot,
    pub is_loading: bool,
    pub has_loaded: bool,
    pub error_message: Option<String>,
    pub projection_version: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SimklLibraryStatusDefinition {
    pub status: SimklListStatus,
    pub key: String,
    pub title: String,
    pub tracking_status: TrackingListStatus,
    pub supported_content_types: Vec<String>,
    pub is_membership_destination: bool,
}

/// Kotlin `simklLibraryStatusDefinitions`.
pub fn simkl_library_status_definitions() -> Vec<SimklLibraryStatusDefinition> {
    let definition = |status: SimklListStatus, title: &str, tracking_status, types: &[&str], destination| SimklLibraryStatusDefinition {
        status,
        key: format!("simkl:status:{}", status.api_value()),
        title: title.to_string(),
        tracking_status,
        supported_content_types: types.iter().map(|t| t.to_string()).collect(),
        is_membership_destination: destination,
    };
    let all: &[&str] = &["movie", "series", "anime"];
    let shows: &[&str] = &["series", "anime"];
    vec![
        definition(SimklListStatus::Watching, "Watching", TrackingListStatus::Watching, shows, true),
        definition(SimklListStatus::PlanToWatch, "Plan to Watch", TrackingListStatus::PlanToWatch, all, true),
        definition(SimklListStatus::OnHold, "On Hold", TrackingListStatus::OnHold, shows, true),
        definition(SimklListStatus::Completed, "Completed", TrackingListStatus::Completed, all, false),
        definition(SimklListStatus::Dropped, "Dropped", TrackingListStatus::Dropped, all, true),
    ]
}
