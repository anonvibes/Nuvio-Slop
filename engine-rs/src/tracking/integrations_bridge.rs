//! Port of desktop-bridge features/IntegrationsBridge.kt: settings and account authorization for
//! TMDB, MDBList, debrid, Simkl and the tracking sources, plus the observers that publish them.
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::core::StateFlow;
use crate::debrid::{DebridDeviceAuthorization, DebridProvider, DebridProviderApis, DebridProviderAuthMethod, DebridProviderCapability, DebridProviders, DebridStreamPreferences};
use crate::library::LibrarySourceMode;

use super::simkl::*;
use super::tracking_provider::TrackingProviderId;
use super::tracking_reads::TrackingRefreshIntent;
use super::tracking_settings::MoreLikeThisSourcePreference;
use super::tracking_sources::*;

const MDB_PROVIDER_IDS: [&str; 8] = ["imdb", "tmdb", "tomatoes", "metacritic", "trakt", "letterboxd", "audience", "mal"];

const TOPICS: [(&str, &str); 5] = [("tmdb", "tmdb"), ("mdblist", "mdblist"), ("debrid", "debrid"), ("simkl", "simkl"), ("trackingSettings", "tracking")];

/// Clears ephemeral authorization material without disconnecting saved provider accounts.
pub fn reset(app: &App) {
    app.debrid.debrid_device_auth_flow.reset();
    let tracker = &app.metadata.mdb_list_tracker;
    if tracker.auth.state.with(|s| s.session.is_some()) {
        tracker.account.cancel(None);
    }
    // Simkl's disconnect also clears a pending PIN flow; a connected account is preserved.
    if app.tracking.simkl_auth_repository.snapshot().mode == SimklConnectionMode::AwaitingApproval {
        app.tracking.simkl_auth_repository.on_disconnect_requested();
    }
}

pub fn snapshot(app: &App) -> Value {
    json!({
        "tmdb": tmdb_snapshot(app),
        "mdblist": mdb_snapshot(app),
        "debrid": debrid_snapshot(app),
        "simkl": simkl_snapshot(app),
        "tracking": tracking_snapshot(app),
    })
}

pub fn tmdb_snapshot(app: &App) -> Value {
    let repository = &app.metadata.tmdb_settings_repository;
    let settings = repository.snapshot();
    json!({
        "enabled": settings.enabled,
        "hasApiKey": settings.has_api_key(),
        "proxyAccess": repository.has_proxy_access(),
        "language": settings.language,
        "useTrailers": settings.use_trailers, "useArtwork": settings.use_artwork,
        "useBasicInfo": settings.use_basic_info, "useDetails": settings.use_details,
        "useCredits": settings.use_credits, "useProductions": settings.use_productions,
        "useNetworks": settings.use_networks, "useEpisodes": settings.use_episodes,
        "useSeasonPosters": settings.use_season_posters, "useMoreLikeThis": settings.use_more_like_this,
        "useCollections": settings.use_collections,
    })
}

/// Callers await `mdb_list_tracker.ensure_loaded()` first.
pub fn mdb_snapshot(app: &App) -> Value {
    let repository = &app.metadata.mdb_list_settings_repository;
    repository.ensure_loaded();
    let settings = repository.snapshot();
    let tracker = &app.metadata.mdb_list_tracker;
    let auth = tracker.auth.state.value();
    let status = Some(tracker.account.status.value()).filter(|s| s.scope == Some(auth.scope));
    let sync = Some(tracker.sync.state.value()).filter(|s| s.scope == Some(auth.scope));
    let error = auth
        .error
        .map(|e| json!(e))
        .or_else(|| status.as_ref().and_then(|s| s.auth_error).map(|e| json!(e)))
        .or_else(|| status.as_ref().and_then(|s| s.error.as_ref()).map(|e| json!(e)))
        .or_else(|| sync.as_ref().and_then(|s| s.error.as_ref()).map(|e| json!(e)));
    let mode = if auth.is_authenticated {
        "connected"
    } else if auth.session.is_some() {
        "awaiting_approval"
    } else {
        "disconnected"
    };
    let synced = sync.as_ref().and_then(|s| s.snapshot.clone());
    let list_options: Vec<Value> = synced
        .as_ref()
        .and_then(|s| s.library.as_ref())
        .map(|library| library.list_options())
        .unwrap_or_default()
        .into_iter()
        .map(|option| json!({ "key": option.key, "name": option.name, "visible": option.visible }))
        .collect();
    let last_synced = synced.as_ref().and_then(|s| s.checked_at_epoch_ms);
    json!({
        "listOptions": list_options,
        "enabled": settings.enabled, "hasApiKey": settings.has_api_key(),
        "hasAccount": auth.is_authenticated, "hasCredentials": settings.has_credentials(), "isActive": settings.is_active(),
        "useImdb": settings.use_imdb, "useTmdb": settings.use_tmdb, "useTomatoes": settings.use_tomatoes,
        "useMetacritic": settings.use_metacritic, "useTrakt": settings.use_trakt, "useLetterboxd": settings.use_letterboxd,
        "useAudience": settings.use_audience, "useMal": settings.use_mal,
        "showOnHero": settings.show_on_hero,
        "account": {
            "connected": auth.is_authenticated,
            "username": auth.user.as_ref().map(|u| u.username.clone()),
            "mode": mode,
            "userCode": auth.session.as_ref().map(|s| s.user_code.clone()),
            "verificationUrl": auth.session.as_ref().map(|s| s.verification_uri.clone()),
            "credentialsConfigured": tracker.auth.has_required_credentials(),
            "isBusy": status.as_ref().is_some_and(|s| s.is_busy),
            "error": error,
            "revokeFailed": status.as_ref().is_some_and(|s| s.revoke_failed),
            "isSyncing": sync.as_ref().is_some_and(|s| s.is_loading),
            "lastSyncedAtEpochMs": last_synced,
        },
    })
}

pub fn debrid_snapshot(app: &App) -> Value {
    let settings = app.debrid.debrid_settings_repository.snapshot();
    let providers: Vec<Value> = DebridProviders::visible()
        .into_iter()
        .map(|provider| {
            let configured = !settings.api_key_for(Some(&provider.id)).trim().is_empty();
            json!({
                "id": provider.id, "displayName": provider.display_name, "shortName": provider.short_name,
                "authMethod": provider.auth_method, "hasApiKey": configured, "configured": configured,
                "supportsCloudLibrary": provider.capabilities.contains(&DebridProviderCapability::CloudLibrary),
            })
        })
        .collect();
    json!({
        "enabled": settings.enabled, "cloudLibraryEnabled": settings.cloud_library_enabled,
        "hasAnyApiKey": settings.has_any_api_key(), "hasResolverProvider": settings.has_resolver_provider(),
        "canResolvePlayableLinks": settings.can_resolve_playable_links(), "hasCloudLibraryProvider": settings.has_cloud_library_provider(),
        "preferredResolverProviderId": settings.preferred_resolver_provider_id,
        "instantPlaybackPreparationLimit": settings.instant_playback_preparation_limit,
        "streamNameTemplate": settings.stream_name_template, "streamDescriptionTemplate": settings.stream_description_template,
        "providers": providers,
        "streamPreferences": settings.stream_preferences,
        "limits": {
            "instantPlaybackMin": 0, "instantPlaybackMax": 5,
            "streamMaxResultsMin": 0, "streamMaxResultsMax": 100,
        },
    })
}

pub fn simkl_snapshot(app: &App) -> Value {
    let state = app.tracking.simkl_auth_repository.snapshot();
    app.tracking.simkl_sync_repository.ensure_loaded();
    let sync = app.tracking.simkl_sync_repository.state.value();
    let mode = match state.mode {
        SimklConnectionMode::Disconnected => "disconnected",
        SimklConnectionMode::AwaitingApproval => "awaiting_approval",
        SimklConnectionMode::Connected => "connected",
    };
    json!({
        "mode": mode, "connected": state.mode == SimklConnectionMode::Connected,
        "credentialsConfigured": state.credentials_configured, "isLoading": state.is_loading, "usesPinFlow": state.uses_pin_flow,
        "username": state.username, "accountId": state.account_id.map(|id| id.to_string()),
        "pendingPinUserCode": state.pending_pin_user_code, "pendingPinVerificationUrl": state.pending_pin_verification_url,
        "error": state.error,
        "isSyncing": sync.is_loading,
        "syncErrorMessage": sync.error_message,
    })
}

struct Connected {
    simkl: bool,
    mdblist: bool,
}
impl Connected {
    fn read(app: &App) -> Self {
        Self {
            simkl: app.tracking.simkl_auth_repository.is_authenticated.value(),
            mdblist: app.metadata.mdb_list_tracker.is_authenticated.value(),
        }
    }
    fn is(&self, id: TrackingProviderId) -> bool {
        match id {
            TrackingProviderId::Simkl => self.simkl,
            TrackingProviderId::Mdblist => self.mdblist,
        }
    }
}

pub fn tracking_snapshot(app: &App) -> Value {
    app.tracking.tracking_settings_repository.ensure_loaded();
    let state = app.tracking.tracking_settings_repository.ui_state.value();
    app.tracking.simkl_auth_repository.ensure_loaded();
    let connected = Connected::read(app);
    let effective_library = effective_library_source_mode(state.library_source_mode, |id| connected.is(id));
    let effective_progress = effective_watch_progress_source(state.watch_progress_source, |id| connected.is(id));
    // Kotlin `effectiveTrackingRecommendationsSource`.
    let effective_more_like_this = match state.more_like_this_source {
        MoreLikeThisSourcePreference::Simkl if !connected.simkl => MoreLikeThisSourcePreference::Tmdb,
        other => other,
    };
    let transition = app.watch.watch_progress_source_coordinator.ui_state.value();
    json!({
        "librarySourceMode": state.library_source_mode, "effectiveLibrarySourceMode": effective_library,
        "watchProgressSource": state.watch_progress_source.name(), "effectiveWatchProgressSource": effective_progress.name(),
        "moreLikeThisSource": state.more_like_this_source.name(), "effectiveMoreLikeThisSource": effective_more_like_this.name(),
        "simklAnimeIdPreference": state.simkl_anime_id_preference.name(),
        // A saved ratings source whose account is disconnected falls back to Off.
        "ratingSource": state.rating_source.map_or("OFF", |p| p.name()),
        "effectiveRatingSource": state.rating_source.filter(|p| connected.is(*p)).map_or("OFF", |p| p.name()),
        "simklConnected": connected.simkl, "mdblistConnected": connected.mdblist,
        "isRefreshingProgress": transition.is_refreshing,
        "lastProgressRefreshSucceeded": transition.last_refresh_succeeded,
    })
}

// ---- parameters ----

fn argument(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message)
}

fn invalid(key: &str) -> BridgeError {
    argument(format!("Invalid value for {key}"))
}

fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn as_bool(value: &Value) -> Option<bool> {
    match content(value)?.to_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Unlike `Params::str`, a blank value is accepted.
fn text(params: &Params, key: &str) -> Result<String, BridgeError> {
    params.0.get(key).and_then(content).ok_or_else(|| argument(format!("{key} is required")))
}

fn boolean(params: &Params, key: &str) -> Result<bool, BridgeError> {
    params.0.get(key).and_then(as_bool).ok_or_else(|| argument(format!("{key} must be a boolean")))
}

fn value_of(params: &Params) -> Result<Value, BridgeError> {
    params.0.get("value").cloned().ok_or_else(|| argument("value is required"))
}

fn string_of(value: &Value, key: &str) -> Result<String, BridgeError> {
    content(value).ok_or_else(|| argument(format!("{key} must be a string")))
}

fn bool_of(value: &Value, key: &str) -> Result<bool, BridgeError> {
    as_bool(value).ok_or_else(|| argument(format!("{key} must be a boolean")))
}

fn int_of(value: &Value, key: &str) -> Result<i32, BridgeError> {
    content(value).and_then(|v| v.parse().ok()).ok_or_else(|| argument(format!("{key} must be an integer")))
}

fn enum_value<T: Copy>(value: &str, type_name: &str, entries: &[(&str, T)]) -> Result<T, BridgeError> {
    entries
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, entry)| *entry)
        .ok_or_else(|| argument(format!("Unknown {type_name}: {value}")))
}

// ---- TMDB ----

fn set_tmdb(app: &App, params: &Params) -> BridgeResult {
    let key = text(params, "key")?;
    let value = value_of(params)?;
    let repository = &app.metadata.tmdb_settings_repository;
    match key.as_str() {
        "enabled" => repository.set_enabled(bool_of(&value, &key)?),
        "apiKey" => {
            let api_key = string_of(&value, &key)?;
            if api_key.encode_utf16().count() > 512 {
                return Err(invalid(&key));
            }
            repository.set_api_key(&api_key);
        }
        "language" => {
            let language = string_of(&value, &key)?.trim().to_string();
            if language.len() > 35 || !language.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(invalid(&key));
            }
            repository.set_language(&language);
        }
        "useTrailers" => repository.set_use_trailers(bool_of(&value, &key)?),
        "useArtwork" => repository.set_use_artwork(bool_of(&value, &key)?),
        "useBasicInfo" => repository.set_use_basic_info(bool_of(&value, &key)?),
        "useDetails" => repository.set_use_details(bool_of(&value, &key)?),
        "useCredits" => repository.set_use_credits(bool_of(&value, &key)?),
        "useProductions" => repository.set_use_productions(bool_of(&value, &key)?),
        "useNetworks" => repository.set_use_networks(bool_of(&value, &key)?),
        "useEpisodes" => repository.set_use_episodes(bool_of(&value, &key)?),
        "useSeasonPosters" => repository.set_use_season_posters(bool_of(&value, &key)?),
        "useMoreLikeThis" => repository.set_use_more_like_this(bool_of(&value, &key)?),
        "useCollections" => repository.set_use_collections(bool_of(&value, &key)?),
        _ => return Err(BridgeError::new("UNKNOWN_SETTING", format!("Unknown TMDB setting: {key}"))),
    }
    Ok(tmdb_snapshot(app))
}

// ---- MDBList ----

fn set_mdb(app: &App, params: &Params) -> BridgeResult {
    let key = text(params, "key")?;
    let value = value_of(params)?;
    let repository = &app.metadata.mdb_list_settings_repository;
    match key.as_str() {
        "enabled" => repository.set_enabled(bool_of(&value, &key)?),
        "showOnHero" => repository.set_show_on_hero(bool_of(&value, &key)?),
        "apiKey" => {
            let api_key = string_of(&value, &key)?;
            if api_key.encode_utf16().count() > 2_048 {
                return Err(invalid(&key));
            }
            repository.set_api_key(&api_key);
        }
        _ => return Err(BridgeError::new("UNKNOWN_SETTING", format!("Unknown MDBList setting: {key}"))),
    }
    Ok(mdb_snapshot(app))
}

async fn mdblist(app: &App, method: &str, params: &Params) -> BridgeResult {
    let tracker = &app.metadata.mdb_list_tracker;
    tracker.ensure_loaded();
    match method {
        "mdblist.set" => set_mdb(app, params),
        "mdblist.setListVisible" => {
            tracker.library.set_list_visible(&text(params, "key")?, boolean(params, "visible")?).await?;
            Ok(mdb_snapshot(app))
        }
        "mdblist.setProviderEnabled" => {
            let provider_id = text(params, "providerId")?;
            if !MDB_PROVIDER_IDS.contains(&provider_id.as_str()) {
                return Err(invalid("providerId"));
            }
            app.metadata.mdb_list_settings_repository.set_provider_enabled(&provider_id, boolean(params, "enabled")?);
            Ok(mdb_snapshot(app))
        }
        "mdblist.connect" => {
            app.metadata.mdb_list_settings_repository.ensure_loaded();
            let verification_url = tracker.account.connect(None).await;
            let state = tracker.auth.state.value();
            if verification_url.as_deref().is_none_or(|u| u.trim().is_empty()) && !state.is_authenticated && state.session.is_none() {
                let code = tracker
                    .account
                    .status
                    .value()
                    .auth_error
                    .and_then(|e| json!(e).as_str().map(str::to_string))
                    .unwrap_or_else(|| "MDBLIST_AUTH_FAILED".to_string());
                return Err(BridgeError::new(&code, "MDBList device authorization could not be started"));
            }
            Ok(json!({ "snapshot": mdb_snapshot(app), "verificationUrl": verification_url }))
        }
        "mdblist.resume" => {
            let url = tracker.account.resume_polling(None);
            Ok(json!({ "verificationUrl": url, "snapshot": mdb_snapshot(app) }))
        }
        "mdblist.cancel" => {
            tracker.account.cancel(None);
            Ok(mdb_snapshot(app))
        }
        "mdblist.disconnect" => {
            tracker.account.disconnect(None).await;
            let revoke_failed = tracker.account.status.value().revoke_failed;
            Ok(json!({ "snapshot": mdb_snapshot(app), "revokeFailed": revoke_failed }))
        }
        "mdblist.sync" => {
            if !tracker.is_authenticated.value() {
                return Err(BridgeError::new("ACCOUNT_REQUIRED", "Connect MDBList before syncing your library"));
            }
            let scope = tracker.auth.state.value().scope;
            let success = app
                .watch
                .watch_progress_source_coordinator
                .refresh_provider_and_active_source(scope.profile_id, TrackingProviderId::Mdblist, || async move {
                    let failed = |error: anyhow::Error| crate::core::log::line("Integrations", &format!("MDBList sync failed: {error}"));
                    if let Err(error) = tracker.store.check_scope(scope) {
                        failed(error);
                        return false;
                    }
                    if let Err(error) = tracker.sync.refresh(TrackingRefreshIntent::UserInitiated).await {
                        failed(error);
                        return false;
                    }
                    tracker.sync.state.with(|s| s.scope == Some(scope) && s.has_loaded() && s.error.is_none())
                })
                .await;
            Ok(json!({ "success": success, "mdblist": mdb_snapshot(app) }))
        }
        _ => Ok(mdb_snapshot(app)),
    }
}

// ---- debrid ----

fn visible_debrid_provider(value: &str) -> Result<DebridProvider, BridgeError> {
    DebridProviders::by_id(Some(value))
        .filter(|p| p.visible_in_ui)
        .ok_or_else(|| argument("Unknown or unavailable debrid provider"))
}

/// Kotlin decodes with `ignoreUnknownKeys = false`: every key sent must be one the settings have.
fn has_only_known_keys(sent: &Value, known: &Value) -> bool {
    match (sent, known) {
        (Value::Object(sent), Value::Object(known)) => {
            sent.iter().all(|(k, v)| known.get(k).is_some_and(|known| has_only_known_keys(v, known)))
        }
        _ => true,
    }
}

fn set_debrid(app: &App, params: &Params) -> BridgeResult {
    let key = text(params, "key")?;
    let value = value_of(params)?;
    let repository = &app.debrid.debrid_settings_repository;
    let required = |message: &str| BridgeError::new("DEBRID_PROVIDER_REQUIRED", message);
    match key.as_str() {
        "enabled" => {
            let enabled = bool_of(&value, &key)?;
            repository.set_enabled(enabled);
            if repository.snapshot().enabled != enabled {
                return Err(required("Configure a resolver provider before enabling debrid playback"));
            }
        }
        "cloudLibraryEnabled" => {
            let enabled = bool_of(&value, &key)?;
            repository.set_cloud_library_enabled(enabled);
            if repository.snapshot().cloud_library_enabled != enabled {
                return Err(required("Configure a cloud-library provider before enabling this setting"));
            }
        }
        "providerApiKey" => {
            let provider_id = text(params, "providerId")?;
            visible_debrid_provider(&provider_id)?;
            let api_key = string_of(&value, &key)?;
            if api_key.encode_utf16().count() > 4_096 {
                return Err(invalid(&key));
            }
            app.debrid.debrid_device_auth_flow.cancel(&provider_id);
            repository.set_provider_api_key(&provider_id, &api_key);
        }
        "preferredResolverProviderId" => {
            let provider_id = string_of(&value, &key)?;
            visible_debrid_provider(&provider_id)?;
            repository.set_preferred_resolver_provider_id(&provider_id);
            if repository.snapshot().preferred_resolver_provider_id != provider_id {
                return Err(invalid(&key));
            }
        }
        "instantPlaybackPreparationLimit" => {
            let limit = int_of(&value, &key)?;
            if !(0..=5).contains(&limit) {
                return Err(invalid(&key));
            }
            repository.set_instant_playback_preparation_limit(limit);
        }
        "streamPreferences" => {
            let preferences: DebridStreamPreferences = serde_json::from_value(value.clone()).map_err(|_| invalid(&key))?;
            if !has_only_known_keys(&value, &json!(preferences)) {
                return Err(invalid(&key));
            }
            repository.set_stream_preferences(preferences);
        }
        "streamNameTemplate" => repository.set_stream_name_template(&string_of(&value, &key)?),
        "streamDescriptionTemplate" => repository.set_stream_description_template(&string_of(&value, &key)?),
        "resetStreamTemplates" => {
            if bool_of(&value, &key)? {
                repository.reset_stream_templates();
            }
        }
        _ => return Err(BridgeError::new("UNKNOWN_SETTING", format!("Unknown debrid setting: {key}"))),
    }
    Ok(debrid_snapshot(app))
}

fn safe_debrid_authorization(auth: &DebridDeviceAuthorization, next_poll_at: Option<i64>) -> Value {
    json!({
        "providerId": auth.provider_id, "userCode": auth.user_code,
        "verificationUrl": auth.verification_url, "friendlyVerificationUrl": auth.friendly_verification_url,
        "intervalSeconds": auth.interval_seconds, "expiresAt": auth.expires_at,
        "nextPollAtEpochMs": next_poll_at,
    })
}

async fn debrid_call(app: &App, method: &str, params: &Params) -> BridgeResult {
    let provider = visible_debrid_provider(&text(params, "providerId")?)?;
    let flow = &app.debrid.debrid_device_auth_flow;
    match method {
        "debrid.device.start" => {
            if provider.auth_method != DebridProviderAuthMethod::DeviceCode {
                return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "This provider uses an API key"));
            }
            if !app.debrid.debrid_settings_repository.snapshot().api_key_for(Some(&provider.id)).trim().is_empty() {
                return Err(BridgeError::new("ALREADY_CONNECTED", "Disconnect this provider before starting device authorization"));
            }
            let restart = params.0.get("restart").and_then(as_bool) == Some(true);
            let authorization = flow.start(&provider.id, restart).await?;
            Ok(safe_debrid_authorization(&authorization, flow.next_poll(&provider.id)))
        }
        "debrid.device.poll" => {
            let status = flow.poll(&provider.id).await?;
            Ok(json!({ "status": status, "providerId": provider.id, "nextPollAtEpochMs": flow.next_poll(&provider.id) }))
        }
        _ => {
            let api_key = text(params, "apiKey")?.trim().to_string();
            if api_key.is_empty() || api_key.encode_utf16().count() > 4_096 {
                return Err(invalid("apiKey"));
            }
            if DebridProviderApis::api_for(Some(&provider.id)).is_none() {
                return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "This provider is unavailable"));
            }
            let valid = app.debrid.debrid_provider_apis.validate_api_key(&provider.id, &api_key).await;
            Ok(json!({ "providerId": provider.id, "valid": valid }))
        }
    }
}

// ---- Simkl ----

async fn simkl_call(app: &App, method: &str) -> BridgeResult {
    let auth = &app.tracking.simkl_auth_repository;
    match method {
        "simkl.connect" => {
            auth.ensure_loaded();
            if auth.is_authenticated.value() {
                return Err(BridgeError::new("ALREADY_CONNECTED", "Simkl is already connected"));
            }
            let url = auth.on_connect_requested();
            let state = simkl_snapshot(app);
            if url.is_none() && state["connected"] != true && state["isLoading"] != true {
                let message = serde_json::to_value(auth.snapshot().error)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "Simkl authorization could not be started".to_string());
                return Err(BridgeError::new("SIMKL_AUTH_START_FAILED", message));
            }
            Ok(json!({ "snapshot": state, "authorizationUrl": url }))
        }
        "simkl.resume" => {
            auth.ensure_loaded();
            let url = auth.pending_authorization_url().or_else(|| auth.on_connect_requested());
            Ok(json!({ "authorizationUrl": url, "snapshot": simkl_snapshot(app) }))
        }
        "simkl.cancel" => {
            auth.on_cancel_authorization();
            Ok(simkl_snapshot(app))
        }
        "simkl.disconnect" => {
            auth.on_disconnect_requested();
            Ok(simkl_snapshot(app))
        }
        "simkl.sync" => {
            auth.ensure_loaded();
            if !auth.is_authenticated.value() {
                return Err(BridgeError::new("ACCOUNT_REQUIRED", "Connect Simkl before syncing your library"));
            }
            app.tracking.simkl_sync_repository.ensure_loaded();
            let success = app
                .watch
                .watch_progress_source_coordinator
                .refresh_provider_and_active_source(
                    app.account.profile_repository.active_profile_id(),
                    TrackingProviderId::Simkl,
                    || app.tracking.simkl_sync_repository.refresh(TrackingRefreshIntent::UserInitiated),
                )
                .await;
            Ok(json!({ "success": success, "simkl": simkl_snapshot(app) }))
        }
        _ => Ok(simkl_snapshot(app)),
    }
}

// ---- tracking settings ----

async fn set_tracking(app: &App, params: &Params) -> BridgeResult {
    let settings = &app.tracking.tracking_settings_repository;
    settings.ensure_loaded();
    let key = text(params, "key")?;
    let value = value_of(params)?;
    let connected = Connected {
        simkl: app.tracking.simkl_auth_repository.snapshot().mode == SimklConnectionMode::Connected,
        mdblist: app.metadata.mdb_list_tracker.is_authenticated.value(),
    };
    let account_required = |message: &str| BridgeError::new("ACCOUNT_REQUIRED", message);
    let require_provider = |provider: Option<TrackingProviderId>| match provider {
        Some(TrackingProviderId::Simkl) if !connected.simkl => {
            Err(account_required("Connect Simkl before selecting it as a data source"))
        }
        Some(TrackingProviderId::Mdblist) if !connected.mdblist => {
            Err(account_required("Connect an MDBList account before selecting it as a data source"))
        }
        _ => Ok(()),
    };
    match key.as_str() {
        "librarySourceMode" => {
            let source = enum_value(
                &string_of(&value, &key)?,
                "LibrarySourceMode",
                &[("LOCAL", LibrarySourceMode::Local), ("SIMKL", LibrarySourceMode::Simkl), ("MDBLIST", LibrarySourceMode::Mdblist)],
            )?;
            require_provider(library_source_mode_provider_id(source))?;
            settings.set_library_source_mode(source);
        }
        "watchProgressSource" => {
            let source = enum_value(
                &string_of(&value, &key)?,
                "WatchProgressSource",
                &[WatchProgressSource::Simkl, WatchProgressSource::NuvioSync, WatchProgressSource::Mdblist].map(|s| (s.name(), s)),
            )?;
            require_provider(source.provider_id())?;
            app.watch
                .watch_progress_source_coordinator
                .select_source(app.account.profile_repository.active_profile_id(), source)
                .await;
        }
        "moreLikeThisSource" => {
            let source = enum_value(
                &string_of(&value, &key)?,
                "MoreLikeThisSourcePreference",
                &[MoreLikeThisSourcePreference::Tmdb, MoreLikeThisSourcePreference::Simkl].map(|s| (s.name(), s)),
            )?;
            if source == MoreLikeThisSourcePreference::Simkl && !connected.simkl {
                return Err(account_required("Connect Simkl before choosing it as a recommendation source"));
            }
            settings.set_more_like_this_source(source);
        }
        "ratingSource" => {
            let raw = string_of(&value, &key)?;
            let source = if raw == "OFF" {
                None
            } else {
                Some(enum_value(&raw, "TrackingProviderId", &TrackingProviderId::ENTRIES.map(|p| (p.name(), p)))?)
            };
            match source {
                Some(TrackingProviderId::Simkl) if !connected.simkl => {
                    return Err(account_required("Connect Simkl before choosing it as the ratings source"));
                }
                Some(TrackingProviderId::Mdblist) if !connected.mdblist => {
                    return Err(account_required("Connect an MDBList account before choosing it as the ratings source"));
                }
                _ => {}
            }
            app.tracking.tracking_ratings.set_source(source);
        }
        "simklAnimeIdPreference" => {
            if !connected.simkl {
                return Err(account_required("Connect Simkl before changing anime ID preference"));
            }
            let entries = [SimklAnimeIdPreference::Imdb, SimklAnimeIdPreference::Mal, SimklAnimeIdPreference::Kitsu, SimklAnimeIdPreference::Tvdb]
                .map(|p| (p.name(), p));
            settings.set_simkl_anime_id_preference(enum_value(&string_of(&value, &key)?, "SimklAnimeIdPreference", &entries)?);
        }
        _ => return Err(BridgeError::new("UNKNOWN_SETTING", format!("Unknown tracking setting: {key}"))),
    }
    Ok(tracking_snapshot(app))
}

// ---- registration ----

async fn dispatch(app: Arc<App>, method: &'static str, params: Params) -> BridgeResult {
    let app = app.as_ref();
    match method {
        "integrations.snapshot" => {
            app.metadata.mdb_list_tracker.ensure_loaded();
            Ok(snapshot(app))
        }
        "tmdb.snapshot" => Ok(tmdb_snapshot(app)),
        "tmdb.set" => set_tmdb(app, &params),
        "debrid.snapshot" => Ok(debrid_snapshot(app)),
        "debrid.set" => set_debrid(app, &params),
        "debrid.device.start" | "debrid.device.poll" | "debrid.validateKey" => debrid_call(app, method, &params).await,
        "trackingSettings.snapshot" => {
            app.metadata.mdb_list_tracker.ensure_loaded();
            Ok(tracking_snapshot(app))
        }
        "trackingSettings.set" => set_tracking(app, &params).await,
        "trackingSettings.refreshProgress" => {
            app.watch
                .watch_progress_source_coordinator
                .refresh_active_source(app.account.profile_repository.active_profile_id(), true)
                .await;
            Ok(tracking_snapshot(app))
        }
        m if m.starts_with("mdblist.") => mdblist(app, m, &params).await,
        m => simkl_call(app, m).await,
    }
}

const METHODS: [&str; 26] = [
    "integrations.snapshot", "tmdb.snapshot", "tmdb.set", "mdblist.snapshot", "mdblist.set", "mdblist.setListVisible",
    "mdblist.setProviderEnabled", "mdblist.connect", "mdblist.cancel", "mdblist.disconnect", "mdblist.resume", "mdblist.sync",
    "debrid.snapshot", "debrid.set", "debrid.device.start", "debrid.device.poll", "debrid.validateKey", "simkl.snapshot",
    "simkl.connect", "simkl.disconnect", "simkl.resume", "simkl.cancel", "simkl.sync", "trackingSettings.snapshot",
    "trackingSettings.set", "trackingSettings.refreshProgress",
];

async fn emit_integrations(app: &App, bridge: &Bridge) {
    app.metadata.mdb_list_tracker.ensure_loaded();
    let whole = snapshot(app);
    let parts: Map<String, Value> = whole.as_object().cloned().unwrap_or_default();
    bridge.emit("integrations", whole);
    for (topic, key) in TOPICS {
        if let Some(part) = parts.get(key) {
            bridge.emit(topic, part.clone());
        }
    }
}

fn observe<T: Clone + Send + Sync + 'static>(flow: &StateFlow<T>, app: &Arc<App>, bridge: &Bridge) {
    let app = app.clone();
    let bridge = bridge.clone();
    flow.collect(move |_| {
        let app = app.clone();
        let bridge = bridge.clone();
        async move { emit_integrations(&app, &bridge).await }
    });
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in METHODS {
        let app = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params, _context| dispatch(app.clone(), method, params));
    }

    for topic in ["integrations", "tmdb", "mdblist", "debrid", "simkl", "trackingSettings"] {
        let app = app.clone();
        bridge.register_snapshot(topic, move || {
            let app = app.clone();
            async move {
                app.metadata.mdb_list_tracker.ensure_loaded();
                Some(match topic {
                    "tmdb" => tmdb_snapshot(&app),
                    "mdblist" => mdb_snapshot(&app),
                    "debrid" => debrid_snapshot(&app),
                    "simkl" => simkl_snapshot(&app),
                    "trackingSettings" => tracking_snapshot(&app),
                    _ => snapshot(&app),
                })
            }
        });
    }

    observe(&app.metadata.tmdb_settings_repository.ui_state, app, bridge);
    observe(&app.metadata.mdb_list_settings_repository.ui_state, app, bridge);
    observe(&app.metadata.mdb_list_tracker.auth.state, app, bridge);
    observe(&app.metadata.mdb_list_tracker.account.status, app, bridge);
    observe(&app.debrid.debrid_settings_repository.ui_state, app, bridge);
    observe(&app.tracking.simkl_auth_repository.ui_state, app, bridge);
    observe(&app.tracking.tracking_settings_repository.ui_state, app, bridge);
    observe(&app.tracking.simkl_sync_repository.state, app, bridge);
    observe(&app.metadata.mdb_list_tracker.sync.state, app, bridge);
    observe(&app.watch.watch_progress_source_coordinator.ui_state, app, bridge);
}

/// Port of TrackingSettingsPresentationTest.
#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[tokio::test]
    async fn tmdb_recommendations_are_shown_as_saved() {
        let app = crate::testing::test_app(None);
        let snapshot = tracking_snapshot(&app);
        assert_eq!(snapshot["effectiveMoreLikeThisSource"], MoreLikeThisSourcePreference::Tmdb.name());
    }
}
