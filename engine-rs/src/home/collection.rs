//! features/collection: models, repositories, sync, resolvers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::account::{put_sync_origin_client_id, AuthState};
use crate::content::{enabled_addons, AddonCatalog, ManagedAddon};
use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};
use crate::core::time::now_millis;
use crate::home::home_models::{media_type_label, primitive};
use crate::home::{
    fetch_catalog_page, filter_released_items, merge_catalog_items, next_catalog_pagination_state, supports_pagination,
    with_custom_poster_urls, CustomPosterScreen, CATALOG_PAGE_SIZE,
};
use crate::metadata::{build_image_url, normalize_tmdb_language};
use crate::watch::CurrentDateProvider;
use crate::home::{CatalogPage, MetaPreview, PosterShape};

// CollectionModels.kt

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderViewMode {
    #[default]
    TabbedGrid,
    Rows,
    FollowLayout,
}

impl FolderViewMode {
    pub fn from_string(value: &str) -> FolderViewMode {
        if value.eq_ignore_ascii_case("FOLLOW_LAYOUT") {
            FolderViewMode::FollowLayout
        } else if value.eq_ignore_ascii_case("ROWS") {
            FolderViewMode::Rows
        } else {
            FolderViewMode::TabbedGrid
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            FolderViewMode::TabbedGrid => "TABBED_GRID",
            FolderViewMode::Rows => "ROWS",
            FolderViewMode::FollowLayout => "FOLLOW_LAYOUT",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionCatalogSource {
    pub addon_id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub catalog_id: String,
    #[serde(default)]
    pub genre: Option<String>,
}

fn default_provider() -> String {
    "addon".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionSource {
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default)]
    pub addon_id: Option<String>,
    #[serde(default, rename = "type")]
    pub r#type: Option<String>,
    #[serde(default)]
    pub catalog_id: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub tmdb_source_type: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub tmdb_id: Option<i32>,
    #[serde(default)]
    pub trakt_list_id: Option<i64>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub sort_by: Option<String>,
    #[serde(default)]
    pub sort_how: Option<String>,
    #[serde(default)]
    pub filters: Option<TmdbCollectionFilters>,
}

impl Default for CollectionSource {
    fn default() -> Self {
        Self {
            provider: default_provider(),
            addon_id: None,
            r#type: None,
            catalog_id: None,
            genre: None,
            tmdb_source_type: None,
            title: None,
            tmdb_id: None,
            trakt_list_id: None,
            media_type: None,
            sort_by: None,
            sort_how: None,
            filters: None,
        }
    }
}

impl CollectionSource {
    pub fn is_tmdb(&self) -> bool {
        self.provider.eq_ignore_ascii_case("tmdb")
    }
    /// A list from a service this app no longer reads. Kept and synced as saved, never loaded.
    pub fn is_unsupported(&self) -> bool {
        self.provider.eq_ignore_ascii_case("trakt")
    }
    pub fn addon_catalog_source(&self) -> Option<CollectionCatalogSource> {
        if self.is_tmdb() || self.is_unsupported() {
            return None;
        }
        let present = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
        Some(CollectionCatalogSource {
            addon_id: present(&self.addon_id)?,
            r#type: present(&self.r#type)?,
            catalog_id: present(&self.catalog_id)?,
            genre: normalized_optional_genre(self.genre.as_deref()),
        })
    }
    /// Kotlin `CollectionSource.catalogRouteKey()`. In-memory only (the filters hash is not Kotlin's).
    pub fn catalog_route_key(&self) -> String {
        let n = |v: &Option<String>| v.clone().unwrap_or_else(|| "null".into());
        if self.is_tmdb() {
            let filters = self.filters.as_ref().map(|f| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                serde_json::to_string(f).unwrap_or_default().hash(&mut hasher);
                hasher.finish() as i32
            });
            format!(
                "tmdb_{}_{}_{}_{}_{}",
                n(&self.tmdb_source_type),
                self.tmdb_id.map_or("null".into(), |v| v.to_string()),
                n(&self.media_type),
                n(&self.sort_by),
                filters.unwrap_or(0)
            )
        } else if self.is_unsupported() {
            format!(
                "{}_{}_{}_{}_{}",
                self.provider,
                self.trakt_list_id.map_or("null".into(), |v| v.to_string()),
                n(&self.media_type),
                n(&self.sort_by),
                n(&self.sort_how)
            )
        } else {
            format!(
                "addon_{}_{}_{}_{}",
                n(&self.addon_id),
                n(&self.r#type),
                n(&self.catalog_id),
                self.genre.clone().unwrap_or_default()
            )
        }
    }
}

pub(crate) fn normalized_optional_genre(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("none")).map(str::to_string)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TmdbCollectionSourceType {
    List,
    Collection,
    Company,
    Network,
    Discover,
    Person,
    Director,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TmdbCollectionMediaType {
    #[default]
    Movie,
    Tv,
}

impl TmdbCollectionMediaType {
    pub fn value(&self) -> &'static str {
        match self {
            TmdbCollectionMediaType::Movie => "movie",
            TmdbCollectionMediaType::Tv => "tv",
        }
    }
    pub fn from_string(value: Option<&str>) -> TmdbCollectionMediaType {
        match value.map(|v| v.trim().to_lowercase()).as_deref() {
            Some("tv") | Some("series") => TmdbCollectionMediaType::Tv,
            _ => TmdbCollectionMediaType::Movie,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TmdbCollectionSort {
    Original,
    PopularDesc,
    VoteAverageDesc,
    VoteCountDesc,
    ReleaseDateDesc,
    FirstAirDateDesc,
}

impl TmdbCollectionSort {
    pub fn value(&self) -> &'static str {
        match self {
            TmdbCollectionSort::Original => "original",
            TmdbCollectionSort::PopularDesc => "popularity.desc",
            TmdbCollectionSort::VoteAverageDesc => "vote_average.desc",
            TmdbCollectionSort::VoteCountDesc => "vote_count.desc",
            TmdbCollectionSort::ReleaseDateDesc => "primary_release_date.desc",
            TmdbCollectionSort::FirstAirDateDesc => "first_air_date.desc",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TmdbCollectionFilters {
    pub with_genres: Option<String>,
    pub without_genres: Option<String>,
    pub release_date_gte: Option<String>,
    pub release_date_lte: Option<String>,
    pub vote_average_gte: Option<f64>,
    pub vote_average_lte: Option<f64>,
    pub vote_count_gte: Option<i32>,
    pub with_original_language: Option<String>,
    pub with_origin_country: Option<String>,
    pub with_keywords: Option<String>,
    pub without_keywords: Option<String>,
    pub with_companies: Option<String>,
    pub without_companies: Option<String>,
    pub with_networks: Option<String>,
    pub year: Option<i32>,
    pub watch_region: Option<String>,
    pub with_watch_providers: Option<String>,
    pub without_watch_providers: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TmdbSourceImportMetadata {
    pub title: Option<String>,
    pub cover_image_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbPresetSource {
    pub label: String,
    pub source: CollectionSource,
}

fn default_true() -> bool {
    true
}
fn default_tile_shape() -> String {
    "poster".to_string()
}
fn default_view_mode() -> String {
    "TABBED_GRID".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionFolder {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub cover_image_url: Option<String>,
    #[serde(default)]
    pub focus_gif_url: Option<String>,
    #[serde(default = "default_true")]
    pub focus_gif_enabled: bool,
    /// Kotlin `@Transient`: never written or read.
    #[serde(skip, default = "default_true")]
    pub mobile_focus_gif_enabled: bool,
    #[serde(default)]
    pub cover_emoji: Option<String>,
    #[serde(default = "default_tile_shape")]
    pub tile_shape: String,
    #[serde(default)]
    pub hide_title: bool,
    #[serde(default)]
    pub sources: Vec<CollectionSource>,
    #[serde(default)]
    pub catalog_sources: Vec<CollectionCatalogSource>,
    #[serde(default)]
    pub hero_backdrop_url: Option<String>,
    #[serde(default)]
    pub hero_video_url: Option<String>,
    #[serde(default)]
    pub title_logo_url: Option<String>,
}

impl CollectionFolder {
    pub fn resolved_sources(&self) -> Vec<CollectionSource> {
        if !self.sources.is_empty() {
            return self.sources.clone();
        }
        self.catalog_sources
            .iter()
            .map(|source| CollectionSource {
                addon_id: Some(source.addon_id.clone()),
                r#type: Some(source.r#type.clone()),
                catalog_id: Some(source.catalog_id.clone()),
                genre: normalized_optional_genre(source.genre.as_deref()),
                ..Default::default()
            })
            .collect()
    }
    pub fn resolved_catalog_sources(&self) -> Vec<CollectionCatalogSource> {
        self.resolved_sources().iter().filter_map(CollectionSource::addon_catalog_source).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub backdrop_image_url: Option<String>,
    #[serde(default)]
    pub pin_to_top: bool,
    #[serde(default = "default_view_mode")]
    pub view_mode: String,
    #[serde(default = "default_true")]
    pub show_all_tab: bool,
    #[serde(default)]
    pub folders: Vec<CollectionFolder>,
}

impl Collection {
    pub fn folder_view_mode(&self) -> FolderViewMode {
        FolderViewMode::from_string(&self.view_mode)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AvailableCatalog {
    pub addon_id: String,
    pub addon_name: String,
    pub r#type: String,
    pub catalog_id: String,
    pub catalog_name: String,
    pub genre_options: Vec<String>,
    pub genre_required: bool,
    pub default_genre: Option<String>,
}

fn default_profile_id() -> i32 {
    1
}
fn empty_array() -> serde_json::Value {
    serde_json::Value::Array(Vec::new())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupabaseCollectionBlob {
    #[serde(rename = "profile_id", default = "default_profile_id")]
    pub profile_id: i32,
    #[serde(rename = "collections_json", default = "empty_array")]
    pub collections_json: serde_json::Value,
    #[serde(rename = "updated_at", default)]
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValidationResult {
    pub valid: bool,
    pub error: Option<String>,
    pub collection_count: i32,
    pub folder_count: i32,
}

// CollectionCatalogResolver.kt

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCollectionCatalog {
    pub addon: ManagedAddon,
    pub catalog: AddonCatalog,
}

/// Kotlin `List<ManagedAddon>.findCollectionCatalog(source)`.
pub fn find_collection_catalog(addons: &[ManagedAddon], source: &CollectionCatalogSource) -> Option<ResolvedCollectionCatalog> {
    let active = enabled_addons(addons);
    let declared = active.iter().find(|a| a.manifest.as_ref().is_some_and(|m| m.id == source.addon_id));
    let resolved = |addon: &ManagedAddon, catalog: AddonCatalog| ResolvedCollectionCatalog { addon: addon.clone(), catalog };
    let exact = |catalogs: &[AddonCatalog], id: &str| catalogs.iter().find(|c| c.id == id && c.type_ == source.r#type).cloned();
    if let Some(addon) = declared {
        if let Some(manifest) = &addon.manifest {
            let base = source.catalog_id.split(',').next().unwrap_or_default();
            if let Some(catalog) = exact(&manifest.catalogs, &source.catalog_id).or_else(|| exact(&manifest.catalogs, base)) {
                return Some(resolved(addon, catalog));
            }
        }
    }
    active
        .iter()
        .find_map(|addon| Some(resolved(addon, exact(&addon.manifest.as_ref()?.catalogs, &source.catalog_id)?)))
        .or_else(|| {
            // The declared addon is installed but its manifest doesn't list this catalog. Addons such
            // as AIOMetadata still serve catalogs left out of a user's manifest, so ask it directly.
            declared.map(|addon| {
                resolved(
                    addon,
                    AddonCatalog {
                        type_: source.r#type.clone(),
                        id: source.catalog_id.clone(),
                        name: readable_catalog_name(&source.catalog_id),
                        extra: Vec::new(),
                        extra_required: Vec::new(),
                        show_in_home: None,
                    },
                )
            })
        })
}

/// Streaming-service codes used by AIOMetadata's `streaming.<code>` catalogs.
const STREAMING_SERVICE_NAMES: [(&str, &str); 25] = [
    ("nfx", "Netflix"), ("nfk", "Netflix Kids"), ("hbm", "HBO Max"), ("dnp", "Disney+"), ("amp", "Prime Video"),
    ("atp", "Apple TV+"), ("pmp", "Paramount+"), ("pcp", "Peacock"), ("hlu", "Hulu"), ("cru", "Crunchyroll"),
    ("cts", "Curiosity Stream"), ("mgl", "MagellanTV"), ("hay", "hayu"), ("clv", "Claro Video"), ("gop", "Globoplay"),
    ("hst", "Hotstar"), ("zee", "ZEE5"), ("nlz", "NLZIET"), ("vil", "Videoland"), ("sst", "SkyShowtime"),
    ("blv", "BluTV"), ("cpd", "Canal+"), ("dpe", "Discovery+"), ("mbi", "MUBI"), ("stz", "Starz"),
];

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A display name for a catalog the add-on's manifest doesn't name (only its ID is known).
pub(crate) fn readable_catalog_name(catalog_id: &str) -> String {
    let base = catalog_id.split(',').next().unwrap_or_default();
    let segments: Vec<&str> = base.split('.').map(str::trim).filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return catalog_id.to_string();
    }
    if segments.len() == 2 && segments[0].eq_ignore_ascii_case("streaming") {
        let code = segments[1].to_lowercase();
        if let Some((_, name)) = STREAMING_SERVICE_NAMES.iter().find(|(c, _)| *c == code) {
            return name.to_string();
        }
    }
    const NOISE: [&str; 9] = ["discover", "movie", "movies", "series", "tv", "show", "shows", "anime", ""];
    const PROVIDERS: [&str; 7] = ["tmdb", "tvdb", "mal", "imdb", "trakt", "tvmaze", "aiom"];
    let meaningful: Vec<&str> = segments
        .into_iter()
        .filter(|s| {
            !(s.chars().all(|c| c.is_ascii_digit()) || NOISE.contains(&s.to_lowercase().as_str()) || is_generated_id_code(s))
        })
        .collect();
    if meaningful.is_empty() {
        return catalog_id.to_string();
    }
    let without: Vec<&str> = meaningful.iter().copied().filter(|s| !PROVIDERS.contains(&s.to_lowercase().as_str())).collect();
    let kept = if without.is_empty() { meaningful } else { without };
    let name = kept
        .iter()
        .flat_map(|s| s.split(['_', '-']))
        .filter(|w| !w.trim().is_empty())
        .map(|word| match word.to_lowercase().as_str() {
            "flixpatrol" => "FlixPatrol".to_string(),
            "tv" => "TV".to_string(),
            "us" => "US".to_string(),
            "uk" => "UK".to_string(),
            _ => capitalize(word),
        })
        .collect::<Vec<_>>()
        .join(" ");
    if name.trim().is_empty() { catalog_id.to_string() } else { name }
}

/// AIOMetadata suffixes custom discover catalogs with a random code (`dreamworks.mp42jyh6`).
fn is_generated_id_code(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 6
        || !chars.iter().any(|c| c.is_alphabetic())
        || !chars.iter().any(|c| c.is_numeric())
        || !chars.iter().all(|c| c.is_alphanumeric())
    {
        return false;
    }
    if chars.len() == 8 && chars.iter().all(|c| c.is_numeric() || c.is_ascii_lowercase()) {
        return true;
    }
    chars.windows(2).filter(|w| w[0].is_numeric() != w[1].is_numeric()).count() >= 2
}

// CollectionJsonPreserver.kt

pub struct CollectionJsonPreserver;

impl CollectionJsonPreserver {
    /// Merges edited collections into the original JSON so unknown fields survive.
    pub fn merge(original_json: Option<&Value>, collections: &[Collection]) -> Value {
        let raw_by_id = objects_by(original_json, id_key);
        Value::Array(
            collections
                .iter()
                .map(|collection| {
                    let raw = raw_by_id.get(&collection.id).copied();
                    let raw_folders = objects_by(raw.and_then(|r| r.get("folders")), id_key);
                    let folders = Value::Array(
                        collection.folders.iter().map(|f| merge_folder(raw_folders.get(&f.id).copied(), f)).collect(),
                    );
                    merge_objects(raw, to_json(collection), &[("folders", folders)])
                })
                .collect(),
        )
    }
}

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn merge_folder(raw: Option<&Map<String, Value>>, folder: &CollectionFolder) -> Value {
    let raw_unified = objects_by(raw.and_then(|r| r.get("sources")), unified_source_key);
    let unified = folder
        .resolved_sources()
        .iter()
        .map(|source| {
            let element = to_json(source);
            let raw = element.as_object().and_then(unified_source_key).and_then(|k| raw_unified.get(&k).copied());
            merge_objects(raw, element, &[])
        })
        .collect();
    let raw_catalog = objects_by(raw.and_then(|r| r.get("catalogSources")), source_key);
    let catalog = folder
        .resolved_catalog_sources()
        .iter()
        .map(|source| {
            let element = to_json(source);
            let raw = element.as_object().and_then(source_key).and_then(|k| raw_catalog.get(&k).copied());
            merge_objects(raw, element, &[])
        })
        .collect();
    merge_objects(raw, to_json(folder), &[("sources", Value::Array(unified)), ("catalogSources", Value::Array(catalog))])
}

fn merge_objects(raw: Option<&Map<String, Value>>, encoded: Value, overrides: &[(&str, Value)]) -> Value {
    let mut out = raw.cloned().unwrap_or_default();
    if let Value::Object(encoded) = encoded {
        for (key, value) in encoded {
            let value = overrides.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone()).unwrap_or(value);
            out.insert(key, value);
        }
    }
    Value::Object(out)
}

fn objects_by<'a>(element: Option<&'a Value>, key: fn(&Map<String, Value>) -> Option<String>) -> HashMap<String, &'a Map<String, Value>> {
    element
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let object = e.as_object()?;
            Some((key(object)?, object))
        })
        .collect()
}

fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(primitive)
}

fn id_key(object: &Map<String, Value>) -> Option<String> {
    text(object, "id")
}

fn source_key(object: &Map<String, Value>) -> Option<String> {
    Some(format!("{}|{}|{}", text(object, "addonId")?, text(object, "type")?, text(object, "catalogId")?))
}

fn unified_source_key(object: &Map<String, Value>) -> Option<String> {
    let provider = text(object, "provider").unwrap_or_else(|| "addon".into());
    let or_empty = |key: &str| text(object, key).unwrap_or_default();
    Some(if provider.eq_ignore_ascii_case("tmdb") {
        format!("{provider}|{}|{}|{}|{}", text(object, "tmdbSourceType")?, or_empty("tmdbId"), or_empty("mediaType"), or_empty("sortBy"))
    } else if provider.eq_ignore_ascii_case("trakt") {
        format!("{provider}|{}|{}|{}|{}", text(object, "traktListId")?, or_empty("mediaType"), or_empty("sortBy"), or_empty("sortHow"))
    } else {
        format!("{provider}|{}", source_key(object)?)
    })
}

// CollectionStorage.kt (+ .desktop.kt)

fn active_profile_key(core: &Arc<Core>, name: &str) -> String {
    profile_key(name, core.app().account.profile_repository.active_profile_id())
}

fn signed_in_account(core: &Arc<Core>) -> bool {
    matches!(core.app().account.auth_repository.state.value(), AuthState::Authenticated { is_anonymous: false, .. })
}

pub struct CollectionStorage {
    core: Arc<Core>,
}

impl CollectionStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    fn get(&self, name: &str) -> Option<String> {
        self.core.storage.store("nuvio_collections").get_string(&active_profile_key(&self.core, name))
    }
    fn put(&self, name: &str, value: &str) {
        self.core.storage.store("nuvio_collections").put_string(&active_profile_key(&self.core, name), Some(value));
    }
    pub fn load_payload(&self) -> Option<String> {
        self.get("collections")
    }
    pub fn save_payload(&self, payload: &str) {
        self.put("collections", payload);
    }
    pub fn load_unsent(&self) -> bool {
        self.get("collections_unsent").as_deref() == Some("true")
    }
    pub fn save_unsent(&self, unsent: bool) {
        self.put("collections_unsent", if unsent { "true" } else { "false" });
    }
}

// CollectionRepository.kt

struct CollectionData {
    raw: Value,
    has_loaded: bool,
}

pub struct CollectionRepository {
    core: Arc<Core>,
    pub storage: CollectionStorage,
    pub collections: StateFlow<Vec<Collection>>,
    /// Held around every read-change-write of the list.
    data: Mutex<CollectionData>,
    /// Profile that made each local edit (Kotlin `localChangeEvents`).
    local_change_events: broadcast::Sender<i32>,
}

impl CollectionRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            storage: CollectionStorage::new(core.clone()),
            core,
            collections: StateFlow::new(Vec::new()),
            data: Mutex::new(CollectionData { raw: Value::Array(Vec::new()), has_loaded: false }),
            local_change_events: broadcast::channel(16).0,
        }
    }
    pub fn initialize(&self) {
        let mut data = self.data.lock();
        self.load(&mut data);
    }
    fn load(&self, data: &mut CollectionData) {
        if data.has_loaded {
            return;
        }
        data.has_loaded = true;
        let Some(payload) = self.storage.load_payload().filter(|p| !p.trim().is_empty()) else { return };
        let Ok(parsed) = serde_json::from_str::<Value>(&payload) else {
            crate::core::log::line("CollectionRepository", "Failed to load collections from storage");
            return;
        };
        data.raw = parsed.clone();
        let Ok(decoded) = serde_json::from_value::<Vec<Collection>>(parsed) else {
            crate::core::log::line("CollectionRepository", "Failed to load collections from storage");
            return;
        };
        let count = decoded.len();
        let normalized = deduplicated_by_id(decoded);
        let changed = normalized.len() != count;
        self.collections.set(self.decorate_all(&normalized));
        if changed {
            self.persist(data, false);
        }
    }
    fn decorate_all(&self, collections: &[Collection]) -> Vec<Collection> {
        self.core.app().home.collection_mobile_settings_repository.apply_to_collections(collections)
    }
    fn locked(&self) -> parking_lot::MutexGuard<'_, CollectionData> {
        let mut data = self.data.lock();
        self.load(&mut data);
        data
    }
    pub fn on_profile_changed(&self) {
        let mut data = self.data.lock();
        data.has_loaded = false;
        data.raw = Value::Array(Vec::new());
        self.collections.set(Vec::new());
    }
    pub fn clear_local_state(&self) {
        self.on_profile_changed();
    }
    pub fn get_collection(&self, id: &str) -> Option<Collection> {
        self.collections.with(|c| c.iter().find(|c| c.id == id).cloned())
    }
    pub fn add_collection(&self, collection: Collection) {
        let mut data = self.locked();
        let decorated = self.core.app().home.collection_mobile_settings_repository.apply_to_collection(&collection);
        let mut list = deduplicated_by_id(self.collections.value());
        match list.iter().position(|c| c.id == decorated.id) {
            Some(index) => list[index] = decorated,
            None => list.push(decorated),
        }
        self.collections.set(list);
        self.persist(&mut data, true);
    }
    pub fn update_collection(&self, collection: Collection) {
        let mut data = self.locked();
        let decorated = self.core.app().home.collection_mobile_settings_repository.apply_to_collection(&collection);
        let list = deduplicated_by_id(self.collections.value())
            .into_iter()
            .map(|c| if c.id == collection.id { decorated.clone() } else { c })
            .collect();
        self.collections.set(list);
        self.persist(&mut data, true);
    }
    pub fn remove_collection(&self, collection_id: &str) {
        let mut data = self.locked();
        let mut list = self.collections.value();
        list.retain(|c| c.id != collection_id);
        self.collections.set(list);
        self.persist(&mut data, true);
    }
    pub fn move_by_index(&self, from_index: i32, to_index: i32) {
        let mut data = self.locked();
        let mut list = self.collections.value();
        let range = 0..list.len() as i32;
        if from_index == to_index || !range.contains(&from_index) || !range.contains(&to_index) {
            return;
        }
        let item = list.remove(from_index as usize);
        list.insert(to_index as usize, item);
        self.collections.set(list);
        self.persist(&mut data, true);
    }
    pub fn export_to_json(&self) -> String {
        let mut data = self.locked();
        self.merged_json(&mut data).to_string()
    }
    pub fn import_from_json(&self, json_string: &str) -> anyhow::Result<Vec<Collection>> {
        let validation = self.validate_json(json_string);
        if !validation.valid {
            anyhow::bail!(validation.error.unwrap_or_default());
        }
        let raw: Value = serde_json::from_str(json_string)?;
        let imported = deduplicated_by_id(serde_json::from_str::<Vec<Collection>>(json_string)?);
        let mut data = self.data.lock();
        data.raw = raw;
        self.collections.set(self.decorate_all(&imported));
        self.persist(&mut data, true);
        Ok(imported)
    }
    pub fn validate_json(&self, json_string: &str) -> ValidationResult {
        let invalid = |error: String| ValidationResult { valid: false, error: Some(error), collection_count: 0, folder_count: 0 };
        if json_string.trim().is_empty() {
            return invalid("JSON is empty.".into());
        }
        match serde_json::from_str::<Vec<Collection>>(json_string) {
            Ok(collections) => match validate_import_model(&collections) {
                Some(error) => invalid(error),
                None => ValidationResult {
                    valid: true,
                    error: None,
                    collection_count: collections.len() as i32,
                    folder_count: collections.iter().map(|c| c.folders.len() as i32).sum(),
                },
            },
            Err(e) => invalid(format!("Invalid JSON: {e}")),
        }
    }
    pub fn get_available_catalogs(&self) -> Vec<AvailableCatalog> {
        let app = self.core.app();
        let addons = enabled_addons(&app.content.addon_repository.ui_state.value().addons);
        let mut out = Vec::new();
        for addon in &addons {
            let Some(manifest) = &addon.manifest else { continue };
            for catalog in manifest.catalogs.iter().filter(|c| c.required_extra_names().iter().all(|n| n.eq_ignore_ascii_case("genre"))) {
                let matches: Vec<_> = catalog.extra.iter().filter(|e| e.name.trim().eq_ignore_ascii_case("genre")).collect();
                let genre = matches.iter().find(|e| !e.options.is_empty()).or(matches.first());
                out.push(AvailableCatalog {
                    addon_id: manifest.id.clone(),
                    addon_name: addon.display_title(),
                    r#type: catalog.type_.clone(),
                    catalog_id: catalog.id.clone(),
                    catalog_name: catalog.name.clone(),
                    genre_options: genre.map(|g| g.options.clone()).unwrap_or_default(),
                    genre_required: catalog.requires_extra("genre"),
                    default_genre: catalog.required_genre_default(),
                });
            }
        }
        out
    }
    pub(crate) fn apply_from_remote(&self, collections: Vec<Collection>, raw_json: Value) {
        let mut data = self.data.lock();
        data.raw = raw_json;
        self.collections.set(self.decorate_all(&deduplicated_by_id(collections)));
        self.persist(&mut data, false);
    }
    pub(crate) fn on_mobile_settings_changed(&self) {
        let data = self.data.lock();
        if !data.has_loaded {
            return;
        }
        self.collections.set(self.decorate_all(&deduplicated_by_id(self.collections.value())));
    }
    fn persist(&self, data: &mut CollectionData, sync: bool) {
        let merged = self.merged_json(data).to_string();
        self.storage.save_payload(&merged);
        if sync {
            // Only an account's edits are owed to the server; a guest's must not replace it at sign-in.
            if signed_in_account(&self.core) {
                self.storage.save_unsent(true);
            }
            let _ = self.local_change_events.send(self.core.app().account.profile_repository.active_profile_id());
        }
    }
    fn merged_json(&self, data: &mut CollectionData) -> Value {
        let merged = self.collections.with(|c| CollectionJsonPreserver::merge(Some(&data.raw), c));
        data.raw = merged.clone();
        merged
    }
}

/// Last write per id wins, in first-seen order.
pub(crate) fn deduplicated_by_id(collections: Vec<Collection>) -> Vec<Collection> {
    let mut out: Vec<Collection> = Vec::with_capacity(collections.len());
    for collection in collections {
        match out.iter().position(|c| c.id == collection.id) {
            Some(index) => out[index] = collection,
            None => out.push(collection),
        }
    }
    out
}

fn validate_import_model(collections: &[Collection]) -> Option<String> {
    let blank = |v: &Option<String>| v.as_deref().is_none_or(|v| v.trim().is_empty());
    let mut ids = HashSet::new();
    for (ci, c) in collections.iter().enumerate() {
        if c.id.trim().is_empty() {
            return Some(format!("Collection {} has blank id.", ci + 1));
        }
        if !ids.insert(&c.id) {
            return Some(format!("Collection id '{}' is used more than once.", c.id));
        }
        if c.title.trim().is_empty() {
            return Some(format!("Collection '{}' has blank title.", c.id));
        }
        let mut folder_ids = HashSet::new();
        for (fi, f) in c.folders.iter().enumerate() {
            if f.id.trim().is_empty() {
                return Some(format!("Folder {} in '{}' has blank id.", fi + 1, c.title));
            }
            if !folder_ids.insert(&f.id) {
                return Some(format!("Folder id '{}' is used more than once in '{}'.", f.id, c.title));
            }
            if f.title.trim().is_empty() {
                return Some(format!("Folder '{}' in '{}' has blank title.", f.id, c.title));
            }
            for (si, s) in f.resolved_sources().iter().enumerate() {
                let bad_addon = !s.is_tmdb() && !s.is_unsupported() && (blank(&s.addon_id) || blank(&s.r#type) || blank(&s.catalog_id));
                let bad_tmdb = s.is_tmdb() && blank(&s.tmdb_source_type);
                if bad_addon || bad_tmdb {
                    return Some(format!("Source {} in folder '{}' has blank fields.", si + 1, f.title));
                }
            }
        }
    }
    None
}

// CollectionMobileSettingsStorage.kt / Repository.kt

pub struct CollectionMobileSettingsStorage {
    core: Arc<Core>,
}

impl CollectionMobileSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        self.core
            .storage
            .store("nuvio_collection_mobile_settings")
            .get_string(&active_profile_key(&self.core, "collection_mobile_settings"))
    }
    pub fn save_payload(&self, payload: &str) {
        self.core
            .storage
            .store("nuvio_collection_mobile_settings")
            .put_string(&active_profile_key(&self.core, "collection_mobile_settings"), Some(payload));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollectionMobileSettingsUiState {
    pub folder_gif_overrides: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredCollectionMobileSettingsPayload {
    #[serde(rename = "folder_gif_overrides", default)]
    pub folder_gif_overrides: Vec<StoredFolderGifOverride>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredFolderGifOverride {
    #[serde(rename = "collection_id")]
    pub collection_id: String,
    #[serde(rename = "folder_id")]
    pub folder_id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

const FOLDER_KEY_SEPARATOR: char = '\u{1F}';

fn folder_key(collection_id: &str, folder_id: &str) -> String {
    format!("{}{FOLDER_KEY_SEPARATOR}{}", collection_id.trim(), folder_id.trim())
}

pub struct CollectionMobileSettingsRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    pub storage: CollectionMobileSettingsStorage,
    pub ui_state: StateFlow<CollectionMobileSettingsUiState>,
}

impl CollectionMobileSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core: core.clone(),
            has_loaded: AtomicBool::new(false),
            storage: CollectionMobileSettingsStorage::new(core),
            ui_state: StateFlow::new(Default::default()),
        }
    }
    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
        self.core.app().home.collection_repository.on_mobile_settings_changed();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(Default::default());
    }
    pub fn is_folder_gif_enabled(&self, collection_id: &str, folder_id: &str) -> bool {
        self.ensure_loaded();
        self.ui_state.with(|s| s.folder_gif_overrides.get(&folder_key(collection_id, folder_id)).copied().unwrap_or(true))
    }
    pub fn apply_to_collections(&self, collections: &[Collection]) -> Vec<Collection> {
        self.ensure_loaded();
        collections.iter().map(|c| self.apply_to_collection(c)).collect()
    }
    pub fn apply_to_collection(&self, collection: &Collection) -> Collection {
        self.ensure_loaded();
        let mut out = collection.clone();
        for folder in &mut out.folders {
            folder.mobile_focus_gif_enabled = self.is_folder_gif_enabled(&collection.id, &folder.id);
        }
        out
    }
    pub fn replace_collection_folder_gif_settings(&self, collection_id: &str, folders: &[CollectionFolder]) {
        self.ensure_loaded();
        let prefix = format!("{}{FOLDER_KEY_SEPARATOR}", collection_id.trim());
        let mut next = self.ui_state.value().folder_gif_overrides;
        next.retain(|key, _| !key.starts_with(&prefix));
        for folder in folders {
            let key = folder_key(collection_id, &folder.id);
            if folder.mobile_focus_gif_enabled {
                next.remove(&key);
            } else {
                next.insert(key, false);
            }
        }
        self.ui_state.set(CollectionMobileSettingsUiState { folder_gif_overrides: next });
        self.persist();
        self.core.app().home.collection_repository.on_mobile_settings_changed();
    }
    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let payload = self.storage.load_payload().unwrap_or_default();
        let stored: StoredCollectionMobileSettingsPayload = serde_json::from_str(payload.trim()).unwrap_or_default();
        let overrides = stored
            .folder_gif_overrides
            .iter()
            .filter(|i| !i.collection_id.trim().is_empty() && !i.folder_id.trim().is_empty())
            .map(|i| (folder_key(&i.collection_id, &i.folder_id), i.enabled))
            .collect();
        self.ui_state.set(CollectionMobileSettingsUiState { folder_gif_overrides: overrides });
    }
    fn persist(&self) {
        let overrides = self.ui_state.value().folder_gif_overrides;
        if overrides.is_empty() {
            self.storage.save_payload("");
            return;
        }
        let mut items: Vec<StoredFolderGifOverride> = overrides
            .iter()
            .filter_map(|(key, enabled)| {
                let (collection_id, folder_id) = key.split_once(FOLDER_KEY_SEPARATOR)?;
                (!collection_id.trim().is_empty() && !folder_id.trim().is_empty()).then(|| StoredFolderGifOverride {
                    collection_id: collection_id.to_string(),
                    folder_id: folder_id.to_string(),
                    enabled: *enabled,
                })
            })
            .collect();
        items.sort_by(|a, b| (&a.collection_id, &a.folder_id).cmp(&(&b.collection_id, &b.folder_id)));
        if let Ok(payload) = serde_json::to_string(&StoredCollectionMobileSettingsPayload { folder_gif_overrides: items }) {
            self.storage.save_payload(&payload);
        }
    }
}

// CollectionSyncService.kt

const PUSH_DEBOUNCE: Duration = Duration::from_millis(1500);

pub struct CollectionSyncService {
    core: Arc<Core>,
    observe_job: Mutex<Option<JoinHandle<()>>>,
}

impl CollectionSyncService {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, observe_job: Mutex::new(None) }
    }
    pub fn start_observing(&self) {
        let mut job = self.observe_job.lock();
        if job.as_ref().is_some_and(|j| !j.is_finished()) {
            return;
        }
        let app = self.core.app();
        let mut events = app.home.collection_repository.local_change_events.subscribe();
        *job = Some(tokio::spawn(async move {
            loop {
                let mut profile_id = match events.recv().await {
                    Ok(id) => id,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                loop {
                    match tokio::time::timeout(PUSH_DEBOUNCE, events.recv()).await {
                        Ok(Ok(id)) => profile_id = id,
                        Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
                        _ => break,
                    }
                }
                if signed_in_account(&app.core) {
                    app.home.collection_sync_service.push_to_remote(profile_id).await;
                }
            }
        }));
    }
    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> {
        if self.core.app().account.profile_repository.active_profile_id() != profile_id {
            return Ok(());
        }
        // Kotlin logs and swallows every failure here.
        if let Err(e) = self.pull(profile_id).await {
            crate::core::log::line("CollectionSyncService", &format!("pullFromServer failed: {e}"));
        }
        Ok(())
    }
    async fn pull(&self, profile_id: i32) -> anyhow::Result<()> {
        let app = self.core.app();
        let active = || app.account.profile_repository.active_profile_id() == profile_id;
        let result = self.core.supabase.rpc("sync_pull_collections", json!({ "p_profile_id": profile_id })).await?;
        if !active() {
            return Ok(());
        }
        let blobs: Vec<SupabaseCollectionBlob> = serde_json::from_value(result)?;
        // An edit that never uploaded, or was made during this download, wins over the server copy.
        if app.home.collection_repository.storage.load_unsent() {
            self.push_to_remote(profile_id).await;
            return Ok(());
        }
        let Some(blob) = blobs.into_iter().next() else { return Ok(()) };
        let remote = if blob.collections_json.is_null() { Value::Array(Vec::new()) } else { blob.collections_json };
        let remote_json = remote.to_string();
        let local_json = app.home.collection_repository.export_to_json();
        if !active() || remote_json == local_json {
            return Ok(());
        }
        let collections: Vec<Collection> = serde_json::from_value(remote.clone())?;
        if active() {
            app.home.collection_repository.apply_from_remote(collections, remote);
        }
        Ok(())
    }
    async fn push_to_remote(&self, profile_id: i32) {
        let app = self.core.app();
        let active = || app.account.profile_repository.active_profile_id() == profile_id;
        if !active() {
            return;
        }
        let collections_json = app.home.collection_repository.export_to_json();
        if !active() {
            return;
        }
        let Ok(element) = serde_json::from_str::<Value>(&collections_json) else { return };
        let mut params = Map::new();
        params.insert("p_profile_id".into(), profile_id.into());
        params.insert("p_collections_json".into(), element);
        put_sync_origin_client_id(&app, &mut params);
        match self.core.supabase.rpc("sync_push_collections", Value::Object(params)).await {
            Ok(_) => {
                if active() && app.home.collection_repository.export_to_json() == collections_json {
                    app.home.collection_repository.storage.save_unsent(false);
                }
            }
            Err(e) => crate::core::log::line("CollectionSyncService", &format!("pushToRemote failed: {e}")),
        }
    }
}

// CollectionEditorRepository.kt

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TmdbBuilderMode {
    #[default]
    Presets,
    List,
    Production,
    Network,
    Collection,
    Person,
    Director,
    Discover,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CollectionEditorUiState {
    pub is_new: bool,
    pub collection_id: String,
    pub title: String,
    pub backdrop_image_url: String,
    pub pin_to_top: bool,
    pub view_mode: FolderViewMode,
    pub show_all_tab: bool,
    pub folders: Vec<CollectionFolder>,
    pub is_loading: bool,
    pub available_catalogs: Vec<AvailableCatalog>,
    pub editing_folder: Option<CollectionFolder>,
    pub show_folder_editor: bool,
    pub show_catalog_picker: bool,
    pub show_tmdb_source_picker: bool,
    pub genre_picker_source_index: Option<i32>,
    pub tmdb_builder_mode: TmdbBuilderMode,
    pub tmdb_input: String,
    pub tmdb_title_input: String,
    pub tmdb_media_type: TmdbCollectionMediaType,
    pub tmdb_media_both: bool,
    pub tmdb_sort_by: String,
    pub tmdb_filters: TmdbCollectionFilters,
    pub tmdb_company_results: Vec<TmdbCompanySearchResult>,
    pub tmdb_collection_results: Vec<TmdbCollectionSearchResult>,
    pub tmdb_search_error: Option<String>,
    pub source_picker_completion_generation: i64,
}

impl Default for CollectionEditorUiState {
    fn default() -> Self {
        Self {
            is_new: true,
            collection_id: String::new(),
            title: String::new(),
            backdrop_image_url: String::new(),
            pin_to_top: false,
            view_mode: FolderViewMode::TabbedGrid,
            show_all_tab: true,
            folders: Vec::new(),
            is_loading: true,
            available_catalogs: Vec::new(),
            editing_folder: None,
            show_folder_editor: false,
            show_catalog_picker: false,
            show_tmdb_source_picker: false,
            genre_picker_source_index: None,
            tmdb_builder_mode: TmdbBuilderMode::Presets,
            tmdb_input: String::new(),
            tmdb_title_input: String::new(),
            tmdb_media_type: TmdbCollectionMediaType::Movie,
            tmdb_media_both: false,
            tmdb_sort_by: TmdbCollectionSort::PopularDesc.value().to_string(),
            tmdb_filters: TmdbCollectionFilters::default(),
            tmdb_company_results: Vec::new(),
            tmdb_collection_results: Vec::new(),
            tmdb_search_error: None,
            source_picker_completion_generation: 0,
        }
    }
}

const COVER_METADATA_SOURCE_TYPES: [TmdbCollectionSourceType; 5] = [
    TmdbCollectionSourceType::Collection,
    TmdbCollectionSourceType::Company,
    TmdbCollectionSourceType::Network,
    TmdbCollectionSourceType::Person,
    TmdbCollectionSourceType::Director,
];

/// Kotlin `CollectionFolder.withSources`.
fn with_sources(folder: &CollectionFolder, sources: Vec<CollectionSource>) -> CollectionFolder {
    CollectionFolder {
        catalog_sources: sources.iter().filter_map(CollectionSource::addon_catalog_source).collect(),
        sources,
        ..folder.clone()
    }
}

fn media_name(media: TmdbCollectionMediaType) -> String {
    match media {
        TmdbCollectionMediaType::Movie => "MOVIE".into(),
        TmdbCollectionMediaType::Tv => "TV".into(),
    }
}

fn selected_media_types(state: &CollectionEditorUiState, source_type: TmdbCollectionSourceType) -> Vec<TmdbCollectionMediaType> {
    use TmdbCollectionSourceType as Kind;
    match source_type {
        Kind::Company | Kind::Person | Kind::Director | Kind::Discover => {
            if state.tmdb_media_both {
                vec![TmdbCollectionMediaType::Movie, TmdbCollectionMediaType::Tv]
            } else {
                vec![state.tmdb_media_type]
            }
        }
        Kind::Network => vec![TmdbCollectionMediaType::Tv],
        Kind::Collection | Kind::List => vec![TmdbCollectionMediaType::Movie],
    }
}

fn title_for_media(title: &str, media: TmdbCollectionMediaType, add_suffix: bool) -> String {
    if !add_suffix {
        return title.to_string();
    }
    let suffix = if media == TmdbCollectionMediaType::Movie { "Movies" } else { "Series" };
    format!("{title} {suffix}")
}

/// Kotlin `object CollectionEditorRepository` (mostly screen state; every Kotlin method kept).
pub struct CollectionEditorRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<CollectionEditorUiState>,
}

impl CollectionEditorRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CollectionEditorUiState::default()) }
    }

    fn edit(&self, change: impl FnOnce(&mut CollectionEditorUiState)) {
        let mut state = self.ui_state.value();
        change(&mut state);
        self.ui_state.set(state);
    }
    fn editing(&self) -> Option<CollectionFolder> {
        self.ui_state.with(|s| s.editing_folder.clone())
    }
    fn edit_editing(&self, change: impl FnOnce(&mut CollectionFolder)) {
        self.edit(|s| {
            if let Some(folder) = &mut s.editing_folder {
                change(folder);
            }
        });
    }

    pub fn initialize(&self, collection_id: Option<&str>) {
        let app = self.core.app();
        let available_catalogs = app.home.collection_repository.get_available_catalogs();
        if let Some(existing) = collection_id.and_then(|id| app.home.collection_repository.get_collection(id)) {
            self.ui_state.set(CollectionEditorUiState {
                is_new: false,
                collection_id: existing.id.clone(),
                title: existing.title.clone(),
                backdrop_image_url: existing.backdrop_image_url.clone().unwrap_or_default(),
                pin_to_top: existing.pin_to_top,
                view_mode: existing.folder_view_mode(),
                show_all_tab: existing.show_all_tab,
                folders: existing.folders,
                is_loading: false,
                available_catalogs,
                ..Default::default()
            });
            return;
        }
        self.ui_state.set(CollectionEditorUiState {
            collection_id: uuid::Uuid::new_v4().to_string(),
            is_loading: false,
            available_catalogs,
            ..Default::default()
        });
    }
    pub fn clear(&self) {
        self.ui_state.set(CollectionEditorUiState::default());
    }
    pub fn set_title(&self, title: &str) {
        self.edit(|s| s.title = title.to_string());
    }
    pub fn set_backdrop_image_url(&self, url: &str) {
        self.edit(|s| s.backdrop_image_url = url.to_string());
    }
    pub fn set_pin_to_top(&self, pin_to_top: bool) {
        self.edit(|s| s.pin_to_top = pin_to_top);
    }
    pub fn set_view_mode(&self, view_mode: FolderViewMode) {
        self.edit(|s| s.view_mode = view_mode);
    }
    pub fn set_show_all_tab(&self, show: bool) {
        self.edit(|s| s.show_all_tab = show);
    }
    pub fn add_folder(&self, default_title: &str) {
        let folder = CollectionFolder {
            id: uuid::Uuid::new_v4().to_string(),
            title: default_title.to_string(),
            cover_image_url: None,
            focus_gif_url: None,
            focus_gif_enabled: true,
            mobile_focus_gif_enabled: true,
            cover_emoji: None,
            tile_shape: default_tile_shape(),
            hide_title: false,
            sources: Vec::new(),
            catalog_sources: Vec::new(),
            hero_backdrop_url: None,
            hero_video_url: None,
            title_logo_url: None,
        };
        self.edit(|s| {
            s.editing_folder = Some(folder);
            s.show_folder_editor = true;
        });
    }
    pub fn edit_folder(&self, folder_id: &str) {
        self.edit(|s| {
            if let Some(folder) = s.folders.iter().find(|f| f.id == folder_id) {
                s.editing_folder = Some(folder.clone());
                s.show_folder_editor = true;
            }
        });
    }
    pub fn remove_folder(&self, folder_id: &str) {
        self.edit(|s| s.folders.retain(|f| f.id != folder_id));
    }
    pub fn move_folder_by_index(&self, from_index: i32, to_index: i32) {
        self.edit(|s| {
            let range = 0..s.folders.len() as i32;
            if from_index != to_index && range.contains(&from_index) && range.contains(&to_index) {
                let item = s.folders.remove(from_index as usize);
                s.folders.insert(to_index as usize, item);
            }
        });
    }
    pub fn update_folder_title(&self, title: &str) {
        self.edit_editing(|f| f.title = title.to_string());
    }
    pub fn update_folder_cover_image(&self, url: &str) {
        self.edit_editing(|f| {
            f.cover_image_url = Some(url.to_string());
            f.cover_emoji = None;
        });
    }
    pub fn update_folder_focus_gif_url(&self, url: &str) {
        self.edit_editing(|f| f.focus_gif_url = Some(url.to_string()).filter(|u| !u.trim().is_empty()));
    }
    pub fn update_folder_mobile_focus_gif_enabled(&self, enabled: bool) {
        self.edit_editing(|f| f.mobile_focus_gif_enabled = enabled);
    }
    pub fn update_folder_cover_emoji(&self, emoji: &str) {
        self.edit_editing(|f| {
            f.cover_emoji = Some(emoji.to_string());
            f.cover_image_url = None;
        });
    }
    pub fn clear_folder_cover(&self) {
        self.edit_editing(|f| {
            f.cover_image_url = None;
            f.cover_emoji = None;
        });
    }
    pub fn update_folder_tile_shape(&self, shape: PosterShape) {
        let name = match shape {
            PosterShape::Poster => "poster",
            PosterShape::Square => "square",
            PosterShape::Landscape => "landscape",
        };
        self.edit_editing(|f| f.tile_shape = name.to_string());
    }
    pub fn update_folder_hide_title(&self, hide: bool) {
        self.edit_editing(|f| f.hide_title = hide);
    }
    pub fn add_catalog_source(&self, catalog: &AvailableCatalog) {
        let Some(folder) = self.editing() else { return };
        let genre = catalog
            .genre_required
            .then(|| catalog.default_genre.clone().or_else(|| catalog.genre_options.first().cloned()))
            .flatten();
        let mut sources = folder.resolved_sources();
        sources.push(CollectionSource {
            addon_id: Some(catalog.addon_id.clone()),
            r#type: Some(catalog.r#type.clone()),
            catalog_id: Some(catalog.catalog_id.clone()),
            genre,
            ..Default::default()
        });
        self.edit(|s| s.editing_folder = Some(with_sources(&folder, sources)));
    }
    pub fn remove_catalog_source(&self, index: i32) {
        let Some(folder) = self.editing() else { return };
        let mut sources = folder.resolved_sources();
        let Some(index) = usize::try_from(index).ok().filter(|i| *i < sources.len()) else { return };
        sources.remove(index);
        self.edit(|s| {
            s.editing_folder = Some(with_sources(&folder, sources));
            s.genre_picker_source_index = None;
        });
    }
    pub fn update_catalog_source_genre(&self, index: i32, genre: Option<&str>) {
        let Some(folder) = self.editing() else { return };
        let mut sources = folder.resolved_sources();
        let Some(source) = usize::try_from(index).ok().and_then(|i| sources.get_mut(i)) else { return };
        if source.addon_catalog_source().is_none() {
            return;
        }
        source.genre = genre.map(str::to_string);
        self.edit(|s| s.editing_folder = Some(with_sources(&folder, sources)));
    }
    pub fn toggle_catalog_source(&self, catalog: &AvailableCatalog) {
        let Some(folder) = self.editing() else { return };
        let existing = folder.resolved_sources().iter().position(|s| {
            !s.is_tmdb()
                && !s.is_unsupported()
                && s.addon_id.as_deref() == Some(&catalog.addon_id)
                && s.r#type.as_deref() == Some(&catalog.r#type)
                && s.catalog_id.as_deref() == Some(&catalog.catalog_id)
        });
        match existing {
            Some(index) => self.remove_catalog_source(index as i32),
            None => self.add_catalog_source(catalog),
        }
    }
    pub fn show_catalog_picker(&self) {
        self.edit(|s| {
            s.show_catalog_picker = true;
            s.show_tmdb_source_picker = false;
            s.genre_picker_source_index = None;
        });
    }
    pub fn hide_catalog_picker(&self) {
        self.edit(|s| s.show_catalog_picker = false);
    }
    pub fn show_tmdb_source_picker(&self) {
        self.edit(|s| {
            s.show_tmdb_source_picker = true;
            s.show_catalog_picker = false;
            s.genre_picker_source_index = None;
            s.tmdb_search_error = None;
        });
    }
    pub fn hide_tmdb_source_picker(&self) {
        self.edit(|s| {
            s.show_tmdb_source_picker = false;
            s.tmdb_search_error = None;
        });
    }
    pub fn show_genre_picker(&self, index: i32) {
        let Some(folder) = self.editing() else { return };
        let sources = folder.resolved_sources();
        if usize::try_from(index).ok().and_then(|i| sources.get(i)).and_then(|s| s.addon_catalog_source()).is_none() {
            return;
        }
        self.edit(|s| {
            s.genre_picker_source_index = Some(index);
            s.show_catalog_picker = false;
            s.show_tmdb_source_picker = false;
        });
    }
    pub fn hide_genre_picker(&self) {
        self.edit(|s| s.genre_picker_source_index = None);
    }
    pub fn save_folder_edit(&self) {
        let Some(folder) = self.editing() else { return };
        let normalized = with_sources(&folder, folder.resolved_sources());
        self.edit(|s| match s.folders.iter().any(|f| f.id == normalized.id) {
            true => s.folders.iter_mut().filter(|f| f.id == normalized.id).for_each(|f| *f = normalized.clone()),
            false => s.folders.push(normalized),
        });
        self.cancel_folder_edit();
    }
    pub fn cancel_folder_edit(&self) {
        self.edit(|s| {
            s.editing_folder = None;
            s.show_folder_editor = false;
            s.show_catalog_picker = false;
            s.show_tmdb_source_picker = false;
            s.genre_picker_source_index = None;
        });
    }
    pub fn set_tmdb_builder_mode(&self, mode: TmdbBuilderMode) {
        use TmdbBuilderMode as Mode;
        self.edit(|s| {
            s.tmdb_builder_mode = mode;
            if mode == Mode::Network {
                s.tmdb_media_type = TmdbCollectionMediaType::Tv;
            }
            s.tmdb_sort_by = match mode {
                Mode::List | Mode::Collection => "original",
                _ => "popularity.desc",
            }
            .to_string();
            if matches!(mode, Mode::Network | Mode::List | Mode::Collection) {
                s.tmdb_media_both = false;
            }
            s.tmdb_company_results = Vec::new();
            s.tmdb_collection_results = Vec::new();
            s.tmdb_search_error = None;
        });
    }
    pub fn set_tmdb_input(&self, value: &str) {
        self.edit(|s| {
            s.tmdb_input = value.to_string();
            s.tmdb_search_error = None;
        });
    }
    pub fn set_tmdb_title_input(&self, value: &str) {
        self.edit(|s| s.tmdb_title_input = value.to_string());
    }
    pub fn set_tmdb_media_type(&self, value: TmdbCollectionMediaType) {
        self.edit(|s| {
            s.tmdb_media_type = value;
            s.tmdb_media_both = false;
        });
    }
    pub fn set_tmdb_media_both(&self, value: bool) {
        self.edit(|s| {
            s.tmdb_media_both = value;
            if value {
                s.tmdb_media_type = TmdbCollectionMediaType::Movie;
            }
        });
    }
    pub fn set_tmdb_sort_by(&self, value: &str) {
        self.edit(|s| s.tmdb_sort_by = value.to_string());
    }
    pub fn update_tmdb_filters(&self, transform: impl FnOnce(&TmdbCollectionFilters) -> TmdbCollectionFilters) {
        self.edit(|s| s.tmdb_filters = transform(&s.tmdb_filters));
    }
    pub fn add_tmdb_preset(&self, source: CollectionSource) {
        self.add_tmdb_source(source);
    }
    pub fn search_tmdb_companies(&self) {
        let query = self.ui_state.with(|s| s.tmdb_input.trim().to_string());
        if query.is_empty() {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let result = app.home.tmdb_collection_source_resolver.search_companies(&query).await;
            app.home.collection_editor_repository.edit(|s| {
                s.tmdb_search_error = result.as_ref().err().map(|e| e.to_string());
                s.tmdb_company_results = result.unwrap_or_default();
            });
        });
    }
    pub fn search_tmdb_collections(&self) {
        let query = self.ui_state.with(|s| s.tmdb_input.trim().to_string());
        if query.is_empty() {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let result = app.home.tmdb_collection_source_resolver.search_collections(&query).await;
            app.home.collection_editor_repository.edit(|s| {
                s.tmdb_search_error = result.as_ref().err().map(|e| e.to_string());
                s.tmdb_collection_results = result.unwrap_or_default();
            });
        });
    }
    pub fn add_tmdb_source(&self, source: CollectionSource) {
        let source_type = tmdb_type(&source);
        match source.tmdb_id.filter(|_| COVER_METADATA_SOURCE_TYPES.contains(&source_type)) {
            Some(id) => {
                let app = self.core.app();
                tokio::spawn(async move {
                    let resolved = app.home.tmdb_collection_source_resolver.import_metadata(source_type, id).await.ok();
                    let mut source = source;
                    if source.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
                        source.title = resolved.as_ref().and_then(|m| m.title.clone());
                    }
                    let cover = resolved.and_then(|m| m.cover_image_url);
                    app.home.collection_editor_repository.add_tmdb_sources(vec![source], cover);
                });
            }
            None => self.add_tmdb_sources(vec![source], None),
        }
    }
    /// A company or collection picked from search: the typed title and "both types" apply to it.
    pub fn add_tmdb_search_result(&self, source: CollectionSource) {
        let state = self.ui_state.value();
        let media_types = selected_media_types(&state, tmdb_type(&source));
        let base = if state.tmdb_title_input.trim().is_empty() {
            source.title.clone().unwrap_or_default()
        } else {
            state.tmdb_title_input.clone()
        };
        let sources = media_types
            .iter()
            .map(|&media| CollectionSource {
                title: Some(title_for_media(&base, media, media_types.len() > 1)),
                media_type: Some(media_name(media)),
                ..source.clone()
            })
            .collect();
        self.add_tmdb_sources_from_picker(sources);
    }
    pub fn add_tmdb_sources_from_picker(&self, sources: Vec<CollectionSource>) {
        let metadata = sources.iter().find_map(|s| {
            let kind = tmdb_type(s);
            s.tmdb_id.filter(|_| COVER_METADATA_SOURCE_TYPES.contains(&kind)).map(|id| (kind, id))
        });
        match metadata {
            Some((kind, id)) => {
                let app = self.core.app();
                tokio::spawn(async move {
                    let cover = app
                        .home
                        .tmdb_collection_source_resolver
                        .import_metadata(kind, id)
                        .await
                        .ok()
                        .and_then(|m| m.cover_image_url);
                    app.home.collection_editor_repository.add_tmdb_sources(sources, cover);
                });
            }
            None => self.add_tmdb_sources(sources, None),
        }
    }
    pub fn add_tmdb_source_from_input(&self) {
        use TmdbCollectionSourceType as Kind;
        let state = self.ui_state.value();
        let source_type = match state.tmdb_builder_mode {
            TmdbBuilderMode::Presets | TmdbBuilderMode::Discover => Kind::Discover,
            TmdbBuilderMode::List => Kind::List,
            TmdbBuilderMode::Collection => Kind::Collection,
            TmdbBuilderMode::Production => Kind::Company,
            TmdbBuilderMode::Network => Kind::Network,
            TmdbBuilderMode::Person => Kind::Person,
            TmdbBuilderMode::Director => Kind::Director,
        };
        let app = self.core.app();
        let id = app.home.tmdb_collection_source_resolver.parse_tmdb_id(&state.tmdb_input);
        if source_type != Kind::Discover && id.is_none() {
            self.edit(|s| s.tmdb_search_error = Some("Enter a valid TMDB ID or URL.".into()));
            return;
        }
        let media_types = selected_media_types(&state, source_type);
        let base = if state.tmdb_title_input.trim().is_empty() {
            let shown = id.map(|i| i.to_string()).unwrap_or_default();
            let named = |kind: &str| format!("TMDB {kind} {shown}").trim().to_string();
            match source_type {
                Kind::List => named("List"),
                Kind::Collection => named("Collection"),
                Kind::Company => named("Production"),
                Kind::Network => named("Network"),
                Kind::Person => named("Person"),
                Kind::Director => named("Director"),
                Kind::Discover => "TMDB Discover".to_string(),
            }
        } else {
            state.tmdb_title_input.clone()
        };
        let sources: Vec<CollectionSource> = media_types
            .iter()
            .map(|&media| CollectionSource {
                provider: "tmdb".into(),
                tmdb_source_type: serde_json::to_value(source_type).ok().and_then(|v| primitive(&v)),
                title: Some(title_for_media(&base, media, media_types.len() > 1)),
                tmdb_id: id,
                media_type: Some(media_name(media)),
                sort_by: Some(state.tmdb_sort_by.clone()),
                // The filter boxes only show in Discover mode; do not carry them to other kinds.
                filters: Some(if source_type == Kind::Discover { state.tmdb_filters.clone() } else { Default::default() }),
                ..Default::default()
            })
            .collect();
        let Some(id) = id.filter(|_| matches!(source_type, Kind::List | Kind::Collection)) else {
            self.add_tmdb_sources_from_picker(sources);
            return;
        };
        let title_input = state.tmdb_title_input.clone();
        tokio::spawn(async move {
            let editor = &app.home.collection_editor_repository;
            match app.home.tmdb_collection_source_resolver.import_metadata(source_type, id).await {
                Ok(metadata) => {
                    let title = if title_input.trim().is_empty() { metadata.title.unwrap_or(base) } else { title_input };
                    let sources = sources.into_iter().map(|s| CollectionSource { title: Some(title.clone()), ..s }).collect();
                    editor.add_tmdb_sources(sources, metadata.cover_image_url);
                }
                Err(error) => editor.edit(|s| s.tmdb_search_error = Some(error.to_string())),
            }
        });
    }
    fn add_tmdb_sources(&self, sources: Vec<CollectionSource>, cover_image_url: Option<String>) {
        let Some(folder) = self.editing() else { return };
        let mut keys: HashSet<String> = folder.resolved_sources().iter().map(CollectionSource::catalog_route_key).collect();
        let new: Vec<CollectionSource> = sources.into_iter().filter(|s| keys.insert(s.catalog_route_key())).collect();
        if new.is_empty() {
            return;
        }
        let apply_cover = new.iter().any(|s| COVER_METADATA_SOURCE_TYPES.contains(&tmdb_type(s)))
            && cover_image_url.as_deref().is_some_and(|c| !c.trim().is_empty())
            && folder.cover_image_url.as_deref().is_none_or(|c| c.trim().is_empty());
        let mut all = folder.resolved_sources();
        all.extend(new);
        let mut updated = with_sources(&folder, all);
        if apply_cover {
            updated.cover_image_url = cover_image_url;
            updated.cover_emoji = None;
        }
        self.edit(|s| {
            s.editing_folder = Some(updated);
            s.show_tmdb_source_picker = false;
            s.tmdb_input = String::new();
            s.tmdb_title_input = String::new();
            s.tmdb_company_results = Vec::new();
            s.tmdb_collection_results = Vec::new();
            s.tmdb_search_error = None;
            s.source_picker_completion_generation += 1;
        });
    }
    pub fn save(&self) -> bool {
        if self.ui_state.with(|s| s.title.trim().is_empty()) {
            return false;
        }
        // A folder still open in the folder editor is part of what the user is saving.
        self.save_folder_edit();
        let state = self.ui_state.value();
        let view_mode = state.view_mode.name().to_string();
        let collection = Collection {
            id: state.collection_id.clone(),
            title: state.title.trim().to_string(),
            backdrop_image_url: Some(state.backdrop_image_url.clone()).filter(|u| !u.trim().is_empty()),
            pin_to_top: state.pin_to_top,
            view_mode,
            show_all_tab: state.show_all_tab,
            folders: state.folders,
        };
        let app = self.core.app();
        app.home.collection_mobile_settings_repository.replace_collection_folder_gif_settings(&collection.id, &collection.folders);
        if state.is_new {
            app.home.collection_repository.add_collection(collection);
        } else {
            app.home.collection_repository.update_collection(collection);
        }
        true
    }
}

// FolderDetailRepository.kt

#[derive(Clone, Debug, PartialEq)]
pub struct FolderTab {
    pub label: String,
    pub type_label: String,
    pub source: Option<CollectionSource>,
    pub source_key: Option<String>,
    pub manifest_url: Option<String>,
    pub r#type: String,
    pub catalog_id: String,
    pub genre: Option<String>,
    pub supports_pagination: bool,
    pub items: Vec<MetaPreview>,
    pub is_loading: bool,
    pub is_loading_more: bool,
    pub next_skip: Option<i32>,
    pub consecutive_duplicate_pages: i32,
    pub error: Option<String>,
    pub is_all_tab: bool,
}

impl FolderTab {
    pub fn can_load_more(&self) -> bool {
        self.supports_pagination && self.next_skip.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FolderDetailUiState {
    pub folder: Option<CollectionFolder>,
    pub collection_title: String,
    pub view_mode: FolderViewMode,
    pub tabs: Vec<FolderTab>,
    pub selected_tab_index: i32,
    pub is_loading: bool,
    pub show_all_tab: bool,
}

impl Default for FolderDetailUiState {
    fn default() -> Self {
        Self {
            folder: None,
            collection_title: String::new(),
            view_mode: FolderViewMode::TabbedGrid,
            tabs: Vec::new(),
            selected_tab_index: 0,
            is_loading: true,
            show_all_tab: true,
        }
    }
}

impl FolderDetailUiState {
    pub fn selected_tab(&self) -> Option<&FolderTab> {
        usize::try_from(self.selected_tab_index).ok().and_then(|i| self.tabs.get(i))
    }
}

#[derive(Default)]
struct FolderJobs {
    load_jobs: HashMap<usize, JoinHandle<()>>,
    active: Option<(String, String, bool)>,
}

pub struct FolderDetailRepository {
    core: Arc<Core>,
    jobs: Mutex<FolderJobs>,
    pub ui_state: StateFlow<FolderDetailUiState>,
}

impl FolderDetailRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, jobs: Mutex::default(), ui_state: StateFlow::new(FolderDetailUiState::default()) }
    }

    pub fn initialize(&self, collection_id: &str, folder_id: &str) {
        let app = self.core.app();
        let show_catalog_type = app.home.home_catalog_settings_repository.snapshot().show_catalog_type;
        let active = (collection_id.to_string(), folder_id.to_string(), show_catalog_type);
        if self.jobs.lock().active.as_ref() == Some(&active)
            && self.ui_state.with(|s| s.folder.as_ref().is_some_and(|f| f.id == folder_id) && !s.tabs.is_empty())
        {
            return;
        }

        self.clear();
        self.jobs.lock().active = Some(active);

        let collection = app.home.collection_repository.get_collection(collection_id);
        let folder = collection.as_ref().and_then(|c| c.folders.iter().find(|f| f.id == folder_id).cloned());
        let (Some(collection), Some(folder)) = (collection, folder) else {
            self.ui_state.set(FolderDetailUiState { is_loading: false, ..Default::default() });
            return;
        };

        let sources: Vec<CollectionSource> = folder.resolved_sources().into_iter().filter(|s| !s.is_unsupported()).collect();
        let show_all = collection.show_all_tab && sources.len() > 1;
        let addons = app.content.addon_repository.ui_state.value().addons;

        let mut tabs = Vec::new();
        if show_all {
            tabs.push(FolderTab { is_all_tab: true, ..blank_tab("All") });
        }
        for source in &sources {
            if source.is_tmdb() {
                let tv = TmdbCollectionMediaType::from_string(source.media_type.as_deref()) == TmdbCollectionMediaType::Tv;
                let label = source.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "TMDB".into());
                let fixed = matches!(source.tmdb_source_type.as_deref(), Some("COLLECTION" | "PERSON" | "DIRECTOR"));
                tabs.push(FolderTab {
                    type_label: "TMDB".into(),
                    source: Some(source.clone()),
                    source_key: Some(source.catalog_route_key()),
                    r#type: if tv { "series" } else { "movie" }.into(),
                    catalog_id: tmdb_catalog_id(source),
                    supports_pagination: !fixed,
                    ..blank_tab(&label)
                });
            } else {
                let Some(catalog_source) = source.addon_catalog_source() else { continue };
                let resolved = find_collection_catalog(&addons, &catalog_source);
                let type_label = media_type_label(&catalog_source.r#type);
                let name = resolved
                    .as_ref()
                    .map(|r| r.catalog.name.clone())
                    .unwrap_or_else(|| readable_catalog_name(&catalog_source.catalog_id));
                let label = folder_catalog_tab_label(&name, &type_label, catalog_source.genre.as_deref(), show_catalog_type, |n, t| {
                    format!("{n} - {t}")
                });
                tabs.push(FolderTab {
                    type_label,
                    source: Some(source.clone()),
                    source_key: Some(source.catalog_route_key()),
                    manifest_url: resolved.as_ref().map(|r| r.addon.manifest_url.clone()),
                    r#type: catalog_source.r#type.clone(),
                    catalog_id: catalog_source.catalog_id.clone(),
                    genre: catalog_source.genre.clone(),
                    supports_pagination: resolved.as_ref().is_some_and(|r| supports_pagination(&r.catalog)),
                    ..blank_tab(&label)
                });
            }
        }

        self.ui_state.set(FolderDetailUiState {
            folder: Some(folder),
            collection_title: collection.title.clone(),
            view_mode: collection.folder_view_mode(),
            tabs: tabs.clone(),
            show_all_tab: show_all,
            ..Default::default()
        });

        // Load catalog data for each tab; unreadable sources have none.
        for (index, tab) in tabs.iter().enumerate() {
            let Some(source) = &tab.source else { continue };
            let catalog_source = source.addon_catalog_source();
            let found = catalog_source.as_ref().and_then(|c| find_collection_catalog(&addons, c)).is_some();
            if !source.is_tmdb() && !found {
                let addon_id = catalog_source.map(|c| c.addon_id).unwrap_or_default();
                self.update_tab(index, |t| {
                    t.is_loading = false;
                    t.error = Some(format!("Addon not found: {addon_id}"));
                });
                self.rebuild_all_tab();
                continue;
            }
            self.load_tab_page(index, true);
        }

        // If no sources, mark as done
        if tabs.iter().all(|t| t.is_all_tab) {
            self.rebuild_all_tab();
            self.ui_state.modify(|s| s.is_loading = false);
        }
    }

    pub fn select_tab(&self, index: i32) {
        self.ui_state.update(|s| FolderDetailUiState { selected_tab_index: index, ..s.clone() });
    }

    pub fn clear(&self) {
        let mut jobs = self.jobs.lock();
        for (_, job) in jobs.load_jobs.drain() {
            job.abort();
        }
        jobs.active = None;
        self.ui_state.set(FolderDetailUiState::default());
    }

    pub fn load_more_selected_tab(&self) {
        let current = self.ui_state.value();
        let Some(selected) = current.selected_tab() else { return };
        let ready = |t: &FolderTab| t.can_load_more() && !t.is_loading && !t.is_loading_more;
        if selected.is_all_tab {
            for (index, tab) in current.tabs.iter().enumerate() {
                if !tab.is_all_tab && ready(tab) {
                    self.load_tab_page(index, false);
                }
            }
        } else if ready(selected) {
            self.load_tab_page(current.selected_tab_index as usize, false);
        }
    }

    fn update_tab(&self, index: usize, change: impl FnOnce(&mut FolderTab)) {
        self.ui_state.modify(|state| {
            let Some(tab) = state.tabs.get_mut(index) else { return };
            change(tab);
            state.is_loading = state.tabs.iter().any(|t| !t.is_all_tab && t.is_loading);
        });
    }

    fn load_tab_page(&self, index: usize, reset: bool) {
        let Some(current) = self.ui_state.with(|s| s.tabs.get(index).cloned()) else { return };
        let requested_skip = if reset {
            0
        } else {
            match current.next_skip {
                Some(skip) => skip,
                None => return,
            }
        };
        let tmdb = current.source.as_ref().is_some_and(CollectionSource::is_tmdb);
        if !tmdb && current.manifest_url.is_none() {
            return;
        }

        self.update_tab(index, |tab| {
            if reset {
                tab.items = Vec::new();
                tab.is_loading = true;
                tab.is_loading_more = false;
                tab.next_skip = None;
                tab.consecutive_duplicate_pages = 0;
            } else {
                tab.is_loading_more = true;
            }
            tab.error = None;
        });

        let app = self.core.app();
        let mut jobs = self.jobs.lock();
        if let Some(job) = jobs.load_jobs.remove(&index) {
            job.abort();
        }
        let job = tokio::spawn(async move {
            let result = match current.source.as_ref().filter(|s| s.is_tmdb()) {
                Some(source) => app.home.tmdb_collection_source_resolver.resolve(source, if reset { 1 } else { requested_skip }).await,
                None => {
                    fetch_catalog_page(
                        &app.core,
                        current.manifest_url.as_deref().unwrap_or_default(),
                        &current.r#type,
                        &current.catalog_id,
                        current.genre.as_deref(),
                        None,
                        Some(requested_skip).filter(|s| *s > 0),
                        None,
                        false,
                    )
                    .await
                }
            };
            let repository = &app.home.folder_detail_repository;
            match result {
                Ok(mut page) => {
                    if app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content {
                        page.items = filter_released_items(&page.items, &CurrentDateProvider::today_iso_date(), now_millis());
                    }
                    let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Collections);
                    repository.update_tab(index, |tab| {
                        let merged = if reset { page.items.clone() } else { merge_catalog_items(&tab.items, &page.items) };
                        let merged = with_custom_poster_urls(&merged, &pattern);
                        let paginates = tab.supports_pagination || page.raw_item_count >= CATALOG_PAGE_SIZE;
                        let loaded_new = reset || merged.len() > tab.items.len();
                        let pagination = next_catalog_pagination_state(
                            paginates,
                            requested_skip,
                            &page,
                            loaded_new,
                            if reset { 0 } else { tab.consecutive_duplicate_pages },
                        );
                        tab.items = merged;
                        tab.supports_pagination = paginates;
                        tab.is_loading = false;
                        tab.is_loading_more = false;
                        tab.next_skip = pagination.next_skip;
                        tab.consecutive_duplicate_pages = pagination.consecutive_duplicate_pages;
                        tab.error = None;
                    });
                }
                Err(error) => {
                    crate::core::log::line("FolderDetailRepository", &format!("Failed to load source {}", current.catalog_id));
                    repository.update_tab(index, |tab| {
                        tab.is_loading = false;
                        tab.is_loading_more = false;
                        if reset {
                            tab.next_skip = None;
                        }
                        tab.error = Some(error.to_string());
                    });
                }
            }
            repository.rebuild_all_tab();
        });
        jobs.load_jobs.insert(index, job);
    }

    fn rebuild_all_tab(&self) {
        self.ui_state.modify(|state| {
            if !state.show_all_tab {
                return;
            }
            let sources: Vec<&FolderTab> = state.tabs.iter().filter(|t| !t.is_all_tab).collect();
            // Round-robin merge
            let mut merged = Vec::new();
            let mut seen = HashSet::new();
            let longest = sources.iter().map(|t| t.items.len()).max().unwrap_or(0);
            for row in 0..longest {
                for item in sources.iter().filter_map(|t| t.items.get(row)) {
                    if seen.insert(item.stable_key()) {
                        merged.push(item.clone());
                    }
                }
            }
            let loading = sources.iter().any(|t| t.is_loading);
            let loading_more = sources.iter().any(|t| t.is_loading_more);
            let error = sources.iter().find_map(|t| t.error.clone()).filter(|_| merged.is_empty());
            if let Some(all) = state.tabs.iter_mut().find(|t| t.is_all_tab) {
                all.items = merged;
                all.is_loading = loading;
                all.is_loading_more = loading_more;
                all.error = error;
            }
        });
    }
}

fn blank_tab(label: &str) -> FolderTab {
    FolderTab {
        label: label.to_string(),
        type_label: String::new(),
        source: None,
        source_key: None,
        manifest_url: None,
        r#type: String::new(),
        catalog_id: String::new(),
        genre: None,
        supports_pagination: false,
        items: Vec::new(),
        is_loading: true,
        is_loading_more: false,
        next_skip: None,
        consecutive_duplicate_pages: 0,
        error: None,
        is_all_tab: false,
    }
}

fn tmdb_catalog_id(source: &CollectionSource) -> String {
    let lower = |v: &Option<String>| v.as_deref().unwrap_or_default().to_lowercase();
    let id = source.tmdb_id.map(|id| format!("_{id}")).unwrap_or_default();
    format!("tmdb_{}{id}_{}", lower(&source.tmdb_source_type), lower(&source.media_type))
}

/// The catalog name and its genre, followed by the type when "Show catalog type" is on.
pub(crate) fn folder_catalog_tab_label(
    catalog_name: &str,
    type_label: &str,
    genre: Option<&str>,
    show_catalog_type: bool,
    with_type: impl Fn(&str, &str) -> String,
) -> String {
    let name = match genre {
        Some(genre) => format!("{catalog_name} \u{b7} {genre}"),
        None => catalog_name.to_string(),
    };
    if show_catalog_type && !type_label.trim().is_empty() {
        with_type(&name, type_label)
    } else {
        name
    }
}

// TmdbCollectionSourceResolver.kt

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TmdbCompanySearchResult {
    pub id: i32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "origin_country", default)]
    pub origin_country: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TmdbCollectionSearchResult {
    pub id: i32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "poster_path", default)]
    pub poster_path: Option<String>,
    #[serde(rename = "backdrop_path", default)]
    pub backdrop_path: Option<String>,
}

pub struct TmdbCollectionSourceResolver {
    core: Arc<Core>,
    /// Real TMDB base URL by default; tests replace it.
    pub base_url: String,
}

#[derive(Default, Deserialize)]
struct TmdbPage {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    page: Option<i32>,
    #[serde(default)]
    total_pages: Option<i32>,
    #[serde(default)]
    items: Option<Vec<TmdbListItem>>,
    #[serde(default)]
    parts: Option<Vec<TmdbListItem>>,
    #[serde(default)]
    results: Option<Vec<TmdbListItem>>,
    #[serde(default)]
    cast: Option<Vec<TmdbListItem>>,
    #[serde(default)]
    crew: Option<Vec<TmdbListItem>>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    logo_path: Option<String>,
    #[serde(default)]
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct TmdbResults<T> {
    #[serde(default = "Option::default")]
    results: Option<Vec<T>>,
}

#[derive(Deserialize)]
struct TmdbListItem {
    id: i32,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    job: Option<String>,
}

impl TmdbListItem {
    fn preview(&self, media_type: TmdbCollectionMediaType) -> Option<MetaPreview> {
        let title = [&self.title, &self.name, &self.original_title, &self.original_name]
            .into_iter()
            .find_map(|v| v.clone().filter(|v| !v.trim().is_empty()))?;
        let tv = media_type == TmdbCollectionMediaType::Tv;
        let date = if tv { &self.first_air_date } else { &self.release_date };
        Some(MetaPreview {
            id: format!("tmdb:{}", self.id),
            r#type: if tv { "series" } else { "movie" }.into(),
            name: title,
            poster: build_image_url(self.poster_path.as_deref(), "w500")
                .or_else(|| build_image_url(self.backdrop_path.as_deref(), "w780")),
            banner: build_image_url(self.backdrop_path.as_deref(), "w1280"),
            logo: None,
            poster_shape: PosterShape::Poster,
            description: self.overview.clone().filter(|v| !v.trim().is_empty()),
            release_info: date.as_ref().map(|d| d.chars().take(4).collect()),
            raw_release_date: date.clone(),
            popularity: self.popularity,
            vote_count: self.vote_count,
            imdb_rating: self.vote_average.map(|v| format!("{:?}", (v * 10.0).round() / 10.0)),
            genres: Vec::new(),
            raw_poster_url: None,
            landscape_poster: None,
            raw_landscape_poster_url: None,
            runtime: None,
            status: None,
            age_rating: None,
            language: None,
            external_ratings: Vec::new(),
        })
    }
}

fn sorted_for(mut items: Vec<MetaPreview>, sort_by: Option<&str>) -> Vec<MetaPreview> {
    use std::cmp::Ordering as Order;
    let date = |i: &MetaPreview| i.raw_release_date.clone().or_else(|| i.release_info.clone()).unwrap_or_default();
    let rating = |i: &MetaPreview| i.imdb_rating.as_deref().and_then(|r| r.parse::<f64>().ok()).unwrap_or(-1.0);
    match sort_by {
        Some("vote_average.desc") => {
            items.sort_by(|a, b| rating(b).partial_cmp(&rating(a)).unwrap_or(Order::Equal).then_with(|| date(b).cmp(&date(a))))
        }
        Some("vote_count.desc") => items.sort_by_key(|i| std::cmp::Reverse(i.vote_count.unwrap_or(0))),
        Some("primary_release_date.desc" | "first_air_date.desc") => items.sort_by(|a, b| date(b).cmp(&date(a))),
        Some("popularity.desc") => items.sort_by(|a, b| {
            b.popularity.unwrap_or(0.0).partial_cmp(&a.popularity.unwrap_or(0.0)).unwrap_or(Order::Equal)
        }),
        _ => {}
    }
    items
}

fn distinct(items: Vec<MetaPreview>) -> Vec<MetaPreview> {
    let mut seen = HashSet::new();
    items.into_iter().filter(|i| seen.insert(i.stable_key())).collect()
}

fn tmdb_type(source: &CollectionSource) -> TmdbCollectionSourceType {
    source
        .tmdb_source_type
        .as_ref()
        .and_then(|raw| serde_json::from_value(Value::String(raw.to_uppercase())).ok())
        .unwrap_or(TmdbCollectionSourceType::Discover)
}

pub(crate) fn build_discover_query(
    source: &CollectionSource,
    source_type: TmdbCollectionSourceType,
    media_type: TmdbCollectionMediaType,
    language: &str,
    page: i32,
    filters: &TmdbCollectionFilters,
) -> Vec<(String, String)> {
    let movie = media_type == TmdbCollectionMediaType::Movie;
    let sort_by = match source.sort_by.as_deref() {
        Some("first_air_date.desc") if movie => "primary_release_date.desc",
        Some("primary_release_date.desc") if !movie => "first_air_date.desc",
        Some("original") | Some("") | None => "popularity.desc",
        Some(other) => other,
    };
    let mut query = vec![
        ("language".to_string(), language.to_string()),
        ("page".to_string(), page.to_string()),
        ("sort_by".to_string(), sort_by.to_string()),
    ];
    let mut put = |key: &str, value: Option<String>| {
        if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
            query.push((key.to_string(), value));
        }
    };
    let own = |wanted: TmdbCollectionSourceType| source.tmdb_id.filter(|_| source_type == wanted).map(|id| id.to_string());
    put("with_companies", own(TmdbCollectionSourceType::Company).or_else(|| filters.with_companies.clone()));
    put("without_companies", filters.without_companies.clone());
    put("with_networks", own(TmdbCollectionSourceType::Network).or_else(|| filters.with_networks.clone()));
    put("with_genres", filters.with_genres.clone());
    put("without_genres", filters.without_genres.clone());
    put("vote_count.gte", filters.vote_count_gte.map(|v| v.to_string()));
    put("vote_average.gte", filters.vote_average_gte.map(|v| format!("{v:?}")));
    put("vote_average.lte", filters.vote_average_lte.map(|v| format!("{v:?}")));
    put("with_original_language", filters.with_original_language.clone());
    put("with_origin_country", filters.with_origin_country.clone());
    put("with_keywords", filters.with_keywords.clone());
    put("without_keywords", filters.without_keywords.clone());
    let with = filters.with_watch_providers.clone().filter(|v| !v.trim().is_empty());
    let without = filters.without_watch_providers.clone().filter(|v| !v.trim().is_empty());
    if with.is_some() || without.is_some() {
        let has_with = with.is_some();
        put("with_watch_providers", with);
        put("without_watch_providers", without);
        put("watch_region", filters.watch_region.clone().filter(|v| !v.trim().is_empty()).or_else(|| Some("US".into())));
        if has_with {
            put("with_watch_monetization_types", Some("flatrate|free|ads|rent|buy".into()));
        }
    }
    let year = filters.year.map(|y| y.to_string());
    put(if movie { "year" } else { "first_air_date_year" }, year);
    put(if movie { "primary_release_date.gte" } else { "first_air_date.gte" }, filters.release_date_gte.clone());
    put(if movie { "primary_release_date.lte" } else { "first_air_date.lte" }, filters.release_date_lte.clone());
    query
}

impl TmdbCollectionSourceResolver {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, base_url: "https://api.themoviedb.org/3".to_string() }
    }

    fn language(&self) -> String {
        let settings = self.core.app().metadata.tmdb_settings_repository.snapshot();
        normalize_tmdb_language(Some(settings.language.as_str()))
    }

    async fn fetch<T: serde::de::DeserializeOwned>(&self, endpoint: &str, query: &[(String, String)]) -> Option<T> {
        let key = self.core.app().metadata.tmdb_settings_repository.effective_api_key();
        let mut params = vec![("api_key".to_string(), key)];
        params.extend(query.iter().filter(|(_, v)| !v.trim().is_empty()).cloned());
        const UNRESERVED: &percent_encoding::AsciiSet =
            &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
        let query = params
            .iter()
            .map(|(k, v)| format!("{k}={}", percent_encoding::utf8_percent_encode(v, UNRESERVED)))
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("{}/{endpoint}?{query}", self.base_url);
        let parsed = match self.core.http.get_text(&url, &[]).await {
            Ok(text) => serde_json::from_str::<T>(&text).ok(),
            Err(_) => None,
        };
        if parsed.is_none() {
            crate::core::log::line("TmdbCollectionSource", &format!("TMDB source request failed for {endpoint}"));
        }
        parsed
    }

    /// Kotlin default `page = 1`.
    pub async fn resolve(&self, source: &CollectionSource, page: i32) -> anyhow::Result<CatalogPage> {
        let language = self.language();
        let source_type = tmdb_type(source);
        let lang = vec![("language".to_string(), language.clone())];
        let media = TmdbCollectionMediaType::from_string(source.media_type.as_deref());
        let need = |what: &str| source.tmdb_id.ok_or_else(|| anyhow::anyhow!("Missing TMDB {what} ID"));
        let done = |items: Vec<MetaPreview>, next_skip: Option<i32>| CatalogPage { raw_item_count: items.len() as i32, items, next_skip };
        let next = |body: &TmdbPage, items: &[MetaPreview]| {
            (body.page.unwrap_or(page) < body.total_pages.unwrap_or(page) && !items.is_empty()).then_some(page + 1)
        };
        Ok(match source_type {
            TmdbCollectionSourceType::List => {
                let id = need("list")?;
                let mut query = lang;
                query.push(("page".into(), page.to_string()));
                let body: TmdbPage = self.fetch(&format!("list/{id}"), &query).await.ok_or_else(|| anyhow::anyhow!("TMDB list not found"))?;
                let previews = body.items.iter().flatten().filter_map(|i| {
                    let tv = i.media_type.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("tv"));
                    i.preview(if tv { TmdbCollectionMediaType::Tv } else { TmdbCollectionMediaType::Movie })
                });
                let items = distinct(sorted_for(previews.collect(), source.sort_by.as_deref()));
                let next_skip = next(&body, &items);
                done(items, next_skip)
            }
            TmdbCollectionSourceType::Collection => {
                let id = need("collection")?;
                let body: TmdbPage = self
                    .fetch(&format!("collection/{id}"), &lang)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("TMDB collection not found"))?;
                let previews = body
                    .parts
                    .iter()
                    .flatten()
                    .filter(|i| i.title.as_deref().is_some_and(|t| !t.trim().is_empty()))
                    .filter_map(|i| i.preview(TmdbCollectionMediaType::Movie));
                done(distinct(sorted_for(previews.collect(), source.sort_by.as_deref())), None)
            }
            TmdbCollectionSourceType::Person | TmdbCollectionSourceType::Director => {
                let id = need("person")?;
                let body: TmdbPage = self
                    .fetch(&format!("person/{id}/combined_credits"), &lang)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("TMDB person credits not found"))?;
                let director = source_type == TmdbCollectionSourceType::Director;
                let credits = if director { &body.crew } else { &body.cast };
                let previews = credits
                    .iter()
                    .flatten()
                    .filter(|i| !director || i.job.as_deref().is_some_and(|j| j.eq_ignore_ascii_case("Director")))
                    .filter(|i| i.media_type.as_deref() == Some(media.value()))
                    .filter_map(|i| i.preview(media));
                done(sorted_for(distinct(previews.collect()), source.sort_by.as_deref()), None)
            }
            TmdbCollectionSourceType::Company | TmdbCollectionSourceType::Network | TmdbCollectionSourceType::Discover => {
                let media = if source_type == TmdbCollectionSourceType::Network { TmdbCollectionMediaType::Tv } else { media };
                let filters = source.filters.clone().unwrap_or_default();
                let query = build_discover_query(source, source_type, media, &language, page, &filters);
                let body: TmdbPage = self
                    .fetch(&format!("discover/{}", media.value()), &query)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("TMDB discover returned no data"))?;
                let items = distinct(body.results.iter().flatten().filter_map(|i| i.preview(media)).collect());
                let next_skip = next(&body, &items);
                done(items, next_skip)
            }
        })
    }

    pub async fn import_metadata(&self, source_type: TmdbCollectionSourceType, id: i32) -> anyhow::Result<TmdbSourceImportMetadata> {
        let lang = vec![("language".to_string(), self.language())];
        let (endpoint, query, missing) = match source_type {
            TmdbCollectionSourceType::List => {
                let mut q = lang;
                q.push(("page".into(), "1".into()));
                (format!("list/{id}"), q, "TMDB list not found")
            }
            TmdbCollectionSourceType::Collection => (format!("collection/{id}"), lang, "TMDB collection not found"),
            TmdbCollectionSourceType::Company => (format!("company/{id}"), Vec::new(), "TMDB company not found"),
            TmdbCollectionSourceType::Network => (format!("network/{id}"), Vec::new(), "TMDB network not found"),
            TmdbCollectionSourceType::Person | TmdbCollectionSourceType::Director => {
                (format!("person/{id}"), lang, "TMDB person not found")
            }
            TmdbCollectionSourceType::Discover => {
                return Ok(TmdbSourceImportMetadata { title: Some("TMDB Discover".into()), cover_image_url: None })
            }
        };
        let body: TmdbPage = self.fetch(&endpoint, &query).await.ok_or_else(|| anyhow::anyhow!(missing))?;
        let cover_image_url = match source_type {
            TmdbCollectionSourceType::Collection => build_image_url(body.poster_path.as_deref(), "w500")
                .or_else(|| build_image_url(body.backdrop_path.as_deref(), "w1280")),
            TmdbCollectionSourceType::Company | TmdbCollectionSourceType::Network => build_image_url(body.logo_path.as_deref(), "w500"),
            TmdbCollectionSourceType::Person | TmdbCollectionSourceType::Director => {
                build_image_url(body.profile_path.as_deref(), "w500")
            }
            _ => None,
        };
        Ok(TmdbSourceImportMetadata { title: body.name.filter(|n| !n.trim().is_empty()), cover_image_url })
    }

    pub async fn search_companies(&self, query: &str) -> anyhow::Result<Vec<TmdbCompanySearchResult>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let params = [("query".to_string(), trimmed.to_string())];
        let body: Option<TmdbResults<TmdbCompanySearchResult>> = self.fetch("search/company", &params).await;
        Ok(body.and_then(|b| b.results).unwrap_or_default())
    }

    pub async fn search_collections(&self, query: &str) -> anyhow::Result<Vec<TmdbCollectionSearchResult>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let params = [("query".to_string(), trimmed.to_string()), ("language".to_string(), self.language())];
        let body: Option<TmdbResults<TmdbCollectionSearchResult>> = self.fetch("search/collection", &params).await;
        Ok(body.and_then(|b| b.results).unwrap_or_default())
    }

    pub fn parse_tmdb_id(&self, input: &str) -> Option<i32> {
        let trimmed = input.trim();
        if let Ok(id) = trimmed.parse() {
            return Some(id);
        }
        [r"(?:list|collection|company|network|person)/([0-9]+)", r"[?&]id=([0-9]+)"].into_iter().find_map(|pattern| {
            let found = regex::Regex::new(pattern).ok()?.captures(trimmed)?;
            found.get(1)?.as_str().parse().ok()
        })
    }

    pub fn presets(&self) -> Vec<TmdbPresetSource> {
        let preset = |title: &str, id: i32, kind: &str, media: &str| TmdbPresetSource {
            label: title.to_string(),
            source: CollectionSource {
                provider: "tmdb".into(),
                tmdb_source_type: Some(kind.into()),
                title: Some(title.into()),
                tmdb_id: Some(id),
                media_type: Some(media.into()),
                sort_by: Some("popularity.desc".into()),
                ..Default::default()
            },
        };
        let company = |t: &str, id: i32| preset(t, id, "COMPANY", "MOVIE");
        let network = |t: &str, id: i32| preset(t, id, "NETWORK", "TV");
        vec![
            company("Marvel Studios", 420),
            company("Walt Disney Pictures", 2),
            company("Pixar", 3),
            company("Lucasfilm", 1),
            company("Warner Bros.", 174),
            network("Netflix", 213),
            network("HBO", 49),
            network("Disney+", 2739),
            network("Prime Video", 1024),
            network("Hulu", 453),
            network("Apple TV+", 2552),
        ]
    }
}

/// Ports of FolderCatalogTabLabelTest and the import checks of CollectionRepositoryTest.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_follows_a_dash_only_when_show_catalog_type_is_on() {
        let with_type = |name: &str, kind: &str| format!("{name} - {kind}");
        assert_eq!(folder_catalog_tab_label("Popular", "Movies", None, true, with_type), "Popular - Movies");
        assert_eq!(folder_catalog_tab_label("Popular", "Movies", None, false, with_type), "Popular");
        assert_eq!(folder_catalog_tab_label("Popular", "Series", Some("Drama"), true, with_type), "Popular \u{b7} Drama - Series");
        assert_eq!(folder_catalog_tab_label("Popular", "Series", Some("Drama"), false, with_type), "Popular \u{b7} Drama");
        assert_eq!(folder_catalog_tab_label("Popular", "", None, true, with_type), "Popular");
    }

    #[test]
    fn duplicate_collection_ids_keep_the_last_write_in_first_seen_order() {
        let collections: Vec<Collection> = serde_json::from_value(serde_json::json!([
            {"id": "a", "title": "Old"}, {"id": "b", "title": "B"}, {"id": "a", "title": "New"}
        ]))
        .unwrap();
        let out = deduplicated_by_id(collections);
        let titles: Vec<&str> = out.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["New", "B"]);
    }

    #[test]
    fn imports_with_blank_or_repeated_ids_are_refused() {
        let check = |value: serde_json::Value| {
            validate_import_model(&serde_json::from_value::<Vec<Collection>>(value).unwrap())
        };
        assert_eq!(check(serde_json::json!([{"id": "a", "title": "A"}])), None);
        assert_eq!(check(serde_json::json!([{"id": " ", "title": "A"}])).as_deref(), Some("Collection 1 has blank id."));
        assert_eq!(
            check(serde_json::json!([{"id": "a", "title": "A"}, {"id": "a", "title": "B"}])).as_deref(),
            Some("Collection id 'a' is used more than once.")
        );
        assert_eq!(check(serde_json::json!([{"id": "a", "title": ""}])).as_deref(), Some("Collection 'a' has blank title."));
    }
}

#[cfg(test)]
#[path = "collection_tests.rs"]
mod ported_tests;
