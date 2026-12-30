//! Port of features/settings files owned by account: ThemeSettings*, AppLanguage, NavBarStyle,
//! DesktopNavigationLayout, AppIcon*, DiscordRichPresence*, SentrySettings*, PlexSignInFlow, SiloSignInFlow,
//! SupportersContributorsPage (repository + CommunityConfig), TrackingSettingsPage (non-Trakt parts).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::storage::profile_key;
use crate::core::storage::synced_settings::SyncedSettings;
use crate::core::{Core, StateFlow};
use crate::social::{AppTheme, CustomThemeColors};

use super::{available_app_themes, resolve_app_theme, resolve_custom_theme_colors};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DesktopNavigationLayout { Sidebar, #[default] TopBar }

impl DesktopNavigationLayout {
    pub fn name(self) -> &'static str {
        match self { Self::Sidebar => "Sidebar", Self::TopBar => "TopBar" }
    }
    pub fn from_name(name: Option<&str>) -> Self {
        [Self::Sidebar, Self::TopBar]
            .into_iter()
            .find(|entry| name.is_some_and(|n| n.eq_ignore_ascii_case(entry.name())))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum NavBarStyle { #[default] ADAPTIVE, EXPANDED, COMPACT, CLASSIC }

impl NavBarStyle {
    pub fn key(self) -> &'static str {
        match self { Self::ADAPTIVE => "adaptive", Self::EXPANDED => "expanded", Self::COMPACT => "compact", Self::CLASSIC => "classic" }
    }
    pub fn from_key(key: Option<&str>) -> Self {
        [Self::ADAPTIVE, Self::EXPANDED, Self::COMPACT, Self::CLASSIC]
            .into_iter()
            .find(|entry| key.is_some_and(|k| k.eq_ignore_ascii_case(entry.key())))
            .unwrap_or_default()
    }
}

const APP_LANGUAGE_CODES: [&str; 31] = [
    "device", "ar", "bn", "bg", "hr", "cs", "nl", "en", "fr", "de", "el", "he", "hu", "id", "it", "pl", "pt-BR", "pt",
    "ro", "ru", "sk", "es", "ta", "tr", "uk", "ur", "nb", "ja", "vi", "zh", "zh-Hant",
];

/// Kotlin enum AppLanguage(code): only the code is needed here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLanguage { pub code: String }
impl Default for AppLanguage { fn default() -> Self { Self { code: "device".into() } } }
impl AppLanguage {
    pub fn from_code(code: Option<&str>) -> AppLanguage {
        APP_LANGUAGE_CODES
            .iter()
            .find(|known| code.is_some_and(|c| c.eq_ignore_ascii_case(known)))
            .map(|known| AppLanguage { code: (*known).to_string() })
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum AppIconOption { #[default] ORIGINAL, GOLD, ARCTIC_BLUE, EMERALD, ROSE_GOLD, COPPER, GRAPHITE }

impl AppIconOption {
    const ALL: [AppIconOption; 7] =
        [Self::ORIGINAL, Self::GOLD, Self::ARCTIC_BLUE, Self::EMERALD, Self::ROSE_GOLD, Self::COPPER, Self::GRAPHITE];
    pub fn key(self) -> &'static str {
        match self {
            Self::ORIGINAL => "original",
            Self::GOLD => "gold",
            Self::ARCTIC_BLUE => "arctic_blue",
            Self::EMERALD => "emerald",
            Self::ROSE_GOLD => "rose_gold",
            Self::COPPER => "copper",
            Self::GRAPHITE => "graphite",
        }
    }
    pub fn platform_name(self) -> Option<&'static str> {
        match self {
            Self::ORIGINAL => None,
            Self::GOLD => Some("AppIconGold"),
            Self::ARCTIC_BLUE => Some("AppIconArcticBlue"),
            Self::EMERALD => Some("AppIconEmerald"),
            Self::ROSE_GOLD => Some("AppIconRoseGold"),
            Self::COPPER => Some("AppIconCopper"),
            Self::GRAPHITE => Some("AppIconGraphite"),
        }
    }
}

pub struct ThemeSettingsRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    observes_membership: AtomicBool,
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
            has_loaded: AtomicBool::new(false),
            observes_membership: AtomicBool::new(false),
            selected_theme_preference: StateFlow::new(None),
            selected_theme: StateFlow::new(AppTheme::WHITE),
            custom_theme_preference: StateFlow::new(CustomThemeColors::default()),
            custom_theme_colors: StateFlow::new(CustomThemeColors::solid(CustomThemeColors::default().second)),
            amoled_enabled: StateFlow::new(true),
            liquid_glass_native_tab_bar_enabled: StateFlow::new(false),
            desktop_navigation_layout: StateFlow::new(DesktopNavigationLayout::default()),
            selected_app_language: StateFlow::new(AppLanguage::default()),
            nav_bar_style: StateFlow::new(NavBarStyle::default()),
            nav_bar_glow_enabled: StateFlow::new(true),
        }
    }

    pub fn ensure_loaded(&self) {
        self.observe_membership();
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }

    pub fn on_profile_changed(&self) { self.load_from_disk() }

    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.selected_theme_preference.set(None);
        self.selected_theme.set(AppTheme::WHITE);
        self.custom_theme_preference.set(CustomThemeColors::default());
        self.custom_theme_colors.set(CustomThemeColors::solid(CustomThemeColors::default().second));
        self.amoled_enabled.set(true);
        self.liquid_glass_native_tab_bar_enabled.set(false);
        self.desktop_navigation_layout.set(DesktopNavigationLayout::default());
        self.selected_app_language.set(AppLanguage::default());
        self.nav_bar_glow_enabled.set(true);
        self.nav_bar_style.set(NavBarStyle::ADAPTIVE);
    }

    pub fn apply_profile_theme(&self, profile_id: i32) {
        let store = self.core.storage.store(THEME_STORE);
        let stored = store.get_string(&profile_key(SELECTED_THEME_KEY, profile_id));
        let theme: Option<AppTheme> =
            stored.and_then(|name| serde_json::from_value(serde_json::Value::String(name)).ok());
        self.selected_theme_preference.set(theme);
        let colors = store.get_string(&profile_key(CUSTOM_THEME_COLORS_KEY, profile_id));
        self.custom_theme_preference.set(CustomThemeColors::decode(colors.as_deref()));
        self.apply_effective_theme();
    }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        self.apply_profile_theme(self.core.app().account.profile_repository.active_profile_id());
        let store = self.core.storage.store(THEME_STORE);
        self.amoled_enabled.set(store.get_boolean(&self.key(AMOLED_KEY)).unwrap_or(true));
        self.liquid_glass_native_tab_bar_enabled.set(store.get_boolean(&self.key(LIQUID_GLASS_KEY)).unwrap_or(false));
        self.desktop_navigation_layout
            .set(DesktopNavigationLayout::from_name(store.get_string(&self.key(NAVIGATION_LAYOUT_KEY)).as_deref()));
        self.selected_app_language.set(AppLanguage::from_code(store.get_string(APP_LANGUAGE_KEY).as_deref()));
        self.nav_bar_glow_enabled.set(store.get_boolean(&self.key(NAV_BAR_GLOW_KEY)).unwrap_or(true));
        self.nav_bar_style.set(NavBarStyle::from_key(store.get_string(&self.key(NAV_BAR_STYLE_KEY)).as_deref()));
    }

    fn key(&self, base: &str) -> String { self.core.profile_scoped_key(base) }

    pub fn set_theme(&self, theme: AppTheme) {
        self.ensure_loaded();
        let access = self.core.app().account.member_access_repository.access.value();
        if !available_app_themes(&access).contains(&theme) {
            return;
        }
        if self.selected_theme_preference.value() == Some(theme) {
            return;
        }
        self.selected_theme_preference.set(Some(theme));
        self.save_selected_theme(theme);
        self.apply_effective_theme();
    }

    fn save_selected_theme(&self, theme: AppTheme) {
        if let Ok(serde_json::Value::String(name)) = serde_json::to_value(theme) {
            self.core.storage.store(THEME_STORE).put_string(&self.key(SELECTED_THEME_KEY), Some(&name));
        }
    }

    pub fn set_custom_theme(&self, colors: CustomThemeColors) {
        self.ensure_loaded();
        let access = self.core.app().account.member_access_repository.access.value();
        let selected = resolve_custom_theme_colors(&colors, access.tier);
        self.core
            .storage
            .store(THEME_STORE)
            .put_string(&self.key(CUSTOM_THEME_COLORS_KEY), Some(&selected.encode()));
        self.save_selected_theme(AppTheme::CUSTOM);
        self.custom_theme_preference.set(selected);
        self.selected_theme_preference.set(Some(AppTheme::CUSTOM));
        self.apply_effective_theme();
    }

    pub fn set_amoled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.amoled_enabled.value() == enabled {
            return;
        }
        self.amoled_enabled.set(enabled);
        self.core.storage.store(THEME_STORE).put_boolean(&self.key(AMOLED_KEY), enabled);
    }

    pub fn set_desktop_navigation_layout(&self, layout: DesktopNavigationLayout) {
        self.ensure_loaded();
        if self.desktop_navigation_layout.value() == layout {
            return;
        }
        self.desktop_navigation_layout.set(layout);
        self.core.storage.store(THEME_STORE).put_string(&self.key(NAVIGATION_LAYOUT_KEY), Some(layout.name()));
    }

    pub fn set_app_language(&self, language: AppLanguage) {
        self.ensure_loaded();
        if self.selected_app_language.value() == language {
            return;
        }
        self.core.storage.store(THEME_STORE).put_string(APP_LANGUAGE_KEY, Some(&language.code));
        self.selected_app_language.set(language);
    }

    pub fn set_nav_bar_style(&self, style: NavBarStyle) {
        self.ensure_loaded();
        if self.nav_bar_style.value() == style {
            return;
        }
        self.nav_bar_style.set(style);
        self.core.storage.store(THEME_STORE).put_string(&self.key(NAV_BAR_STYLE_KEY), Some(style.key()));
    }

    pub fn set_nav_bar_glow_enabled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.nav_bar_glow_enabled.value() == enabled {
            return;
        }
        self.nav_bar_glow_enabled.set(enabled);
        self.core.storage.store(THEME_STORE).put_boolean(&self.key(NAV_BAR_GLOW_KEY), enabled);
    }

    fn observe_membership(&self) {
        if self.observes_membership.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.core.app();
        app.account.member_access_repository.ensure_started();
        let target = app.clone();
        app.account.member_access_repository.access.collect(move |_| {
            let theme = &target.account.theme_settings_repository;
            if theme.has_loaded.load(Ordering::SeqCst) {
                theme.apply_effective_theme();
            }
            std::future::ready(())
        });
    }

    fn apply_effective_theme(&self) {
        let access = self.core.app().account.member_access_repository.access.value();
        let effective = resolve_app_theme(self.selected_theme_preference.value(), &access);
        self.custom_theme_colors.set(resolve_custom_theme_colors(&self.custom_theme_preference.value(), access.tier));
        self.selected_theme.set(effective);
    }
}

const THEME_STORE: &str = "nuvio_theme_settings";
const SELECTED_THEME_KEY: &str = "selected_theme";
const CUSTOM_THEME_COLORS_KEY: &str = "custom_theme_colors";
const AMOLED_KEY: &str = "amoled_enabled";
const LIQUID_GLASS_KEY: &str = "liquid_glass_native_tab_bar_enabled";
const NAVIGATION_LAYOUT_KEY: &str = "desktop_navigation_layout";
const APP_LANGUAGE_KEY: &str = "selected_app_language";
const NAV_BAR_STYLE_KEY: &str = "nav_bar_style";
const NAV_BAR_GLOW_KEY: &str = "nav_bar_glow_enabled";

/// ThemeSettingsStorage: only the sync half lives here, the rest is in the repository.
pub struct ThemeSettingsStorage;

impl ThemeSettingsStorage {
    fn synced(core: &Core) -> SyncedSettings {
        SyncedSettings::new(
            core.storage.store(THEME_STORE),
            &[
                SELECTED_THEME_KEY, CUSTOM_THEME_COLORS_KEY, AMOLED_KEY, LIQUID_GLASS_KEY, NAVIGATION_LAYOUT_KEY,
                NAV_BAR_STYLE_KEY, NAV_BAR_GLOW_KEY,
            ],
            &[SELECTED_THEME_KEY, CUSTOM_THEME_COLORS_KEY, NAVIGATION_LAYOUT_KEY, NAV_BAR_STYLE_KEY],
        )
    }
    pub fn export_to_sync_payload(core: &Core) -> serde_json::Value {
        Self::synced(core).export(core.app().account.profile_repository.active_profile_id())
    }
    pub fn replace_from_sync_payload(core: &Core, payload: &serde_json::Value) {
        let synced = Self::synced(core);
        let profile_id = core.app().account.profile_repository.active_profile_id();
        let _ = core.storage.store(THEME_STORE).update(|edit| {
            synced.replace_from(edit, profile_id, payload);
            Ok::<_, ()>(())
        });
    }
}

pub struct AppIconRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    pub selected: StateFlow<AppIconOption>,
}
impl AppIconRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, has_loaded: AtomicBool::new(false), selected: StateFlow::new(AppIconOption::default()) }
    }
    pub fn ensure_loaded(&self) {
        if self.has_loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store("nuvio_app_icon");
        let saved_key = store.get_string("selected_icon_key");
        let saved = AppIconOption::ALL.into_iter().find(|o| saved_key.as_deref() == Some(o.key()));
        let selected = saved.unwrap_or_else(|| {
            let current = store.get_string("selected_icon");
            AppIconOption::ALL
                .into_iter()
                .find(|o| o.platform_name() == current.as_deref())
                .unwrap_or_default()
        });
        if saved.is_none() && selected != AppIconOption::ORIGINAL {
            store.put_string("selected_icon_key", Some(selected.key()));
        }
        self.selected.set(selected);
    }
    /// Saves the choice. Repainting the desktop shortcuts is not ported.
    pub fn set_icon(&self, option: AppIconOption) {
        self.ensure_loaded();
        if self.selected.value() == option {
            return;
        }
        let store = self.core.storage.store("nuvio_app_icon");
        store.put_string("selected_icon", option.platform_name());
        store.put_string("selected_icon_key", Some(option.key()));
        self.selected.set(option);
    }
}

pub struct DiscordRichPresenceRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    pub enabled: StateFlow<bool>,
}
impl DiscordRichPresenceRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, has_loaded: AtomicBool::new(false), enabled: StateFlow::new(false) } }
    pub fn ensure_loaded(&self) {
        if self.has_loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store("nuvio_discord_rich_presence");
        self.enabled.set(store.get_boolean("enabled").unwrap_or(false));
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.enabled.value() == enabled {
            return;
        }
        self.enabled.set(enabled);
        self.core.storage.store("nuvio_discord_rich_presence").put_boolean("enabled", enabled);
    }
}

pub struct SentrySettingsRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    pub enabled: StateFlow<bool>,
}
impl SentrySettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, has_loaded: AtomicBool::new(false), enabled: StateFlow::new(true) } }
    pub fn ensure_loaded(&self) {
        if self.has_loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store("nuvio_sentry_settings");
        self.enabled.set(store.get_boolean("enabled").unwrap_or(true));
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.enabled.value() == enabled {
            return;
        }
        self.enabled.set(enabled);
        self.core.storage.store("nuvio_sentry_settings").put_boolean("enabled", enabled);
    }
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
