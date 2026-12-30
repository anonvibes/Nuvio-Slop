//! LibraryDisplaySettings.kt + LibraryDisplaySettingsStorage(.desktop).kt + LibraryWatched.kt enum.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering as AtomicOrdering};
use std::sync::Arc;

use once_cell::sync::Lazy;
use regex::Regex;

use serde::{Deserialize, Serialize};

use crate::core::{storage::profile_key, Core, StateFlow};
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
    core: Arc<Core>,
    has_loaded: AtomicBool,
    /// The profile whose settings are in `ui_state`.
    loaded_profile: AtomicI32,
    pub ui_state: StateFlow<LibraryDisplaySettingsUiState>,
}

const STORE: &str = "nuvio_library_display_settings";
const PAYLOAD_KEY: &str = "library_display_settings_payload";

impl LibraryDisplaySettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, has_loaded: AtomicBool::new(false), loaded_profile: AtomicI32::new(0), ui_state: StateFlow::new(LibraryDisplaySettingsUiState::default()) }
    }
    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(AtomicOrdering::SeqCst)
            || self.loaded_profile.load(AtomicOrdering::SeqCst) != self.core.app().account.profile_repository.active_profile_id()
        {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, AtomicOrdering::SeqCst);
        self.ui_state.set(LibraryDisplaySettingsUiState::default());
    }
    pub fn set_layout_mode(&self, layout_mode: LibraryLayoutMode) {
        self.change(|s| s.layout_mode = layout_mode);
    }
    pub fn set_sort_option(&self, sort_option: LibrarySortOption) {
        self.change(|s| s.sort_option = sort_option);
    }
    pub fn set_watched_sort_option(&self, sort_option: LibraryWatchedSortOption) {
        self.change(|s| s.watched_sort_option = sort_option);
    }

    fn change(&self, edit: impl FnOnce(&mut LibraryDisplaySettingsUiState)) {
        self.ensure_loaded();
        let current = self.ui_state.value();
        let mut next = current.clone();
        edit(&mut next);
        if next == current {
            return;
        }
        self.ui_state.set(next);
        let payload = encode_library_display_settings(&self.ui_state.value());
        self.core.storage.store(STORE).put_string(&self.key(), Some(&payload));
    }
    fn key(&self) -> String {
        profile_key(PAYLOAD_KEY, self.core.app().account.profile_repository.active_profile_id())
    }
    fn load_from_disk(&self) {
        self.has_loaded.store(true, AtomicOrdering::SeqCst);
        self.loaded_profile.store(self.core.app().account.profile_repository.active_profile_id(), AtomicOrdering::SeqCst);
        let payload = self.core.storage.store(STORE).get_string(&self.key());
        self.ui_state.set(decode_library_display_settings(payload.as_deref()));
    }
}

fn is_release_sort(option: LibrarySortOption) -> bool {
    matches!(option, LibrarySortOption::RELEASED_DESC | LibrarySortOption::RELEASED_ASC)
}

impl LibrarySortOption {
    pub const ENTRIES: [LibrarySortOption; 7] = [
        LibrarySortOption::DEFAULT,
        LibrarySortOption::ADDED_DESC,
        LibrarySortOption::ADDED_ASC,
        LibrarySortOption::RELEASED_DESC,
        LibrarySortOption::RELEASED_ASC,
        LibrarySortOption::TITLE_ASC,
        LibrarySortOption::TITLE_DESC,
    ];
    /// Kotlin `name`.
    pub fn name(self) -> &'static str {
        match self {
            LibrarySortOption::DEFAULT => "DEFAULT",
            LibrarySortOption::ADDED_DESC => "ADDED_DESC",
            LibrarySortOption::ADDED_ASC => "ADDED_ASC",
            LibrarySortOption::RELEASED_DESC => "RELEASED_DESC",
            LibrarySortOption::RELEASED_ASC => "RELEASED_ASC",
            LibrarySortOption::TITLE_ASC => "TITLE_ASC",
            LibrarySortOption::TITLE_DESC => "TITLE_DESC",
        }
    }
}

pub fn available_library_sort_options(source_mode: LibrarySourceMode) -> Vec<LibrarySortOption> {
    LibrarySortOption::ENTRIES
        .into_iter()
        .filter(|option| match source_mode {
            LibrarySourceMode::Mdblist => true,
            LibrarySourceMode::Local => *option != LibrarySortOption::DEFAULT && !is_release_sort(*option),
            _ => !is_release_sort(*option),
        })
        .collect()
}

/// The sort option is shared by all sources, so one a source does not offer falls back to its default.
pub fn effective_library_sort_option(selected: LibrarySortOption, source_mode: LibrarySourceMode) -> LibrarySortOption {
    if available_library_sort_options(source_mode).contains(&selected) {
        selected
    } else if source_mode != LibrarySourceMode::Local {
        LibrarySortOption::DEFAULT
    } else {
        LibrarySortOption::ADDED_DESC
    }
}

pub fn sort_library_items(items: &[LibraryItem], selected: LibrarySortOption, source_mode: LibrarySourceMode, list_key: Option<&str>) -> Vec<LibraryItem> {
    sort_library_items_with_order(items, selected, source_mode, list_key, None)
}

/// Kotlin `sortLibraryItems` with its `providerOrder` parameter.
pub fn sort_library_items_with_order(
    items: &[LibraryItem],
    selected: LibrarySortOption,
    source_mode: LibrarySourceMode,
    list_key: Option<&str>,
    provider_order: Option<&HashMap<String, i32>>,
) -> Vec<LibraryItem> {
    let option = effective_library_sort_option(selected, source_mode);
    let mut sorted = items.to_vec();
    let by_order = |a: &LibraryItem, b: &LibraryItem, ranks: &HashMap<String, i32>| {
        let rank = |i: &LibraryItem| ranks.get(&library_display_item_key(i)).copied().unwrap_or(i32::MAX);
        rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id))
    };
    let by_title = |a: &LibraryItem, b: &LibraryItem| {
        title_tie_break_key(a).cmp(&title_tie_break_key(b)).then_with(|| a.id.cmp(&b.id))
    };
    sorted.sort_by(|a, b| match (option, provider_order) {
        (LibrarySortOption::DEFAULT, _) => {
            let rank = |i: &LibraryItem| list_key.and_then(|k| i.list_ranks.get(k)).copied().unwrap_or(i32::MAX);
            rank(a).cmp(&rank(b)).then_with(|| b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms)).then_with(|| by_title(a, b))
        }
        (LibrarySortOption::TITLE_ASC, _) => title_sort_key(a).cmp(&title_sort_key(b)).then_with(|| a.id.cmp(&b.id)),
        (LibrarySortOption::TITLE_DESC, _) => title_sort_key(b).cmp(&title_sort_key(a)).then_with(|| a.id.cmp(&b.id)),
        (_, Some(ranks)) => by_order(a, b, ranks),
        (LibrarySortOption::ADDED_DESC, None) => b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms).then_with(|| by_title(a, b)),
        (LibrarySortOption::ADDED_ASC, None) => a.saved_at_epoch_ms.cmp(&b.saved_at_epoch_ms).then_with(|| by_title(a, b)),
        (LibrarySortOption::RELEASED_DESC, None) => release_year(b).cmp(&release_year(a)).then_with(|| by_title(a, b)),
        (LibrarySortOption::RELEASED_ASC, None) => match (release_year(a), release_year(b)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
        .then_with(|| by_title(a, b)),
    });
    sorted
}

pub fn sort_library_sections(sections: &[LibrarySection], selected: LibrarySortOption, source_mode: LibrarySourceMode, provider_orders: &HashMap<String, HashMap<String, i32>>) -> Vec<LibrarySection> {
    sections
        .iter()
        .map(|section| LibrarySection {
            r#type: section.r#type.clone(),
            display_title: section.display_title.clone(),
            items: sort_library_items_with_order(&section.items, selected, source_mode, Some(&section.r#type), provider_orders.get(&section.r#type)),
        })
        .collect()
}

#[derive(Serialize, Deserialize)]
struct StoredLibraryDisplaySettings {
    #[serde(default)]
    layout_mode: Option<String>,
    #[serde(default)]
    sort_option: Option<String>,
    #[serde(default)]
    watched_sort_option: Option<String>,
}

pub fn encode_library_display_settings(state: &LibraryDisplaySettingsUiState) -> String {
    let name = |v: serde_json::Result<serde_json::Value>| v.ok().and_then(|v| v.as_str().map(str::to_string));
    serde_json::to_string(&StoredLibraryDisplaySettings {
        layout_mode: name(serde_json::to_value(state.layout_mode)),
        sort_option: name(serde_json::to_value(state.sort_option)),
        watched_sort_option: name(serde_json::to_value(state.watched_sort_option)),
    })
    .unwrap_or_default()
}

pub fn decode_library_display_settings(payload: Option<&str>) -> LibraryDisplaySettingsUiState {
    fn entry<T: serde::de::DeserializeOwned + Default>(value: Option<String>) -> T {
        value.and_then(|v| serde_json::from_value(serde_json::Value::String(v)).ok()).unwrap_or_default()
    }
    // A missing field has a Kotlin default; anything that fails to parse gives all defaults.
    let stored = payload.filter(|p| !p.trim().is_empty()).and_then(|p| serde_json::from_str::<StoredLibraryDisplaySettings>(p).ok());
    match stored {
        Some(s) => LibraryDisplaySettingsUiState {
            layout_mode: entry(s.layout_mode),
            sort_option: entry(s.sort_option),
            watched_sort_option: entry(s.watched_sort_option),
        },
        None => LibraryDisplaySettingsUiState::default(),
    }
}

static LEADING_ARTICLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^(the|an|a)\s+").expect("fixed pattern"));

/// Leading "The", "A" and "An" are ignored.
pub(crate) fn strip_leading_article(title: &str) -> String {
    LEADING_ARTICLE.replace(title, "").into_owned()
}

fn title_sort_key(item: &LibraryItem) -> String {
    strip_leading_article(title_tie_break_key(item).trim())
}

fn release_year(item: &LibraryItem) -> Option<i32> {
    static YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"[0-9]{4}").expect("fixed pattern"));
    item.release_info.as_deref().and_then(|info| YEAR.find(info)).and_then(|m| m.as_str().parse().ok())
}

fn title_tie_break_key(item: &LibraryItem) -> String {
    if item.name.trim().is_empty() { item.id.to_lowercase() } else { item.name.to_lowercase() }
}

pub fn library_display_item_key(item: &LibraryItem) -> String {
    format!("{}:{}", item.r#type.trim().to_lowercase(), item.id.trim())
}
