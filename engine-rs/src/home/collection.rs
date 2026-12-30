//! features/collection: models, repositories, sync, resolvers.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::{AddonCatalog, ManagedAddon};
use crate::core::{Core, StateFlow};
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
        todo!()
    }
    /// Kotlin `CollectionSource.catalogRouteKey()`.
    pub fn catalog_route_key(&self) -> String {
        todo!()
    }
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
        todo!()
    }
    pub fn resolved_catalog_sources(&self) -> Vec<CollectionCatalogSource> {
        todo!()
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
    let _ = (addons, source);
    todo!()
}

// CollectionJsonPreserver.kt

pub struct CollectionJsonPreserver;

impl CollectionJsonPreserver {
    /// Merges edited collections into the original JSON so unknown fields survive.
    pub fn merge(original_json: Option<&serde_json::Value>, collections: &[Collection]) -> serde_json::Value {
        let _ = (original_json, collections);
        todo!()
    }
}

// CollectionStorage.kt (+ .desktop.kt)

pub struct CollectionStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CollectionStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        todo!()
    }
    pub fn save_payload(&self, payload: &str) {
        let _ = payload;
        todo!()
    }
    pub fn load_unsent(&self) -> bool {
        todo!()
    }
    pub fn save_unsent(&self, unsent: bool) {
        let _ = unsent;
        todo!()
    }
}

// CollectionRepository.kt

pub struct CollectionRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub storage: CollectionStorage,
    pub collections: StateFlow<Vec<Collection>>,
}

impl CollectionRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { storage: CollectionStorage::new(core.clone()), core, collections: StateFlow::new(Vec::new()) }
    }
    pub fn initialize(&self) {
        todo!()
    }
    pub fn on_profile_changed(&self) {
        todo!()
    }
    pub fn clear_local_state(&self) {
        todo!()
    }
    pub fn get_collection(&self, id: &str) -> Option<Collection> {
        let _ = id;
        todo!()
    }
    pub fn add_collection(&self, collection: Collection) {
        let _ = collection;
        todo!()
    }
    pub fn update_collection(&self, collection: Collection) {
        let _ = collection;
        todo!()
    }
    pub fn remove_collection(&self, collection_id: &str) {
        let _ = collection_id;
        todo!()
    }
    pub fn move_by_index(&self, from_index: i32, to_index: i32) {
        let _ = (from_index, to_index);
        todo!()
    }
    pub fn export_to_json(&self) -> String {
        todo!()
    }
    pub fn import_from_json(&self, json_string: &str) -> anyhow::Result<Vec<Collection>> {
        let _ = json_string;
        todo!()
    }
    pub fn validate_json(&self, json_string: &str) -> ValidationResult {
        let _ = json_string;
        todo!()
    }
    pub fn get_available_catalogs(&self) -> Vec<AvailableCatalog> {
        todo!()
    }
}

// CollectionMobileSettingsStorage.kt / Repository.kt

pub struct CollectionMobileSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CollectionMobileSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        todo!()
    }
    pub fn save_payload(&self, payload: &str) {
        let _ = payload;
        todo!()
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

pub struct CollectionMobileSettingsRepository {
    pub storage: CollectionMobileSettingsStorage,
    pub ui_state: StateFlow<CollectionMobileSettingsUiState>,
}

impl CollectionMobileSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { storage: CollectionMobileSettingsStorage::new(core), ui_state: StateFlow::new(Default::default()) }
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
    pub fn is_folder_gif_enabled(&self, collection_id: &str, folder_id: &str) -> bool {
        let _ = (collection_id, folder_id);
        todo!()
    }
    pub fn apply_to_collections(&self, collections: &[Collection]) -> Vec<Collection> {
        let _ = collections;
        todo!()
    }
    pub fn apply_to_collection(&self, collection: &Collection) -> Collection {
        let _ = collection;
        todo!()
    }
    pub fn replace_collection_folder_gif_settings(&self, collection_id: &str, folders: &[CollectionFolder]) {
        let _ = (collection_id, folders);
        todo!()
    }
}

// CollectionSyncService.kt

pub struct CollectionSyncService {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CollectionSyncService {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn start_observing(&self) {
        todo!()
    }
    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> {
        let _ = profile_id;
        todo!()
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

/// Kotlin `object CollectionEditorRepository` (mostly screen state; every Kotlin method kept).
pub struct CollectionEditorRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<CollectionEditorUiState>,
}

macro_rules! todo_methods {
    ($( $name:ident ( $( $arg:ident : $ty:ty ),* ) $( -> $ret:ty )? ; )*) => {
        $( pub fn $name(&self $(, $arg: $ty)*) $( -> $ret )? { let _ = ($( $arg, )*); todo!() } )*
    };
}

impl CollectionEditorRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CollectionEditorUiState::default()) }
    }
    todo_methods! {
        initialize(collection_id: Option<&str>);
        clear();
        set_title(title: &str);
        set_backdrop_image_url(url: &str);
        set_pin_to_top(pin_to_top: bool);
        set_view_mode(view_mode: FolderViewMode);
        set_show_all_tab(show: bool);
        add_folder(default_title: &str);
        edit_folder(folder_id: &str);
        remove_folder(folder_id: &str);
        move_folder_by_index(from_index: i32, to_index: i32);
        update_folder_title(title: &str);
        update_folder_cover_image(url: &str);
        update_folder_focus_gif_url(url: &str);
        update_folder_mobile_focus_gif_enabled(enabled: bool);
        update_folder_cover_emoji(emoji: &str);
        clear_folder_cover();
        update_folder_tile_shape(shape: PosterShape);
        update_folder_hide_title(hide: bool);
        add_catalog_source(catalog: &AvailableCatalog);
        remove_catalog_source(index: i32);
        update_catalog_source_genre(index: i32, genre: Option<&str>);
        toggle_catalog_source(catalog: &AvailableCatalog);
        show_catalog_picker();
        hide_catalog_picker();
        show_tmdb_source_picker();
        hide_tmdb_source_picker();
        show_genre_picker(index: i32);
        hide_genre_picker();
        save_folder_edit();
        cancel_folder_edit();
        set_tmdb_builder_mode(mode: TmdbBuilderMode);
        set_tmdb_input(value: &str);
        set_tmdb_title_input(value: &str);
        set_tmdb_media_type(value: TmdbCollectionMediaType);
        set_tmdb_media_both(value: bool);
        set_tmdb_sort_by(value: &str);
        add_tmdb_preset(source: CollectionSource);
        search_tmdb_companies();
        search_tmdb_collections();
        add_tmdb_source(source: CollectionSource);
        add_tmdb_search_result(source: CollectionSource);
        add_tmdb_sources_from_picker(sources: Vec<CollectionSource>);
        add_tmdb_source_from_input();
        save() -> bool;
    }
    pub fn update_tmdb_filters(&self, transform: impl FnOnce(&TmdbCollectionFilters) -> TmdbCollectionFilters) {
        let _ = transform;
        todo!()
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

pub struct FolderDetailRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<FolderDetailUiState>,
}

impl FolderDetailRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(FolderDetailUiState::default()) }
    }
    pub fn initialize(&self, collection_id: &str, folder_id: &str) {
        let _ = (collection_id, folder_id);
        todo!()
    }
    pub fn select_tab(&self, index: i32) {
        let _ = index;
        todo!()
    }
    pub fn clear(&self) {
        todo!()
    }
    pub fn load_more_selected_tab(&self) {
        todo!()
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
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Real TMDB base URL by default; tests replace it.
    pub base_url: String,
}

impl TmdbCollectionSourceResolver {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, base_url: "https://api.themoviedb.org/3".to_string() }
    }
    /// Kotlin default `page = 1`.
    pub async fn resolve(&self, source: &CollectionSource, page: i32) -> anyhow::Result<CatalogPage> {
        let _ = (source, page);
        todo!()
    }
    pub async fn import_metadata(&self, source_type: TmdbCollectionSourceType, id: i32) -> anyhow::Result<TmdbSourceImportMetadata> {
        let _ = (source_type, id);
        todo!()
    }
    pub async fn search_companies(&self, query: &str) -> anyhow::Result<Vec<TmdbCompanySearchResult>> {
        let _ = query;
        todo!()
    }
    pub async fn search_collections(&self, query: &str) -> anyhow::Result<Vec<TmdbCollectionSearchResult>> {
        let _ = query;
        todo!()
    }
    pub fn parse_tmdb_id(&self, input: &str) -> Option<i32> {
        let _ = input;
        todo!()
    }
    pub fn presets(&self) -> Vec<TmdbPresetSource> {
        todo!()
    }
}
