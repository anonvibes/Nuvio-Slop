//! Port of features/tracking/TrackingMedia.kt (interfaces only).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingMediaKind { Movie, Show, Anime }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackingExternalIds {
    pub imdb: Option<String>,
    pub tmdb: Option<i64>,
    pub tvdb: Option<String>,
    pub trakt: Option<i64>,
    pub simkl: Option<i64>,
    pub mal: Option<i64>,
    pub anidb: Option<i64>,
    pub anilist: Option<i64>,
    pub kitsu: Option<i64>,
    pub mdblist: Option<String>,
}

impl TrackingExternalIds {
    pub fn has_any(&self) -> bool { todo!() }
    pub fn merge_missing(&self, _other: &TrackingExternalIds) -> TrackingExternalIds { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingEpisode {
    #[serde(default)] pub season: Option<i32>,
    pub number: i32,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub tmdb_id: Option<i64>,
    #[serde(default)] pub tvdb_id: Option<i64>,
    #[serde(default)] pub uses_tvdb_season_mapping: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingCatalogReference {
    pub content_id: String,
    pub content_type: String,
    #[serde(default)] pub video_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingMediaReference {
    pub kind: TrackingMediaKind,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub year: Option<i32>,
    #[serde(default)] pub ids: TrackingExternalIds,
    #[serde(default)] pub episode: Option<TrackingEpisode>,
    #[serde(default)] pub catalog: Option<TrackingCatalogReference>,
    #[serde(default)] pub poster_url: Option<String>,
}

impl TrackingMediaReference {
    pub fn has_resolvable_identity(&self) -> bool { todo!() }
    pub fn stable_key(&self) -> String { todo!() }
}

pub fn parse_tracking_external_ids(_raw_value: Option<&str>) -> TrackingExternalIds { todo!() }

pub fn tracking_media_kind(_content_type: &str, _ids: &TrackingExternalIds) -> TrackingMediaKind { todo!() }

pub fn extract_tracking_year(_value: Option<&str>) -> Option<i32> { todo!() }

/// Mirrors Kotlin `buildTrackingMediaReference` (parameter order kept).
#[allow(clippy::too_many_arguments)]
pub fn build_tracking_media_reference(
    _content_type: &str,
    _parent_meta_id: &str,
    _video_id: Option<&str>,
    _title: Option<&str>,
    _release_info: Option<&str>,
    _season_number: Option<i32>,
    _episode_number: Option<i32>,
    _episode_title: Option<&str>,
) -> TrackingMediaReference { todo!() }
