//! MetaScreenSettingsRepository.kt + MetaScreenSettingsStorage(.desktop).kt (stage 1: types and signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};

use super::meta_details_models::EpisodeRatingsVisibility;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MetaScreenSectionKey {
    Actions, Overview, Production, Cast, Comments, Trailers, Episodes, Details, Collection, MoreLikeThis,
}
impl MetaScreenSectionKey {
    pub fn can_be_tabbed(self) -> bool { todo!() }
}

pub fn desktop_hero_owned_meta_section_keys() -> Vec<MetaScreenSectionKey> { todo!() }

#[derive(Clone, Debug, PartialEq)]
pub struct MetaScreenSectionItem {
    pub key: MetaScreenSectionKey,
    pub title: String,
    pub description: String,
    pub enabled: bool,
    pub order: i32,
    pub tab_group: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetaScreenBackgroundMode { Normal, Cinematic, #[default] DominantColor }
impl MetaScreenBackgroundMode {
    pub fn uses_backdrop_background(self) -> bool { todo!() }
    pub fn parse(raw: Option<&str>) -> Option<Self> { todo!() }
    pub fn persist(mode: Self) -> String { todo!() }
    pub fn from_legacy_cinematic(enabled: bool) -> Self { todo!() }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetaEpisodeCardStyle { Horizontal, #[default] List }
impl MetaEpisodeCardStyle {
    pub fn parse(raw: Option<&str>) -> Option<Self> { todo!() }
    pub fn persist(style: Self) -> String { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetaScreenSettingsUiState {
    pub items: Vec<MetaScreenSectionItem>,
    pub background_mode: MetaScreenBackgroundMode,
    pub hero_trailer_playback: bool,
    pub desktop_hero_trailer_autoplay: bool,
    pub tab_layout: bool,
    pub episode_card_style: MetaEpisodeCardStyle,
    pub blur_unwatched_episodes: bool,
    pub poster_transition_enabled: bool,
    pub show_overall_ratings: bool,
    pub episode_ratings_visibility: EpisodeRatingsVisibility,
}
impl Default for MetaScreenSettingsUiState {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            background_mode: MetaScreenBackgroundMode::default(),
            hero_trailer_playback: false,
            desktop_hero_trailer_autoplay: true,
            tab_layout: false,
            episode_card_style: MetaEpisodeCardStyle::default(),
            blur_unwatched_episodes: false,
            poster_transition_enabled: false,
            show_overall_ratings: true,
            episode_ratings_visibility: EpisodeRatingsVisibility::ShowAll,
        }
    }
}

pub struct MetaScreenSettingsStorage {
    core: Arc<Core>,
}
impl MetaScreenSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_payload(&self) -> Option<String> { todo!() }
    pub fn save_payload(&self, payload: &str) { todo!() }
}

pub struct MetaScreenSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<MetaScreenSettingsUiState>,
}
impl MetaScreenSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(MetaScreenSettingsUiState::default()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn set_background_mode(&self, mode: MetaScreenBackgroundMode) { todo!() }
    pub fn set_desktop_hero_trailer_autoplay(&self, enabled: bool) { todo!() }
    pub fn set_tab_layout(&self, enabled: bool) { todo!() }
    pub fn set_episode_card_style(&self, style: MetaEpisodeCardStyle) { todo!() }
    pub fn set_blur_unwatched_episodes(&self, enabled: bool) { todo!() }
    pub fn set_show_overall_ratings(&self, enabled: bool) { todo!() }
    pub fn set_episode_ratings_visibility(&self, visibility: EpisodeRatingsVisibility) { todo!() }
    pub fn set_poster_transition_enabled(&self, enabled: bool) { todo!() }
    pub fn set_tab_group(&self, key: MetaScreenSectionKey, group_id: Option<i32>) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_enabled(&self, key: MetaScreenSectionKey, enabled: bool) { todo!() }
    pub fn reset_to_defaults(&self) { todo!() }
    pub fn move_by_key(&self, from_key: MetaScreenSectionKey, to_key: MetaScreenSectionKey) { todo!() }
}
