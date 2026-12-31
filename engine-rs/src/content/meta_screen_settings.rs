//! MetaScreenSettingsRepository.kt + MetaScreenSettingsStorage(.desktop).kt.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};

use super::meta_details_models::EpisodeRatingsVisibility;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MetaScreenSectionKey {
    Actions, Overview, Production, Cast, Comments, Trailers, Episodes, Details, Collection, MoreLikeThis,
}

/// Definition order (Kotlin `definitions`): key, title, description. Comments is stored but no longer shown.
const DEFINITIONS: [(MetaScreenSectionKey, Option<(&str, &str)>); 10] = [
    (MetaScreenSectionKey::Actions, Some(("Actions", "Play and save controls."))),
    (MetaScreenSectionKey::Overview, Some(("Overview", "Synopsis, ratings, genres, and core credits."))),
    (MetaScreenSectionKey::Episodes, Some(("Episodes", "Seasons and episode list for series."))),
    (MetaScreenSectionKey::Production, Some(("Production", "Studios and networks."))),
    (MetaScreenSectionKey::Cast, Some(("Cast", "Principal cast list."))),
    (MetaScreenSectionKey::Comments, None),
    (MetaScreenSectionKey::Trailers, Some(("Trailers", "Trailer rail and playback shortcuts."))),
    (MetaScreenSectionKey::Details, Some(("Details", "Runtime, status, release, language, and related info."))),
    (MetaScreenSectionKey::Collection, Some(("Collection", "Related collection or franchise rail."))),
    (MetaScreenSectionKey::MoreLikeThis, Some(("More Like This", "Recommendation rail."))),
];

impl MetaScreenSectionKey {
    pub fn can_be_tabbed(self) -> bool {
        self != Self::Actions && self != Self::Overview
    }

    /// Kotlin enum `name`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Actions => "ACTIONS",
            Self::Overview => "OVERVIEW",
            Self::Production => "PRODUCTION",
            Self::Cast => "CAST",
            Self::Comments => "COMMENTS",
            Self::Trailers => "TRAILERS",
            Self::Episodes => "EPISODES",
            Self::Details => "DETAILS",
            Self::Collection => "COLLECTION",
            Self::MoreLikeThis => "MORE_LIKE_THIS",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        DEFINITIONS.iter().map(|d| d.0).find(|k| k.name() == name)
    }
}

pub fn desktop_hero_owned_meta_section_keys() -> Vec<MetaScreenSectionKey> {
    vec![MetaScreenSectionKey::Actions, MetaScreenSectionKey::Overview]
}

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
    pub fn uses_backdrop_background(self) -> bool {
        self != Self::Normal
    }
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw?.to_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "cinematic" => Some(Self::Cinematic),
            "dominant_color" => Some(Self::DominantColor),
            _ => None,
        }
    }
    pub fn persist(mode: Self) -> String {
        match mode {
            Self::Normal => "normal",
            Self::Cinematic => "cinematic",
            Self::DominantColor => "dominant_color",
        }
        .to_string()
    }
    pub fn from_legacy_cinematic(enabled: bool) -> Self {
        if enabled { Self::Cinematic } else { Self::default() }
    }
}

/// The desktop default is the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetaEpisodeCardStyle { Horizontal, #[default] List }
impl MetaEpisodeCardStyle {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw?.to_lowercase().as_str() {
            "horizontal" => Some(Self::Horizontal),
            "list" => Some(Self::List),
            _ => None,
        }
    }
    pub fn persist(style: Self) -> String {
        match style {
            Self::Horizontal => "horizontal",
            Self::List => "list",
        }
        .to_string()
    }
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

fn yes() -> bool { true }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSection {
    key: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    order: i32,
    #[serde(default)]
    tab_group: Option<i32>,
}

fn default_card_style() -> String { "list".to_string() }
fn default_visibility() -> String { "SHOW_ALL".to_string() }

#[derive(Serialize, Deserialize)]
struct StoredPayload {
    #[serde(default)]
    items: Vec<StoredSection>,
    #[serde(rename = "background_mode", default)]
    background_mode: Option<String>,
    #[serde(rename = "cinematicBackground", default)]
    cinematic_background: bool,
    #[serde(rename = "hero_trailer_playback", default)]
    hero_trailer_playback: bool,
    #[serde(rename = "desktop_hero_trailer_autoplay", default = "yes")]
    desktop_hero_trailer_autoplay: bool,
    #[serde(rename = "tvStyleLayout", default)]
    tab_layout: bool,
    #[serde(rename = "episodeCardStyle", default = "default_card_style")]
    episode_card_style: String,
    #[serde(rename = "blur_unwatched_episodes", default)]
    blur_unwatched_episodes: bool,
    #[serde(rename = "poster_transition_enabled", default)]
    poster_transition_enabled: bool,
    #[serde(rename = "show_overall_ratings", default = "yes")]
    show_overall_ratings: bool,
    #[serde(rename = "episode_ratings_visibility", default = "default_visibility")]
    episode_ratings_visibility: String,
}

pub struct MetaScreenSettingsStorage {
    core: Arc<Core>,
}
impl MetaScreenSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    fn key(&self) -> String {
        let profile_id = self.core.app().account.profile_repository.active_profile_id();
        crate::core::storage::profile_key("meta_screen_settings", profile_id)
    }

    pub fn load_payload(&self) -> Option<String> {
        self.core.storage.store("nuvio_meta_screen_settings").get_string(&self.key())
    }

    pub fn save_payload(&self, payload: &str) {
        self.core.storage.store("nuvio_meta_screen_settings").put_string(&self.key(), Some(payload));
    }
}

/// The repository's plain fields; `items` of `values` is rebuilt from `preferences` on publish.
#[derive(Default)]
struct Fields {
    has_loaded: bool,
    preferences: HashMap<MetaScreenSectionKey, StoredSection>,
    values: MetaScreenSettingsUiState,
}

impl Fields {
    fn reset(&mut self) {
        self.preferences.clear();
        self.values = MetaScreenSettingsUiState::default();
    }

    fn ordered_keys(&self) -> Vec<MetaScreenSectionKey> {
        let mut keys: Vec<MetaScreenSectionKey> = DEFINITIONS.iter().map(|d| d.0).collect();
        keys.sort_by_key(|k| self.preferences.get(k).map_or(i32::MAX, |p| p.order));
        keys
    }

    fn normalize(&mut self) {
        let normalized = self
            .ordered_keys()
            .into_iter()
            .enumerate()
            .map(|(index, key)| {
                let stored = self.preferences.get(&key);
                let section = StoredSection {
                    key: key.name().to_string(),
                    enabled: stored.map_or(true, |s| s.enabled),
                    order: index as i32,
                    tab_group: stored.and_then(|s| s.tab_group),
                };
                (key, section)
            })
            .collect();
        self.preferences = normalized;
    }

    fn state(&self) -> MetaScreenSettingsUiState {
        let items = self
            .ordered_keys()
            .into_iter()
            .filter_map(|key| {
                let (title, description) = DEFINITIONS.iter().find(|d| d.0 == key)?.1?;
                let preference = self.preferences.get(&key);
                Some(MetaScreenSectionItem {
                    key,
                    title: title.to_string(),
                    description: description.to_string(),
                    enabled: preference.map_or(true, |p| p.enabled),
                    order: preference.map_or(0, |p| p.order),
                    tab_group: preference.and_then(|p| p.tab_group),
                })
            })
            .collect();
        MetaScreenSettingsUiState { items, ..self.values.clone() }
    }

    fn payload(&self) -> Option<String> {
        let mut items: Vec<StoredSection> = self.preferences.values().cloned().collect();
        items.sort_by_key(|s| s.order);
        let v = &self.values;
        serde_json::to_string(&StoredPayload {
            items,
            background_mode: Some(MetaScreenBackgroundMode::persist(v.background_mode)),
            cinematic_background: v.background_mode.uses_backdrop_background(),
            hero_trailer_playback: v.hero_trailer_playback,
            desktop_hero_trailer_autoplay: v.desktop_hero_trailer_autoplay,
            tab_layout: v.tab_layout,
            episode_card_style: MetaEpisodeCardStyle::persist(v.episode_card_style),
            blur_unwatched_episodes: v.blur_unwatched_episodes,
            poster_transition_enabled: v.poster_transition_enabled,
            show_overall_ratings: v.show_overall_ratings,
            episode_ratings_visibility: v.episode_ratings_visibility.name().to_string(),
        })
        .ok()
    }
}

pub struct MetaScreenSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<MetaScreenSettingsUiState>,
    fields: Mutex<Fields>,
}
impl MetaScreenSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(MetaScreenSettingsUiState::default()), fields: Mutex::default() }
    }

    fn publish_and_persist(&self, fields: &Fields) {
        self.ui_state.set(fields.state());
        if let Some(payload) = fields.payload() {
            self.core.app().content.meta_screen_settings_storage.save_payload(&payload);
        }
    }

    fn change(&self, apply: impl FnOnce(&mut Fields) -> bool) {
        self.ensure_loaded();
        let mut fields = self.fields.lock();
        if apply(&mut fields) {
            self.publish_and_persist(&fields);
        }
    }

    pub fn ensure_loaded(&self) {
        let mut fields = self.fields.lock();
        if fields.has_loaded {
            return;
        }
        fields.has_loaded = true;

        let payload = self.core.app().content.meta_screen_settings_storage.load_payload().unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<StoredPayload>(payload.trim()) {
            fields.values = MetaScreenSettingsUiState {
                items: Vec::new(),
                background_mode: MetaScreenBackgroundMode::parse(parsed.background_mode.as_deref())
                    .unwrap_or_else(|| MetaScreenBackgroundMode::from_legacy_cinematic(parsed.cinematic_background)),
                hero_trailer_playback: parsed.hero_trailer_playback,
                desktop_hero_trailer_autoplay: parsed.desktop_hero_trailer_autoplay,
                tab_layout: parsed.tab_layout,
                episode_card_style: MetaEpisodeCardStyle::parse(Some(&parsed.episode_card_style)).unwrap_or_default(),
                blur_unwatched_episodes: parsed.blur_unwatched_episodes,
                poster_transition_enabled: parsed.poster_transition_enabled,
                show_overall_ratings: parsed.show_overall_ratings,
                episode_ratings_visibility: EpisodeRatingsVisibility::parse(&parsed.episode_ratings_visibility),
            };
            fields.preferences = parsed
                .items
                .into_iter()
                .filter_map(|item| Some((MetaScreenSectionKey::from_name(&item.key)?, item)))
                .collect();
        }

        fields.normalize();
        self.publish_and_persist(&fields);
    }

    pub fn on_profile_changed(&self) {
        self.clear_local_state();
        self.ensure_loaded();
    }

    pub fn set_background_mode(&self, mode: MetaScreenBackgroundMode) {
        self.change(|f| { f.values.background_mode = mode; true });
    }
    pub fn set_desktop_hero_trailer_autoplay(&self, enabled: bool) {
        self.change(|f| { f.values.desktop_hero_trailer_autoplay = enabled; true });
    }
    pub fn set_tab_layout(&self, enabled: bool) {
        self.change(|f| { f.values.tab_layout = enabled; true });
    }
    pub fn set_episode_card_style(&self, style: MetaEpisodeCardStyle) {
        self.change(|f| { f.values.episode_card_style = style; true });
    }
    pub fn set_blur_unwatched_episodes(&self, enabled: bool) {
        self.change(|f| { f.values.blur_unwatched_episodes = enabled; true });
    }
    pub fn set_show_overall_ratings(&self, enabled: bool) {
        self.change(|f| { f.values.show_overall_ratings = enabled; true });
    }
    pub fn set_episode_ratings_visibility(&self, visibility: EpisodeRatingsVisibility) {
        self.change(|f| { f.values.episode_ratings_visibility = visibility; true });
    }
    pub fn set_poster_transition_enabled(&self, enabled: bool) {
        self.change(|f| { f.values.poster_transition_enabled = enabled; true });
    }

    pub fn set_tab_group(&self, key: MetaScreenSectionKey, group_id: Option<i32>) {
        self.ensure_loaded();
        if !key.can_be_tabbed() {
            return;
        }
        self.change(|f| {
            if group_id.is_some() {
                // At most 3 sections per group.
                let count = f
                    .preferences
                    .iter()
                    .filter(|(k, p)| p.tab_group == group_id && **k != key && **k != MetaScreenSectionKey::Comments)
                    .count();
                if count >= 3 {
                    return false;
                }
            }
            f.preferences.get_mut(&key).map(|p| p.tab_group = group_id).is_some()
        });
    }

    pub fn clear_local_state(&self) {
        let mut fields = self.fields.lock();
        fields.has_loaded = false;
        fields.reset();
        self.ui_state.set(MetaScreenSettingsUiState::default());
    }

    pub fn set_enabled(&self, key: MetaScreenSectionKey, enabled: bool) {
        self.change(|f| f.preferences.get_mut(&key).map(|p| p.enabled = enabled).is_some());
    }

    pub fn reset_to_defaults(&self) {
        self.change(|f| {
            f.reset();
            f.normalize();
            true
        });
    }

    pub fn move_by_key(&self, from_key: MetaScreenSectionKey, to_key: MetaScreenSectionKey) {
        self.ensure_loaded();
        if from_key == to_key {
            return;
        }
        self.change(|f| {
            let mut ordered = f.ordered_keys();
            let (Some(from), Some(to)) =
                (ordered.iter().position(|k| *k == from_key), ordered.iter().position(|k| *k == to_key))
            else {
                return false;
            };
            let moving = ordered.remove(from);
            ordered.insert(to, moving);
            for (index, key) in ordered.iter().enumerate() {
                if let Some(preference) = f.preferences.get_mut(key) {
                    preference.order = index as i32;
                }
            }
            true
        });
    }
}

#[cfg(test)]
#[path = "meta_screen_ratings_tests.rs"]
mod meta_screen_ratings_tests;
