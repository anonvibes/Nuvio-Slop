//! Port of features/profiles/ProfileRepository.kt, ProfileStorage(.desktop).kt, ProfilePinCache*.kt,
//! ProfilePinCrypto*.kt, ProfileAddonLinks.kt, KidsProfileManagement.kt.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::core::log::line;
use crate::core::{Core, StateFlow};

use super::{
    AuthState, NuvioProfile, PinVerifyResult, ProfileCreationResult, ProfilePushPayload, ProfileSettingsGuard,
    ProfileState, MAX_PROFILES,
};

const PIN_FORMAT_MESSAGE: &str = "Enter a four digit PIN.";
const PIN_OFFLINE_MESSAGE: &str =
    "This PIN can't be verified offline on this device yet. Connect once and unlock it online first.";

fn default_index() -> i32 { 1 }

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredProfilePayload {
    #[serde(default)] user_id: String,
    #[serde(default = "default_index")] active_profile_index: i32,
    #[serde(default)] has_ever_selected_profile: bool,
    #[serde(default)] remember_last_profile_enabled: bool,
    #[serde(default)] profiles: Vec<NuvioProfile>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedProfilePinPayload {
    salt: String,
    digest: String,
    #[serde(default)] profile_updated_at: String,
}

struct Inner {
    active_profile_index: i32,
    loaded_cache_for_user_id: Option<String>,
}

pub struct ProfileRepository {
    core: Arc<Core>,
    pub state: StateFlow<ProfileState>,
    pub settings_guard: ProfileSettingsGuard,
    inner: parking_lot::Mutex<Inner>,
    switch_mutex: tokio::sync::Mutex<()>,
    write_mutex: tokio::sync::Mutex<()>,
}

impl ProfileRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(ProfileState::default()),
            settings_guard: ProfileSettingsGuard::new(),
            inner: parking_lot::Mutex::new(Inner { active_profile_index: 1, loaded_cache_for_user_id: None }),
            switch_mutex: Default::default(),
            write_mutex: Default::default(),
        }
    }

    /// Kotlin `val activeProfileId: Int`.
    pub fn active_profile_id(&self) -> i32 {
        self.inner.lock().active_profile_index
    }

    fn set_active_index(&self, index: i32) {
        self.inner.lock().active_profile_index = index;
    }

    fn auth_state(&self) -> AuthState {
        self.core.app().account.auth_repository.state.value()
    }

    pub async fn check_addon_link_available(&self, target: Option<i32>, source: Option<i32>) -> anyhow::Result<()> {
        validate_addon_profile_link(&self.state.value().profiles, target, source)?;
        if source.is_some() && !self.auth_state().is_anonymous() {
            // Fail before creating a profile if its server has not installed the migration.
            self.core.supabase.rpc("sync_profile_addon_links_available", json!({})).await?;
        }
        Ok(())
    }

    pub async fn set_addon_profile_link(&self, target: i32, source: Option<i32>) -> anyhow::Result<()> {
        let profiles = self.state.value().profiles;
        validate_addon_profile_link(&profiles, Some(target), source)?;
        let Some(existing) = profiles.iter().find(|p| p.profile_index == target) else {
            anyhow::bail!("Profile no longer exists");
        };
        if existing.addon_sync_profile_id == source {
            return Ok(());
        }
        let app = self.core.app();
        app.content.addon_repository.flush_pending_pushes().await;
        let mut rows = None;
        if self.auth_state().is_anonymous() {
            if let Some(source) = source {
                rows = Some(app.content.addon_repository.read_profile_addon_snapshot(source).await?);
            }
        } else {
            let mut params = Map::new();
            params.insert("p_profile_id".into(), json!(target));
            params.insert("p_source_profile_id".into(), json!(source));
            super::put_sync_origin_client_id(&app, &mut params);
            let result = self.core.supabase.rpc("sync_set_profile_addon_link", Value::Object(params)).await?;
            if source.is_some() {
                rows = Some(serde_json::from_value(result)?);
            }
        }
        self.change_profiles(|p| {
            if p.profile_index == target {
                p.addon_sync_profile_id = source;
                p.uses_primary_addons = false;
                p.primary_addons_allowlist = None;
            }
        });
        if let Some(rows) = rows {
            let members = addon_group_members(&self.state.value().profiles, target);
            app.content.addon_repository.apply_profile_addon_snapshot(&members, &rows);
        }
        Ok(())
    }

    /// Edits every profile in place, re-points the active one and saves.
    fn change_profiles(&self, change: impl Fn(&mut NuvioProfile)) {
        let active = self.active_profile_id();
        self.state.update(|state| {
            let mut next = state.clone();
            next.profiles.iter_mut().for_each(&change);
            next.active_profile = next.profiles.iter().find(|p| p.profile_index == active).cloned();
            next
        });
        self.persist();
    }

    pub fn set_remember_last_profile_enabled(&self, enabled: bool) {
        if self.state.with(|s| s.remember_last_profile_enabled) == enabled {
            return;
        }
        self.state.update(|s| ProfileState { remember_last_profile_enabled: enabled, ..s.clone() });
        self.persist();
    }

    pub fn load_cached_profiles(&self) -> bool {
        let Some(stored) = self.decode_stored_payload() else { return false };
        self.inner.lock().loaded_cache_for_user_id = Some(stored.user_id.clone());
        self.apply_stored_payload(stored);
        self.core.app().account.theme_settings_repository.on_profile_changed();
        self.state.with(|s| !s.profiles.is_empty())
    }

    pub fn ensure_loaded(&self, user_id: &str) {
        if self.has_loaded_profiles_for(user_id) {
            return;
        }
        let stored = self.decode_stored_payload();
        self.inner.lock().loaded_cache_for_user_id = Some(user_id.to_string());
        match stored {
            Some(stored) if stored.user_id == user_id => self.apply_stored_payload(stored),
            _ => {
                self.state.set(ProfileState::default());
                self.set_active_index(1);
            }
        }
    }

    pub fn has_loaded_profiles_for(&self, user_id: &str) -> bool {
        let same = self.inner.lock().loaded_cache_for_user_id.as_deref() == Some(user_id);
        same && self.state.with(|s| s.is_loaded)
    }

    pub fn clear_in_memory(&self) {
        {
            let mut inner = self.inner.lock();
            inner.loaded_cache_for_user_id = None;
            inner.active_profile_index = 1;
        }
        self.state.set(ProfileState::default());
    }

    fn mark_loaded(&self) {
        self.state.update(|s| ProfileState { is_loaded: true, ..s.clone() });
    }

    /// Returns None when the profile list could not be read.
    pub async fn pull_profiles(&self) -> Option<Vec<NuvioProfile>> {
        let auth_state = self.auth_state();
        // Without a renewed login the request would go out signed out and could replace the saved profiles.
        if auth_state.is_anonymous() || matches!(auth_state, AuthState::Authenticated { session_pending: true, .. }) {
            self.mark_loaded();
            return Some(self.state.value().profiles);
        }
        let result: anyhow::Result<Vec<NuvioProfile>> =
            match self.core.supabase.rpc("sync_pull_profiles", json!({})).await {
                Ok(value) => serde_json::from_value(value).map_err(anyhow::Error::from),
                Err(error) => Err(error.into()),
            };
        if self.auth_state() != auth_state {
            return None;
        }
        match result {
            Ok(mut profiles) => {
                profiles.sort_by_key(|p| p.profile_index);
                self.apply_profile_list(profiles.clone());
                self.persist();
                Some(profiles)
            }
            Err(error) => {
                if self.core.app().account.auth_repository.sign_out_if_session_invalid(&error, "Profile pull").await {
                    return None;
                }
                line("ProfileRepository", &format!("Failed to pull profiles: {error}"));
                self.mark_loaded();
                None
            }
        }
    }

    pub async fn refresh_profiles(&self) {
        self.pull_profiles().await;
    }

    /// Stores a fresh list, keeping the active profile (or the first one).
    fn apply_profile_list(&self, profiles: Vec<NuvioProfile>) {
        let index = self.active_profile_id();
        let active = profiles.iter().find(|p| p.profile_index == index).or_else(|| profiles.first()).cloned();
        if let Some(active) = &active {
            self.set_active_index(active.profile_index);
        }
        self.state.update(|s| ProfileState { profiles, is_loaded: true, active_profile: active, ..s.clone() });
    }

    /// The server replaces the whole list on push, so writes start from a fresh read.
    async fn read_profiles_for_write(&self, auth_state: &AuthState) -> Option<Vec<NuvioProfile>> {
        let profiles = match auth_state {
            AuthState::Authenticated { session_pending: true, .. } => return None,
            AuthState::Authenticated { is_anonymous: true, .. } => Some(self.state.value().profiles),
            _ => self.pull_profiles().await,
        };
        profiles.filter(|_| self.auth_state() == *auth_state)
    }

    pub async fn switch_to_profile(&self, profile_index: i32) -> anyhow::Result<()> {
        let _guard = self.switch_mutex.lock().await;
        self.select_profile(profile_index);
        Ok(())
    }

    fn select_profile(&self, profile_index: i32) {
        let app: Arc<App> = self.core.app();
        // Held for the whole switch, so a sync never reads a half-switched set of settings.
        self.settings_guard.switching(|| self.select_profile_locked(&app, profile_index));
    }

    fn select_profile_locked(&self, app: &Arc<App>, profile_index: i32) {
        self.set_active_index(profile_index);
        app.home.custom_poster_url_repository.on_profile_changed();
        let selected = self.state.with(|s| s.profiles.iter().find(|p| p.profile_index == profile_index).cloned());
        self.state.update(|s| ProfileState {
            has_ever_selected_profile: selected.is_some() || s.has_ever_selected_profile,
            active_profile: selected,
            ..s.clone()
        });
        self.persist();
        app.watch.watched_repository.on_profile_changed(profile_index);
        app.tracking.tracking_settings_repository.on_profile_changed();
        crate::tracking::tracking_provider_bootstrap::ensure_tracking_providers_registered(app);
        app.tracking.tracking_provider_registry.on_profile_changed();
        app.library.library_repository.on_profile_changed(profile_index);
        app.library.library_display_settings_repository.on_profile_changed();
        app.watch.watch_progress_repository.on_profile_changed(profile_index);
        app.content.addon_repository.on_profile_changed(profile_index);
        app.streams.plugin_repository.on_profile_changed(profile_index);
        app.account.theme_settings_repository.on_profile_changed();
        app.social.poster_card_style_repository.on_profile_changed();
        app.social.card_depth_style_repository.on_profile_changed();
        app.debrid.debrid_settings_repository.on_profile_changed();
        app.player_settings.player_settings_repository.on_profile_changed();
        app.streams.stream_badge_settings_repository.on_profile_changed();
        app.debrid.p2p_settings_repository.on_profile_changed();
        app.home.home_catalog_settings_repository.on_profile_changed();
        // The catalog cache is kept so Home can render at once after switching.
        app.home.home_repository.clear(true);
        app.content.meta_screen_settings_repository.on_profile_changed();
        app.content.episode_shuffle_repository.on_profile_changed();
        app.watch.continue_watching_preferences_repository.on_profile_changed();
        app.watch.continue_watching_enrichment_cache.on_profile_changed();
        app.social.episode_release_notifications_repository.on_profile_changed();
        app.metadata.tmdb_settings_repository.on_profile_changed();
        app.metadata.mdb_list_settings_repository.on_profile_changed();
        app.home.search_history_repository.on_profile_changed();
        app.home.search_repository.reset();
        app.home.collection_repository.on_profile_changed();
        app.home.collection_mobile_settings_repository.on_profile_changed();
        app.library.downloads_repository.on_profile_changed();
        app.library.download_filter_settings_repository.on_profile_changed();
        app.social.data_saver_settings_repository.on_profile_changed();
        app.social.data_saver_playback_repository.on_profile_changed();
        app.servers.server_repository.on_profile_changed();
        app.account.profile_settings_sync.on_profile_changed();
    }

    async fn push_profiles(&self, payloads: Vec<ProfilePushPayload>) -> bool {
        if self.auth_state().is_anonymous() {
            self.apply_payloads_locally(payloads);
            return true;
        }
        let app = self.core.app();
        let mut params = Map::new();
        params.insert("p_client_max_profiles".into(), json!(MAX_PROFILES));
        params.insert("p_profiles".into(), json!(payloads));
        super::put_sync_origin_client_id(&app, &mut params);
        if let Err(error) = self.core.supabase.rpc("sync_push_profiles", Value::Object(params)).await {
            let error = anyhow::Error::from(error);
            if !app.account.auth_repository.sign_out_if_session_invalid(&error, "Profile push").await {
                line("ProfileRepository", &format!("Failed to push profiles: {error}"));
            }
            return false;
        }
        self.pull_profiles().await;
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_profile(
        &self,
        name: &str,
        avatar_color_hex: &str,
        uses_primary_addons: bool,
        uses_primary_plugins: bool,
        avatar_id: Option<&str>,
        avatar_url: Option<&str>,
    ) -> ProfileCreationResult {
        let _guard = self.write_mutex.lock().await;
        let auth_state = self.auth_state();
        if !matches!(auth_state, AuthState::Authenticated { .. }) {
            return ProfileCreationResult::SignInRequired;
        }
        let failed = || {
            if self.auth_state() != auth_state {
                ProfileCreationResult::SignInRequired
            } else {
                ProfileCreationResult::Failed
            }
        };
        let Some(existing) = self.read_profiles_for_write(&auth_state).await else { return failed() };
        let occupied: BTreeSet<i32> = existing.iter().map(|p| p.profile_index).collect();
        let Some(next_index) = (1..=MAX_PROFILES).find(|i| !occupied.contains(i)) else {
            return ProfileCreationResult::LimitReached;
        };
        let mut payloads: Vec<ProfilePushPayload> = existing.iter().map(to_push_payload).collect();
        payloads.push(ProfilePushPayload {
            profile_index: next_index,
            name: name.to_string(),
            avatar_color_hex: avatar_color_hex.to_string(),
            uses_primary_addons,
            uses_primary_plugins,
            primary_addons_allowlist: None,
            avatar_id: avatar_id.map(str::to_string),
            avatar_url: avatar_url.map(str::to_string),
            profile_background_id: None,
            profile_background_url: None,
        });
        if !self.push_profiles(payloads).await {
            return failed();
        }
        // Seed before the profile is first selected, or its defaults become the first uploaded settings.
        if !self.auth_state().is_anonymous()
            && self.state.with(|s| s.profiles.iter().any(|p| p.profile_index == next_index))
        {
            let app = self.core.app();
            app.account.profile_settings_sync.seed_profile_from_current(next_index).await;
            app.home.home_catalog_settings_sync_service.seed_profile_from_current(next_index).await;
        }
        ProfileCreationResult::Created
    }

    pub async fn update_profile(&self, profile: &NuvioProfile) -> bool {
        let _guard = self.write_mutex.lock().await;
        let auth_state = self.auth_state();
        if !matches!(auth_state, AuthState::Authenticated { .. }) {
            return false;
        }
        let Some(existing) = self.read_profiles_for_write(&auth_state).await else { return false };
        if !existing.iter().any(|p| p.profile_index == profile.profile_index) {
            return false;
        }
        let payloads = existing
            .iter()
            .map(|p| to_push_payload(if p.profile_index == profile.profile_index { profile } else { p }))
            .collect();
        self.push_profiles(payloads).await
    }

    pub async fn delete_profile(&self, profile_index: i32) -> anyhow::Result<()> {
        let app = self.core.app();
        if self.auth_state().is_anonymous() {
            app.content.addon_repository.clear_local_data_for_deleted_profile(profile_index);
            let mut remaining = self.state.value().profiles;
            remaining.retain(|p| p.profile_index != profile_index);
            for p in &mut remaining {
                if p.addon_sync_profile_id == Some(profile_index) {
                    p.addon_sync_profile_id = None;
                }
            }
            self.remove_pin_payload(profile_index);
            app.servers.server_repository.remove_profile(profile_index);
            let index = self.active_profile_id();
            let deleted_active =
                self.state.with(|s| s.active_profile.as_ref().is_some_and(|p| p.profile_index == profile_index));
            let active = if deleted_active {
                remaining.first().cloned()
            } else {
                remaining.iter().find(|p| p.profile_index == index).cloned()
            };
            if let Some(active) = &active {
                self.set_active_index(active.profile_index);
            }
            self.state.update(|s| ProfileState { profiles: remaining, active_profile: active, ..s.clone() });
            self.persist();
            return Ok(());
        }
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_index));
        super::put_sync_origin_client_id(&app, &mut params);
        match self.core.supabase.rpc("sync_delete_profile_data", Value::Object(params)).await {
            Ok(_) => {
                app.content.addon_repository.clear_local_data_for_deleted_profile(profile_index);
                app.servers.server_repository.remove_profile(profile_index);
                self.pull_profiles().await;
            }
            Err(error) => {
                let error = anyhow::Error::from(error);
                if !app.account.auth_repository.sign_out_if_session_invalid(&error, "Profile delete").await {
                    line("ProfileRepository", &format!("Failed to delete profile {profile_index}: {error}"));
                }
            }
        }
        Ok(())
    }

    pub async fn verify_pin(&self, profile_index: i32, pin: &str) -> PinVerifyResult {
        if !is_pin(pin) {
            return refused(PIN_FORMAT_MESSAGE);
        }
        if !matches!(self.auth_state(), AuthState::Authenticated { .. }) {
            return self.verify_pin_locally(profile_index, pin);
        }
        let params = json!({ "p_profile_id": profile_index, "p_pin": pin });
        let answer = self.core.supabase.rpc("verify_profile_pin", params).await.ok().and_then(|value| {
            // decodeSingle: the server answers with a one-row list.
            let row = match value {
                Value::Array(mut rows) if rows.len() == 1 => rows.pop()?,
                other => other,
            };
            serde_json::from_value::<PinVerifyResult>(row).ok()
        });
        match answer {
            Some(result) => {
                if result.unlocked {
                    self.pull_profiles().await;
                    self.remember_verified_pin(profile_index, pin);
                }
                result
            }
            None => {
                line("ProfileRepository", "Failed to verify pin");
                self.verify_pin_locally(profile_index, pin)
            }
        }
    }

    pub async fn set_pin(&self, profile_index: i32, pin: &str, current_pin: Option<&str>) -> PinVerifyResult {
        if !is_pin(pin) {
            return refused(PIN_FORMAT_MESSAGE);
        }
        if !matches!(self.auth_state(), AuthState::Authenticated { .. }) {
            return refused("Connect to the internet to set a PIN.");
        }
        let mut params = json!({ "p_profile_id": profile_index, "p_pin": pin });
        if let Some(current) = current_pin {
            params["p_current_pin"] = json!(current);
        }
        if let Err(error) = self.core.supabase.rpc("set_profile_pin", params).await {
            line("ProfileRepository", &format!("Failed to set pin: {error}"));
            return refused("Couldn't set PIN. Try again.");
        }
        self.update_pin_state(profile_index, true);
        self.pull_profiles().await;
        self.remember_verified_pin(profile_index, pin);
        PinVerifyResult { unlocked: true, ..Default::default() }
    }

    pub async fn clear_pin(&self, profile_index: i32, current_pin: Option<&str>) -> PinVerifyResult {
        if !matches!(self.auth_state(), AuthState::Authenticated { .. }) {
            return refused("Connect to the internet to remove the PIN lock.");
        }
        let mut params = json!({ "p_profile_id": profile_index });
        if let Some(current) = current_pin {
            params["p_current_pin"] = json!(current);
        }
        if let Err(error) = self.core.supabase.rpc("clear_profile_pin", params).await {
            line("ProfileRepository", &format!("Failed to clear pin: {error}"));
            return refused("Couldn't remove PIN lock. Try again.");
        }
        self.pin_cleared(profile_index).await
    }

    pub async fn clear_pin_with_password(&self, profile_index: i32, account_password: &str) -> PinVerifyResult {
        if self.auth_state().is_anonymous() || account_password.trim().is_empty() {
            return refused("Enter your signed-in account password.");
        }
        let params = json!({ "p_account_password": account_password, "p_profile_id": profile_index });
        if let Err(error) = self.core.supabase.rpc("clear_profile_pin_with_account_password", params).await {
            line("ProfileRepository", &format!("Failed to clear pin with password: {error}"));
            return refused("Could not remove the PIN. Check your account password and connection.");
        }
        self.pin_cleared(profile_index).await
    }

    async fn pin_cleared(&self, profile_index: i32) -> PinVerifyResult {
        self.update_pin_state(profile_index, false);
        self.pull_profiles().await;
        self.remove_pin_payload(profile_index);
        PinVerifyResult { unlocked: true, ..Default::default() }
    }

    fn update_pin_state(&self, profile_index: i32, enabled: bool) {
        self.change_profiles(|p| {
            if p.profile_index == profile_index {
                p.pin_enabled = enabled;
                p.pin_locked_until = None;
                p.updated_at = String::new();
            }
        });
    }

    fn apply_payloads_locally(&self, payloads: Vec<ProfilePushPayload>) {
        let AuthState::Authenticated { user_id, .. } = self.auth_state() else { return };
        let old = self.state.value().profiles;
        let mut profiles: Vec<NuvioProfile> = payloads
            .into_iter()
            .map(|p| NuvioProfile {
                user_id: user_id.clone(),
                addon_sync_profile_id: old
                    .iter()
                    .find(|o| o.profile_index == p.profile_index)
                    .and_then(|o| o.addon_sync_profile_id),
                profile_index: p.profile_index,
                name: p.name,
                avatar_color_hex: p.avatar_color_hex,
                avatar_id: p.avatar_id,
                avatar_url: p.avatar_url,
                profile_background_id: p.profile_background_id,
                profile_background_url: p.profile_background_url,
                uses_primary_addons: p.uses_primary_addons,
                uses_primary_plugins: p.uses_primary_plugins,
                ..NuvioProfile::default()
            })
            .collect();
        profiles.sort_by_key(|p| p.profile_index);
        self.apply_profile_list(profiles.clone());
        self.sync_pin_cache(&profiles);
        self.persist();
    }

    fn decode_stored_payload(&self) -> Option<StoredProfilePayload> {
        let payload = self.core.storage.store("nuvio_profiles").get_string("profiles")?;
        serde_json::from_str(payload.trim()).ok()
    }

    fn apply_stored_payload(&self, stored: StoredProfilePayload) {
        let mut profiles = stored.profiles;
        profiles.sort_by_key(|p| p.profile_index);
        let active = profiles
            .iter()
            .find(|p| p.profile_index == stored.active_profile_index)
            .or_else(|| profiles.first())
            .cloned();
        self.set_active_index(active.as_ref().map_or(stored.active_profile_index, |p| p.profile_index));
        self.state.set(ProfileState {
            profiles: profiles.clone(),
            active_profile: active,
            is_loaded: !profiles.is_empty(),
            has_ever_selected_profile: stored.has_ever_selected_profile,
            remember_last_profile_enabled: stored.remember_last_profile_enabled,
        });
        self.sync_pin_cache(&profiles);
    }

    fn pin_store_key(profile_index: i32) -> String {
        format!("profile_pin_{profile_index}")
    }

    fn load_pin_payload(&self, profile_index: i32) -> Option<String> {
        self.core.storage.store("nuvio_profile_pin_cache").get_string(&Self::pin_store_key(profile_index))
    }

    fn remove_pin_payload(&self, profile_index: i32) {
        self.core.storage.store("nuvio_profile_pin_cache").remove(&Self::pin_store_key(profile_index));
    }

    fn remember_verified_pin(&self, profile_index: i32, pin: &str) {
        let updated_at = self
            .state
            .with(|s| s.profiles.iter().find(|p| p.profile_index == profile_index).map(|p| p.updated_at.clone()))
            .unwrap_or_default();
        let salt = format!("{:x}{:x}", rand::random::<u64>(), rand::random::<u64>());
        let payload = CachedProfilePinPayload {
            digest: pin_digest(profile_index, &salt, pin),
            salt,
            profile_updated_at: updated_at,
        };
        if let Ok(text) = serde_json::to_string(&payload) {
            self.core
                .storage
                .store("nuvio_profile_pin_cache")
                .put_string(&Self::pin_store_key(profile_index), Some(&text));
        }
    }

    fn verify_pin_locally(&self, profile_index: i32, pin: &str) -> PinVerifyResult {
        let Some(profile) = self.state.with(|s| s.profiles.iter().find(|p| p.profile_index == profile_index).cloned())
        else {
            return refused("Profile not found");
        };
        if !profile.pin_enabled {
            return PinVerifyResult { unlocked: true, ..Default::default() };
        }
        let cached = self
            .load_pin_payload(profile_index)
            .and_then(|text| serde_json::from_str::<CachedProfilePinPayload>(text.trim()).ok());
        let Some(cached) = cached else { return refused(PIN_OFFLINE_MESSAGE) };
        if pin_is_stale(&cached, &profile) {
            self.remove_pin_payload(profile_index);
            return refused("This profile PIN changed. Connect once to refresh the lock on this device.");
        }
        if pin_digest(profile_index, &cached.salt, pin) == cached.digest {
            PinVerifyResult { unlocked: true, ..Default::default() }
        } else {
            refused("Incorrect PIN")
        }
    }

    fn sync_pin_cache(&self, profiles: &[NuvioProfile]) {
        for index in 1..=MAX_PROFILES {
            let Some(profile) = profiles.iter().find(|p| p.profile_index == index && p.pin_enabled) else {
                self.remove_pin_payload(index);
                continue;
            };
            let raw = self.load_pin_payload(index).unwrap_or_default();
            if raw.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<CachedProfilePinPayload>(raw.trim()) {
                Ok(cached) if !pin_is_stale(&cached, profile) => {}
                _ => self.remove_pin_payload(index),
            }
        }
    }

    fn persist(&self) {
        let AuthState::Authenticated { user_id, .. } = self.auth_state() else { return };
        let state = self.state.value();
        let payload = StoredProfilePayload {
            user_id,
            active_profile_index: self.active_profile_id(),
            has_ever_selected_profile: state.has_ever_selected_profile,
            remember_last_profile_enabled: state.remember_last_profile_enabled,
            profiles: state.profiles,
        };
        if let Ok(text) = serde_json::to_string(&payload) {
            self.core.storage.store("nuvio_profiles").put_string("profiles", Some(&text));
        }
    }
}

fn refused(message: &str) -> PinVerifyResult {
    PinVerifyResult { message: Some(message.to_string()), ..Default::default() }
}

fn is_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

fn pin_is_stale(cached: &CachedProfilePinPayload, profile: &NuvioProfile) -> bool {
    !cached.profile_updated_at.trim().is_empty()
        && !profile.updated_at.trim().is_empty()
        && cached.profile_updated_at != profile.updated_at
}

fn pin_digest(profile_index: i32, salt: &str, pin: &str) -> String {
    ProfilePinCrypto::hash(pin, &format!("profile:{profile_index}:{salt}"))
}

fn to_push_payload(p: &NuvioProfile) -> ProfilePushPayload {
    ProfilePushPayload {
        profile_index: p.profile_index,
        name: p.name.clone(),
        avatar_color_hex: p.avatar_color_hex.clone(),
        uses_primary_addons: p.uses_primary_addons,
        uses_primary_plugins: p.uses_primary_plugins,
        primary_addons_allowlist: p.primary_addons_allowlist.clone(),
        avatar_id: p.avatar_id.clone(),
        avatar_url: p.avatar_url.clone(),
        profile_background_id: p.profile_background_id.clone(),
        profile_background_url: p.profile_background_url.clone(),
    }
}

/// ProfilePinCrypto: hash a PIN the way the Kotlin desktop actual does.
pub struct ProfilePinCrypto;
impl ProfilePinCrypto {
    /// SHA-256 hex of "salt:pin"; the repository's salt part is "profile:<index>:<salt>".
    pub fn hash(pin: &str, salt: &str) -> String {
        hex::encode(Sha256::digest(format!("{salt}:{pin}").as_bytes()))
    }
}

/// ProfileAddonLinks.kt `addonGroupRoot`. Kotlin fails on a cycle; here the walk stops there.
fn addon_group_root(profiles: &[NuvioProfile], profile_index: i32) -> i32 {
    let mut current = profile_index;
    let mut visited = BTreeSet::new();
    while visited.insert(current) {
        let source = profiles.iter().find(|p| p.profile_index == current).and_then(|p| p.addon_sync_profile_id);
        let Some(source) = source else { return current };
        if !profiles.iter().any(|p| p.profile_index == source) {
            return current;
        }
        current = source;
    }
    current
}

/// ProfileAddonLinks.kt `addonGroupMembers`.
pub fn addon_group_members(profiles: &[NuvioProfile], profile_index: i32) -> Vec<i32> {
    let root = addon_group_root(profiles, profile_index);
    let members: Vec<i32> = profiles
        .iter()
        .filter(|p| addon_group_root(profiles, p.profile_index) == root)
        .map(|p| p.profile_index)
        .collect();
    if members.is_empty() { vec![profile_index] } else { members }
}

fn validate_addon_profile_link(
    profiles: &[NuvioProfile],
    target: Option<i32>,
    source: Option<i32>,
) -> anyhow::Result<()> {
    let Some(source) = source else { return Ok(()) };
    anyhow::ensure!(
        profiles.iter().any(|p| p.profile_index == source),
        "Select an available profile to sync add-ons with"
    );
    let mut current = Some(source);
    let mut visited = BTreeSet::new();
    while let Some(index) = current {
        if !visited.insert(index) {
            break;
        }
        anyhow::ensure!(
            Some(index) != target,
            "A profile cannot sync add-ons with itself or one of its linked profiles"
        );
        current = profiles.iter().find(|p| p.profile_index == index).and_then(|p| p.addon_sync_profile_id);
    }
    Ok(())
}

/// Port of ProfileAddonLinksTest.
#[cfg(test)]
mod addon_link_tests {
    use super::*;

    fn profile(index: i32, source: Option<i32>) -> NuvioProfile {
        let mut profile: NuvioProfile = serde_json::from_value(serde_json::json!({ "profile_index": index })).unwrap();
        assert_eq!(profile.addon_sync_profile_id, None);
        profile.addon_sync_profile_id = source;
        profile
    }

    fn profiles() -> Vec<NuvioProfile> {
        vec![profile(1, None), profile(2, Some(1)), profile(3, Some(2)), profile(4, None)]
    }

    #[test]
    fn a_linked_group_is_reached_from_either_side() {
        let all = profiles();
        assert_eq!(addon_group_members(&all, 1), [1, 2, 3]);
        assert_eq!(addon_group_members(&all, 3), [1, 2, 3]);
        assert_eq!(addon_group_members(&all, 4), [4]);
        let mut unlinked = profiles();
        unlinked[1].addon_sync_profile_id = None;
        assert_eq!(addon_group_members(&unlinked, 1), [1]);
        assert_eq!(addon_group_members(&unlinked, 2), [2, 3]);
        assert_eq!(addon_group_members(&all[1..], 2), [2, 3]);
    }

    #[test]
    fn self_links_missing_sources_and_cycles_are_refused() {
        let all = profiles();
        for (target, source) in [(Some(2), 2), (Some(1), 3), (Some(2), 3), (None, 6)] {
            assert!(validate_addon_profile_link(&all, target, Some(source)).is_err(), "{target:?} {source}");
        }
        assert!(validate_addon_profile_link(&all, None, Some(3)).is_ok());
        assert!(validate_addon_profile_link(&all, Some(4), Some(2)).is_ok());
    }
}
