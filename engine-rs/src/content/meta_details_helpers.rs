//! MetaDetailsParser.kt, MetaDetailsReleaseStatus.kt, HeroTrailerSelector.kt, RuntimeFormat.kt,
//! SeriesPlaybackResolver.kt, SeriesSeasonSupport.kt, components/RatingSheet.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::collections::{BTreeMap, BTreeSet};

use super::meta_details_models::{MetaDetails, MetaReleaseState, MetaTrailer, MetaVideo};

pub const CINEMA_ONLY_WINDOW_MS: i64 = 120 * 24 * 60 * 60 * 1000;
pub const SPECIALS_SEASON_NUMBER: i32 = 0;

pub struct MetaDetailsParser;
impl MetaDetailsParser {
    pub fn parse(payload: &str) -> anyhow::Result<MetaDetails> { todo!() }
}

pub type SeriesPrimaryAction = crate::watch::WatchingSeriesPrimaryAction;

impl MetaDetails {
    pub fn is_unreleased(&self, today_iso_date: &str, now_epoch_ms: i64) -> Option<bool> { todo!() }
    pub fn release_state(&self, today_iso_date: &str, now_epoch_ms: i64) -> Option<MetaReleaseState> { todo!() }
    pub fn sorted_playable_episodes(&self) -> Vec<MetaVideo> { todo!() }
    pub fn next_released_episode_after(&self, season_number: Option<i32>, episode_number: Option<i32>, today_iso_date: &str) -> Option<MetaVideo> { todo!() }
    #[allow(clippy::too_many_arguments)]
    pub fn series_primary_action(
        &self,
        entries: &[crate::watch::WatchProgressEntry],
        watched_items: &[crate::watch::WatchedItem],
        today_iso_date: &str,
        prefer_furthest_episode: bool,
        show_unaired_next_up: bool,
        watched_keys: &BTreeSet<String>,
        allow_rewatch: bool,
    ) -> Option<SeriesPrimaryAction> { todo!() }
    pub fn grouped_episodes_for_display(&self) -> BTreeMap<i32, Vec<MetaVideo>> { todo!() }
    pub fn rating_reference(&self, episode: Option<&MetaVideo>) -> crate::tracking::TrackingMediaReference { todo!() }
}

impl MetaVideo {
    pub fn play_label(&self) -> String { todo!() }
    pub fn is_released_by(&self, today_iso_date: &str) -> bool { todo!() }
    pub fn to_domain_released_episode(&self) -> crate::watch::WatchingReleasedEpisode { todo!() }
}

impl MetaTrailer {
    pub fn youtube_playback_url(&self) -> String { todo!() }
}

pub fn filter_unavailable_future_seasons(videos: &[MetaVideo], today_iso_date: &str) -> Vec<MetaVideo> { todo!() }
pub fn numbered_episodes_in_viewing_order(videos: &[MetaVideo]) -> Vec<(usize, MetaVideo)> { todo!() }
pub fn meta_video_season_episode_cmp(a: &MetaVideo, b: &MetaVideo) -> std::cmp::Ordering { todo!() }
pub fn normalize_season_number(season_number: Option<i32>) -> i32 { todo!() }
pub fn season_sort_key(season_number: Option<i32>) -> i32 { todo!() }
pub fn resume_label(entry: &crate::watch::WatchProgressEntry) -> String { todo!() }

pub fn select_hero_trailer(trailers: &[MetaTrailer]) -> Option<MetaTrailer> { todo!() }
pub fn select_original_trailer(trailers: &[MetaTrailer]) -> Option<MetaTrailer> { todo!() }
pub fn original_trailer_first(a: &MetaTrailer, b: &MetaTrailer) -> std::cmp::Ordering { todo!() }

pub fn parse_runtime_minutes(raw_runtime: Option<&str>) -> Option<i32> { todo!() }
