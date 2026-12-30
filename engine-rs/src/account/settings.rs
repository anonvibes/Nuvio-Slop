//! Port of features/settings files owned by account: ThemeSettings*, AppLanguage, NavBarStyle,
//! DesktopNavigationLayout, AppIcon*, DiscordRichPresence*, SentrySettings*, PlexSignInFlow, SiloSignInFlow,
//! SupportersContributorsPage (repository + CommunityConfig), TrackingSettingsPage (non-Trakt parts).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::social::{AppTheme, CustomThemeColors};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum DesktopNavigationLayout { #[default] SIDEBAR, TOP_BAR }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum NavBarStyle { #[default] DEFAULT, FLOATING }

/// Kotlin enum AppLanguage(code); stage 1 keeps the code only. Body stage fills the full list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLanguage { pub code: String }
impl Default for AppLanguage { fn default() -> Self { Self { code: "device".into() } } }
impl AppLanguage {
    pub fn from_code(_code: Option<&str>) -> AppLanguage { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum AppIconOption { #[default] DEFAULT }

pub struct ThemeSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub selected_theme_preference: StateFlow<Option<AppTheme>>,
    pub selected_theme: StateFlow<AppTheme>,
    pub custom_theme_preference: StateFlow<CustomThemeColors>,
    pub custom_theme_colors: StateFlow<CustomThemeColors>,
    pub amoled_enabled: StateFlow<bool>,
    pub liquid_glass_native_tab_bar_enabled: StateFlow<bool>,
    pub desktop_navigation_layout: StateFlow<DesktopNavigationLayout>,
    pub selected_app_language: StateFlow<AppLanguage>,
    pub nav_bar_style: StateFlow<NavBarStyle>,
    pub nav_bar_glow_enabled: StateFlow<bool>,
}
impl ThemeSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            selected_theme_preference: StateFlow::new(None),
            selected_theme: StateFlow::new(AppTheme::default()),
            custom_theme_preference: StateFlow::new(CustomThemeColors::default()),
            custom_theme_colors: StateFlow::new(CustomThemeColors::default()),
            amoled_enabled: StateFlow::new(false),
            liquid_glass_native_tab_bar_enabled: StateFlow::new(false),
            desktop_navigation_layout: StateFlow::new(DesktopNavigationLayout::default()),
            selected_app_language: StateFlow::new(AppLanguage::default()),
            nav_bar_style: StateFlow::new(NavBarStyle::default()),
            nav_bar_glow_enabled: StateFlow::new(false),
        }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn apply_profile_theme(&self, _profile_id: i32) { todo!() }
    pub fn set_theme(&self, _theme: AppTheme) { todo!() }
    pub fn set_custom_theme(&self, _colors: CustomThemeColors) { todo!() }
    pub fn set_amoled(&self, _enabled: bool) { todo!() }
    pub fn set_desktop_navigation_layout(&self, _layout: DesktopNavigationLayout) { todo!() }
    pub fn set_app_language(&self, _language: AppLanguage) { todo!() }
    pub fn set_nav_bar_style(&self, _style: NavBarStyle) { todo!() }
    pub fn set_nav_bar_glow_enabled(&self, _enabled: bool) { todo!() }
}

/// ThemeSettingsStorage (store name copied from the Kotlin desktop actual in stage 2).
pub struct ThemeSettingsStorage;

pub struct AppIconRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub selected: StateFlow<AppIconOption>,
}
impl AppIconRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, selected: StateFlow::new(AppIconOption::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn set_icon(&self, _option: AppIconOption) { todo!() }
}

pub struct DiscordRichPresenceRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub enabled: StateFlow<bool>,
}
impl DiscordRichPresenceRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, enabled: StateFlow::new(false) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn set_enabled(&self, _enabled: bool) { todo!() }
}

pub struct SentrySettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub enabled: StateFlow<bool>,
}
impl SentrySettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, enabled: StateFlow::new(false) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn set_enabled(&self, _enabled: bool) { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlexCodeMode { #[default] Pin, Link }

#[derive(Clone, Debug, PartialEq, Default)]
pub enum SiloSignInStep { #[default] Idle, AwaitingCode { code: String, url: String }, Done, Failed { message: String } }

pub struct PlexSignInFlow;
pub struct SiloSignInFlow;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct CommunityConfig {
    #[serde(flatten)] pub fields: serde_json::Map<String, serde_json::Value>,
}

pub struct SupportersContributorsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl SupportersContributorsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn load(&self) -> anyhow::Result<serde_json::Value> { todo!() }
}

/// TrackingSettingsPage.kt `effectiveTrackingRecommendationsSource`.
pub fn effective_tracking_recommendations_source(_selected: Option<&str>) -> String { todo!() }
