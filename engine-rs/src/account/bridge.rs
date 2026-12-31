//! Port of desktop-bridge features/AboutBridge.kt, AuthOptionsBridge.kt, ProfilesBridge.kt.
//! Registered from `super::register`. The `profiles` and `authOptions` snapshots, their observers and the
//! topic each call sends back are the runtime's (`runtime/`).

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, CallContext, MethodOptions, Params};
use crate::content::AddonRow;
use crate::core::network::server_configuration::ServerConfiguration;

use super::{
    AppLanguage, AuthState, CommunityConfig, CosmeticEntitlement, DeviceLinkAuthState, NuvioProfile,
    MembershipOverviewState, ProfileCreationResult, MAX_PROFILES,
};

fn reg<F, Fut>(app: &Arc<App>, bridge: &Bridge, method: &'static str, options: MethodOptions, handler: F)
where
    F: Fn(Arc<App>, Params) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BridgeResult> + Send + 'static,
{
    let app = app.clone();
    bridge.register(method, options, move |params: Params, _ctx: CallContext| handler(app.clone(), params));
}

pub fn register_profiles(app: &Arc<App>, bridge: &Bridge) {
    let serial = MethodOptions::SERIAL;
    reg(app, bridge, "profiles.snapshot", serial, |app, _| async move {
        app.account.member_access_repository.ensure_started();
        app.account.avatar_repository.ensure_loaded();
        app.account.profile_background_repository.ensure_loaded();
        Ok(profiles_snapshot_json(&app))
    });
    reg(app, bridge, "profiles.kids.configure", serial, |app, params| async move {
        super::kids::configure(&app, &Value::Object(params.0)).await?;
        Ok(profiles_snapshot_json(&app))
    });
    reg(app, bridge, "profiles.create", serial, |app, params| async move { create(&app, &params).await });
    reg(app, bridge, "profiles.update", serial, |app, params| async move { update(&app, &params).await });
    reg(app, bridge, "profiles.addons.snapshot", serial, |app, params| async move {
        let profile = require_profile(&app, int(&params, "id")?)?;
        app.content.addon_repository.flush_pending_pushes().await;
        let rows = app.content.addon_repository.read_profile_addon_snapshot(profile.profile_index).await?;
        let items: Vec<Value> = crate::content::with_recommended_subtitles(&rows)
            .iter()
            .map(|row| {
                let name = row.name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&row.url);
                json!({
                    "url": row.url,
                    "name": name,
                    "enabled": row.enabled,
                    "kidsConflicting": crate::content::is_kids_conflicting_addon(row),
                    "recommended": crate::content::is_managed_subtitles_url(&row.url),
                })
            })
            .collect();
        Ok(Value::Array(items))
    });
    reg(app, bridge, "profiles.delete", serial.epoch_changing(), |app, params| async move {
        let index = int(&params, "id")?;
        require_profile(&app, index)?;
        let repository = &app.account.profile_repository;
        let was_active = repository.active_profile_id() == index;
        repository.delete_profile(index).await?;
        if repository.state.with(|s| s.profiles.iter().any(|p| p.profile_index == index)) {
            return Err(BridgeError::new("PROFILE_DELETE_FAILED", "Profile could not be deleted"));
        }
        app.core.storage.clear_profile_data(index);
        if was_active {
            repository.switch_to_profile(repository.active_profile_id()).await?;
        }
        Ok(profiles_snapshot_json(&app))
    });
    reg(app, bridge, "profiles.pin.verify", serial, |app, params| async move { pin(&app, &params, "verify").await });
    reg(app, bridge, "profiles.pin.set", serial, |app, params| async move { pin(&app, &params, "set").await });
    reg(app, bridge, "profiles.pin.clear", serial, |app, params| async move { pin(&app, &params, "clear").await });
    reg(app, bridge, "profiles.pin.clearWithPassword", serial, |app, params| async move {
        pin(&app, &params, "clearWithPassword").await
    });
    reg(app, bridge, "profiles.rememberLast.set", serial, |app, params| async move {
        app.account.profile_repository.set_remember_last_profile_enabled(boolean(&params, "enabled")?);
        Ok(profiles_snapshot_json(&app))
    });
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message)
}

fn opt_str(params: &Params, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(str::to_string)
}

fn text(params: &Params, key: &str) -> Result<String, BridgeError> {
    opt_str(params, key).ok_or_else(|| invalid(format!("{key} is required")))
}

fn int(params: &Params, key: &str) -> Result<i32, BridgeError> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| invalid(format!("{key} must be an integer")))
}

fn opt_bool(params: &Params, key: &str) -> Option<bool> {
    params.get(key).and_then(Value::as_bool)
}

fn boolean(params: &Params, key: &str) -> Result<bool, BridgeError> {
    opt_bool(params, key).ok_or_else(|| invalid(format!("{key} must be a boolean")))
}

fn opt_list(params: &Params, key: &str) -> Result<Option<Vec<String>>, BridgeError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => Ok(Some(items.iter().filter_map(Value::as_str).map(str::to_string).collect())),
        Some(_) => Err(invalid(format!("{key} must be an array of strings"))),
    }
}

fn opt_profile_index(params: &Params, key: &str) -> Result<Option<i32>, BridgeError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .filter(|v| (1..=i64::from(MAX_PROFILES)).contains(v))
            .map(|v| Some(v as i32))
            .ok_or_else(|| invalid(format!("{key} must be an available profile"))),
    }
}

/// A key that is present replaces the value (null clears it); an absent one keeps it.
fn replaced(params: &Params, key: &str, current: &Option<String>) -> Option<String> {
    if params.0.contains_key(key) { opt_str(params, key) } else { current.clone() }
}

fn require_profile(app: &App, index: i32) -> Result<NuvioProfile, BridgeError> {
    app.account
        .profile_repository
        .state
        .with(|s| s.profiles.iter().find(|p| p.profile_index == index).cloned())
        .ok_or_else(|| BridgeError::new("PROFILE_NOT_FOUND", "Profile does not exist"))
}

fn valid_name(name: &str) -> Result<String, BridgeError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BridgeError::new("INVALID_PROFILE_NAME", "Profile name cannot be empty"));
    }
    if name.encode_utf16().count() > 40 {
        return Err(BridgeError::new("INVALID_PROFILE_NAME", "Profile name is too long"));
    }
    Ok(name.to_string())
}

fn require_four_digit_pin(pin: &str) -> Result<(), BridgeError> {
    if pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(BridgeError::new("INVALID_PROFILE_PIN", "Enter a four digit PIN"))
    }
}

fn validate_cosmetics(
    app: &App,
    avatar_id: Option<&str>,
    avatar_url: Option<&str>,
    background_id: Option<&str>,
    background_url: Option<&str>,
) -> Result<(), BridgeError> {
    let access = app.account.member_access_repository.access.value();
    let has_text = |v: Option<&str>| v.is_some_and(|v| !v.trim().is_empty());
    if has_text(avatar_url) && super::normalized_avatar_url(avatar_url).is_none() {
        return Err(BridgeError::new("INVALID_AVATAR_URL", "Avatar URL must be a valid HTTP or HTTPS URL"));
    }
    if let Some(id) = avatar_id {
        let avatar = app
            .account
            .avatar_repository
            .avatars
            .with(|list| list.iter().find(|a| a.id == id).cloned())
            .ok_or_else(|| BridgeError::new("AVATAR_NOT_AVAILABLE", "Selected avatar is not available"))?;
        if avatar.member_only && !access.entitlements.includes(CosmeticEntitlement::PROFILE_AVATARS) {
            return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "This avatar requires profile avatar access"));
        }
    }
    if background_id.is_some() || has_text(background_url) {
        if !access.entitlements.includes(CosmeticEntitlement::PROFILE_BACKGROUNDS) {
            return Err(BridgeError::new(
                "CAPABILITY_UNAVAILABLE",
                "Profile backgrounds require profile background access",
            ));
        }
        let listed = |id: &str| {
            app.account.profile_background_repository.catalog.with(|list| list.iter().any(|b| b.id == id))
        };
        if background_id.is_some_and(|id| !listed(id)) {
            return Err(BridgeError::new("BACKGROUND_NOT_AVAILABLE", "Selected profile background is not available"));
        }
        if has_text(background_url) && super::normalized_avatar_url(background_url).is_none() {
            return Err(BridgeError::new("INVALID_BACKGROUND_URL", "Background URL must be a valid HTTP or HTTPS URL"));
        }
    }
    Ok(())
}

async fn prepare_addon_copy(
    app: &App,
    params: &Params,
    target: Option<i32>,
    live_source: Option<i32>,
) -> Result<Option<Vec<AddonRow>>, BridgeError> {
    let Some(source) = opt_profile_index(params, "addonCopyProfileId")? else { return Ok(None) };
    require_profile(app, source)?;
    if Some(source) == target || live_source.is_some() {
        return Err(invalid("Choose a different profile and turn off Sync all add-ons to copy"));
    }
    let urls = opt_list(params, "addonCopyUrls")?.ok_or_else(|| invalid("Select the add-ons to copy"))?;
    if target.is_some() && urls.is_empty() {
        return Err(invalid("Select at least one add-on to import"));
    }
    app.content.addon_repository.flush_pending_pushes().await;
    let snapshot = app.content.addon_repository.read_profile_addon_snapshot(source).await?;
    let mut rows = crate::content::with_recommended_subtitles(&snapshot);
    let kids = opt_bool(params, "kidsEnabled") == Some(true)
        || match target {
            Some(target) => require_profile(app, target)?.kids_enabled,
            None => false,
        };
    rows = select_copied_addons(rows, &urls, kids)?;
    Ok(Some(rows))
}

/// Kotlin `ProfilesBridge.selectCopiedAddons`.
fn select_copied_addons(mut rows: Vec<AddonRow>, urls: &[String], kids: bool) -> Result<Vec<AddonRow>, BridgeError> {
    if urls.iter().any(|url| !rows.iter().any(|row| &row.url == url)) {
        return Err(invalid("Source add-ons changed. Reload the selection and try again"));
    }
    rows.sort_by_key(|row| row.sort_order);
    let mut seen = BTreeSet::new();
    rows.retain(|row| {
        urls.contains(&row.url)
            && (!kids || !crate::content::is_kids_conflicting_addon(row))
            && seen.insert(row.url.clone())
    });
    Ok(rows)
}

async fn create(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.account.profile_repository;
    let name = valid_name(&text(params, "name")?)?;
    let color = opt_str(params, "avatarColorHex").unwrap_or_else(|| "#1E88E5".into());
    let avatar_id = opt_str(params, "avatarId");
    let avatar_url = opt_str(params, "avatarUrl");
    let background_id = opt_str(params, "backgroundId");
    let background_url = opt_str(params, "backgroundUrl");
    validate_cosmetics(
        app,
        avatar_id.as_deref(),
        avatar_url.as_deref(),
        background_id.as_deref(),
        background_url.as_deref(),
    )?;
    let primary_addons = opt_bool(params, "usesPrimaryAddons").unwrap_or(false);
    let plugins = opt_bool(params, "usesPrimaryPlugins").unwrap_or(false);
    let allowlist = opt_list(params, "primaryAddonsAllowlist")?;
    let addon_source = opt_profile_index(params, "addonSyncProfileId")?;
    let copied = prepare_addon_copy(app, params, None, addon_source).await?;
    let settings_source = opt_profile_index(params, "settingsCopyProfileId")?;
    if let Some(source) = settings_source {
        require_profile(app, source)?;
    }
    repository.check_addon_link_available(None, addon_source).await?;
    let before: BTreeSet<i32> = repository
        .pull_profiles()
        .await
        .unwrap_or_else(|| repository.state.value().profiles)
        .iter()
        .map(|p| p.profile_index)
        .collect();
    let failed = |message: &str| BridgeError::new("PROFILE_CREATE_FAILED", message);
    let result = repository
        .create_profile(&name, &color, primary_addons, false, avatar_id.as_deref(), avatar_url.as_deref())
        .await;
    match result {
        ProfileCreationResult::Created => {}
        ProfileCreationResult::LimitReached => {
            return Err(failed("You already have the maximum number of profiles"));
        }
        ProfileCreationResult::SignInRequired => return Err(failed("Sign in again to create a profile")),
        ProfileCreationResult::Failed => {
            return Err(failed("Profile could not be created. Check your connection and try again"));
        }
    }
    let created = repository
        .state
        .with(|s| s.profiles.iter().find(|p| !before.contains(&p.profile_index)).cloned())
        .ok_or_else(|| failed("Profile was created, but the profile list could not be refreshed"))?;
    let index = created.profile_index;
    if plugins || allowlist.is_some() || params.get("backgroundId").is_some() || params.get("backgroundUrl").is_some() {
        let mut wanted = created.clone();
        wanted.uses_primary_plugins = plugins;
        wanted.primary_addons_allowlist = allowlist;
        wanted.profile_background_id = background_id.clone();
        wanted.profile_background_url = background_url.clone();
        repository.update_profile(&wanted).await;
        let saved = require_profile(app, index).ok().is_some_and(|p| {
            p.profile_background_id == background_id
                && p.profile_background_url == background_url
                && p.uses_primary_plugins == plugins
        });
        if !saved {
            return Err(BridgeError::new(
                "PROFILE_UPDATE_FAILED",
                "Profile was created, but some requested settings were not saved",
            ));
        }
    }
    if addon_source.is_some() {
        repository.set_addon_profile_link(index, addon_source).await?;
    }
    if let Some(rows) = copied {
        if app.content.addon_repository.save_independent_profile_addons(index, &rows).await.is_err() {
            return Err(BridgeError::new(
                "PROFILE_CREATED_ADDON_COPY_FAILED",
                format!(
                    "Profile was created, but add-ons could not be copied. Open All profiles and edit {} to retry",
                    created.name
                ),
            ));
        }
    }
    let signed_in = matches!(
        app.account.auth_repository.state.value(),
        AuthState::Authenticated { is_anonymous: false, .. }
    );
    if let Some(source) = settings_source {
        if signed_in && source != repository.active_profile_id() && source != index {
            let settings = app.account.profile_settings_sync.seed_profile_from(source, index).await;
            let layout = app.home.home_catalog_settings_sync_service.seed_profile_from(source, index).await;
            if !settings && !layout {
                return Err(BridgeError::new(
                    "PROFILE_CREATED_SETTINGS_COPY_FAILED",
                    format!(
                        "Profile was created, but settings could not be copied. Open All profiles and edit {} to adjust them",
                        created.name
                    ),
                ));
            }
        }
    }
    Ok(profiles_snapshot_json(app))
}

async fn update(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.account.profile_repository;
    let index = int(params, "id")?;
    let profile = require_profile(app, index)?;
    let addon_source = if params.0.contains_key("addonSyncProfileId") {
        opt_profile_index(params, "addonSyncProfileId")?
    } else {
        profile.addon_sync_profile_id
    };
    let copied = prepare_addon_copy(app, params, Some(index), addon_source).await?;
    if addon_source != profile.addon_sync_profile_id {
        repository.check_addon_link_available(Some(index), addon_source).await?;
    }
    let mut wanted = profile.clone();
    if let Some(name) = opt_str(params, "name") {
        wanted.name = valid_name(&name)?;
    }
    wanted.uses_primary_addons = opt_bool(params, "usesPrimaryAddons").unwrap_or(profile.uses_primary_addons);
    wanted.uses_primary_plugins = opt_bool(params, "usesPrimaryPlugins").unwrap_or(profile.uses_primary_plugins);
    // Only what changes is checked: a saved member picture must not block other edits once access ends.
    let changed = |key: &str, current: &Option<String>| {
        opt_str(params, key).filter(|v| Some(v) != current.as_ref())
    };
    validate_cosmetics(
        app,
        changed("avatarId", &profile.avatar_id).as_deref(),
        changed("avatarUrl", &profile.avatar_url).as_deref(),
        changed("backgroundId", &profile.profile_background_id).as_deref(),
        changed("backgroundUrl", &profile.profile_background_url).as_deref(),
    )?;
    if let Some(color) = opt_str(params, "avatarColorHex") {
        wanted.avatar_color_hex = color;
    }
    wanted.avatar_id = replaced(params, "avatarId", &profile.avatar_id);
    wanted.avatar_url = replaced(params, "avatarUrl", &profile.avatar_url);
    wanted.profile_background_id = replaced(params, "backgroundId", &profile.profile_background_id);
    wanted.profile_background_url = replaced(params, "backgroundUrl", &profile.profile_background_url);
    if params.0.contains_key("primaryAddonsAllowlist") {
        wanted.primary_addons_allowlist = opt_list(params, "primaryAddonsAllowlist")?;
    }
    let saved = repository.update_profile(&wanted).await;
    let stored = saved
        && require_profile(app, index).ok().is_some_and(|p| {
            p.name == wanted.name
                && p.avatar_color_hex == wanted.avatar_color_hex
                && p.avatar_id == wanted.avatar_id
                && p.avatar_url == wanted.avatar_url
                && p.profile_background_id == wanted.profile_background_id
                && p.profile_background_url == wanted.profile_background_url
                && p.uses_primary_addons == wanted.uses_primary_addons
                && p.uses_primary_plugins == wanted.uses_primary_plugins
                && p.primary_addons_allowlist == wanted.primary_addons_allowlist
        });
    if !stored {
        return Err(BridgeError::new("PROFILE_UPDATE_FAILED", "Profile changes were not saved"));
    }
    if params.0.contains_key("addonSyncProfileId") {
        repository.set_addon_profile_link(index, addon_source).await?;
    }
    if let Some(rows) = copied {
        app.content.addon_repository.import_profile_addons(index, &rows).await?;
    }
    Ok(profiles_snapshot_json(app))
}

const VERIFIED_PIN_REUSE_MS: i64 = 60_000;

/// The PIN the server has just accepted, so opening the profile does not ask it again. Used once.
pub(crate) struct VerifiedPin {
    user_id: Option<String>,
    profile_index: i32,
    pin: String,
    at_millis: i64,
}

fn current_user_id(app: &App) -> Option<String> {
    match app.account.auth_repository.state.value() {
        AuthState::Authenticated { user_id, .. } => Some(user_id),
        _ => None,
    }
}

fn consume_verified(app: &App, index: i32, pin: &str) -> bool {
    let Some(verified) = app.account.verified_pin.lock().take() else { return false };
    verified.profile_index == index
        && verified.pin == pin
        && verified.user_id == current_user_id(app)
        && (0..=VERIFIED_PIN_REUSE_MS).contains(&(crate::core::time::now_millis() - verified.at_millis))
}

/// Kotlin `ProfilesBridge.authorizeSelection`: a locked profile opens only with its PIN.
pub(crate) async fn authorize_selection(app: &App, index: i32, pin: Option<&str>) -> Result<(), BridgeError> {
    let profile = require_profile(app, index)?;
    if !profile.pin_enabled {
        return Ok(());
    }
    let pin = pin
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| BridgeError::new("PROFILE_PIN_REQUIRED", "This profile requires a PIN"))?;
    require_four_digit_pin(pin)?;
    if consume_verified(app, index, pin) {
        return Ok(());
    }
    let result = app.account.profile_repository.verify_pin(index, pin).await;
    if !result.unlocked {
        let message = result.message.unwrap_or_else(|| "The profile PIN is incorrect".to_string());
        return Err(BridgeError::new("PROFILE_PIN_REJECTED", message));
    }
    Ok(())
}

async fn pin(app: &Arc<App>, params: &Params, operation: &str) -> BridgeResult {
    let repository = &app.account.profile_repository;
    let index = int(params, "id")?;
    let profile = require_profile(app, index)?;
    if matches!(operation, "verify" | "set") {
        require_four_digit_pin(&text(params, "pin")?)?;
    }
    if matches!(operation, "set" | "clear") && profile.pin_enabled {
        let current = opt_str(params, "currentPin")
            .ok_or_else(|| BridgeError::new("PROFILE_PIN_REQUIRED", "Enter the current four digit PIN"))?;
        require_four_digit_pin(&current)?;
        let verified = repository.verify_pin(index, &current).await;
        if !verified.unlocked {
            return Err(BridgeError::new(
                "PROFILE_PIN_REJECTED",
                verified.message.unwrap_or_else(|| "The profile PIN is incorrect".into()),
            ));
        }
    }
    let current = opt_str(params, "currentPin");
    let result = match operation {
        "verify" => repository.verify_pin(index, &text(params, "pin")?).await,
        "set" => repository.set_pin(index, &text(params, "pin")?, current.as_deref()).await,
        "clear" => repository.clear_pin(index, current.as_deref()).await,
        _ => {
            let signed_in = matches!(
                app.account.auth_repository.state.value(),
                AuthState::Authenticated { is_anonymous: false, .. }
            );
            if !signed_in {
                return Err(BridgeError::new(
                    "PROFILE_PIN_PASSWORD_UNAVAILABLE",
                    "Account password verification requires a signed-in account",
                ));
            }
            let cleared = repository.clear_pin_with_password(index, &text(params, "accountPassword")?).await;
            if !cleared.unlocked {
                return Err(BridgeError::new(
                    "PROFILE_PIN_CLEAR_FAILED",
                    cleared.message.unwrap_or_else(|| "The profile PIN could not be cleared".into()),
                ));
            }
            return Ok(profiles_snapshot_json(app));
        }
    };
    if operation == "verify" {
        crate::runtime::startup_marks::mark("pin-checked");
    }
    *app.account.verified_pin.lock() = (operation == "verify" && result.unlocked).then(|| VerifiedPin {
        user_id: current_user_id(app),
        profile_index: index,
        pin: opt_str(params, "pin").unwrap_or_default(),
        at_millis: crate::core::time::now_millis(),
    });
    if operation != "verify" && !result.unlocked {
        return Err(BridgeError::new(
            "PROFILE_PIN_UPDATE_FAILED",
            result.message.unwrap_or_else(|| "The profile PIN could not be updated".into()),
        ));
    }
    Ok(json!({
        "unlocked": result.unlocked,
        "retryAfterSeconds": result.retry_after_seconds,
        "message": result.message,
        "snapshot": profiles_snapshot_json(app),
    }))
}

pub fn register_auth_options(app: &Arc<App>, bridge: &Bridge) {
    let serial = MethodOptions::SERIAL;
    reg(app, bridge, "authOptions.snapshot", serial, |app, _| async move { Ok(auth_snapshot_json(&app)) });
    reg(app, bridge, "authOptions.discoverServer", serial, |app, params| async move {
        require_custom_servers()?;
        let url = opt_str(&params, "url").ok_or_else(|| BridgeError::failed("URL required"))?;
        app.account.server_connection_controller.discover(url);
        Ok(auth_snapshot_json(&app))
    });
    reg(app, bridge, "authOptions.connectServer", serial, |app, _| async move {
        require_custom_servers()?;
        app.account.server_connection_controller.connect_discovered();
        Ok(auth_snapshot_json(&app))
    });
    reg(app, bridge, "authOptions.useOfficialServer", serial, |app, _| async move {
        require_custom_servers()?;
        app.account.server_connection_controller.use_official();
        Ok(auth_snapshot_json(&app))
    });
    reg(app, bridge, "authOptions.resetDiscovery", serial, |app, _| async move {
        app.account.server_connection_controller.reset_discovery();
        Ok(auth_snapshot_json(&app))
    });
    reg(app, bridge, "authOptions.deviceStart", serial, |app, _| async move {
        if !app.core.server_configuration.active.value().capabilities.tv_login {
            return Err(BridgeError::failed("Failed requirement."));
        }
        app.account.device_link_auth_repository.start().await;
        Ok(auth_snapshot_json(&app))
    });
    reg(app, bridge, "authOptions.deviceCancel", serial, |app, _| async move {
        app.account.device_link_auth_repository.cancel();
        Ok(auth_snapshot_json(&app))
    });
}

fn require_custom_servers() -> Result<(), BridgeError> {
    if crate::core::build::AppFeaturePolicy::CUSTOM_SERVER_CONNECTIONS_ENABLED {
        Ok(())
    } else {
        Err(BridgeError::failed("Failed requirement."))
    }
}

pub fn register_about(app: &Arc<App>, bridge: &Bridge) {
    let serial = MethodOptions::SERIAL;
    reg(app, bridge, "about.snapshot", serial, |app, _| async move { Ok(about_snapshot_json(&app)) });
    reg(app, bridge, "about.refreshCommunity", serial, |app, params| async move {
        let kind = text(&params, "kind")?;
        let repository = &app.account.supporters_contributors_repository;
        match kind.as_str() {
            "contributors" => Ok(json!({ "kind": kind, "items": repository.contributors().await? })),
            "supporters" => {
                Ok(json!({ "kind": kind, "items": repository.supporters().await?, "donationProgress": Value::Null }))
            }
            _ => Err(invalid("kind must be contributors or supporters")),
        }
    });
    reg(app, bridge, "about.refreshMembership", serial, |app, _| async move {
        app.account.membership_overview_repository.refresh();
        Ok(json!({ "accepted": true }))
    });
    reg(app, bridge, "about.setLanguage", serial, |app, params| async move {
        let code = text(&params, "language")?;
        let selected = AppLanguage::from_code(Some(&code));
        if !selected.code.eq_ignore_ascii_case(&code) {
            return Err(invalid("Unknown language"));
        }
        let code = selected.code.clone();
        app.account.theme_settings_repository.set_app_language(selected);
        Ok(json!({ "language": code }))
    });
    reg(app, bridge, "advanced.snapshot", serial, |app, _| async move { Ok(advanced_snapshot_json(&app)) });
    reg(app, bridge, "advanced.clearContinueWatchingCache", serial, |app, _| async move {
        let profile_id = app.account.profile_repository.active_profile_id();
        app.watch.continue_watching_enrichment_cache.clear_all(profile_id);
        app.watch.watch_progress_repository.clear_local_and_force_snapshot_refresh_from_server(profile_id).await;
        Ok(json!({ "cleared": true, "profileId": profile_id }))
    });
    reg(app, bridge, "advanced.setSentry", serial, |app, params| async move {
        app.account.sentry_settings_repository.set_enabled(boolean(&params, "enabled")?);
        Ok(advanced_snapshot_json(&app))
    });
    reg(app, bridge, "advanced.setDiscordPresence", serial, |app, params| async move {
        app.account.discord_rich_presence_repository.set_enabled(boolean(&params, "enabled")?);
        Ok(advanced_snapshot_json(&app))
    });
    reg(app, bridge, "advanced.setControllerSounds", serial, |app, params| async move {
        let enabled = boolean(&params, "enabled")?;
        if !app.social.controller_sound_settings.is_supported() {
            return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "Controller sounds are unavailable"));
        }
        app.social.controller_sound_settings.set_enabled(enabled);
        Ok(advanced_snapshot_json(&app))
    });
    reg(app, bridge, "advanced.setDns", serial, |app, params| async move {
        app.core
            .dns_settings
            .save(&text(&params, "provider")?, &text(&params, "customUrl")?)
            .map_err(|error| invalid(error.to_string()))?;
        Ok(advanced_snapshot_json(&app))
    });
}

/// Labels of the offered languages, in the order of the Kotlin `AppLanguage` entries.
const LANGUAGES: [(&str, &str); 31] = [
    ("device", "Device language"),
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("bg", "Bulgarian"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("pl", "Polish"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("pt", "Portuguese (Portugal)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("es", "Spanish"),
    ("ta", "Tamil"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("nb", "Norwegian"),
    ("ja", "Japanese"),
    ("vi", "Vietnamese"),
    ("zh", "Chinese"),
    ("zh-Hant", "Chinese (Traditional)"),
];

const RELEASES_URL: &str = "https://github.com/anonvibes/Nuvio-Slop/releases";

fn membership_json(state: &MembershipOverviewState) -> Value {
    let mut membership = Map::new();
    membership.insert("loading".into(), json!(state.is_loading));
    membership.insert("refreshing".into(), json!(state.is_refreshing));
    membership.insert("error".into(), json!(state.error_message));
    if let Some(overview) = &state.overview {
        let field = |key: &str| overview.extra.get(key).cloned().unwrap_or(Value::Null);
        let active = field("status") == json!("active") && overview.tier.is_some();
        membership.insert("tier".into(), json!(overview.tier));
        membership.insert("active".into(), json!(active));
        for key in [
            "status",
            "providerConnected",
            "subscriptionActive",
            "supporterSince",
            "hasActiveGrant",
            "grantKind",
            "grantTier",
        ] {
            membership.insert(key.into(), field(key));
        }
    }
    Value::Object(membership)
}

/// AboutBridge snapshot (topic "about").
fn about_snapshot_json(app: &App) -> Value {
    use crate::core::build::{AppFeaturePolicy, AppVersionPolicy};
    app.account.theme_settings_repository.ensure_loaded();
    app.account.membership_overview_repository.ensure_started();
    let languages: Vec<Value> = LANGUAGES.iter().map(|(code, label)| json!({ "code": code, "label": label })).collect();
    let donate = CommunityConfig::donations_donate_url();
    json!({
        "versionCode": AppVersionPolicy::display_version_code(),
        "basedOnVersion": AppVersionPolicy::based_on_version_name(),
        "language": app.account.theme_settings_repository.selected_app_language.value().code,
        "languages": languages,
        "membership": membership_json(&app.account.membership_overview_repository.state.value()),
        "community": {
            "supportersEnabled": AppFeaturePolicy::SUPPORTERS_CONTRIBUTORS_PAGE_ENABLED,
            "donationActionsEnabled": AppFeaturePolicy::DONATION_ACTIONS_ENABLED,
            "donationProgressEnabled": AppFeaturePolicy::DONATION_PROGRESS_ENABLED,
            "donateUrl": donate.strip_suffix('/').unwrap_or(donate),
            "membershipUrl": "https://www.patreon.com/settings/memberships",
            "donationsConfigured": !CommunityConfig::donations_base_url().is_empty(),
            "contributorsConfigured": !CommunityConfig::contributions_url().is_empty(),
        },
        "updater": {
            "currentVersion": AppVersionPolicy::display_version_name(),
            "releaseUrl": RELEASES_URL,
        },
    })
}

fn advanced_snapshot_json(app: &App) -> Value {
    app.account.sentry_settings_repository.ensure_loaded();
    app.account.discord_rich_presence_repository.ensure_loaded();
    json!({
        "sentrySupported": true,
        "sentryEnabled": app.account.sentry_settings_repository.enabled.value(),
        "discordSupported": true,
        "discordPresenceEnabled": app.account.discord_rich_presence_repository.enabled.value(),
        "continueWatchingCacheClearSupported": true,
        "controllerSoundsSupported": app.social.controller_sound_settings.is_supported(),
        "controllerSoundsEnabled": app.social.controller_sound_settings.is_enabled(),
        "dnsProvider": app.core.dns_settings.provider(),
        "dnsRestartRequired": app.core.dns_settings.restart_required(),
    })
}

/// ProfilesBridge snapshot (topic "profiles").
pub fn profiles_snapshot_json(app: &App) -> Value {
    let state = app.account.profile_repository.state.value();
    let backend = app.core.server_configuration.active.value().backend_url;
    let avatars: Vec<Value> = app.account.avatar_repository.avatars.with(|list| {
        list.iter()
            .map(|avatar| {
                json!({
                    "id": avatar.id,
                    "name": avatar.display_name,
                    "category": avatar.category,
                    "color": avatar.bg_color,
                    "url": super::avatar_image_url(avatar, &backend),
                    "memberOnly": avatar.member_only,
                })
            })
            .collect()
    });
    let mut snapshot = Map::new();
    snapshot.insert("items".into(), Value::Array(state.profiles.iter().map(profile_json).collect()));
    snapshot.insert("activeProfile".into(), json!(state.active_profile.as_ref().map(|p| p.profile_index)));
    snapshot.insert("rememberLastProfileEnabled".into(), json!(state.remember_last_profile_enabled));
    snapshot.insert("avatars".into(), Value::Array(avatars));
    let backgrounds: Vec<Value> = app.account.profile_background_repository.catalog.with(|list| {
        list.iter()
            .map(|background| {
                json!({
                    "id": background.id,
                    "name": background.display_name,
                    "url": format!("nuvio-profile-background:{}:{}", background.asset_version, background.id),
                })
            })
            .collect()
    });
    snapshot.insert("backgrounds".into(), Value::Array(backgrounds));
    Value::Object(snapshot)
}

fn profile_json(profile: &NuvioProfile) -> Value {
    json!({
        "id": profile.profile_index,
        "name": profile.name,
        "avatarColorHex": profile.avatar_color_hex,
        "avatarId": profile.avatar_id,
        "avatarUrl": profile.avatar_url,
        "backgroundId": profile.profile_background_id,
        "backgroundUrl": profile.profile_background_url,
        "kidsEnabled": profile.kids_enabled,
        "kidsMaxRating": profile.kids_max_rating,
        "kidsServiceUrl": profile.kids_service_url,
        "locked": profile.pin_enabled,
        "pinLockedUntil": profile.pin_locked_until,
        "usesPrimaryAddons": profile.uses_primary_addons,
        "usesPrimaryPlugins": profile.uses_primary_plugins,
        "addonSyncProfileId": profile.addon_sync_profile_id,
        "primaryAddonsAllowlist": profile.primary_addons_allowlist,
    })
}

/// AuthOptions/session snapshot as the Kotlin bridge builds it.
pub fn auth_snapshot_json(app: &App) -> Value {
    let state = app.account.server_connection_controller.state.value();
    let server = app.core.server_configuration.active.value();
    let device = match app.account.device_link_auth_repository.state.value() {
        DeviceLinkAuthState::Idle => json!({ "status": "idle" }),
        DeviceLinkAuthState::Starting => json!({ "status": "starting" }),
        DeviceLinkAuthState::AwaitingApproval { code, web_url, .. } => {
            json!({ "status": "waiting", "code": code, "verificationUrl": web_url, "completing": false })
        }
        DeviceLinkAuthState::Approved => json!({ "status": "waiting", "completing": true }),
        DeviceLinkAuthState::Expired => json!({ "status": "failed", "error": "Expired" }),
        DeviceLinkAuthState::Error { message } => json!({ "status": "failed", "error": message }),
    };
    json!({
        "customServersEnabled": crate::core::build::AppFeaturePolicy::CUSTOM_SERVER_CONNECTIONS_ENABLED,
        "active": server_json(&server),
        "discovered": state.discovered.as_ref().map(server_json),
        "discovering": state.discovering,
        "switching": state.switching,
        "error": state
            .failure
            .map(|failure| format!("{failure:?}"))
            .or_else(|| state.switch_failure.map(|failure| format!("{failure:?}"))),
        "device": device,
    })
}

fn server_json(server: &ServerConfiguration) -> Value {
    json!({
        "url": server.backend_url,
        "custom": server.is_custom,
        "secure": server.is_secure(),
        "emailPassword": server.capabilities.email_password_auth,
        "deviceLogin": server.capabilities.tv_login,
    })
}

/// The review found these methods unregistered, and the top bar impossible to pick again.
#[cfg(test)]
mod tests {
    use serde_json::json;

    #[tokio::test]
    async fn the_account_methods_answer_and_the_layout_can_go_back_to_the_top_bar() {
        let app = crate::testing::test_app(None);
        let bridge = &app.core.bridge;

        for method in ["profiles.snapshot", "authOptions.snapshot", "about.snapshot", "advanced.snapshot"] {
            assert!(bridge.call(method, json!({})).await.is_ok(), "{method}");
        }
        let missing = bridge.call("profiles.delete", json!({ "id": 5 })).await.unwrap_err();
        assert_eq!(missing.code, "PROFILE_NOT_FOUND");

        for layout in ["sidebar", "topbar"] {
            let answer = bridge.call("appearance.setNavigationLayout", json!({ "layout": layout })).await.unwrap();
            assert_eq!(answer["navigationLayout"], layout);
        }
    }
}

/// Kotlin `ProfileAddonCopyTest`.
#[cfg(test)]
mod addon_copy_tests {
    use super::*;

    fn row(url: &str, name: &str, enabled: bool, sort_order: i32) -> AddonRow {
        AddonRow { url: url.to_string(), name: Some(name.to_string()), enabled, sort_order }
    }
    fn rows() -> Vec<AddonRow> {
        vec![
            row("https://second/manifest.json", "Second", false, 2),
            row("https://first/manifest.json", "First", true, 0),
            row("https://omit/manifest.json", "Omit", true, 1),
        ]
    }
    fn urls(rows: &[AddonRow]) -> Vec<String> {
        rows.iter().map(|r| r.url.clone()).collect()
    }

    #[test]
    fn selection_preserves_source_order_configuration_and_enabled_state() {
        let all = rows();
        let wanted = urls(&[all[0].clone(), all[1].clone(), all[0].clone()]);
        let selected = select_copied_addons(all.clone(), &wanted, false).expect("selection");
        assert_eq!(selected, [all[1].clone(), all[0].clone()]);
    }

    #[test]
    fn empty_selection_copies_nothing_rather_than_everything() {
        assert!(select_copied_addons(rows(), &[], false).expect("selection").is_empty());
    }

    #[test]
    fn rejects_removed_or_unrecognized_addon_urls() {
        assert!(select_copied_addons(rows(), &["https://missing/manifest.json".to_string()], false).is_err());
    }

    #[test]
    fn kids_copies_reject_conflicting_catalogs_even_when_requested() {
        let mut all = rows();
        all.push(row("https://v3-cinemeta.strem.io/manifest.json", "Cinemeta", true, 0));
        all.push(row("https://aiometadata.elfhosted.com/stremio/config/manifest.json", "AIOMetadata", true, 0));
        let mut expected = rows();
        expected.sort_by_key(|r| r.sort_order);
        assert_eq!(select_copied_addons(all.clone(), &urls(&all), true).expect("selection"), expected);
    }
}
