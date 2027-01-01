//! AddonModels.kt, AddonCatalogRequirements.kt, AddonTransportUrls.kt, ManagedProfileAddons.kt (stage 1: signatures).

use serde::{Deserialize, Serialize};

pub const ADDON_PLAYER_RESOURCE: &str = "player";
pub const ADDON_LIBRARY_RESOURCE: &str = "library";
pub const RECOMMENDED_SUBTITLES_URL: &str = "https://opensubtitlesv3-pro.dexter21767.com/eyJsYW5ncyI6WyJlbmdsaXNoIl0sInNvdXJjZSI6ImFsbCIsImFpVHJhbnNsYXRlZCI6ZmFsc2UsImF1dG9BZGp1c3RtZW50IjpmYWxzZX0=/manifest.json";

/// Kotlin `OfficialServerMode.OFFICIAL_NUVIO_SERVER`: this build signs in to the official Nuvio service,
/// so the fork-only writes (shared TMDB settings bucket, copying settings or home layout to another
/// profile, managed subtitles add-on, default add-on for an empty profile) stay switched off.
pub const OFFICIAL_NUVIO_SERVER: bool = true;

const OPENSUBTITLES_PRO_BASE: &str = "https://opensubtitlesv3-pro.dexter21767.com/";

fn is_legacy_subtitles_url(url: &str) -> bool {
    let url = ensure_manifest_suffix(url);
    url == "https://opensubtitles-v3.strem.io/manifest.json" || url == format!("{OPENSUBTITLES_PRO_BASE}manifest.json")
}

fn is_configured_open_subtitles_pro_url(url: &str) -> bool {
    url.starts_with(OPENSUBTITLES_PRO_BASE) && !is_legacy_subtitles_url(url)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonManifest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub logo_url: Option<String>,
    pub resources: Vec<AddonResource>,
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
    #[serde(default)]
    pub catalogs: Vec<AddonCatalog>,
    #[serde(default)]
    pub behavior_hints: AddonBehaviorHints,
    pub transport_url: String,
}

impl AddonManifest {
    pub fn supports_resource(&self, name: &str, type_: &str, id: &str) -> bool {
        self.resources.iter().any(|resource| {
            resource.name == name
                && resource.types.iter().any(|t| t == type_)
                && (resource.id_prefixes.is_empty() || resource.id_prefixes.iter().any(|p| id.starts_with(p.as_str())))
        })
}
    pub fn is_tracking_addon(&self) -> bool {
        self.resources.iter().any(|r| r.name == ADDON_PLAYER_RESOURCE || r.name == ADDON_LIBRARY_RESOURCE)
}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonResource {
    pub name: String,
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonCatalog {
    #[serde(rename = "type")]
    pub type_: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub extra: Vec<AddonExtraProperty>,
    #[serde(default)]
    pub extra_required: Vec<String>,
    #[serde(default)]
    pub show_in_home: Option<bool>,
}

impl AddonCatalog {
    pub fn required_extra_names(&self) -> Vec<String> {
        self.extra
            .iter()
            .filter(|e| e.is_required)
            .map(|e| &e.name)
            .chain(self.extra_required.iter())
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect()
}
    pub fn requires_extra(&self, name: &str) -> bool {
        self.required_extra_names().iter().any(|n| n.to_lowercase() == name.to_lowercase())
}
    pub fn is_search_only_catalog(&self) -> bool {
        self.requires_extra("search")
}
    pub fn required_genre_default(&self) -> Option<String> {
        if !self.requires_extra("genre") {
            return None;
        }
        let with_default: Vec<&AddonExtraProperty> = self
            .extra
            .iter()
            .filter(|e| {
                e.name.trim().eq_ignore_ascii_case("genre")
                    && e.default_value.as_deref().is_some_and(|d| !d.trim().is_empty())
            })
            .collect();
        with_default
            .iter()
            .find(|e| e.is_required)
            .or_else(|| with_default.first())
            .and_then(|e| e.default_value.as_deref())
            .map(|d| d.trim().to_string())
}
    pub fn can_be_requested_with(&self, genre: Option<&str>) -> bool {
        let has_genre = genre.is_some_and(|g| !g.trim().is_empty());
        self.required_extra_names().iter().all(|n| n.eq_ignore_ascii_case("genre") && has_genre)
}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonExtraProperty {
    pub name: String,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub options_limit: Option<i32>,
    #[serde(default)]
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonBehaviorHints {
    #[serde(default)]
    pub configurable: bool,
    #[serde(default)]
    pub configuration_required: bool,
    #[serde(default)]
    pub adult: bool,
    #[serde(default)]
    pub p2p: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManagedAddon {
    pub manifest_url: String,
    pub manifest: Option<AddonManifest>,
    pub user_set_name: Option<String>,
    pub enabled: bool,
    pub is_refreshing: bool,
    pub error_message: Option<String>,
}

impl ManagedAddon {
    pub fn is_active(&self) -> bool {
        self.enabled && self.manifest.is_some()
}
    pub fn display_title(&self) -> String {
        let manifest_name = self.manifest.as_ref().map(|m| m.name.as_str());
        if let Some(name) = self.user_set_name.as_deref() {
            if !name.trim().is_empty() && Some(name) != manifest_name {
                return name.to_string();
            }
        }
        if let Some(name) = manifest_name {
            return name.to_string();
        }
        let path = self.manifest_url.split('?').next().unwrap_or("");
        let last = path.rsplit('/').next().unwrap_or("");
        if last.trim().is_empty() { "Addon".to_string() } else { last.to_string() }
}
    pub fn needs_initial_manifest_fetch(&self) -> bool {
        self.enabled && self.manifest.is_none()
}
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddonsUiState {
    pub addons: Vec<ManagedAddon>,
    pub profile_load_pending: bool,
    pub profile_load_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AddAddonResult {
    Success(AddonManifest),
    TrackingConsentRequired(AddonManifest),
    Error(String),
}

/// Kotlin `@Serializable AddonRow` (server table `addons` / profile snapshot).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddonRow {
    pub url: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(rename = "sort_order", default)]
    pub sort_order: i32,
}

fn default_true() -> bool { true }

// List<ManagedAddon> extension functions.
pub fn enabled_addons(addons: &[ManagedAddon]) -> Vec<ManagedAddon> {
    addons.iter().filter(|a| a.enabled).cloned().collect()
}
pub fn has_pending_enabled_manifests(addons: &[ManagedAddon]) -> bool {
    addons.iter().any(|a| a.enabled && a.is_refreshing)
}
pub fn is_waiting_for_first_enabled_manifest(addons: &[ManagedAddon]) -> bool {
    let enabled: Vec<&ManagedAddon> = addons.iter().filter(|a| a.enabled).collect();
    !enabled.is_empty() && enabled.iter().all(|a| a.manifest.is_none()) && enabled.iter().any(|a| a.is_refreshing)
}
pub fn first_enabled_manifest_error(addons: &[ManagedAddon]) -> Option<String> {
    addons
        .iter()
        .filter(|a| a.enabled && a.manifest.is_none())
        .find_map(|a| a.error_message.clone().filter(|m| !m.trim().is_empty()))
}

// AddonTransportUrls.kt
pub fn addon_transport_base_url(manifest_url: &str) -> String {
    let path = manifest_url.split('?').next().unwrap_or("");
    path.strip_suffix("/manifest.json").unwrap_or(path).to_string()
}
pub fn build_addon_resource_url(manifest_url: &str, resource: &str, type_: &str, id: &str, extra_path_segment: Option<&str>) -> String {
    let encoded_id = encode_addon_path_segment(id);
    let base = addon_transport_base_url(manifest_url);
    let query = match manifest_url.split_once('?') {
        Some((_, q)) if !q.trim().is_empty() => format!("?{q}"),
        _ => String::new(),
    };
    let url = match extra_path_segment {
        Some(extra) if !extra.is_empty() => format!("{base}/{resource}/{type_}/{encoded_id}/{extra}.json"),
        _ => format!("{base}/{resource}/{type_}/{encoded_id}.json"),
    };
    encode_unsafe_http_url_characters(&(url + &query))
}
pub fn encode_addon_path_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
pub fn encode_unsafe_http_url_characters(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            ' ' | '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}' => out.push_str(&format!("%{:02X}", c as u32)),
            c if (c as u32) <= 0x1F || (c as u32) == 0x7F => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

// AddonRepository.kt top-level helpers
pub fn ensure_manifest_suffix(url: &str) -> String {
    let (before, query) = url.split_once('?').unwrap_or((url, ""));
    let path = before.trim_end_matches('/');
    let with_suffix = if path.ends_with("/manifest.json") { path.to_string() } else { format!("{path}/manifest.json") };
    let manifest_url = if query.is_empty() { with_suffix } else { format!("{with_suffix}?{query}") };
    encode_unsafe_http_url_characters(&manifest_url)
}
pub fn dedupe_manifest_urls(urls: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    urls.iter().map(|u| ensure_manifest_suffix(u)).filter(|u| seen.insert(u.clone())).collect()
}

// ManagedProfileAddons.kt
pub fn reconcile_managed_profile_addons(rows: &[AddonRow], profile: Option<&crate::account::NuvioProfile>) -> Vec<AddonRow> {
    let Some(profile) = profile else { return rows.to_vec() };
    let Some(required) = crate::account::kids_manifest_url(profile) else { return rows.to_vec() };
    let mut out = rows.to_vec();
    match out.iter().position(|r| ensure_manifest_suffix(&r.url) == required) {
        Some(index) => out[index].enabled = true,
        None => {
            let sort_order = rows.iter().map(|r| r.sort_order).max().unwrap_or(-1) + 1;
            out.push(AddonRow {
                url: required,
                name: Some(format!("KidsScreen \u{b7} {}", profile.kids_max_rating)),
                enabled: true,
                sort_order,
            });
        }
    }
    out
}
pub fn is_managed_subtitles_url(url: &str) -> bool {
    is_configured_open_subtitles_pro_url(url) || is_legacy_subtitles_url(url)
}
pub fn with_recommended_subtitles(rows: &[AddonRow]) -> Vec<AddonRow> {
    if OFFICIAL_NUVIO_SERVER {
        return rows.to_vec();
    }
    let mut has_pro = rows.iter().any(|r| is_configured_open_subtitles_pro_url(&r.url));
    let mut migrated: Vec<AddonRow> = Vec::new();
    for row in rows {
        if !is_legacy_subtitles_url(&row.url) {
            migrated.push(row.clone());
        } else if !has_pro {
            has_pro = true;
            migrated.push(AddonRow { url: RECOMMENDED_SUBTITLES_URL.into(), name: Some("OpenSubtitles Pro".into()), ..row.clone() });
        }
    }
    if !has_pro {
        let sort_order = migrated.iter().map(|r| r.sort_order).max().unwrap_or(-1) + 1;
        migrated.push(AddonRow { url: RECOMMENDED_SUBTITLES_URL.into(), name: Some("OpenSubtitles Pro".into()), enabled: true, sort_order });
    }
    migrated
}
pub fn is_kids_conflicting_addon(row: &AddonRow) -> bool {
    let identity = format!("{} {}", row.name.as_deref().unwrap_or(""), row.url).to_lowercase();
    identity.contains("cinemeta") || identity.contains("aiometadata") || identity.contains("catalog.nuvio.tv")
}
pub fn reconcile_profile_addons(rows: &[AddonRow], profile: Option<&crate::account::NuvioProfile>) -> Vec<AddonRow> {
    with_recommended_subtitles(&reconcile_managed_profile_addons(rows, profile))
}

/// Kotlin `AddonTransportUrlsTest`.
#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn unsafe_characters_are_encoded_once() {
        let manifest = "https://addon.invalid/realdebrid=abc|premiumize=xyz/manifest.json";
        assert_eq!(
            build_addon_resource_url(manifest, "stream", "movie", "tt0111161", None),
            "https://addon.invalid/realdebrid=abc%7Cpremiumize=xyz/stream/movie/tt0111161.json"
        );
        let escaped = "https://addon.invalid/realdebrid=abc%7Cpremiumize=xyz/manifest.json";
        assert_eq!(encode_unsafe_http_url_characters(escaped), escaped);
        assert_eq!(
            build_addon_resource_url("https://addon.invalid/addon/manifest.json?config=one|two", "catalog", "movie", "popular", Some("skip=0")),
            "https://addon.invalid/addon/catalog/movie/popular/skip=0.json?config=one%7Ctwo"
        );
    }
}
