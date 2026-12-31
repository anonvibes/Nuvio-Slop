//! Port of features/profiles/ProfileModels.kt.

use serde::{Deserialize, Serialize};

pub const MAX_PROFILES: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileCreationResult { Created, Failed, LimitReached, SignInRequired }

fn default_profile_index() -> i32 { 1 }
fn default_avatar_color() -> String { "#1E88E5".into() }
fn default_kids_rating() -> String { "G".into() }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NuvioProfile {
    #[serde(default)] pub id: String,
    #[serde(rename = "user_id", default)] pub user_id: String,
    #[serde(rename = "profile_index", default = "default_profile_index")] pub profile_index: i32,
    #[serde(default)] pub name: String,
    #[serde(rename = "avatar_color_hex", default = "default_avatar_color")] pub avatar_color_hex: String,
    #[serde(rename = "avatar_id", default)] pub avatar_id: Option<String>,
    #[serde(rename = "avatar_url", default)] pub avatar_url: Option<String>,
    #[serde(rename = "profile_background_id", default)] pub profile_background_id: Option<String>,
    #[serde(rename = "profile_background_url", default)] pub profile_background_url: Option<String>,
    #[serde(rename = "uses_primary_addons", default)] pub uses_primary_addons: bool,
    #[serde(rename = "addon_sync_profile_id", default)] pub addon_sync_profile_id: Option<i32>,
    #[serde(rename = "kids_enabled", default)] pub kids_enabled: bool,
    #[serde(rename = "kids_max_rating", default = "default_kids_rating")] pub kids_max_rating: String,
    #[serde(rename = "kids_service_url", default)] pub kids_service_url: Option<String>,
    #[serde(rename = "kids_config_id", default)] pub kids_config_id: Option<String>,
    #[serde(rename = "uses_primary_plugins", default)] pub uses_primary_plugins: bool,
    #[serde(rename = "primary_addons_allowlist", default)] pub primary_addons_allowlist: Option<Vec<String>>,
    #[serde(rename = "pin_enabled", default)] pub pin_enabled: bool,
    #[serde(rename = "pin_locked_until", default)] pub pin_locked_until: Option<String>,
    #[serde(rename = "created_at", default)] pub created_at: String,
    #[serde(rename = "updated_at", default)] pub updated_at: String,
}

impl Default for NuvioProfile {
    fn default() -> Self {
        Self {
            id: String::new(), user_id: String::new(), profile_index: 1, name: String::new(),
            avatar_color_hex: default_avatar_color(), avatar_id: None, avatar_url: None,
            profile_background_id: None, profile_background_url: None, uses_primary_addons: false,
            addon_sync_profile_id: None, kids_enabled: false, kids_max_rating: default_kids_rating(),
            kids_service_url: None, kids_config_id: None, uses_primary_plugins: false,
            primary_addons_allowlist: None, pin_enabled: false, pin_locked_until: None,
            created_at: String::new(), updated_at: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfilePushPayload {
    #[serde(rename = "profile_index")] pub profile_index: i32,
    pub name: String,
    #[serde(rename = "avatar_color_hex")] pub avatar_color_hex: String,
    #[serde(rename = "uses_primary_addons", default)] pub uses_primary_addons: bool,
    #[serde(rename = "uses_primary_plugins", default)] pub uses_primary_plugins: bool,
    #[serde(rename = "primary_addons_allowlist", default)] pub primary_addons_allowlist: Option<Vec<String>>,
    #[serde(rename = "avatar_id", default)] pub avatar_id: Option<String>,
    #[serde(rename = "avatar_url", default)] pub avatar_url: Option<String>,
    #[serde(rename = "profile_background_id", default)] pub profile_background_id: Option<String>,
    #[serde(rename = "profile_background_url", default)] pub profile_background_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PinVerifyResult {
    #[serde(default)] pub unlocked: bool,
    #[serde(rename = "retry_after_seconds", default)] pub retry_after_seconds: i32,
    #[serde(default)] pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProfileState {
    pub profiles: Vec<NuvioProfile>,
    pub active_profile: Option<NuvioProfile>,
    pub is_loaded: bool,
    pub has_ever_selected_profile: bool,
    pub remember_last_profile_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AvatarCatalogItem {
    pub id: String,
    #[serde(rename = "display_name", default)] pub display_name: String,
    #[serde(rename = "storage_path", default)] pub storage_path: String,
    #[serde(default = "default_category")] pub category: String,
    #[serde(rename = "sort_order", default)] pub sort_order: i32,
    #[serde(rename = "is_active", default = "default_true")] pub is_active: bool,
    #[serde(rename = "bg_color", default)] pub bg_color: Option<String>,
    #[serde(skip)] pub local_image_url: Option<String>,
    #[serde(skip)] pub member_only: bool,
}
fn default_category() -> String { "character".into() }
fn default_true() -> bool { true }

/// Kotlin `parseHexColor` returns a Compose Color; here ARGB as u32 (default 0xFF1E88E5).
pub fn parse_hex_color(hex: &str) -> u32 {
    const DEFAULT: u32 = 0xFF1E88E5;
    let cleaned = hex.strip_prefix('#').unwrap_or(hex);
    // Kotlin: toLong(16) then Color(Long) keeps the low 32 bits; failure -> default.
    let parsed = match cleaned.chars().count() {
        6 => i64::from_str_radix(&format!("FF{cleaned}"), 16).ok(),
        8 => i64::from_str_radix(cleaned, 16).ok(),
        _ => Some(DEFAULT as i64),
    };
    parsed.map(|v| v as u32).unwrap_or(DEFAULT)
}

/// ProfileAddonLinksTest: old profile caches decode without a link.
#[cfg(test)]
mod old_cache_tests {
    use super::*;

    #[test]
    fn old_profile_caches_decode_without_a_link() {
        let decoded: NuvioProfile = serde_json::from_str(r#"{"profile_index":2}"#).expect("profile");
        assert_eq!(decoded.addon_sync_profile_id, None);
    }
}
