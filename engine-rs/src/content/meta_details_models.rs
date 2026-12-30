//! MetaDetailsModels.kt, PersonDetail.kt, EpisodeRatingsVisibility.kt (stage 1: types).
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::home::MetaPreview;
use crate::streams::StreamItem;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaDetails {
    pub id: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub name: String,
    #[serde(default)] pub imdb_id: Option<String>,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub background: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub release_info: Option<String>,
    #[serde(default)] pub last_air_date: Option<String>,
    #[serde(default)] pub released: Option<String>,
    #[serde(default)] pub tmdb_release_window: Option<MetaReleaseWindow>,
    #[serde(default)] pub status: Option<String>,
    #[serde(default)] pub imdb_rating: Option<String>,
    #[serde(default)] pub age_rating: Option<String>,
    #[serde(default)] pub runtime: Option<String>,
    #[serde(default)] pub external_ratings: Vec<MetaExternalRating>,
    #[serde(default)] pub genres: Vec<String>,
    #[serde(default)] pub director: Vec<String>,
    #[serde(default)] pub writer: Vec<String>,
    #[serde(default)] pub cast: Vec<MetaPerson>,
    #[serde(default)] pub production_companies: Vec<MetaCompany>,
    #[serde(default)] pub networks: Vec<MetaCompany>,
    #[serde(default)] pub country: Option<String>,
    #[serde(default)] pub awards: Option<String>,
    #[serde(default)] pub language: Option<String>,
    #[serde(default)] pub website: Option<String>,
    #[serde(default)] pub has_scheduled_videos: bool,
    #[serde(default)] pub default_video_id: Option<String>,
    #[serde(default)] pub more_like_this: Vec<MetaPreview>,
    #[serde(default)] pub more_like_this_source: Option<MoreLikeThisSource>,
    #[serde(default)] pub collection_name: Option<String>,
    #[serde(default)] pub collection_items: Vec<MetaPreview>,
    #[serde(default)] pub trailers: Vec<MetaTrailer>,
    #[serde(default)] pub links: Vec<MetaLink>,
    #[serde(default)] pub season_posters: BTreeMap<i32, String>,
    #[serde(default)] pub videos: Vec<MetaVideo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoreLikeThisSource { Tmdb, Simkl }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaExternalRating {
    pub source: String,
    pub value: f64,
    #[serde(default)] pub is_certified: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaTrailer {
    pub id: String,
    pub key: String,
    pub name: String,
    pub site: String,
    #[serde(default)] pub size: Option<i32>,
    #[serde(rename = "type", default = "default_trailer_type")] pub type_: String,
    #[serde(default)] pub official: bool,
    #[serde(default)] pub published_at: Option<String>,
    #[serde(default)] pub season_number: Option<i32>,
    #[serde(default)] pub display_name: Option<String>,
    #[serde(rename = "iso6391", default)] pub iso6391: Option<String>,
}

fn default_trailer_type() -> String { "Trailer".to_string() }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaPerson {
    pub name: String,
    #[serde(default)] pub role: Option<String>,
    #[serde(default)] pub photo: Option<String>,
    #[serde(default)] pub tmdb_id: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaCompany {
    pub name: String,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub tmdb_id: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaLink {
    pub name: String,
    pub category: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaVideo {
    pub id: String,
    pub title: String,
    #[serde(default)] pub released: Option<String>,
    #[serde(default = "default_true")] pub available: bool,
    #[serde(default)] pub thumbnail: Option<String>,
    #[serde(default)] pub season_poster: Option<String>,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub overview: Option<String>,
    #[serde(default)] pub runtime: Option<i32>,
    #[serde(default)] pub rating: Option<f64>,
    #[serde(default)] pub streams: Vec<StreamItem>,
    #[serde(default)] pub imdb_id: Option<String>,
    #[serde(default)] pub imdb_season: Option<i32>,
    #[serde(default)] pub imdb_episode: Option<i32>,
}

fn default_true() -> bool { true }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaDetailsUiState {
    pub is_loading: bool,
    pub meta: Option<MetaDetails>,
    pub error_message: Option<String>,
    pub loading_sections: BTreeSet<MetaDetailsSection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MetaDetailsSection { Details, Production, Cast, Trailers, Collection, MoreLikeThis }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaReleaseWindow {
    #[serde(default)] pub theatrical: Option<String>,
    #[serde(default)] pub digital: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MetaReleaseState { Unreleased, InCinemas, Released }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EpisodeRatingsVisibility { #[default] ShowAll, HideEpisodes, HideUnwatchedEpisodes }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonDetail {
    pub tmdb_id: i32,
    pub name: String,
    pub biography: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub place_of_birth: Option<String>,
    pub profile_photo: Option<String>,
    pub known_for: Option<String>,
    pub movie_credits: Vec<MetaPreview>,
    pub tv_credits: Vec<MetaPreview>,
}

impl EpisodeRatingsVisibility {
    pub fn show_ratings(self) -> bool {
        self != Self::HideEpisodes
    }

    pub fn show_rating(self, is_watched: bool) -> bool {
        match self {
            Self::ShowAll => true,
            Self::HideEpisodes => false,
            Self::HideUnwatchedEpisodes => is_watched,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ShowAll => "SHOW_ALL",
            Self::HideEpisodes => "HIDE_EPISODES",
            Self::HideUnwatchedEpisodes => "HIDE_UNWATCHED_EPISODES",
        }
    }

    pub fn parse(value: &str) -> Self {
        [Self::ShowAll, Self::HideEpisodes, Self::HideUnwatchedEpisodes]
            .into_iter()
            .find(|v| v.name() == value)
            .unwrap_or(Self::ShowAll)
    }
}
