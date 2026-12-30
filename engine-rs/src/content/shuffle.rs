//! features/shuffle/*.kt (stage 1: types and signatures).
#![allow(dead_code, unused_variables)]

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};

use super::meta_details_models::MetaVideo;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeShuffleSettings {
    #[serde(default)] pub enabled: bool,
    #[serde(default)] pub include_watched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShuffleSurface { Detail, Home, Playback }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeShuffleProfile {
    #[serde(default)] pub available: bool,
    #[serde(default)] pub shows: BTreeMap<String, EpisodeShuffleSettings>,
}
impl EpisodeShuffleProfile {
    pub fn settings(&self, content_id: &str, content_type: &str) -> EpisodeShuffleSettings { todo!() }
}

/// Session memory of picked episodes (Kotlin `class EpisodeShuffle`).
#[derive(Default)]
pub struct EpisodeShuffle {}
impl EpisodeShuffle {
    pub fn clear(&self) { todo!() }
    pub fn clear_selection(&self, profile_id: i32, content_id: &str, surface: ShuffleSurface) { todo!() }
}

pub struct EpisodeShuffleStorage {
    core: Arc<Core>,
}
impl EpisodeShuffleStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load(&self, profile_id: i32) -> Option<String> { todo!() }
    pub fn save(&self, profile_id: i32, payload: &str) { todo!() }
}

pub struct EpisodeShuffleRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<EpisodeShuffleProfile>,
    pub shuffle: EpisodeShuffle,
}
impl EpisodeShuffleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(EpisodeShuffleProfile::default()), shuffle: EpisodeShuffle::default() }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn read_profile(&self, profile_id: i32) -> EpisodeShuffleProfile { todo!() }
    pub fn set_available(&self, available: bool) -> bool { todo!() }
    pub fn save(&self, content_id: &str, settings: EpisodeShuffleSettings, profile_id: i32) -> bool { todo!() }
    pub fn clear_local_state(&self) { todo!() }
}

pub fn watched_shuffle_episodes(content_id: &str, content_type: &str, videos: &[MetaVideo], watched_keys: &std::collections::BTreeSet<String>) -> std::collections::BTreeSet<(i32, i32)> { todo!() }
pub fn shuffle_episode_progress(content_id: &str, entries: &[crate::watch::WatchProgressEntry]) -> BTreeMap<(i32, i32), crate::watch::WatchProgressEntry> { todo!() }

pub struct RandomEpisodePicker {}
impl RandomEpisodePicker {
    /// Kotlin defaults: random = Random.Default, todayIsoDate = today.
    pub fn new(content_id: &str, videos: &[MetaVideo], watched_episodes: &std::collections::BTreeSet<(i32, i32)>, episode_progress: &BTreeMap<(i32, i32), crate::watch::WatchProgressEntry>, today_iso_date: &str) -> Self { todo!() }
}
