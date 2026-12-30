//! Port of features/membership: MemberAccess, MemberAccessRepository/RemoteDataSource, MemberAssetStorage,
//! MembershipOverview*, ProfileBackgroundRepository, ThemeAccess.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::core::{Core, StateFlow};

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
    pub fn names(&self) -> Vec<String> { todo!() }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MemberAccess { pub tier: Option<MemberTier>, pub entitlements: CosmeticEntitlements }

pub struct MemberAccessRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub access: StateFlow<MemberAccess>,
    pub verified_access: StateFlow<Option<MemberAccess>>,
}
impl MemberAccessRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, access: StateFlow::new(MemberAccess::default()), verified_access: StateFlow::new(None) }
    }
    pub fn ensure_started(&self) { todo!() }
    pub fn refresh(&self) { todo!() }
    pub fn refresh_if_stale(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
}

/// MembershipOverview.kt (shape returned to the screens is built in the bridge as JSON).
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct MembershipOverview {
    #[serde(default)] pub tier: Option<String>,
    #[serde(default)] pub entitlements: Vec<String>,
    #[serde(flatten)] pub extra: serde_json::Map<String, serde_json::Value>,
}

pub struct MembershipOverviewRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub overview: StateFlow<Option<MembershipOverview>>,
}
impl MembershipOverviewRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, overview: StateFlow::new(None) } }
    pub async fn refresh(&self) -> anyhow::Result<()> { todo!() }
    pub fn clear_local_state(&self) { todo!() }
}

pub struct ProfileBackgroundRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl ProfileBackgroundRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn refresh(&self, _force: bool) { todo!() }
    /// Local file for the `/profile-background` route.
    pub fn local_background_path(&self, _id: &str) -> Option<std::path::PathBuf> { todo!() }
}

pub struct MemberAssetStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl MemberAssetStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_access_payload(&self) -> Option<String> { todo!() }
    pub fn save_access_payload(&self, _payload: Option<&str>) { todo!() }
    pub fn load_profile_avatar(&self, _cache_key: &str) -> Option<String> { todo!() }
}

/// ThemeAccess.kt.
pub fn available_app_themes(_access: &MemberAccess) -> Vec<crate::social::AppTheme> { todo!() }
pub fn resolve_app_theme(_selected: Option<crate::social::AppTheme>, _access: &MemberAccess) -> crate::social::AppTheme { todo!() }
pub fn resolve_custom_theme_colors(_colors: &crate::social::CustomThemeColors, _tier: Option<MemberTier>) -> crate::social::CustomThemeColors { todo!() }
