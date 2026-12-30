//! HomeModels.kt, ReleaseInfoUtils.kt, HomeCatalogParser.kt, HomeCatalogDefinitions.kt, HomeHeroMetaRepository.kt models.

use serde::{Deserialize, Serialize};

use crate::content::{AddonManifest, ManagedAddon, MetaDetails, MetaExternalRating};
use crate::home::CatalogTarget;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaPreview {
    pub id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub poster_shape: PosterShape,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub release_info: Option<String>,
    #[serde(default)]
    pub raw_release_date: Option<String>,
    #[serde(default)]
    pub popularity: Option<f64>,
    #[serde(default)]
    pub vote_count: Option<i32>,
    #[serde(default)]
    pub imdb_rating: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub raw_poster_url: Option<String>,
    #[serde(default)]
    pub landscape_poster: Option<String>,
    #[serde(default)]
    pub raw_landscape_poster_url: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub age_rating: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub external_ratings: Vec<MetaExternalRating>,
}

impl MetaPreview {
    /// Kotlin `MetaPreview.stableKey()`.
    pub fn stable_key(&self) -> String {
        format!("{}:{}", self.r#type, self.id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PosterShape {
    #[default]
    Poster,
    Square,
    Landscape,
}

/// Kotlin `String?.toPosterShape()`.
pub fn to_poster_shape(value: Option<&str>) -> PosterShape {
    let _ = value;
    todo!()
}

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogSection {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub addon_name: String,
    pub target: CatalogTarget,
    pub items: Vec<MetaPreview>,
    pub available_item_count: i32,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeUiState {
    pub is_loading: bool,
    pub hero_items: Vec<MetaPreview>,
    pub sections: Vec<HomeCatalogSection>,
    pub error_message: Option<String>,
}

pub fn should_show_initial_home_loading(
    has_renderable_home_rows: bool,
    addon_manifests_loading: bool,
    home_catalog_loading: bool,
) -> bool {
    !has_renderable_home_rows && (addon_manifests_loading || home_catalog_loading)
}

pub fn should_show_home_hero_slot(
    hero_enabled: bool,
    has_hero_items: bool,
    is_resolving_hero_sources: bool,
    has_renderable_home_rows: bool,
) -> bool {
    hero_enabled && (has_hero_items || is_resolving_hero_sources || has_renderable_home_rows)
}

// ReleaseInfoUtils.kt

/// Kotlin `HomeCatalogSection.filterReleasedItems(todayIsoDate, nowEpochMs)`.
pub fn filter_released_section(section: &HomeCatalogSection, today_iso_date: &str, now_epoch_ms: i64) -> HomeCatalogSection {
    let _ = (section, today_iso_date, now_epoch_ms);
    todo!()
}

/// Kotlin `List<MetaPreview>.filterReleasedItems(todayIsoDate, nowEpochMs)`.
pub fn filter_released_items(items: &[MetaPreview], today_iso_date: &str, now_epoch_ms: i64) -> Vec<MetaPreview> {
    let _ = (items, today_iso_date, now_epoch_ms);
    todo!()
}

// HomeCatalogParser.kt

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCatalogResponse {
    pub items: Vec<MetaPreview>,
    pub raw_item_count: i32,
}

/// Kotlin `internal object HomeCatalogParser`.
pub struct HomeCatalogParser;

impl HomeCatalogParser {
    pub fn parse_catalog_response(payload: &str, max_items: Option<i32>) -> anyhow::Result<ParsedCatalogResponse> {
        let _ = (payload, max_items);
        todo!()
    }
}

// HomeCatalogDefinitions.kt

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogDefinition {
    pub key: String,
    pub default_title: String,
    pub catalog_name: String,
    pub addon_name: String,
    pub manifest_url: String,
    pub r#type: String,
    pub catalog_id: String,
    pub supports_pagination: bool,
    pub descriptor_signature: String,
    pub server_connection_id: Option<String>,
    pub genre: Option<String>,
}

impl HomeCatalogDefinition {
    pub fn cache_key(&self) -> String {
        format!("{}|{}", self.key, self.descriptor_signature)
    }
    pub fn title_for(&self, show_catalog_type: bool) -> String {
        let _ = show_catalog_type;
        todo!()
    }
}

pub fn build_addon_catalog_refresh_signature(addons: &[ManagedAddon]) -> Vec<String> {
    let _ = addons;
    todo!()
}

pub fn build_home_catalog_definitions(addons: &[ManagedAddon]) -> Vec<HomeCatalogDefinition> {
    let _ = addons;
    todo!()
}

#[allow(dead_code)]
fn _manifest_type_used(_: &AddonManifest) {}

// HomeHeroMetaRepository.kt

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeHeroMeta {
    pub details: Option<MetaDetails>,
    pub ratings: Vec<MetaExternalRating>,
}

/// Kotlin `MetaPreview.withHeroMeta(meta)`.
pub fn with_hero_meta(item: &MetaPreview, meta: &HomeHeroMeta) -> MetaPreview {
    let _ = (item, meta);
    todo!()
}
