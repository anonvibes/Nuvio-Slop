//! Port of features/membership: MemberAccess, MemberAccessRepository/RemoteDataSource, MemberAssetStorage,
//! MembershipOverview*, ProfileBackgroundRepository, ThemeAccess.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::core::log;
use crate::core::storage::Store;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::social::{AppTheme, CustomThemeColors};

use super::AuthState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum MemberTier { SUPPORTER, SUPPORTER_PLUS }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum CosmeticEntitlement { GOLD_THEME, JADE_THEME, ROSE_GOLD_THEME, ARCTIC_BLUE_THEME, GRAPHITE_THEME, PROFILE_BACKGROUNDS, PROFILE_AVATARS }

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CosmeticEntitlements { pub values: BTreeSet<CosmeticEntitlement> }
impl CosmeticEntitlements {
    pub fn includes(&self, entitlement: CosmeticEntitlement) -> bool { self.values.contains(&entitlement) }
    pub fn names(&self) -> Vec<String> { self.values.iter().map(|value| format!("{value:?}")).collect() }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MemberAccess { pub tier: Option<MemberTier>, pub entitlements: CosmeticEntitlements }

const VERIFICATION_INTERVAL_MS: i64 = 15 * 60 * 1_000;
const RETRY_DELAYS_MS: [u64; 3] = [1_000, 2_000, 4_000];

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredMemberAccess {
    user_id: String,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    entitlements: Vec<String>,
}

fn member_tier(name: &str) -> Option<MemberTier> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
}

fn member_access_from(tier: Option<&str>, entitlements: &[String]) -> MemberAccess {
    let Some(tier) = tier.and_then(member_tier) else { return MemberAccess::default() };
    let values = entitlements
        .iter()
        .filter_map(|name| serde_json::from_value(serde_json::Value::String(name.clone())).ok())
        .collect();
    MemberAccess { tier: Some(tier), entitlements: CosmeticEntitlements { values } }
}

pub struct MemberAccessRepository {
    core: Arc<Core>,
    refresh_generation: StateFlow<u64>,
    started: AtomicBool,
    verified: parking_lot::Mutex<(Option<String>, i64)>,
    pub access: StateFlow<MemberAccess>,
    pub verified_access: StateFlow<Option<MemberAccess>>,
}
impl MemberAccessRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            refresh_generation: StateFlow::new(0),
            started: AtomicBool::new(false),
            verified: Default::default(),
            access: StateFlow::new(MemberAccess::default()),
            verified_access: StateFlow::new(None),
        }
    }

    pub fn ensure_started(&self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.hydrate_cached_access();
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.account.member_access_repository;
            let mut auth = app.account.auth_repository.state.subscribe();
            let mut generation = repository.refresh_generation.subscribe();
            loop {
                let state = auth.borrow_and_update().clone();
                generation.borrow_and_update();
                // A newer sign-in state or refresh request drops the load in progress (collectLatest).
                let load = async {
                    repository.load_access(state).await;
                    std::future::pending::<()>().await
                };
                tokio::select! {
                    changed = auth.changed() => if changed.is_err() { return },
                    changed = generation.changed() => if changed.is_err() { return },
                    () = load => {}
                }
            }
        });
        let app = self.core.app();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(VERIFICATION_INTERVAL_MS as u64)).await;
                app.account.member_access_repository.refresh_if_stale();
            }
        });
    }

    pub fn refresh(&self) {
        self.ensure_started();
        self.refresh_generation.modify(|generation| *generation += 1);
    }

    pub fn refresh_if_stale(&self) {
        self.ensure_started();
        let AuthState::Authenticated { user_id, is_anonymous: false, .. } =
            self.core.app().account.auth_repository.state.value()
        else {
            return;
        };
        let stale = {
            let verified = self.verified.lock();
            verified.0.as_deref() != Some(user_id.as_str()) || now_millis() - verified.1 >= VERIFICATION_INTERVAL_MS
        };
        if stale {
            self.refresh();
        }
    }

    pub fn clear_local_state(&self) {
        self.access.set(MemberAccess::default());
        self.verified_access.set(None);
        *self.verified.lock() = (None, 0);
        let app = self.core.app();
        app.account.member_asset_storage.save_access_payload(None);
        app.account.profile_background_repository.invalidate();
    }

    async fn load_access(&self, auth: AuthState) {
        let user_id = match auth {
            AuthState::Loading => return,
            AuthState::Authenticated { user_id, is_anonymous: false, .. } => user_id,
            _ => {
                self.access.set(MemberAccess::default());
                return;
            }
        };
        let cached = self
            .load_stored_access()
            .filter(|stored| stored.user_id == user_id)
            .map(|stored| member_access_from(stored.tier.as_deref(), &stored.entitlements));
        self.access.set(cached.unwrap_or_default());
        self.warm_member_assets(&self.access.value());
        let Some(remote) = self.fetch_with_retry().await else { return };
        self.save_remote(&user_id, &remote);
        self.access.set(remote.clone());
        self.warm_member_assets(&remote);
        self.verified_access.set(Some(remote));
        *self.verified.lock() = (Some(user_id), now_millis());
    }

    async fn fetch_with_retry(&self) -> Option<MemberAccess> {
        for attempt in 0..=RETRY_DELAYS_MS.len() {
            match self.fetch_remote().await {
                Ok(access) => return Some(access),
                Err(error) => match RETRY_DELAYS_MS.get(attempt) {
                    Some(delay) => tokio::time::sleep(Duration::from_millis(*delay)).await,
                    None => log::line(
                        "MemberAccessRepository",
                        &format!("Unable to verify supporter access; retaining cached access: {error}"),
                    ),
                },
            }
        }
        None
    }

    async fn fetch_remote(&self) -> anyhow::Result<MemberAccess> {
        #[derive(serde::Deserialize)]
        struct Row {
            tier: String,
            entitlements: Vec<String>,
        }
        let response = self.core.supabase.rpc("get_my_member_access", serde_json::json!({})).await?;
        let rows: Vec<Row> = serde_json::from_value(response)?;
        Ok(rows
            .first()
            .map(|row| member_access_from(Some(&row.tier), &row.entitlements))
            .unwrap_or_default())
    }

    fn warm_member_assets(&self, access: &MemberAccess) {
        if access.entitlements.includes(CosmeticEntitlement::PROFILE_BACKGROUNDS) {
            let app = self.core.app();
            tokio::spawn(async move { app.account.profile_background_repository.refresh(false).await });
        }
    }

    fn hydrate_cached_access(&self) {
        if let Some(stored) = self.load_stored_access() {
            self.access.set(member_access_from(stored.tier.as_deref(), &stored.entitlements));
            self.warm_member_assets(&self.access.value());
        }
    }

    fn load_stored_access(&self) -> Option<StoredMemberAccess> {
        let payload = self.core.app().account.member_asset_storage.load_access_payload()?;
        serde_json::from_str(&payload).ok()
    }

    fn save_remote(&self, user_id: &str, remote: &MemberAccess) {
        let stored = StoredMemberAccess {
            user_id: user_id.to_string(),
            tier: remote.tier.map(|tier| format!("{tier:?}")),
            entitlements: remote.entitlements.names(),
        };
        if let Ok(payload) = serde_json::to_string(&stored) {
            self.core.app().account.member_asset_storage.save_access_payload(Some(&payload));
        }
    }
}

/// MembershipOverview.kt (shape returned to the screens is built in the bridge as JSON).
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct MembershipOverview {
    #[serde(default)] pub tier: Option<String>,
    #[serde(default)] pub entitlements: Vec<String>,
    #[serde(flatten)] pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MembershipOverviewState {
    pub overview: Option<MembershipOverview>,
    pub is_loading: bool,
    pub is_refreshing: bool,
    pub error_message: Option<String>,
}

impl Default for MembershipOverviewState {
    fn default() -> Self { Self { overview: None, is_loading: true, is_refreshing: false, error_message: None } }
}

pub struct MembershipOverviewRepository {
    core: Arc<Core>,
    started: AtomicBool,
    refresh_generation: StateFlow<u64>,
    current_user_id: parking_lot::Mutex<Option<String>>,
    pub state: StateFlow<MembershipOverviewState>,
}
impl MembershipOverviewRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            started: AtomicBool::new(false),
            refresh_generation: StateFlow::new(0),
            current_user_id: Default::default(),
            state: StateFlow::new(MembershipOverviewState::default()),
        }
    }

    pub fn ensure_started(&self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.account.membership_overview_repository;
            let mut auth = app.account.auth_repository.state.subscribe();
            let mut generation = repository.refresh_generation.subscribe();
            loop {
                let value = auth.borrow_and_update().clone();
                generation.borrow_and_update();
                // A newer sign-in state or refresh request drops the load in progress (collectLatest).
                let load = async {
                    repository.load_overview(value).await;
                    std::future::pending::<()>().await
                };
                tokio::select! {
                    changed = auth.changed() => if changed.is_err() { return },
                    changed = generation.changed() => if changed.is_err() { return },
                    () = load => {}
                }
            }
        });
    }

    pub fn refresh(&self) {
        self.ensure_started();
        self.refresh_generation.modify(|generation| *generation += 1);
    }

    async fn load_overview(&self, auth: AuthState) {
        let user_id = match auth {
            AuthState::Loading => {
                self.state.set(MembershipOverviewState::default());
                return;
            }
            AuthState::Authenticated { user_id, is_anonymous: false, .. } => user_id,
            _ => {
                self.clear_local_state();
                return;
            }
        };
        let same_user = self.current_user_id.lock().replace(user_id.clone()).as_ref() == Some(&user_id);
        let previous = if same_user { self.state.value().overview } else { None };
        self.state.set(MembershipOverviewState {
            overview: previous.clone(),
            is_loading: previous.is_none(),
            is_refreshing: previous.is_some(),
            error_message: None,
        });
        match self.fetch_overview().await {
            Ok(overview) => self.state.set(MembershipOverviewState {
                overview: Some(overview),
                is_loading: false,
                is_refreshing: false,
                error_message: None,
            }),
            Err(error) => {
                log::line("MembershipOverviewRepository", &format!("Unable to load membership overview: {error}"));
                self.state.set(MembershipOverviewState {
                    overview: previous,
                    is_loading: false,
                    is_refreshing: false,
                    error_message: Some(error.to_string()),
                });
            }
        }
    }

    async fn fetch_overview(&self) -> anyhow::Result<MembershipOverview> {
        let response = self.core.supabase.rpc("get_my_membership_overview", serde_json::json!({})).await?;
        let row = response.as_array().and_then(|rows| rows.first()).and_then(|row| row.as_object()).cloned();
        Ok(overview_from_row(&row.unwrap_or_default()))
    }

    /// The signed-out answer.
    pub fn clear_local_state(&self) {
        *self.current_user_id.lock() = None;
        self.state.set(MembershipOverviewState {
            overview: Some(overview_from_row(&serde_json::Map::new())),
            is_loading: false,
            is_refreshing: false,
            error_message: None,
        });
    }
}

fn overview_from_row(row: &serde_json::Map<String, serde_json::Value>) -> MembershipOverview {
    use serde_json::{json, Value};
    let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
    let flag = |key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    let tier = |key: &str| text(key).filter(|name| member_tier(name).is_some());
    let grant = flag("has_active_grant");
    let subscription = flag("subscription_access_active");
    let granted = |value: Option<String>| if grant { value } else { None };
    let mut extra = serde_json::Map::new();
    for (key, value) in [
        ("status", json!(text("status").unwrap_or_else(|| "inactive".into()))),
        ("supporterSince", json!(text("supporter_since"))),
        ("providerConnected", json!(flag("provider_connected"))),
        ("hasSubscription", json!(flag("has_subscription"))),
        ("subscriptionActive", json!(subscription)),
        ("subscriptionStatus", json!(text("subscription_status"))),
        ("billingProvider", json!(text("provider"))),
        ("membershipLevel", json!(tier("membership_level"))),
        ("currentPeriodEnd", json!(text("current_period_end"))),
        ("cancelsAtPeriodEnd", json!(subscription && flag("cancels_at_period_end"))),
        ("hasActiveGrant", json!(grant)),
        ("grantIsLifetime", json!(grant && flag("grant_is_lifetime"))),
        ("grantExpiresAt", json!(granted(text("grant_expires_at")))),
        ("grantKind", json!(granted(text("grant_kind")))),
        ("grantTier", json!(granted(tier("grant_tier")))),
        ("grantSource", json!(granted(text("grant_source")))),
    ] {
        extra.insert(key.to_string(), value);
    }
    MembershipOverview { tier: tier("tier"), entitlements: Vec::new(), extra }
}

const PROFILE_BACKGROUND_BUCKET: &str = "membership-profile-backgrounds";
const BACKGROUND_CATALOG_KEY: &str = "profile_background_catalog_payload";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SupabaseProfileBackgroundCatalogItem {
    id: String,
    display_name: String,
    storage_path: String,
    #[serde(default)]
    portrait_storage_path: Option<String>,
    asset_version: i32,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredProfileBackgroundCatalogPayload {
    #[serde(default)]
    items: Vec<SupabaseProfileBackgroundCatalogItem>,
}

/// What the profile editor lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileBackgroundCatalogItem {
    pub id: String,
    pub display_name: String,
    pub asset_version: i32,
}

pub struct ProfileBackgroundRepository {
    core: Arc<Core>,
    refresh_mutex: tokio::sync::Mutex<()>,
    remote_loaded: AtomicBool,
    cache_hydrated: AtomicBool,
    loading: AtomicBool,
    pub catalog: StateFlow<Vec<ProfileBackgroundCatalogItem>>,
}
impl ProfileBackgroundRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            refresh_mutex: tokio::sync::Mutex::new(()),
            remote_loaded: AtomicBool::new(false),
            cache_hydrated: AtomicBool::new(false),
            loading: AtomicBool::new(false),
            catalog: StateFlow::new(Vec::new()),
        }
    }

    /// Publishes the saved catalogue at once and asks the server for the current one.
    pub fn ensure_loaded(&self) {
        self.hydrate_from_cache();
        if self.remote_loaded.load(Ordering::SeqCst) || self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.account.profile_background_repository;
            repository.refresh(false).await;
            repository.loading.store(false, Ordering::SeqCst);
        });
    }

    pub fn invalidate(&self) {
        self.cache_hydrated.store(false, Ordering::SeqCst);
        self.remote_loaded.store(false, Ordering::SeqCst);
        self.catalog.set(Vec::new());
    }

    fn hydrate_from_cache(&self) {
        if !self.cache_hydrated.swap(true, Ordering::SeqCst) {
            self.publish(&self.cached_catalog());
        }
    }

    fn publish(&self, items: &[SupabaseProfileBackgroundCatalogItem]) {
        self.catalog.set(
            items
                .iter()
                .map(|item| ProfileBackgroundCatalogItem {
                    id: item.id.clone(),
                    display_name: item.display_name.clone(),
                    asset_version: item.asset_version,
                })
                .collect(),
        );
    }

    /// Loads the catalogue (once, unless forced) and saves the wide pictures that are missing.
    pub async fn refresh(&self, force: bool) {
        let _guard = self.refresh_mutex.lock().await;
        self.hydrate_from_cache();
        if force || !self.remote_loaded.load(Ordering::SeqCst) {
            if let Err(error) = self.load_catalog().await {
                log::line("ProfileBackgroundRepository", &format!("Unable to load supporter profile backgrounds: {error}"));
            }
        }
        for item in self.cached_catalog() {
            let path = self.background_file(&item);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
                continue;
            }
            match self.core.supabase.storage_download(PROFILE_BACKGROUND_BUCKET, &item.storage_path).await {
                Ok(bytes) => {
                    if let Err(error) = save_file(&path, &bytes) {
                        log::line("ProfileBackgroundRepository", &format!("Unable to save background {}: {error}", item.id));
                    }
                }
                Err(error) => {
                    log::line("ProfileBackgroundRepository", &format!("Unable to load background {}: {error}", item.id))
                }
            }
        }
    }

    async fn load_catalog(&self) -> anyhow::Result<()> {
        let response = self.core.supabase.rpc("get_member_profile_background_catalog", serde_json::json!({})).await?;
        let items: Vec<SupabaseProfileBackgroundCatalogItem> = serde_json::from_value(response)?;
        let payload = serde_json::to_string(&StoredProfileBackgroundCatalogPayload { items })?;
        self.core.storage.store("nuvio_member_access").put_string(BACKGROUND_CATALOG_KEY, Some(&payload));
        self.publish(&self.cached_catalog());
        self.remote_loaded.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn cached_catalog(&self) -> Vec<SupabaseProfileBackgroundCatalogItem> {
        self.core
            .storage
            .store("nuvio_member_access")
            .get_string(BACKGROUND_CATALOG_KEY)
            .and_then(|payload| serde_json::from_str::<StoredProfileBackgroundCatalogPayload>(&payload).ok())
            .map(|stored| stored.items)
            .unwrap_or_default()
    }

    fn background_file(&self, item: &SupabaseProfileBackgroundCatalogItem) -> std::path::PathBuf {
        let key = safe_key(&format!("{}-v{}", item.id, item.asset_version));
        self.core.storage.cache_dir().join("member_profile_backgrounds").join(format!("{key}.png"))
    }

    /// Local file for the `/profile-background` route.
    pub fn local_background_path(&self, id: &str) -> Option<std::path::PathBuf> {
        let item = self.cached_catalog().into_iter().find(|item| item.id == id)?;
        let path = self.background_file(&item);
        std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0).then_some(path)
    }
}

fn safe_key(value: &str) -> String {
    value.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

fn save_file(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let Some(directory) = file.parent() else { return Ok(()) };
    std::fs::create_dir_all(directory)?;
    let temporary = file.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, file)
}

const ACCESS_PAYLOAD_KEY: &str = "access_payload";

pub struct MemberAssetStorage {
    core: Arc<Core>,
}
impl MemberAssetStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    fn store(&self) -> Arc<Store> { self.core.storage.store("nuvio_member_access") }
    pub fn load_access_payload(&self) -> Option<String> { self.store().get_string(ACCESS_PAYLOAD_KEY) }
    /// None is Kotlin `clearAccess`.
    pub fn save_access_payload(&self, payload: Option<&str>) { self.store().put_string(ACCESS_PAYLOAD_KEY, payload) }
    /// `file:` address of a saved avatar.
    pub fn load_profile_avatar(&self, cache_key: &str) -> Option<String> {
        let file = self.core.storage.cache_dir().join("member_profile_avatars").join(safe_key(cache_key));
        let usable = std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() > 0);
        if !usable {
            return None;
        }
        url::Url::from_file_path(&file).ok().map(|url| url.to_string())
    }
}

/// ThemeAccess.kt.
const SUPPORTER_THEMES: [(AppTheme, CosmeticEntitlement); 5] = [
    (AppTheme::GOLD, CosmeticEntitlement::GOLD_THEME),
    (AppTheme::JADE, CosmeticEntitlement::JADE_THEME),
    (AppTheme::ROSE_GOLD, CosmeticEntitlement::ROSE_GOLD_THEME),
    (AppTheme::ARCTIC_BLUE, CosmeticEntitlement::ARCTIC_BLUE_THEME),
    (AppTheme::GRAPHITE, CosmeticEntitlement::GRAPHITE_THEME),
];

pub fn available_app_themes(access: &MemberAccess) -> Vec<AppTheme> {
    let mut themes: Vec<AppTheme> = SUPPORTER_THEMES
        .iter()
        .filter(|(_, needed)| access.entitlements.includes(*needed))
        .map(|(theme, _)| *theme)
        .collect();
    themes.extend([
        AppTheme::CUSTOM, AppTheme::WHITE, AppTheme::CRIMSON, AppTheme::OCEAN, AppTheme::VIOLET, AppTheme::EMERALD,
        AppTheme::AMBER, AppTheme::ROSE,
    ]);
    themes
}

pub fn resolve_app_theme(selected: Option<AppTheme>, access: &MemberAccess) -> AppTheme {
    match selected {
        None => SUPPORTER_THEMES
            .iter()
            .find(|(_, needed)| access.entitlements.includes(*needed))
            .map(|(theme, _)| *theme)
            .unwrap_or(AppTheme::WHITE),
        Some(theme) if available_app_themes(access).contains(&theme) => theme,
        Some(_) => AppTheme::WHITE,
    }
}

pub fn resolve_custom_theme_colors(colors: &CustomThemeColors, tier: Option<MemberTier>) -> CustomThemeColors {
    if tier.is_none() { CustomThemeColors::solid(colors.second) } else { *colors }
}

/// Port of ThemeAccessTest.
#[cfg(test)]
mod theme_access_tests {
    use super::*;

    fn access(tier: Option<MemberTier>, values: &[CosmeticEntitlement]) -> MemberAccess {
        MemberAccess { tier, entitlements: CosmeticEntitlements { values: values.iter().copied().collect() } }
    }

    #[test]
    fn themes_follow_the_entitlements() {
        let none = access(None, &[]);
        let gold = access(None, &[CosmeticEntitlement::GOLD_THEME]);
        assert_eq!(resolve_app_theme(None, &gold), AppTheme::GOLD);
        assert_eq!(resolve_app_theme(None, &none), AppTheme::WHITE);
        assert_eq!(resolve_app_theme(Some(AppTheme::JADE), &none), AppTheme::WHITE);
        assert_eq!(resolve_app_theme(Some(AppTheme::CUSTOM), &none), AppTheme::CUSTOM);
        assert_eq!(available_app_themes(&none)[0], AppTheme::CUSTOM);
        assert_eq!(available_app_themes(&gold)[..3], [AppTheme::GOLD, AppTheme::CUSTOM, AppTheme::WHITE]);
        let rose = available_app_themes(&access(None, &[CosmeticEntitlement::ROSE_GOLD_THEME]));
        assert_eq!(rose[0], AppTheme::ROSE_GOLD);
        assert!(rose.contains(&AppTheme::CRIMSON) && !rose.contains(&AppTheme::GOLD));
    }

    #[test]
    fn a_saved_gradient_shows_its_main_colour_without_membership() {
        let saved = CustomThemeColors { first: 0x112233, second: 0x445566, third: 0x778899 };
        assert_eq!(resolve_custom_theme_colors(&saved, None), CustomThemeColors::solid(0x445566));
        assert_eq!(resolve_custom_theme_colors(&saved, Some(MemberTier::SUPPORTER)), saved);
        assert_eq!(resolve_custom_theme_colors(&saved, Some(MemberTier::SUPPORTER_PLUS)), saved);
    }
}

/// The rest of ThemeAccessTest.
#[cfg(test)]
mod theme_access_rest_tests {
    use super::*;

    #[test]
    fn solid_colours_stay_the_same_and_no_theme_is_listed_twice() {
        let solid = CustomThemeColors::solid(0x123456);
        for tier in [None, Some(MemberTier::SUPPORTER), Some(MemberTier::SUPPORTER_PLUS)] {
            assert_eq!(resolve_custom_theme_colors(&solid, tier), solid);
        }
        let gold = MemberAccess {
            tier: None,
            entitlements: CosmeticEntitlements { values: [CosmeticEntitlement::GOLD_THEME].into_iter().collect() },
        };
        let themes = available_app_themes(&gold);
        assert!(themes.iter().enumerate().all(|(i, theme)| !themes[..i].contains(theme)));
    }
}
