//! HomeCatalogSettingsRepository.kt, HomeCatalogSettingsStorage(.desktop).kt, HomeCatalogSettingsSyncService.kt.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::content::ManagedAddon;
use crate::account::AuthState;
use crate::content::enabled_addons;
use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};
use crate::home::home_models::all_home_catalog_definitions;
use crate::home::{Collection, HomeCatalogDefinition};
use crate::servers::ServerCatalog;

pub const HOME_CATALOG_SETTINGS_STORE: &str = "nuvio_home_catalog_settings";

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogSettingsItem {
    pub key: String,
    pub default_title: String,
    pub addon_name: String,
    pub custom_title: String,
    pub enabled: bool,
    pub hero_source_enabled: bool,
    pub order: i32,
    pub is_collection: bool,
    pub collection_id: Option<String>,
    pub is_pinned_to_top: bool,
    pub can_reorder: bool,
    pub addon_key: Option<String>,
}

impl HomeCatalogSettingsItem {
    pub fn display_title(&self) -> &str {
        if self.custom_title.trim().is_empty() { &self.default_title } else { &self.custom_title }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogSettingsUiState {
    pub hero_enabled: bool,
    pub show_catalog_type: bool,
    pub hide_unreleased_content: bool,
    pub follow_addons_order: bool,
    pub items: Vec<HomeCatalogSettingsItem>,
}

impl Default for HomeCatalogSettingsUiState {
    fn default() -> Self {
        Self { hero_enabled: true, show_catalog_type: true, hide_unreleased_content: false, follow_addons_order: false, items: Vec::new() }
    }
}

fn default_true() -> bool {
    true
}
fn default_profile_id() -> i32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncCatalogItem {
    #[serde(rename = "addon_id")]
    pub addon_id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(rename = "catalog_id")]
    pub catalog_id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(rename = "custom_title", default)]
    pub custom_title: String,
    #[serde(rename = "is_collection", default)]
    pub is_collection: bool,
    #[serde(rename = "collection_id", default)]
    pub collection_id: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncHomeCatalogPayload {
    #[serde(rename = "show_catalog_type", default = "default_true")]
    pub show_catalog_type: bool,
    #[serde(rename = "hide_unreleased_content", default)]
    pub hide_unreleased_content: bool,
    #[serde(default)]
    pub items: Vec<SyncCatalogItem>,
}

impl Default for SyncHomeCatalogPayload {
    fn default() -> Self {
        Self { show_catalog_type: true, hide_unreleased_content: false, items: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupabaseHomeCatalogSettingsBlob {
    #[serde(rename = "profile_id", default = "default_profile_id")]
    pub profile_id: i32,
    #[serde(rename = "settings_json", default)]
    pub settings_json: serde_json::Map<String, serde_json::Value>,
}

/// Kotlin `HomeCatalogSettingsStorage` (desktop store `nuvio_home_catalog_settings`).
pub struct HomeCatalogSettingsStorage {
    core: Arc<Core>,
}

impl HomeCatalogSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    fn key(&self) -> String {
        profile_key("home_catalog_settings", self.core.app().account.profile_repository.active_profile_id())
    }
    pub fn load_payload(&self) -> Option<String> {
        self.core.storage.store(HOME_CATALOG_SETTINGS_STORE).get_string(&self.key())
    }
    pub fn save_payload(&self, payload: &str) {
        self.core.storage.store(HOME_CATALOG_SETTINGS_STORE).put_string(&self.key(), Some(payload));
    }
}

/// Kotlin core/sync/SyncPlatform.kt.
const HOME_CATALOG_SHARED_SYNC_PLATFORM: &str = "home_catalog_shared";

pub const HERO_SOURCE_SELECTION_LIMIT: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HomeCatalogPreference {
    pub custom_title: String,
    pub enabled: bool,
    pub hero_source_enabled: bool,
    pub order: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HomeCatalogSettingsSnapshot {
    pub hero_enabled: bool,
    pub show_catalog_type: bool,
    pub hide_unreleased_content: bool,
    pub preferences: HashMap<String, HomeCatalogPreference>,
}

impl Default for HomeCatalogSettingsSnapshot {
    fn default() -> Self {
        Self { hero_enabled: true, show_catalog_type: true, hide_unreleased_content: false, preferences: HashMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPreference {
    key: String,
    #[serde(default)]
    custom_title: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default = "default_true")]
    hero_source_enabled: bool,
    #[serde(default)]
    order: i32,
    /// Stands in only until a source the user chose is available again.
    #[serde(default)]
    hero_auto_picked: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPayload {
    #[serde(default = "default_true")]
    hero_enabled: bool,
    #[serde(default = "default_true")]
    show_catalog_type: bool,
    #[serde(default)]
    hide_unreleased_content: bool,
    #[serde(default)]
    follow_addons_order: bool,
    #[serde(default)]
    items: Vec<StoredPreference>,
}

struct CollectionDefinition {
    key: String,
    collection_id: String,
    title: String,
    subtitle: String,
    is_pinned_to_top: bool,
}

pub(crate) fn visible_collections_with_unique_ids(collections: &[Collection]) -> Vec<Collection> {
    let mut seen = HashSet::new();
    collections.iter().filter(|c| !c.folders.is_empty() && seen.insert(c.id.clone())).cloned().collect()
}

fn build_collection_definitions(collections: &[Collection]) -> Vec<CollectionDefinition> {
    visible_collections_with_unique_ids(collections)
        .into_iter()
        .map(|c| CollectionDefinition {
            key: format!("collection_{}", c.id),
            subtitle: format!("{} folder(s)", c.folders.len()),
            collection_id: c.id,
            title: c.title,
            is_pinned_to_top: c.pin_to_top,
        })
        .collect()
}

fn addon_key(definition: &HomeCatalogDefinition) -> String {
    definition.server_connection_id.clone().unwrap_or_else(|| definition.manifest_url.clone())
}

/// Preferences keep Kotlin's map order (insertion order), which decides ties in the saved order.
#[derive(Clone, Default)]
struct Preferences(Vec<StoredPreference>);

impl Preferences {
    fn get(&self, key: &str) -> Option<&StoredPreference> {
        self.0.iter().find(|p| p.key == key)
    }
    fn put(&mut self, preference: StoredPreference) {
        match self.0.iter_mut().find(|p| p.key == preference.key) {
            Some(existing) => *existing = preference,
            None => self.0.push(preference),
        }
    }
    fn max_order(&self) -> i32 {
        self.0.iter().map(|p| p.order).max().unwrap_or(-1)
    }
}

#[derive(Default)]
struct State {
    snapshot: HomeCatalogSettingsSnapshot,
    has_loaded: bool,
    last_persisted_payload: Option<String>,
    definitions: Vec<HomeCatalogDefinition>,
    collection_definitions: Vec<CollectionDefinition>,
    /// Add-ons, collections and server revision of the last catalog sync.
    last_catalog_sync: Option<(Vec<ManagedAddon>, Vec<Collection>, i32)>,
    last_collection_sync: Option<Vec<Collection>>,
    preferences: Preferences,
    /// The stored flags, inverted where the default is true so that Default matches Kotlin.
    hero_disabled: bool,
    catalog_type_hidden: bool,
    hide_unreleased_content: bool,
    follow_addons_order: bool,
}

impl State {
    fn catalog_keys(&self) -> HashSet<&str> {
        self.definitions.iter().map(|d| d.key.as_str()).collect()
    }
    fn selected_hero_source_count(&self, excluding: Option<&str>) -> usize {
        let keys = self.catalog_keys();
        self.preferences
            .0
            .iter()
            .filter(|p| Some(p.key.as_str()) != excluding && keys.contains(p.key.as_str()) && p.hero_source_enabled)
            .count()
    }
    fn all_ordered_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .definitions
            .iter()
            .map(|d| d.key.clone())
            .chain(self.collection_definitions.iter().map(|c| c.key.clone()))
            .collect();
        keys.sort_by_key(|k| self.preferences.get(k).map_or(i32::MAX, |p| p.order));
        keys
    }
    fn pinned_keys(&self) -> HashSet<String> {
        self.collection_definitions.iter().filter(|c| c.is_pinned_to_top).map(|c| c.key.clone()).collect()
    }
    fn collection_keys(&self) -> HashSet<String> {
        self.collection_definitions.iter().map(|c| c.key.clone()).collect()
    }
    fn owners(&self) -> HashMap<String, String> {
        self.definitions.iter().map(|d| (d.key.clone(), addon_key(d))).collect()
    }
    fn effective_ordered_keys(&self) -> Vec<String> {
        let ordered = self.all_ordered_keys();
        if !self.follow_addons_order {
            return ordered;
        }
        let pinned = self.pinned_keys();
        let owners = self.owners();
        let addon_keys: Vec<String> = self.definitions.iter().map(|d| d.key.clone()).collect();
        let collection_keys: Vec<String> =
            self.collection_definitions.iter().map(|c| c.key.clone()).filter(|k| !pinned.contains(k)).collect();
        let reference: Vec<String> = ordered.iter().filter(|k| !pinned.contains(*k)).cloned().collect();
        let mut out: Vec<String> = ordered.iter().filter(|k| pinned.contains(*k)).cloned().collect();
        out.extend(follow_addons_order_keys(&addon_keys, &collection_keys, &reference, &|k| owners.get(k).cloned()));
        out
    }
    fn apply_order(&mut self, keys: &[String]) {
        for (index, key) in keys.iter().enumerate() {
            if let Some(preference) = self.preferences.0.iter_mut().find(|p| &p.key == key) {
                preference.order = index as i32;
            }
        }
    }
    fn normalize_preferences(&mut self) {
        let current = self.preferences.clone();
        let entries: Vec<(String, bool)> = self
            .definitions
            .iter()
            .map(|d| (d.key.clone(), false))
            .chain(self.collection_definitions.iter().map(|c| (c.key.clone(), true)))
            .collect();
        let known: HashSet<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
        let mut next_order = current.max_order() + 1;
        // Saved order first; keys without one keep their default order after them (the sort is stable).
        let mut ordered = entries.clone();
        ordered.sort_by_key(|(k, _)| current.get(k).map_or(i32::MAX, |p| p.order));
        let mut normalized = Preferences(current.0.iter().filter(|p| !known.contains(p.key.as_str())).cloned().collect());
        let mut enabled_hero = 0;
        let has_chosen = ordered
            .iter()
            .any(|(k, collection)| !collection && current.get(k).is_some_and(|p| p.hero_source_enabled && !p.hero_auto_picked));
        for (key, is_collection) in &ordered {
            let stored = current.get(key);
            let hero = !is_collection
                && stored.is_none_or(|p| p.hero_source_enabled)
                && !(stored.is_some_and(|p| p.hero_auto_picked) && has_chosen)
                && enabled_hero < HERO_SOURCE_SELECTION_LIMIT;
            if hero {
                enabled_hero += 1;
            }
            let order = match stored {
                Some(p) => p.order,
                None => {
                    next_order += 1;
                    next_order - 1
                }
            };
            normalized.put(StoredPreference {
                key: key.clone(),
                custom_title: stored.map(|p| p.custom_title.clone()).unwrap_or_default(),
                enabled: stored.is_none_or(|p| p.enabled),
                hero_source_enabled: hero,
                order,
                hero_auto_picked: hero && stored.is_some_and(|p| p.hero_auto_picked),
            });
        }
        self.preferences = normalized;
    }
    fn enforce_pinned_collections_at_top(&mut self) {
        let ordered = self.all_ordered_keys();
        let pinned = self.pinned_keys();
        let mut reordered: Vec<String> = ordered.iter().filter(|k| pinned.contains(*k)).cloned().collect();
        reordered.extend(ordered.iter().filter(|k| !pinned.contains(*k)).cloned());
        if reordered != ordered {
            self.apply_order(&reordered);
        }
    }
    /// After the add-on catalogs change, an empty hero selection would leave the carousel empty:
    /// pick the first catalog in Home order.
    fn select_first_hero_source_if_none(&mut self) {
        if self.selected_hero_source_count(None) > 0 {
            return;
        }
        let keys = self.catalog_keys();
        let Some(first) = self.preferences.0.iter().filter(|p| keys.contains(p.key.as_str())).min_by_key(|p| p.order).cloned()
        else {
            return;
        };
        self.preferences.put(StoredPreference { hero_source_enabled: true, hero_auto_picked: true, ..first });
    }
    fn default_preference_for_missing_key(&self, key: &str, ui: &HomeCatalogSettingsUiState) -> Option<StoredPreference> {
        let is_collection = self.collection_definitions.iter().any(|c| c.key == key);
        let is_catalog = self.definitions.iter().any(|d| d.key == key);
        if !is_collection && !is_catalog {
            return None;
        }
        Some(StoredPreference {
            key: key.to_string(),
            custom_title: String::new(),
            enabled: true,
            hero_source_enabled: is_catalog && self.selected_hero_source_count(Some(key)) < HERO_SOURCE_SELECTION_LIMIT,
            order: ui.items.iter().find(|i| i.key == key).map_or_else(|| self.preferences.max_order() + 1, |i| i.order),
            hero_auto_picked: false,
        })
    }
}

/// Kotlin `object HomeCatalogSettingsRepository`.
pub struct HomeCatalogSettingsRepository {
    core: Arc<Core>,
    state: Mutex<State>,
    sync_mutex: tokio::sync::Mutex<()>,
    pub storage: HomeCatalogSettingsStorage,
    pub ui_state: StateFlow<HomeCatalogSettingsUiState>,
}

impl HomeCatalogSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            storage: HomeCatalogSettingsStorage::new(core.clone()),
            core,
            state: Mutex::default(),
            sync_mutex: tokio::sync::Mutex::new(()),
            ui_state: StateFlow::new(Default::default()),
        }
    }

    fn locked(&self) -> parking_lot::MutexGuard<'_, State> {
        let mut state = self.state.lock();
        self.ensure_loaded(&mut state);
        state
    }

    /// Never call while holding the state lock: the Home publish reads the settings.
    fn apply_to_home(&self) {
        self.core.app().home.home_repository.apply_current_settings();
    }

    pub fn on_profile_changed(&self) {
        let mut state = self.state.lock();
        *state = State::default();
        self.ui_state.set(HomeCatalogSettingsUiState::default());
    }
    pub fn clear_local_state(&self) {
        self.on_profile_changed();
    }

    /// Kotlin default `catalogDefinitions = null`.
    pub async fn sync_catalogs(&self, addons: &[ManagedAddon], catalog_definitions: Option<&[HomeCatalogDefinition]>) {
        let _guard = self.sync_mutex.lock().await;
        let app = self.core.app();
        let collections = app.home.collection_repository.collections.value();
        let revision = app.servers.server_repository.ui_state.value().revision;
        let definitions = match catalog_definitions {
            Some(definitions) => definitions.to_vec(),
            None => all_home_catalog_definitions(&app, addons),
        };
        let mut state = self.locked();
        let input = (addons.to_vec(), collections.clone(), revision);
        if state.last_catalog_sync.as_ref() == Some(&input) {
            return;
        }
        state.definitions = definitions;
        state.collection_definitions = build_collection_definitions(&collections);
        state.last_catalog_sync = Some(input);
        state.last_collection_sync = state.last_collection_sync.take().filter(|c| c == &collections);
        if state.definitions.is_empty() && state.collection_definitions.is_empty() {
            self.publish(&mut state);
            return;
        }
        state.normalize_preferences();
        state.enforce_pinned_collections_at_top();
        state.select_first_hero_source_if_none();
        self.publish(&mut state);
        self.persist(&mut state);
    }

    /// Kotlin default `addons` = enabled add-ons from the add-on repository (pass None for that).
    pub async fn sync_collections(&self, collections: &[Collection], addons: Option<&[ManagedAddon]>) {
        let _guard = self.sync_mutex.lock().await;
        let app = self.core.app();
        let addons = match addons {
            Some(addons) => addons.to_vec(),
            None => enabled_addons(&app.content.addon_repository.ui_state.value().addons),
        };
        {
            let mut state = self.locked();
            if state.last_collection_sync.as_deref() == Some(collections) {
                return;
            }
            if state.definitions.is_empty() {
                state.definitions = all_home_catalog_definitions(&app, &addons);
            }
            state.collection_definitions = build_collection_definitions(collections);
            state.last_catalog_sync = state.last_catalog_sync.take().filter(|(_, c, _)| c.as_slice() == collections);
            state.last_collection_sync = Some(collections.to_vec());
            state.normalize_preferences();
            state.enforce_pinned_collections_at_top();
            self.publish(&mut state);
            self.persist(&mut state);
        }
        self.apply_to_home();
    }

    pub(crate) fn snapshot(&self) -> HomeCatalogSettingsSnapshot {
        self.locked().snapshot.clone()
    }

    fn change_flag(&self, change: impl FnOnce(&mut State) -> bool) {
        {
            let mut state = self.locked();
            if !change(&mut state) {
                return;
            }
            self.publish(&mut state);
            self.persist(&mut state);
        }
        self.apply_to_home();
    }

    pub fn set_hero_enabled(&self, enabled: bool) {
        self.change_flag(|s| std::mem::replace(&mut s.hero_disabled, !enabled) == enabled);
    }
    pub fn set_show_catalog_type(&self, enabled: bool) {
        self.change_flag(|s| std::mem::replace(&mut s.catalog_type_hidden, !enabled) == enabled);
    }
    pub fn set_hide_unreleased_content(&self, enabled: bool) {
        self.change_flag(|s| std::mem::replace(&mut s.hide_unreleased_content, enabled) != enabled);
    }
    pub fn set_follow_addons_order(&self, enabled: bool) {
        self.change_flag(|s| std::mem::replace(&mut s.follow_addons_order, enabled) != enabled);
    }

    fn update_preference(&self, key: &str, transform: impl FnOnce(&State, StoredPreference) -> StoredPreference) {
        self.change_flag(|state| {
            let current = state.preferences.get(key).cloned().or_else(|| {
                self.ui_state.with(|ui| state.default_preference_for_missing_key(key, ui))
            });
            let Some(current) = current else { return false };
            let updated = transform(state, current.clone());
            if updated == current {
                return false;
            }
            state.preferences.put(updated);
            true
        });
    }

    pub fn set_hero_source_enabled(&self, key: &str, enabled: bool) {
        self.update_preference(key, |state, preference| {
            if !enabled {
                StoredPreference { hero_source_enabled: false, hero_auto_picked: false, ..preference }
            } else if state.selected_hero_source_count(Some(key)) >= HERO_SOURCE_SELECTION_LIMIT {
                preference
            } else {
                StoredPreference { hero_source_enabled: true, hero_auto_picked: false, ..preference }
            }
        });
    }
    pub fn set_enabled(&self, key: &str, enabled: bool) {
        self.update_preference(key, |_, preference| StoredPreference { enabled, ..preference });
    }
    pub fn set_custom_title(&self, key: &str, title: &str) {
        self.update_preference(key, |_, preference| StoredPreference { custom_title: title.to_string(), ..preference });
    }

    pub fn reset_to_defaults(&self) {
        self.change_flag(|state| {
            state.hero_disabled = false;
            state.catalog_type_hidden = false;
            state.hide_unreleased_content = false;
            state.follow_addons_order = false;
            state.preferences = Preferences::default();
            state.normalize_preferences();
            state.enforce_pinned_collections_at_top();
            true
        });
    }

    pub fn move_up(&self, key: &str) {
        self.move_key(key, -1);
    }
    pub fn move_down(&self, key: &str) {
        self.move_key(key, 1);
    }

    fn move_key(&self, key: &str, direction: i32) {
        self.change_flag(|state| {
            let mut keys = state.effective_ordered_keys();
            if keys.is_empty() {
                return false;
            }
            if state.follow_addons_order {
                let owners = state.owners();
                match move_collection_across_addon_block(&keys, key, direction, &state.collection_keys(), &state.pinned_keys(), &|k| {
                    owners.get(k).cloned()
                }) {
                    Some(moved) => keys = moved,
                    None => return false,
                }
            } else {
                let Some(current) = keys.iter().position(|k| k == key) else { return false };
                let target = current as i64 + direction as i64;
                if target < 0 || target >= keys.len() as i64 {
                    return false;
                }
                let item = keys.remove(current);
                keys.insert(target as usize, item);
            }
            state.apply_order(&keys);
            true
        });
    }

    pub fn move_by_index(&self, from_index: i32, to_index: i32) {
        self.change_flag(|state| {
            let mut keys = state.effective_ordered_keys();
            let range = 0..keys.len() as i32;
            if !range.contains(&from_index) || !range.contains(&to_index) || from_index == to_index {
                return false;
            }
            let (from, to) = (from_index as usize, to_index as usize);
            let pinned = state.pinned_keys();
            if pinned.contains(&keys[from]) || pinned.contains(&keys[to]) {
                return false;
            }
            if state.follow_addons_order {
                let owners = state.owners();
                let (key, target) = (keys[from].clone(), keys[to].clone());
                match drag_collection_over_addon_block(&keys, &key, &target, &state.collection_keys(), &pinned, &|k| {
                    owners.get(k).cloned()
                }) {
                    Some(moved) => keys = moved,
                    None => return false,
                }
            } else {
                let item = keys.remove(from);
                keys.insert(to, item);
            }
            state.apply_order(&keys);
            true
        });
    }

    fn ensure_loaded(&self, state: &mut State) {
        if state.has_loaded {
            return;
        }
        state.has_loaded = true;
        let payload = self.storage.load_payload().unwrap_or_default();
        let payload = payload.trim();
        if payload.is_empty() {
            return;
        }
        let items = match serde_json::from_str::<StoredPayload>(payload) {
            Ok(parsed) => {
                state.last_persisted_payload = Some(payload.to_string());
                state.hero_disabled = !parsed.hero_enabled;
                state.catalog_type_hidden = !parsed.show_catalog_type;
                state.hide_unreleased_content = parsed.hide_unreleased_content;
                state.follow_addons_order = parsed.follow_addons_order;
                parsed.items
            }
            // The legacy format was the bare list.
            Err(_) => serde_json::from_str::<Vec<StoredPreference>>(payload).unwrap_or_default(),
        };
        let mut preferences = Preferences::default();
        items.into_iter().for_each(|p| preferences.put(p));
        state.preferences = preferences;
        self.publish(state);
    }

    fn publish(&self, state: &mut State) {
        let effective: HashMap<String, i32> = if state.follow_addons_order {
            state.effective_ordered_keys().into_iter().enumerate().map(|(i, k)| (k, i as i32)).collect()
        } else {
            HashMap::new()
        };
        let order_of = |key: &str, preference: Option<&StoredPreference>| {
            effective.get(key).copied().or_else(|| preference.map(|p| p.order)).unwrap_or(0)
        };
        state.snapshot = HomeCatalogSettingsSnapshot {
            hero_enabled: !state.hero_disabled,
            show_catalog_type: !state.catalog_type_hidden,
            hide_unreleased_content: state.hide_unreleased_content,
            preferences: state
                .preferences
                .0
                .iter()
                .map(|p| {
                    let preference = HomeCatalogPreference {
                        custom_title: p.custom_title.clone(),
                        enabled: p.enabled,
                        hero_source_enabled: p.hero_source_enabled,
                        order: order_of(&p.key, Some(p)),
                    };
                    (p.key.clone(), preference)
                })
                .collect(),
        };
        let mut items: Vec<HomeCatalogSettingsItem> = Vec::new();
        for definition in &state.definitions {
            let preference = state.preferences.get(&definition.key);
            items.push(HomeCatalogSettingsItem {
                key: definition.key.clone(),
                default_title: definition.default_title.clone(),
                addon_name: definition.addon_name.clone(),
                custom_title: preference.map(|p| p.custom_title.clone()).unwrap_or_default(),
                enabled: preference.is_none_or(|p| p.enabled),
                hero_source_enabled: preference.is_none_or(|p| p.hero_source_enabled),
                order: order_of(&definition.key, preference),
                is_collection: false,
                collection_id: None,
                is_pinned_to_top: false,
                can_reorder: !state.follow_addons_order,
                addon_key: Some(addon_key(definition)),
            });
        }
        for definition in &state.collection_definitions {
            let preference = state.preferences.get(&definition.key);
            items.push(HomeCatalogSettingsItem {
                key: definition.key.clone(),
                default_title: definition.title.clone(),
                addon_name: definition.subtitle.clone(),
                custom_title: preference.map(|p| p.custom_title.clone()).unwrap_or_default(),
                enabled: preference.is_none_or(|p| p.enabled),
                hero_source_enabled: false,
                order: order_of(&definition.key, preference),
                is_collection: true,
                collection_id: Some(definition.collection_id.clone()),
                is_pinned_to_top: definition.is_pinned_to_top,
                can_reorder: true,
                addon_key: None,
            });
        }
        items.sort_by_key(|i| i.order);
        self.ui_state.set(HomeCatalogSettingsUiState {
            hero_enabled: !state.hero_disabled,
            show_catalog_type: !state.catalog_type_hidden,
            hide_unreleased_content: state.hide_unreleased_content,
            follow_addons_order: state.follow_addons_order,
            items,
        });
    }

    fn persist(&self, state: &mut State) {
        let mut items = state.preferences.0.clone();
        items.sort_by_key(|p| p.order);
        let payload = serde_json::to_string(&StoredPayload {
            hero_enabled: !state.hero_disabled,
            show_catalog_type: !state.catalog_type_hidden,
            hide_unreleased_content: state.hide_unreleased_content,
            follow_addons_order: state.follow_addons_order,
            items,
        });
        let Ok(payload) = payload else { return };
        if state.last_persisted_payload.as_ref() == Some(&payload) {
            return;
        }
        self.storage.save_payload(&payload);
        state.last_persisted_payload = Some(payload);
    }

    pub fn export_to_sync_payload(&self) -> SyncHomeCatalogPayload {
        let state = self.locked();
        let mut preferences: Vec<&StoredPreference> =
            state.preferences.0.iter().filter(|p| !ServerCatalog::is_server_key(&p.key)).collect();
        preferences.sort_by_key(|p| p.order);
        let items = preferences
            .into_iter()
            .map(|p| {
                let catalog = state.definitions.iter().find(|d| d.key == p.key);
                let collection = state.collection_definitions.iter().find(|c| c.key == p.key);
                let base = SyncCatalogItem {
                    addon_id: String::new(),
                    r#type: String::new(),
                    catalog_id: String::new(),
                    enabled: p.enabled,
                    order: p.order,
                    custom_title: p.custom_title.clone(),
                    is_collection: false,
                    collection_id: String::new(),
                    key: p.key.clone(),
                };
                if collection.is_some() || p.key.starts_with("collection_") {
                    let collection_id = collection.map(|c| c.collection_id.clone()).unwrap_or_else(|| {
                        p.key.strip_prefix("collection_").unwrap_or(&p.key).to_string()
                    });
                    return SyncCatalogItem { is_collection: true, collection_id, ..base };
                }
                let parts: Vec<&str> = p.key.splitn(3, ':').collect();
                let part = |i: usize| parts.get(i).copied().unwrap_or_default().to_string();
                SyncCatalogItem {
                    addon_id: catalog.map_or_else(
                        || part(0),
                        |d| {
                            let suffix = format!(":{}:{}", d.r#type, d.catalog_id);
                            d.key.strip_suffix(&suffix).unwrap_or(&d.key).to_string()
                        },
                    ),
                    r#type: catalog.map_or_else(|| part(1), |d| d.r#type.clone()),
                    catalog_id: catalog.map_or_else(|| part(2), |d| d.catalog_id.clone()),
                    ..base
                }
            })
            .collect();
        SyncHomeCatalogPayload {
            show_catalog_type: !state.catalog_type_hidden,
            hide_unreleased_content: state.hide_unreleased_content,
            items,
        }
    }

    pub fn apply_from_remote(&self, payload: SyncHomeCatalogPayload) {
        {
            let mut state = self.locked();
            state.catalog_type_hidden = !payload.show_catalog_type;
            state.hide_unreleased_content = payload.hide_unreleased_content;
            if !payload.items.is_empty() {
                let mut remote = Preferences::default();
                for item in &payload.items {
                    let key = if !item.key.trim().is_empty() {
                        item.key.clone()
                    } else if item.is_collection {
                        format!("collection_{}", item.collection_id)
                    } else {
                        format!("{}:{}:{}", item.addon_id, item.r#type, item.catalog_id)
                    };
                    let existing = state.preferences.get(&key);
                    let preference = StoredPreference {
                        custom_title: item.custom_title.clone(),
                        enabled: item.enabled,
                        hero_source_enabled: existing.is_none_or(|p| p.hero_source_enabled),
                        order: item.order,
                        hero_auto_picked: existing.is_some_and(|p| p.hero_auto_picked),
                        key,
                    };
                    remote.put(preference);
                }
                // Keys only this device knows (or that need the explicit sync key) are kept.
                let mut preserved: Vec<StoredPreference> = state
                    .preferences
                    .0
                    .iter()
                    .filter(|p| {
                        let known = state.definitions.iter().any(|d| d.key == p.key)
                            || state.collection_definitions.iter().any(|c| c.key == p.key);
                        let explicit = !p.key.starts_with("collection_") && p.key.matches(':').count() > 2;
                        remote.get(&p.key).is_none() && (known || explicit)
                    })
                    .cloned()
                    .collect();
                preserved.extend(remote.0);
                state.preferences = Preferences(preserved);
                state.normalize_preferences();
            }
            self.publish(&mut state);
            self.persist(&mut state);
        }
        self.apply_to_home();
    }
}

// HomeCatalogAddonsOrder.kt

type OwnerOf<'a> = &'a dyn Fn(&str) -> Option<String>;

pub(crate) fn follow_addons_order_keys(addon_keys: &[String], collection_keys: &[String], reference: &[String], owner_of: OwnerOf) -> Vec<String> {
    let collections: HashSet<String> = collection_keys.iter().cloned().collect();
    if reference.is_empty() {
        return addon_keys.iter().chain(collection_keys).cloned().collect();
    }
    let index: HashMap<&String, usize> = addon_keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let mut result: Vec<String> = Vec::new();
    let mut added: HashSet<String> = HashSet::new();
    let mut pointer = 0;
    let mut add = |key: &String, result: &mut Vec<String>| {
        if added.insert(key.clone()) {
            result.push(key.clone());
        }
    };
    for key in reference {
        if collections.contains(key) {
            add(key, &mut result);
            continue;
        }
        let Some(&target) = index.get(key) else { continue };
        while pointer <= target {
            add(&addon_keys[pointer], &mut result);
            pointer += 1;
        }
    }
    for key in addon_keys.iter().skip(pointer).chain(collection_keys) {
        add(key, &mut result);
    }
    move_collections_to_addon_boundaries(result, &collections, owner_of)
}

pub(crate) fn move_collection_across_addon_block(
    order: &[String],
    key: &str,
    direction: i32,
    collection_keys: &HashSet<String>,
    pinned_keys: &HashSet<String>,
    owner_of: OwnerOf,
) -> Option<Vec<String>> {
    if !collection_keys.contains(key) || pinned_keys.contains(key) || direction == 0 {
        return None;
    }
    let current = order.iter().position(|k| k == key)?;
    let step: i64 = if direction < 0 { -1 } else { 1 };
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| order.get(i));
    let mut scan = current as i64 + step;
    while at(scan).is_some_and(|k| collection_keys.contains(k)) {
        scan += step;
    }
    let owner = owner_of(at(scan)?)?;
    while at(scan + step).is_some_and(|k| !collection_keys.contains(k) && owner_of(k).as_ref() == Some(&owner)) {
        scan += step;
    }
    let scan = scan as usize;
    if scan == current || pinned_keys.contains(&order[scan]) {
        return None;
    }
    let mut out = order.to_vec();
    let item = out.remove(current);
    out.insert(scan.min(out.len()), item);
    Some(out)
}

pub(crate) fn drag_collection_over_addon_block(
    order: &[String],
    key: &str,
    target_key: &str,
    collection_keys: &HashSet<String>,
    pinned_keys: &HashSet<String>,
    owner_of: OwnerOf,
) -> Option<Vec<String>> {
    if !collection_keys.contains(key) || pinned_keys.contains(key) || pinned_keys.contains(target_key) {
        return None;
    }
    let from = order.iter().position(|k| k == key)?;
    let target = order.iter().position(|k| k == target_key)?;
    if from == target {
        return None;
    }
    if collection_keys.contains(target_key) {
        let mut out = order.to_vec();
        let item = out.remove(from);
        out.insert(target, item);
        return Some(out);
    }
    let direction = if target > from { 1 } else { -1 };
    move_collection_across_addon_block(order, key, direction, collection_keys, pinned_keys, owner_of)
}

fn move_collections_to_addon_boundaries(mut result: Vec<String>, collection_keys: &HashSet<String>, owner_of: OwnerOf) -> Vec<String> {
    let nearest = |order: &[String], index: usize, step: i64| -> Option<String> {
        let mut scan = index as i64 + step;
        while let Some(key) = usize::try_from(scan).ok().and_then(|i| order.get(i)) {
            if !collection_keys.contains(key) {
                return owner_of(key);
            }
            scan += step;
        }
        None
    };
    let mut changed = true;
    while changed {
        changed = false;
        let mut index = 0;
        while index < result.len() {
            if !collection_keys.contains(&result[index]) {
                index += 1;
                continue;
            }
            let previous = nearest(&result, index, -1);
            if previous.is_some() && previous == nearest(&result, index, 1) {
                let key = result.remove(index);
                let mut insert_at = index;
                while insert_at < result.len() && !collection_keys.contains(&result[insert_at]) && owner_of(&result[insert_at]) == previous {
                    insert_at += 1;
                }
                result.insert(insert_at, key);
                if insert_at != index {
                    changed = true;
                }
            }
            index += 1;
        }
    }
    result
}

/// Kotlin `object HomeCatalogSettingsSyncService`.
pub struct HomeCatalogSettingsSyncService {
    core: Arc<Core>,
}

impl HomeCatalogSettingsSyncService {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> {
        // Kotlin logs and swallows every failure here.
        if let Err(e) = self.pull(profile_id).await {
            crate::core::log::line("HomeCatalogSettingsSyncService", &format!("pullFromServer failed: {e}"));
        }
        Ok(())
    }
    async fn pull(&self, profile_id: i32) -> anyhow::Result<()> {
        let app = self.core.app();
        if !matches!(app.account.auth_repository.state.value(), AuthState::Authenticated { is_anonymous: false, .. }) {
            return Ok(());
        }
        let repository = &app.home.home_catalog_settings_repository;
        let local = repository.export_to_sync_payload();
        let result = self
            .core
            .supabase
            .rpc(
                "sync_pull_home_catalog_settings",
                json!({ "p_profile_id": profile_id, "p_platform": HOME_CATALOG_SHARED_SYNC_PLATFORM }),
            )
            .await?;
        let blobs: Vec<SupabaseHomeCatalogSettingsBlob> = serde_json::from_value(result)?;
        let Some(blob) = blobs.into_iter().next() else { return Ok(()) };
        let has = |key: &str| blob.settings_json.contains_key(key);
        let (has_type, has_hide) = (has("show_catalog_type"), has("hide_unreleased_content"));
        let mut remote: SyncHomeCatalogPayload = serde_json::from_value(serde_json::Value::Object(blob.settings_json))?;
        if !has_type {
            remote.show_catalog_type = local.show_catalog_type;
        }
        if !has_hide {
            remote.hide_unreleased_content = local.hide_unreleased_content;
        }
        // Empty remote items leave the local catalog order alone; apply_from_remote handles that.
        repository.apply_from_remote(remote);
        Ok(())
    }
    // The home layout must never be pushed to the official server, so nothing here uploads it and
    // new profiles are not seeded with it.
    pub async fn seed_profile_from_current(&self, profile_id: i32) -> bool {
        let source = self.core.app().account.profile_repository.active_profile_id();
        self.seed_profile_from(source, profile_id).await
    }
    /// Kotlin returns false (switched off).
    pub async fn seed_profile_from(&self, source_profile_id: i32, profile_id: i32) -> bool {
        let _ = (source_profile_id, profile_id);
        false
    }
}

#[cfg(test)]
#[path = "home_catalog_settings_tests.rs"]
mod tests;
