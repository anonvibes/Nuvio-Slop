//! LibraryDisplaySettings.kt + LibraryDisplaySettingsStorage(.desktop).kt + LibraryWatched.kt enum.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use super::library_models::{LibraryItem, LibrarySection, LibrarySourceMode};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LibraryLayoutMode {
    #[default]
    HORIZONTAL,
    VERTICAL,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LibrarySortOption {
    #[default]
    DEFAULT,
    ADDED_DESC,
    ADDED_ASC,
    RELEASED_DESC,
    RELEASED_ASC,
    TITLE_ASC,
    TITLE_DESC,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LibraryWatchedSortOption {
    #[default]
    RECENTLY_WATCHED,
    OLDEST_WATCHED,
    TITLE_ASC,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryDisplaySettingsUiState {
    pub layout_mode: LibraryLayoutMode,
    pub sort_option: LibrarySortOption,
    pub watched_sort_option: LibraryWatchedSortOption,
}

pub struct LibraryDisplaySettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<LibraryDisplaySettingsUiState>,
}

impl LibraryDisplaySettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(LibraryDisplaySettingsUiState::default()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_layout_mode(&self, layout_mode: LibraryLayoutMode) { let _ = layout_mode; todo!() }
    pub fn set_sort_option(&self, sort_option: LibrarySortOption) { let _ = sort_option; todo!() }
    pub fn set_watched_sort_option(&self, sort_option: LibraryWatchedSortOption) { let _ = sort_option; todo!() }
}

pub fn available_library_sort_options(source_mode: LibrarySourceMode) -> Vec<LibrarySortOption> { let _ = source_mode; todo!() }
pub fn effective_library_sort_option(selected: LibrarySortOption, source_mode: LibrarySourceMode) -> LibrarySortOption { let _ = (selected, source_mode); todo!() }
pub fn sort_library_items(items: &[LibraryItem], selected: LibrarySortOption, source_mode: LibrarySourceMode, list_key: Option<&str>) -> Vec<LibraryItem> { let _ = (items, selected, source_mode, list_key); todo!() }
pub fn sort_library_sections(sections: &[LibrarySection], selected: LibrarySortOption, source_mode: LibrarySourceMode, provider_orders: &std::collections::HashMap<String, std::collections::HashMap<String, i32>>) -> Vec<LibrarySection> { let _ = (sections, selected, source_mode, provider_orders); todo!() }
pub fn encode_library_display_settings(state: &LibraryDisplaySettingsUiState) -> String { let _ = state; todo!() }
pub fn decode_library_display_settings(payload: Option<&str>) -> LibraryDisplaySettingsUiState { let _ = payload; todo!() }
pub fn library_display_item_key(item: &LibraryItem) -> String { let _ = item; todo!() }
