//! Port of features/profiles/ProfileRepository.kt, ProfileStorage(.desktop).kt, ProfilePinCache*.kt,
//! ProfilePinCrypto*.kt, ProfileAddonLinks.kt, KidsProfileManagement.kt.

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::{NuvioProfile, PinVerifyResult, ProfileCreationResult, ProfileSettingsGuard, ProfileState};

pub struct ProfileRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<ProfileState>,
    pub settings_guard: ProfileSettingsGuard,
}

impl ProfileRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, state: StateFlow::new(ProfileState::default()), settings_guard: ProfileSettingsGuard::new() }
    }
    /// Kotlin `val activeProfileId: Int`.
    pub fn active_profile_id(&self) -> i32 { todo!() }
    pub async fn check_addon_link_available(&self, _target: Option<i32>, _source: Option<i32>) -> anyhow::Result<()> { todo!() }
    pub async fn set_addon_profile_link(&self, _target: i32, _source: Option<i32>) -> anyhow::Result<()> { todo!() }
    pub fn set_remember_last_profile_enabled(&self, _enabled: bool) { todo!() }
    pub fn load_cached_profiles(&self) -> bool { todo!() }
    pub fn ensure_loaded(&self, _user_id: &str) { todo!() }
    pub fn has_loaded_profiles_for(&self, _user_id: &str) -> bool { todo!() }
    pub fn clear_in_memory(&self) { todo!() }
    pub async fn pull_profiles(&self) -> Option<Vec<NuvioProfile>> { todo!() }
    pub async fn refresh_profiles(&self) { todo!() }
    pub async fn switch_to_profile(&self, _profile_index: i32) -> anyhow::Result<()> { todo!() }
    #[allow(clippy::too_many_arguments)]
    pub async fn create_profile(
        &self,
        _name: &str,
        _avatar_color_hex: &str,
        _uses_primary_addons: bool,
        _uses_primary_plugins: bool,
        _avatar_id: Option<&str>,
        _avatar_url: Option<&str>,
    ) -> ProfileCreationResult { todo!() }
    pub async fn update_profile(&self, _profile: &NuvioProfile) -> bool { todo!() }
    pub async fn delete_profile(&self, _profile_index: i32) -> anyhow::Result<()> { todo!() }
    pub async fn verify_pin(&self, _profile_index: i32, _pin: &str) -> PinVerifyResult { todo!() }
    pub async fn set_pin(&self, _profile_index: i32, _pin: &str, _current_pin: Option<&str>) -> PinVerifyResult { todo!() }
    pub async fn clear_pin(&self, _profile_index: i32, _current_pin: Option<&str>) -> PinVerifyResult { todo!() }
}

/// ProfilePinCrypto: hash a PIN the way the Kotlin desktop actual does.
pub struct ProfilePinCrypto;
impl ProfilePinCrypto {
    pub fn hash(_pin: &str, _salt: &str) -> String { todo!() }
}

/// ProfileAddonLinks.kt `addonGroupMembers`.
pub fn addon_group_members(_profiles: &[NuvioProfile], _profile_index: i32) -> Vec<i32> { todo!() }
