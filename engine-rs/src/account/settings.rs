//! Port of features/settings files owned by account: ThemeSettings*, AppLanguage, NavBarStyle,
//! DesktopNavigationLayout, AppIcon*, DiscordRichPresence*, SentrySettings*, SupportersContributorsPage
//! (repository + CommunityConfig). The Plex and Silo sign-in flows are in `servers/`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::log::line;
use crate::core::storage::profile_key;
use crate::core::storage::synced_settings::SyncedSettings;
use crate::core::{Core, StateFlow};
use crate::social::{AppTheme, CustomThemeColors};
use super::AppVisibility;

use super::{
    available_app_themes, resolve_app_theme, resolve_custom_theme_colors, CosmeticEntitlement, MemberAccess,
};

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
    /// The supporter entitlement an icon needs; the others are free.
    pub fn entitlement(self) -> Option<CosmeticEntitlement> {
        (self == Self::GOLD).then_some(CosmeticEntitlement::GOLD_THEME)
    }
    fn windows_icon(self) -> &'static [u8] {
        macro_rules! icon {
            ($key:literal) => {
                include_bytes!(concat!(
                    "../../../composeApp/src/desktopMain/resources/icons/app-icon-",
                    $key,
                    "-transparent.ico"
                ))
            };
        }
        match self {
            Self::ORIGINAL => icon!("original"),
            Self::GOLD => icon!("gold"),
            Self::ARCTIC_BLUE => icon!("arctic_blue"),
            Self::EMERALD => icon!("emerald"),
            Self::ROSE_GOLD => icon!("rose_gold"),
            Self::COPPER => icon!("copper"),
            Self::GRAPHITE => icon!("graphite"),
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
        self.revert_when_entitlement_lost();
    }

    /// A supporter icon goes back to the original one once the server says it is no longer included.
    fn revert_when_entitlement_lost(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let mut verified = app.account.member_access_repository.verified_access.subscribe();
            let mut visibility = app.account.app_foreground_monitor.visibility.subscribe();
            loop {
                let access = verified.borrow_and_update().clone();
                if let Some(access) = access {
                    let repository = &app.account.app_icon_repository;
                    let entitled = |access: &MemberAccess| {
                        repository.selected.value().entitlement().is_none_or(|needed| access.entitlements.includes(needed))
                    };
                    if !entitled(&access) {
                        // Changing the icon waits until the window is in the background.
                        if visibility.wait_for(|v| *v == AppVisibility::Background).await.is_err() {
                            return;
                        }
                        let latest = app.account.member_access_repository.verified_access.value().unwrap_or(access);
                        if !entitled(&latest) {
                            repository.set_icon(AppIconOption::ORIGINAL);
                        }
                    }
                }
                if verified.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    /// Saves the choice and, in the real app on Windows, repaints this app's shortcuts. No restart.
    pub fn set_icon(&self, option: AppIconOption) {
        self.ensure_loaded();
        if self.selected.value() == option {
            return;
        }
        let store = self.core.storage.store("nuvio_app_icon");
        store.put_string("selected_icon", option.platform_name());
        store.put_string("selected_icon_key", Some(option.key()));
        self.selected.set(option);
        if cfg!(windows) && self.core.real {
            std::thread::spawn(move || {
                if let Err(error) = update_windows_shortcuts(option) {
                    line("AppIcon", &format!("Unable to update the shortcut icons: {error}"));
                }
            });
        }
    }
}

/// Kotlin WindowsAppShortcutIconUpdater. Only shortcuts that point into this app's folder are
/// changed (the shell is this process's parent); another Nuvio may be installed too.
fn update_windows_shortcuts(option: AppIconOption) -> std::io::Result<()> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return Ok(()) };
    let directory = std::path::PathBuf::from(local).join("Nuvio").join("icons");
    std::fs::create_dir_all(&directory)?;
    let icon = directory.join(format!("app-icon-{}-transparent.ico", option.key()));
    std::fs::write(&icon, option.windows_icon())?;

    let quoted = |value: &str| format!("'{}'", value.replace('\'', "''"));
    let script = [
        format!("$me = Get-CimInstance Win32_Process -Filter 'ProcessId={}'", std::process::id()),
        "$shellPath = (Get-CimInstance Win32_Process -Filter ('ProcessId=' + $($me.ParentProcessId))).ExecutablePath".to_string(),
        "if (-not $shellPath) { exit }".to_string(),
        "$appFolder = (Split-Path -Parent $shellPath) + '\\'".to_string(),
        "$folders = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'), \
         (Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar'))"
            .to_string(),
        "$shell = New-Object -ComObject WScript.Shell".to_string(),
        "Get-ChildItem -LiteralPath $folders -Filter *.lnk | ForEach-Object {".to_string(),
        "    $shortcut = $shell.CreateShortcut($_.FullName)".to_string(),
        "    if ($shortcut.TargetPath.StartsWith($appFolder, [StringComparison]::OrdinalIgnoreCase)) {".to_string(),
        format!("        $shortcut.IconLocation = {}", quoted(&format!("{},0", icon.display()))),
        "        $shortcut.Save()".to_string(),
        "    }".to_string(),
        "}".to_string(),
    ]
    .join("\n");

    let mut command = std::process::Command::new("powershell.exe");
    command
        .args(["-WindowStyle", "Hidden", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while child.try_wait()?.is_none() {
        if std::time::Instant::now() >= deadline {
            child.kill()?;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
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

/// SupportersContributorsPage.kt: `CommunityConfig`, compiled in from local.properties.
pub struct CommunityConfig;

impl CommunityConfig {
    pub fn contributions_url() -> &'static str {
        option_env!("NUVIO_CFG_CONTRIBUTIONS_URL").unwrap_or("").trim()
    }
    pub fn supporters_wall_url() -> &'static str {
        option_env!("NUVIO_CFG_SUPPORTERS_WALL_URL").unwrap_or("https://nuvio.tv/api/supporters/wall").trim()
    }
    pub fn donations_base_url() -> &'static str {
        option_env!("NUVIO_CFG_DONATIONS_BASE_URL").unwrap_or("").trim()
    }
    pub fn donations_donate_url() -> &'static str {
        option_env!("NUVIO_CFG_DONATIONS_DONATE_URL").unwrap_or("").trim()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityContributor {
    pub login: String,
    pub avatar_url: Option<String>,
    pub profile_url: Option<String>,
    pub total_contributions: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunitySupporter {
    pub key: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub membership_level: String,
    pub supporter_since: Option<String>,
}

fn filled(value: Option<&serde_json::Value>) -> Option<String> {
    value.and_then(serde_json::Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn parse_contributors(body: &serde_json::Value) -> Vec<CommunityContributor> {
    let mut list: Vec<CommunityContributor> = body
        .get("contributors")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let login = filled(entry.get("name"))?;
            let total = entry.get("total").and_then(serde_json::Value::as_i64).filter(|t| *t > 0)?;
            Some(CommunityContributor {
                login,
                avatar_url: filled(entry.get("avatar")),
                profile_url: filled(entry.get("profile")),
                total_contributions: total,
            })
        })
        .collect();
    list.sort_by(|a, b| {
        b.total_contributions.cmp(&a.total_contributions).then_with(|| a.login.to_lowercase().cmp(&b.login.to_lowercase()))
    });
    list
}

fn parse_supporters(body: &serde_json::Value) -> Vec<CommunitySupporter> {
    body.get("top")
        .and_then(|top| top.get("members"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|member| {
            let name = filled(member.get("displayName"))?;
            let since = member.get("supporterSince").and_then(serde_json::Value::as_str).unwrap_or("");
            Some((format!("{}-{since}", name.to_lowercase()), name, member))
        })
        .enumerate()
        .map(|(index, (key, name, member))| CommunitySupporter {
            key: format!("{key}#{index}"),
            name,
            avatar_url: filled(member.get("avatarUrl")),
            membership_level: filled(member.get("membershipLevel")).unwrap_or_else(|| "SUPPORTER".into()),
            supporter_since: filled(member.get("supporterSince")),
        })
        .collect()
}

pub struct SupportersContributorsRepository {
    core: Arc<Core>,
}
impl SupportersContributorsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    async fn fetch(&self, url: &str, failed: &str) -> anyhow::Result<serde_json::Value> {
        // The address and the answer stay out of errors and logs.
        let failure = || anyhow::anyhow!("{failed}");
        let response = self.core.http.raw_following().get(url).send().await.map_err(|_| failure())?;
        if !response.status().is_success() {
            return Err(failure());
        }
        let bytes = response.bytes().await.map_err(|_| failure())?;
        serde_json::from_slice(&bytes).map_err(|_| failure())
    }

    pub async fn contributors(&self) -> anyhow::Result<Vec<CommunityContributor>> {
        let url = CommunityConfig::contributions_url();
        anyhow::ensure!(!url.is_empty(), "Unable to load contributors.");
        Ok(parse_contributors(&self.fetch(url, "Couldn't load contributors right now.").await?))
    }

    pub async fn supporters(&self) -> anyhow::Result<Vec<CommunitySupporter>> {
        let url = CommunityConfig::supporters_wall_url();
        anyhow::ensure!(
            !url.is_empty(),
            "Supporters API is not configured. Add DONATIONS_BASE_URL to local.properties."
        );
        Ok(parse_supporters(&self.fetch(url, "Couldn't load supporters right now.").await?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn community_answers_are_filtered_and_ordered() {
        let contributors = parse_contributors(&json!({ "contributors": [
            { "name": "b", "total": 2 }, { "name": "A", "total": 2 }, { "name": "c", "total": 5 },
            { "name": " ", "total": 9 }, { "name": "none", "total": 0 }
        ] }));
        assert_eq!(contributors.iter().map(|c| c.login.as_str()).collect::<Vec<_>>(), ["c", "A", "b"]);
        let supporters = parse_supporters(&json!({ "top": { "members": [
            { "displayName": " " }, { "displayName": "Ann", "supporterSince": "2024" }
        ] } }));
        assert_eq!(supporters.len(), 1);
        assert_eq!(supporters[0].key, "ann-2024#0");
        assert_eq!(supporters[0].membership_level, "SUPPORTER");
    }
}

/// Port of AppIconOptionTest, and the Kotlin spelling of the navigation layout.
#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn icon_names_round_trip_and_the_original_has_none() {
        assert_eq!(AppIconOption::ORIGINAL.platform_name(), None);
        for icon in AppIconOption::ALL.into_iter().skip(1) {
            let found = AppIconOption::ALL.into_iter().find(|o| o.platform_name() == icon.platform_name());
            assert_eq!(found, Some(icon));
        }
    }

    #[test]
    fn navigation_layout_reads_the_kotlin_names() {
        assert_eq!(DesktopNavigationLayout::from_name(Some("TopBar")), DesktopNavigationLayout::TopBar);
        assert_eq!(DesktopNavigationLayout::from_name(Some("sidebar")), DesktopNavigationLayout::Sidebar);
        assert_eq!(DesktopNavigationLayout::from_name(Some("unknown")), DesktopNavigationLayout::TopBar);
    }
}

/// AppIconOptionTest: an unknown saved name.
#[cfg(test)]
mod app_icon_fallback_tests {
    use super::*;

    /// What is selected when only the platform's icon name was saved.
    fn loaded(platform_name: Option<&str>) -> AppIconOption {
        let core = Core::for_tests(None);
        core.storage.store("nuvio_app_icon").put_string("selected_icon", platform_name);
        let repository = AppIconRepository::new(core);
        repository.ensure_loaded();
        repository.selected.value()
    }

    #[test]
    fn unknown_icon_falls_back_to_original() {
        let alternate = AppIconOption::ALL[1];
        assert_eq!(loaded(alternate.platform_name()), alternate);
        assert_eq!(loaded(None), AppIconOption::ORIGINAL);
        assert_eq!(loaded(Some("UnknownIcon")), AppIconOption::ORIGINAL);
    }
}
