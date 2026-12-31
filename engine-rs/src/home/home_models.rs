//! HomeModels.kt, ReleaseInfoUtils.kt, HomeCatalogParser.kt, HomeCatalogDefinitions.kt, HomeHeroMetaRepository.kt models.

use std::collections::HashSet;
use std::sync::OnceLock;

use chrono::TimeZone;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::App;
use crate::content::{enabled_addons, AddonCatalog, AddonManifest, ManagedAddon, MetaDetails, MetaExternalRating};
use crate::home::{supports_pagination, CatalogTarget};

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
    match value.map(str::to_lowercase).as_deref() {
        Some("square") => PosterShape::Square,
        Some("landscape") => PosterShape::Landscape,
        _ => PosterShape::Poster,
    }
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
    let items = filter_released_items(&section.items, today_iso_date, now_epoch_ms);
    if items.len() == section.items.len() {
        section.clone()
    } else {
        HomeCatalogSection { items, ..section.clone() }
    }
}

/// Kotlin `List<MetaPreview>.filterReleasedItems(todayIsoDate, nowEpochMs)`.
pub fn filter_released_items(items: &[MetaPreview], today_iso_date: &str, now_epoch_ms: i64) -> Vec<MetaPreview> {
    items.iter().filter(|i| !is_unreleased(i, today_iso_date, now_epoch_ms)).cloned().collect()
}

fn is_unreleased(item: &MetaPreview, today_iso_date: &str, now_epoch_ms: i64) -> bool {
    let aired = |raw: &str| parse_release_epoch_ms(raw).map(|at| at <= now_epoch_ms);
    if let Some(raw) = item.raw_release_date.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        if let Some(has_aired) = aired(raw) {
            return !has_aired;
        }
    }
    let Some(info) = item.release_info.as_deref() else { return false };
    if let Some(has_aired) = aired(info.trim()) {
        return !has_aired;
    }
    let year = regex(&YEAR, r"(?-u:\b)(19|20)[0-9]{2}(?-u:\b)").find(info).and_then(|m| m.as_str().parse::<i32>().ok());
    let current: Option<i32> = today_iso_date.chars().take(4).collect::<String>().parse().ok();
    matches!((year, current), (Some(y), Some(c)) if y > c)
}

static YEAR: OnceLock<Regex> = OnceLock::new();
static DATE_TIME: OnceLock<Regex> = OnceLock::new();
static ANY_DATE: OnceLock<Regex> = OnceLock::new();

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("constant pattern"))
}

/// Kotlin `core/time/EpisodeReleaseDateParser.parseEpisodeReleaseEpochMs`: zoned instant, then local
/// date-time, then plain date (midnight UTC), then a date embedded in other text.
fn parse_release_epoch_ms(raw: &str) -> Option<i64> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    let full = regex(
        &DATE_TIME,
        r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]{1,9}))?(Z|[+-][0-9]{2}:?[0-9]{2})?$",
    );
    if let Some(c) = full.captures(value) {
        if let Some(local) = date_time_of(&c) {
            match c.get(8).map(|m| m.as_str()) {
                Some("Z") => return Some(local.and_utc().timestamp_millis()),
                Some(offset) => {
                    let sign = if offset.starts_with('-') { -1 } else { 1 };
                    let digits = offset[1..].replace(':', "");
                    let hours: i64 = digits[..2].parse().ok()?;
                    let minutes: i64 = digits[2..].parse().ok()?;
                    if hours <= 23 && minutes <= 59 {
                        return Some(local.and_utc().timestamp_millis() - sign * (hours * 3_600_000 + minutes * 60_000));
                    }
                }
                None => {
                    if let Some(at) = chrono::Local.from_local_datetime(&local).earliest() {
                        return Some(at.timestamp_millis());
                    }
                }
            }
        }
    }
    if let Some(at) = date_epoch_ms(value) {
        return Some(at);
    }
    // Kotlin's lookarounds: an ISO date not touching other digits.
    let bytes = value.as_bytes();
    let found = regex(&ANY_DATE, r"[0-9]{4}-[0-9]{2}-[0-9]{2}").find_iter(value).find(|m| {
        !(m.start() > 0 && bytes[m.start() - 1].is_ascii_digit()) && !bytes.get(m.end()).is_some_and(u8::is_ascii_digit)
    })?;
    date_epoch_ms(found.as_str())
}

fn date_time_of(c: &regex::Captures) -> Option<chrono::NaiveDateTime> {
    let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let millis = match c.get(7) {
        Some(m) => format!("{:0<3}", m.as_str())[..3].parse().unwrap_or(0),
        None => 0,
    };
    chrono::NaiveDate::from_ymd_opt(n(1)? as i32, n(2)?, n(3)?)?.and_hms_milli_opt(n(4)?, n(5)?, n(6)?, millis)
}

fn date_epoch_ms(date: &str) -> Option<i64> {
    let b = date.as_bytes();
    if b.len() != 10 || !b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }) {
        return None;
    }
    let day = chrono::NaiveDate::from_ymd_opt(date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..].parse().ok()?)?;
    Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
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
        let root: Value = serde_json::from_str(payload)?;
        let root = root.as_object().ok_or_else(|| anyhow::anyhow!("Catalog response is not an object"))?;
        let metas: &[Value] = root.get("metas").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let mut items: Vec<MetaPreview> = Vec::new();
        let mut seen = HashSet::new();
        for element in metas {
            if max_items.is_some_and(|max| items.len() as i64 >= max as i64) {
                break;
            }
            let Some(meta) = element.as_object() else { continue };
            let string = |name: &str| meta.get(name).and_then(primitive);
            let required = |name: &str| string(name).filter(|v| !v.trim().is_empty());
            let (Some(id), Some(r#type), Some(name)) = (required("id"), required("type"), required("name")) else { continue };
            let trimmed = |name: &str| string(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            let landscape_poster = string("landscapePoster").filter(|v| !v.trim().is_empty());
            let item = MetaPreview {
                id,
                r#type,
                name,
                poster: string("poster"),
                banner: string("banner").or_else(|| string("background")).or_else(|| landscape_poster.clone()),
                logo: string("logo"),
                poster_shape: to_poster_shape(string("posterShape").as_deref()),
                description: string("description"),
                release_info: string("releaseInfo"),
                raw_release_date: string("released"),
                popularity: None,
                vote_count: None,
                imdb_rating: string("imdbRating"),
                genres: meta
                    .get("genres")
                    .and_then(Value::as_array)
                    .map(|g| g.iter().filter_map(primitive).filter(|v| !v.trim().is_empty()).collect())
                    .unwrap_or_default(),
                raw_poster_url: None,
                landscape_poster,
                raw_landscape_poster_url: None,
                runtime: trimmed("runtime"),
                status: trimmed("status"),
                age_rating: None,
                language: None,
                external_ratings: Vec::new(),
            };
            if seen.insert(item.stable_key()) {
                items.push(item);
            }
        }
        Ok(ParsedCatalogResponse { items, raw_item_count: metas.len() as i32 })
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
        if show_catalog_type {
            self.default_title.clone()
        } else {
            self.catalog_name.clone()
        }
    }
}

pub fn build_addon_catalog_refresh_signature(addons: &[ManagedAddon]) -> Vec<String> {
    let mut out: Vec<String> = enabled_addons(addons)
        .iter()
        .map(|addon| {
            let mut signature = CatalogDescriptorSignature::new();
            signature.add_addon(addon);
            if let Some(manifest) = &addon.manifest {
                signature.add_manifest(manifest);
                manifest.catalogs.iter().for_each(|c| signature.add_catalog(c));
            }
            signature.value()
        })
        .collect();
    out.sort();
    out
}

/// Kotlin also appends `ServerCatalog.homeDefinitions()`; callers with the app use
/// [`all_home_catalog_definitions`], so this stays a pure function.
pub fn build_home_catalog_definitions(addons: &[ManagedAddon]) -> Vec<HomeCatalogDefinition> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for addon in enabled_addons(addons) {
        let Some(manifest) = &addon.manifest else { continue };
        for catalog in manifest.catalogs.iter().filter(|c| should_show_on_home(c)) {
            let key = format!("{}:{}:{}", manifest.id, catalog.type_, catalog.id);
            if !seen.insert(key.clone()) {
                continue;
            }
            let mut signature = CatalogDescriptorSignature::new();
            // Only what changes the fetched rows belongs here (not the display name or refresh state).
            signature.add_str(&addon.manifest_url);
            signature.add_manifest(manifest);
            signature.add_catalog(catalog);
            out.push(HomeCatalogDefinition {
                key,
                default_title: format!("{} - {}", catalog.name, media_type_label(&catalog.type_)),
                catalog_name: catalog.name.clone(),
                addon_name: addon.display_title(),
                manifest_url: addon.manifest_url.clone(),
                r#type: catalog.type_.clone(),
                catalog_id: catalog.id.clone(),
                supports_pagination: supports_pagination(catalog),
                descriptor_signature: signature.value(),
                server_connection_id: None,
                genre: catalog.required_genre_default(),
            });
        }
    }
    out
}

/// The whole Kotlin `buildHomeCatalogDefinitions`: add-on catalogs plus the media servers' rows.
pub fn all_home_catalog_definitions(app: &App, addons: &[ManagedAddon]) -> Vec<HomeCatalogDefinition> {
    let mut out = build_home_catalog_definitions(addons);
    out.extend(app.servers.server_catalog.home_definitions());
    out
}

/// Kotlin `AddonCatalog.shouldShowOnHome()` (HomeCatalogEligibility.kt).
pub(crate) fn should_show_on_home(catalog: &AddonCatalog) -> bool {
    if catalog.is_search_only_catalog() {
        return false;
    }
    catalog.show_in_home.unwrap_or_else(|| catalog.can_be_requested_with(catalog.required_genre_default().as_deref()))
}

pub(crate) fn media_type_label(value: &str) -> String {
    match value.trim().to_lowercase().as_str() {
        "movie" => "Movies".into(),
        "series" => "Series".into(),
        "anime" => "Anime".into(),
        "channel" => "Channels".into(),
        "tv" => "TV".into(),
        _ => {
            let mut chars = value.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    }
}

/// FNV-1a over UTF-16 units, as in Kotlin's CatalogDescriptorSignature.
struct CatalogDescriptorSignature(i64);

impl CatalogDescriptorSignature {
    fn new() -> Self {
        Self(-3750763034362895579)
    }
    fn mix(&mut self, value: i32) {
        self.0 = (self.0 ^ value as i64).wrapping_mul(1099511628211);
    }
    fn add(&mut self, value: Option<&str>) {
        let text = value.unwrap_or_default();
        self.mix(text.encode_utf16().count() as i32);
        text.encode_utf16().for_each(|unit| self.mix(unit as i32));
    }
    fn add_str(&mut self, value: &str) {
        self.add(Some(value));
    }
    fn add_bool(&mut self, value: bool) {
        self.mix(value as i32);
    }
    fn add_int(&mut self, value: Option<i32>) {
        self.mix(value.unwrap_or(i32::MIN));
    }
    fn add_addon(&mut self, addon: &ManagedAddon) {
        self.add_bool(addon.enabled);
        self.add_str(&addon.manifest_url);
    }
    fn add_manifest(&mut self, manifest: &AddonManifest) {
        self.add_str(&manifest.id);
        self.add_str(&manifest.name);
        self.add_str(&manifest.version);
        self.add_str(&manifest.description);
        self.add(manifest.logo_url.as_deref());
        self.add_str(&manifest.transport_url);
        manifest.types.iter().for_each(|v| self.add_str(v));
        manifest.id_prefixes.iter().for_each(|v| self.add_str(v));
        for resource in &manifest.resources {
            self.add_str(&resource.name);
            resource.types.iter().for_each(|v| self.add_str(v));
            resource.id_prefixes.iter().for_each(|v| self.add_str(v));
        }
        self.add_bool(manifest.behavior_hints.configurable);
        self.add_bool(manifest.behavior_hints.configuration_required);
        self.add_bool(manifest.behavior_hints.adult);
        self.add_bool(manifest.behavior_hints.p2p);
    }
    fn add_catalog(&mut self, catalog: &AddonCatalog) {
        self.add_str(&catalog.type_);
        self.add_str(&catalog.id);
        self.add_str(&catalog.name);
        self.add_bool(supports_pagination(catalog));
        for extra in &catalog.extra {
            self.add_str(&extra.name);
            self.add_bool(extra.is_required);
            extra.options.iter().for_each(|v| self.add_str(v));
            self.add_int(extra.options_limit);
            self.add(extra.default_value.as_deref());
        }
        catalog.extra_required.iter().for_each(|v| self.add_str(v));
        self.add_int(catalog.show_in_home.map(i32::from));
    }
    fn value(&self) -> String {
        format!("{:x}", self.0 as u64)
    }
}

// HomeHeroMetaRepository.kt

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeHeroMeta {
    pub details: Option<MetaDetails>,
    pub ratings: Vec<MetaExternalRating>,
}

/// Kotlin `MetaPreview.withHeroMeta(meta)`.
pub fn with_hero_meta(item: &MetaPreview, meta: &HomeHeroMeta) -> MetaPreview {
    let details = meta.details.as_ref();
    let text = |value: Option<&Option<String>>, fallback: &Option<String>| {
        value.and_then(Clone::clone).filter(|v| !v.trim().is_empty()).or_else(|| fallback.clone())
    };
    MetaPreview {
        genres: details.map(|d| d.genres.clone()).filter(|g| !g.is_empty()).unwrap_or_else(|| item.genres.clone()),
        imdb_rating: text(details.map(|d| &d.imdb_rating), &item.imdb_rating),
        runtime: text(details.map(|d| &d.runtime), &item.runtime),
        status: text(details.map(|d| &d.status), &item.status),
        age_rating: text(details.map(|d| &d.age_rating), &item.age_rating),
        language: text(details.map(|d| &d.language), &item.language),
        external_ratings: meta.ratings.clone(),
        ..item.clone()
    }
}

/// serde `JsonPrimitive.contentOrNull`: strings, numbers and booleans as text.
pub(crate) fn primitive(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Ports of HomeCatalogParserTest and ReleaseInfoUtilsTest.
#[cfg(test)]
mod tests {
    use super::*;

    fn keys(items: &[MetaPreview]) -> Vec<String> {
        items.iter().map(MetaPreview::stable_key).collect()
    }

    #[test]
    fn repeated_metas_are_dropped_but_still_counted() {
        let payload = r#"{"metas":[
            {"id":"mal:62516","type":"series","name":"A"},
            {"id":"mal:62516","type":"series","name":"A duplicate"},
            {"id":"mal:1","type":"movie","name":"B"}]}"#;
        let result = HomeCatalogParser::parse_catalog_response(payload, None).unwrap();
        assert_eq!(result.raw_item_count, 3);
        assert_eq!(keys(&result.items), ["series:mal:62516", "movie:mal:1"]);
        assert_eq!(result.items[0].name, "A");
    }

    #[test]
    fn the_item_cap_keeps_the_raw_count() {
        let payload = r#"{"metas":[
            {"id":"tt1","type":"movie","name":"One"},
            {"id":"tt1","type":"movie","name":"One duplicate"},
            {"id":"tt2","type":"movie","name":"Two"},
            {"id":"tt3","type":"movie","name":"Three"}]}"#;
        let result = HomeCatalogParser::parse_catalog_response(payload, Some(2)).unwrap();
        assert_eq!(result.raw_item_count, 4);
        assert_eq!(keys(&result.items), ["movie:tt1", "movie:tt2"]);
    }

    #[test]
    fn release_date_and_addon_landscape_poster_are_kept() {
        let payload = r#"{"metas":[{"id":"tt1","type":"movie","name":"Future Movie","releaseInfo":"2027",
            "released":"2027-05-12T00:00:00.000Z","landscapePoster":"https://img/landscape-1.jpg"}]}"#;
        let item = HomeCatalogParser::parse_catalog_response(payload, None).unwrap().items.remove(0);
        assert_eq!(item.release_info.as_deref(), Some("2027"));
        assert_eq!(item.raw_release_date.as_deref(), Some("2027-05-12T00:00:00.000Z"));
        assert_eq!(item.landscape_poster.as_deref(), Some("https://img/landscape-1.jpg"));
    }

    fn preview(id: &str, released: Option<&str>, info: Option<&str>) -> MetaPreview {
        serde_json::from_value(serde_json::json!({
            "id": id, "type": "movie", "name": id, "rawReleaseDate": released, "releaseInfo": info,
        }))
        .unwrap()
    }

    #[test]
    fn only_titles_dated_after_today_are_unreleased() {
        let today = "2026-05-06";
        let now = parse_release_epoch_ms("2026-05-06T12:00:00Z").unwrap();
        let future = [
            preview("a", Some("2026-06-15T00:00:00.000Z"), Some("2026")),
            preview("b", None, Some("2026-06-15")),
            preview("c", None, Some("Coming in 2027")),
        ];
        for item in &future {
            assert!(is_unreleased(item, today, now), "{}", item.id);
        }
        let kept = [
            preview("d", Some("2026-05-06"), Some("2026")),
            preview("e", Some("2026-05-05"), Some("2026")),
            preview("f", None, None),
        ];
        assert_eq!(filter_released_items(&kept, today, now).len(), 3);
    }
}

#[cfg(test)]
#[path = "home_models_tests.rs"]
mod ported_tests;
