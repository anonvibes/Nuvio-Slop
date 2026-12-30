//! core/poster: CustomPosterScreen, CustomPosterUrlRepository, CustomPosterUrlResolver, CustomPosterUrlStorage, CustomPosterOverlay.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::content::{MetaDetails, PersonDetail};
use crate::core::{Core, StateFlow};
use crate::home::MetaPreview;
use crate::watch::ContinueWatchingItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CustomPosterScreen {
    Home,
    ContinueWatching,
    Collections,
    Library,
    Search,
    Details,
}

impl CustomPosterScreen {
    pub const ALL: [CustomPosterScreen; 6] = [
        CustomPosterScreen::Home,
        CustomPosterScreen::ContinueWatching,
        CustomPosterScreen::Collections,
        CustomPosterScreen::Library,
        CustomPosterScreen::Search,
        CustomPosterScreen::Details,
    ];
    pub fn key(&self) -> &'static str {
        match self {
            CustomPosterScreen::Home => "home",
            CustomPosterScreen::ContinueWatching => "continue_watching",
            CustomPosterScreen::Collections => "collections",
            CustomPosterScreen::Library => "library",
            CustomPosterScreen::Search => "search",
            CustomPosterScreen::Details => "details",
        }
    }
    pub fn from_keys(keys: Option<&[String]>) -> BTreeSet<CustomPosterScreen> {
        match keys {
            None => Self::ALL.into_iter().collect(),
            Some(keys) => Self::ALL.into_iter().filter(|s| keys.iter().any(|k| k == s.key())).collect(),
        }
    }
    pub fn to_keys(screens: &BTreeSet<CustomPosterScreen>) -> Vec<String> {
        screens.iter().map(|s| s.key().to_string()).collect()
    }
}

/// Kotlin `CustomPosterUrlStorage` (desktop: store from CustomPosterUrlStorage.desktop.kt).
pub struct CustomPosterUrlStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CustomPosterUrlStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_pattern(&self) -> Option<String> {
        todo!()
    }
    pub fn save_pattern(&self, pattern: Option<&str>) {
        let _ = pattern;
        todo!()
    }
    pub fn load_enabled_screens(&self) -> Option<Vec<String>> {
        todo!()
    }
    pub fn save_enabled_screens(&self, keys: Option<&[String]>) {
        let _ = keys;
        todo!()
    }
}

/// Kotlin `object CustomPosterUrlRepository`.
pub struct CustomPosterUrlRepository {
    pub storage: CustomPosterUrlStorage,
    pub pattern: StateFlow<String>,
    pub enabled_screens: StateFlow<BTreeSet<CustomPosterScreen>>,
}

impl CustomPosterUrlRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            storage: CustomPosterUrlStorage::new(core),
            pattern: StateFlow::new(String::new()),
            enabled_screens: StateFlow::new(CustomPosterScreen::ALL.into_iter().collect()),
        }
    }
    pub fn ensure_loaded(&self) {
        todo!()
    }
    pub fn on_profile_changed(&self) {
        todo!()
    }
    pub fn clear_local_state(&self) {
        todo!()
    }
    pub fn set_pattern(&self, pattern: &str) {
        let _ = pattern;
        todo!()
    }
    pub fn clear_pattern(&self) {
        todo!()
    }
    pub fn pattern_for_screen(&self, screen: CustomPosterScreen) -> String {
        let _ = screen;
        todo!()
    }
    pub fn set_screen_enabled(&self, screen: CustomPosterScreen, enabled: bool) {
        let _ = (screen, enabled);
        todo!()
    }
}

/// Kotlin `CustomPosterUrlResolver.ContentIds`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContentIds {
    pub id: String,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub kitsu_id: Option<String>,
    pub anilist_id: Option<String>,
    pub mal_id: Option<String>,
    pub anidb_id: Option<String>,
}

/// Kotlin `object CustomPosterUrlResolver`.
pub struct CustomPosterUrlResolver;

impl CustomPosterUrlResolver {
    /// `shape` defaults to "poster" in Kotlin.
    pub fn resolve(pattern: &str, ids: &ContentIds, r#type: &str, shape: &str) -> Option<String> {
        let _ = (pattern, ids, r#type, shape);
        todo!()
    }
    pub fn extract_ids(meta_id: &str, explicit_imdb_id: Option<&str>) -> ContentIds {
        let _ = (meta_id, explicit_imdb_id);
        todo!()
    }
}

// CustomPosterOverlay.kt (extension functions -> free functions)

pub fn with_custom_poster_url(item: &MetaPreview, pattern: &str) -> MetaPreview {
    let _ = (item, pattern);
    todo!()
}

pub fn reapply_custom_poster_url(item: &MetaPreview, pattern: &str) -> MetaPreview {
    let _ = (item, pattern);
    todo!()
}

pub fn reapply_custom_poster_urls(items: &[MetaPreview], pattern: &str) -> Vec<MetaPreview> {
    let _ = (items, pattern);
    todo!()
}

pub fn with_custom_poster_urls(items: &[MetaPreview], pattern: &str) -> Vec<MetaPreview> {
    let _ = (items, pattern);
    todo!()
}

pub fn continue_watching_with_custom_poster_url(item: &ContinueWatchingItem, pattern: &str) -> ContinueWatchingItem {
    let _ = (item, pattern);
    todo!()
}

pub fn continue_watching_with_custom_poster_urls(items: &[ContinueWatchingItem], pattern: &str) -> Vec<ContinueWatchingItem> {
    let _ = (items, pattern);
    todo!()
}

pub fn meta_details_with_custom_poster_urls(details: &MetaDetails, pattern: &str) -> MetaDetails {
    let _ = (details, pattern);
    todo!()
}

pub fn person_detail_with_custom_poster_urls(person: &PersonDetail, pattern: &str) -> PersonDetail {
    let _ = (person, pattern);
    todo!()
}
