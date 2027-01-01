//! Port of `DesktopBridgeRuntime.kt`. The HTTP/WebSocket server, token check, epoch gate and rpc mutex
//! live in the foundation (`crate::bridge`); this file keeps the runtime's own state, startup order,
//! observers and the dispatch branches the Kotlin runtime answers itself (registered from `super::register`
//! through [`register`]).
//! (playback.* belong to `player_runtime` per PORTING.md.)

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use super::bridge_sync_lifecycle::{BridgeSyncLifecycle, SyncAction};
use super::{bridge_params, feature_publish, kids_publish, startup_marks};
use crate::account::{AuthState, KidsBridge, NuvioProfile};
use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, CallContext, MethodOptions, Params};
use crate::core::{Core, StateFlow};

/// Delay before warming other profiles' manifest caches after the active profile settles.
pub const ADDON_MANIFEST_PREFETCH_DELAY_MS: u64 = 2_000;
/// Shortest gap between two Home events.
pub const HOME_EVENT_INTERVAL_MS: u64 = 500;
/// Kotlin `sendInitialSnapshots`: what a newly connected screen is sent, in this order.
const INITIAL_TOPICS: [&str; 21] = [
    "session", "home", "library", "addons", "settings", "playback", "profiles", "appearance", "downloads",
    "dataSaver", "plugins", "servers", "libraryExtras", "cloud", "watched", "homeExtras", "authOptions", "party",
    "catalog", "discover", "searchHistory",
];

/// Kotlin `interface BridgePlaybackAdapter` (implemented by the player area).
#[async_trait::async_trait]
pub trait BridgePlaybackAdapter: Send + Sync {
    async fn start(
        &self,
        stream: crate::streams::StreamItem,
        meta: Option<crate::content::MetaDetails>,
        video_id: Option<String>,
        start_from_beginning: bool,
        native_host_window: Option<i64>,
        native_host_fullscreen: bool,
    ) -> anyhow::Result<Value>;
    async fn stop(&self) -> anyhow::Result<()>;
    async fn shutdown(&self) -> anyhow::Result<()> {
        self.stop().await
    }
    /// Cancels a start still running; a playback already on screen is left alone.
    fn cancel_pending_start(&self) {}
}

/// Kotlin private `StreamRecord`: a stream the screens may play, keyed by its bridge id.
#[derive(Clone, Debug)]
pub struct StreamRecord {
    pub stream: crate::streams::StreamItem,
    pub meta: Option<crate::content::MetaDetails>,
    pub video_id: Option<String>,
    /// (type, id) the kids check already approved when the streams were loaded.
    pub authorized: Option<(String, String)>,
}

impl StreamRecord {
    pub fn kids_type(&self) -> Option<String> {
        self.authorized.as_ref().map(|(t, _)| t.clone()).or_else(|| self.meta.as_ref().map(|m| m.type_.clone()))
    }
    pub fn kids_id(&self) -> Option<String> {
        self.authorized.as_ref().map(|(_, id)| id.clone()).or_else(|| self.meta.as_ref().map(|m| m.id.clone()))
    }
}

/// Mutable session fields of the Kotlin runtime (`sessionStatus`, `sessionProfilesReady`, ...).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    /// "loading", "signedOut", "ready", ... exactly as Kotlin.
    pub status: String,
    pub profiles_ready: bool,
    pub error: Option<String>,
    pub observed_auth_user_id: Option<String>,
    pub has_observed_auth_user: bool,
}

/// Kotlin private `HomeEmission(epoch, version, data)`.
#[derive(Clone, Debug, PartialEq)]
struct HomeEmission {
    epoch: u64,
    version: u64,
    data: Value,
}

pub struct DesktopBridgeRuntime {
    core: Arc<Core>,
    pub session: Mutex<SessionStatus>,
    pub stream_registry: Mutex<HashMap<String, StreamRecord>>,
    pub last_details: Mutex<Option<crate::content::MetaDetails>>,
    pub app_visible: Mutex<bool>,
    pub revisions: AtomicU64,
    pub source_sequence: AtomicU64,
    pub source_versions: Mutex<HashMap<String, u64>>,
    /// Last home payload sent (epoch, data), so an unchanged one is not sent again.
    pub sent_home: Mutex<Option<(u64, Value)>>,
    pub request_queries: Mutex<HashMap<String, String>>,
    /// Kotlin `latestRequest`.
    pub latest_request: Mutex<HashMap<String, String>>,
    /// Keeps title loads from overlapping each other, so the title shown and its request id stay paired.
    pub details_order: Mutex<()>,
    /// Kotlin `streamContext` / `streamAuthorized`.
    pub stream_context: Mutex<HashMap<String, (Option<crate::content::MetaDetails>, Option<String>)>>,
    pub stream_authorized: Mutex<HashMap<String, (String, String)>>,
    /// Kotlin `playbackAdapter` (NativePlayback); installed at startup.
    pub playback_adapter: Mutex<Option<Arc<dyn BridgePlaybackAdapter>>>,
    /// Kotlin `syncLifecycle`; the lock is held while its steps run, like Kotlin's @Synchronized.
    sync_lifecycle: Mutex<BridgeSyncLifecycle>,
    /// Kotlin `screensHaveSession` (CompletableDeferred).
    screens_have_session: StateFlow<bool>,
    /// Kotlin `homeEmissions` (Channel.CONFLATED).
    home_queue: StateFlow<Option<HomeEmission>>,
}

impl DesktopBridgeRuntime {
    /// No I/O, no `core.app()`.
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            session: Mutex::new(SessionStatus { status: "loading".to_string(), ..SessionStatus::default() }),
            stream_registry: Mutex::new(HashMap::new()),
            last_details: Mutex::new(None),
            app_visible: Mutex::new(true),
            revisions: AtomicU64::new(0),
            source_sequence: AtomicU64::new(0),
            source_versions: Mutex::new(HashMap::new()),
            sent_home: Mutex::new(None),
            request_queries: Mutex::new(HashMap::new()),
            latest_request: Mutex::new(HashMap::new()),
            details_order: Mutex::new(()),
            stream_context: Mutex::new(HashMap::new()),
            stream_authorized: Mutex::new(HashMap::new()),
            playback_adapter: Mutex::new(None),
            sync_lifecycle: Mutex::new(BridgeSyncLifecycle::default()),
            screens_have_session: StateFlow::new(false),
            home_queue: StateFlow::new(None),
        }
    }

    /// Kotlin `epoch` (delegates to `core.bridge.epoch()`).
    pub fn epoch(&self) -> u64 {
        self.core.bridge.epoch()
    }

    /// Waits until the screens have their session, at most 5 s (Kotlin `later`).
    pub async fn wait_for_screens(&self) {
        let mut ready = self.screens_have_session.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(5), ready.wait_for(|ready| *ready)).await;
    }

    /// Kotlin `updateProfileSync()`: starts collection/settings upload observers for a signed-in
    /// non-guest account and drives the sync lifecycle (watch source, profile pull, periodic pull).
    pub fn update_profile_sync(&self, app: &Arc<App>) {
        let state = app.account.auth_repository.state.value();
        let (account_user, session_pending, anonymous) = match &state {
            AuthState::Authenticated { user_id, session_pending, is_anonymous, .. } => {
                (Some(user_id.clone()), *session_pending, *is_anonymous)
            }
            _ => (None, false, false),
        };
        let auth_user = account_user.filter(|_| !session_pending);
        // Edits made before an expired login is renewed need a time, or they cannot be weighed against the cloud.
        if session_pending {
            app.account.profile_settings_sync.start_recording_edits();
        }
        // AppGate starts these uploads in the Compose app. Without them an edit stays on this device
        // and the next pull replaces it. Both calls do nothing while already running; sign-out stops one.
        if auth_user.is_some() && !anonymous {
            app.home.collection_sync_service.start_observing();
            app.account.profile_settings_sync.start_observing();
        }
        let user_id = auth_user.filter(|_| !anonymous);
        let profile_id = app.account.profile_repository.state.with(|s| s.active_profile.as_ref().map(|p| p.profile_index));
        let visible = *self.app_visible.lock();
        self.sync_lifecycle_update(app, user_id, profile_id, visible);
    }

    /// Kotlin `BridgeSyncLifecycle.update(userId, profileId, visible)` with the runtime's callbacks.
    fn sync_lifecycle_update(&self, app: &Arc<App>, user_id: Option<String>, profile_id: Option<i32>, visible: bool) {
        let mut lifecycle = self.sync_lifecycle.lock();
        for action in lifecycle.update(user_id, profile_id, visible) {
            run_sync_action(app, action);
        }
    }

    /// Kotlin `BridgeSyncLifecycle.stop()`.
    fn sync_lifecycle_stop(&self, app: &Arc<App>) {
        let mut lifecycle = self.sync_lifecycle.lock();
        for action in lifecycle.stop() {
            run_sync_action(app, action);
        }
    }

    /// Kotlin `sessionJson()`: the `session` topic / `session.snapshot` result.
    pub fn session_json(&self, app: &Arc<App>) -> Value {
        let auth = app.account.auth_repository.state.value();
        let email = match &auth {
            AuthState::Authenticated { email, .. } => email.clone(),
            _ => None,
        };
        let authenticated = matches!(auth, AuthState::Authenticated { .. });
        let profile = app.account.profile_repository.state.value();
        let session = self.session.lock().clone();
        let status = if session.status == "signedIn" && !session.profiles_ready { "loading".to_string() } else { session.status };
        let active_profile = match (&profile.active_profile, authenticated) {
            (Some(active), true) => json!(active.profile_index),
            _ => Value::Null,
        };
        let error = session.error.or_else(|| app.account.auth_repository.error.value());
        json!({
            "status": status,
            "email": email,
            "version": crate::core::build::AppVersionPolicy::display_version_name(),
            "activeProfile": active_profile,
            "profiles": profile.profiles.iter().map(profile_json).collect::<Vec<_>>(),
            "capabilities": ["auth", "profiles", "home", "library", "addons", "settings", "search", "details", "streams"],
            "error": error,
            // The variant names are Kotlin's `NetworkCondition.name`.
            "networkCondition": format!("{:?}", app.core.network_status.ui_state.value().condition),
        })
    }

    /// Kotlin home coalescing: queue a Home payload; at most one event per HOME_EVENT_INTERVAL_MS,
    /// dropped if the epoch or source version changed, skipped if equal to the last one sent.
    pub fn emit_home(&self, app: &Arc<App>, data: Value) {
        let _ = app;
        let epoch = self.epoch();
        let version = self.next_version("home");
        self.home_queue.force_set(Some(HomeEmission { epoch, version, data }));
    }

    /// Kotlin `emit(topic, data)` with Kids sanitizing and Plex art rewriting applied.
    pub fn emit(&self, app: &Arc<App>, topic: &str, data: Value) {
        if topic == "home" {
            self.emit_home(app, data);
            return;
        }
        let emitted_epoch = self.epoch();
        let version = self.next_version(topic);
        let app = app.clone();
        let topic = topic.to_string();
        tokio::spawn(async move {
            let runtime = &app.runtime.desktop_bridge_runtime;
            let current = || runtime.is_current(&topic, emitted_epoch, version);
            if !current() {
                return;
            }
            if topic == "details" {
                // Show the verified title without waiting for every related title's rating check.
                kids_publish::publish_details(&app, &data, &current, &mut |safe| {
                    runtime.deliver_event(&app, &topic, safe, emitted_epoch, version);
                });
                return;
            }
            let Some(safe) = KidsBridge::sanitize_topic(&app, &topic, data) else { return };
            runtime.deliver_event(&app, &topic, safe, emitted_epoch, version);
        });
    }

    /// Like `emit`, but sent before returning, so it reaches the screens ahead of the reply to the call
    /// that changed the topic.
    pub(super) fn emit_now(&self, app: &Arc<App>, topic: &str, data: Value) {
        if topic == "home" {
            self.emit_home(app, data);
            return;
        }
        let emitted_epoch = self.epoch();
        let version = self.next_version(topic);
        if let Some(safe) = KidsBridge::sanitize_topic(app, topic, data) {
            self.deliver_event(app, topic, safe, emitted_epoch, version);
        }
    }

    fn next_version(&self, topic: &str) -> u64 {
        let mut versions = self.source_versions.lock();
        let next = self.source_sequence.fetch_add(1, Ordering::SeqCst) + 1;
        versions.insert(topic.to_string(), next);
        next
    }

    fn is_current(&self, topic: &str, epoch: u64, version: u64) -> bool {
        epoch == self.epoch() && self.source_versions.lock().get(topic).copied() == Some(version)
    }

    /// Kotlin `deliverEvent`: false when nothing was sent (out of date, or Home unchanged).
    fn deliver_event(&self, app: &Arc<App>, topic: &str, safe: Value, emitted_epoch: u64, version: u64) -> bool {
        if !self.is_current(topic, emitted_epoch, version) {
            return false;
        }
        if topic == "home" {
            let mut sent = self.sent_home.lock();
            let next = (emitted_epoch, safe.clone());
            if sent.as_ref() == Some(&next) {
                return false;
            }
            *sent = Some(next);
        }
        self.revisions.fetch_add(1, Ordering::SeqCst);
        app.core.bridge.emit_for_epoch(topic, safe, emitted_epoch);
        true
    }

    /// Looks up a stream registered by `streams.load`.
    pub fn stream(&self, id: &str) -> Option<StreamRecord> {
        self.stream_registry.lock().get(id).cloned()
    }

    /// Kotlin `clearStreamRequest()`.
    fn clear_stream_request(&self) {
        self.stream_registry.lock().clear();
        self.stream_context.lock().clear();
        self.stream_authorized.lock().clear();
    }

    /// Kotlin `advanceEpoch()`.
    pub fn advance_epoch(&self, app: &Arc<App>) {
        self.core.bridge.bump_epoch();
        self.latest_request.lock().clear();
        self.request_queries.lock().clear();
        self.stream_context.lock().clear();
        self.stream_authorized.lock().clear();
        self.stream_registry.lock().clear();
        // Kotlin cancels every request job here, a playback still starting included.
        let adapter = self.playback_adapter.lock().clone();
        if let Some(adapter) = adapter {
            adapter.cancel_pending_start();
        }
        app.home.catalog_bridge.reset();
        app.home.home_bridge.reset();
        crate::tracking::integrations_bridge::reset(app);
        app.home.collections_bridge.reset();
        self.emit(app, "session", self.session_json(app));
    }

    pub(super) async fn stop_playback(&self) -> anyhow::Result<()> {
        let adapter = self.playback_adapter.lock().clone();
        match adapter {
            Some(adapter) => adapter.stop().await,
            None => Ok(()),
        }
    }

    /// Kotlin `stop()` (process shutdown).
    pub async fn stop(&self, app: &Arc<App>) {
        app.home.home_bridge.reset();
        self.sync_lifecycle_stop(app);
        let adapter = self.playback_adapter.lock().clone();
        if let Some(adapter) = adapter {
            let _ = adapter.shutdown().await;
        }
        app.core.bridge.stop().await;
        self.stream_registry.lock().clear();
    }
}

/// The callbacks Kotlin hands `BridgeSyncLifecycle`.
fn run_sync_action(app: &Arc<App>, action: SyncAction) {
    match action {
        SyncAction::StopPeriodic => app.account.sync_manager.stop_periodic_nuvio_sync_pull(),
        SyncAction::StartWatchSource => app.watch.watch_progress_source_coordinator.ensure_started(),
        SyncAction::PullProfile(profile) => app.account.sync_manager.pull_all_for_profile(profile),
        SyncAction::StartPeriodic(profile) => app.account.sync_manager.start_periodic_nuvio_sync_pull(profile),
        SyncAction::PullForeground(profile) => app.account.sync_manager.request_foreground_pull(profile),
    }
}

fn safe_message(error: &anyhow::Error) -> String {
    let message: String = error.to_string().chars().take(500).collect();
    if message.trim().is_empty() { "Operation failed".to_string() } else { message }
}

fn profile_json(profile: &NuvioProfile) -> Value {
    json!({
        "id": profile.profile_index, "name": profile.name, "avatarUrl": profile.avatar_url,
        "color": profile.avatar_color_hex, "kidsEnabled": profile.kids_enabled, "kidsMaxRating": profile.kids_max_rating,
        "locked": profile.pin_enabled,
    })
}

/// A stream's id for this request: stable for the same stream, so listed and auto-play entries match.
/// Kotlin hashes `stream.toString()` (the data class text); the Debug text stands in for it.
fn stream_record_id(request_id: Option<&str>, stream: &crate::streams::StreamItem, epoch: u64) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{stream:?}").as_bytes());
    let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    format!("s-{}-{hex}", request_id.map(str::to_string).unwrap_or_else(|| epoch.to_string()))
}

// ---- JSON builders ------------------------------------------------------------------------------

fn active_profile(app: &App) -> Option<NuvioProfile> {
    app.account.profile_repository.state.with(|s| s.active_profile.clone())
}

fn kids_enabled_addons(app: &App) -> Vec<crate::content::ManagedAddon> {
    let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
    crate::account::for_kids_catalogs(&crate::content::enabled_addons(&addons), active_profile(app).as_ref())
}

fn media_preview_json(item: &crate::home::MetaPreview) -> Value {
    json!({
        "id": item.id, "type": item.r#type, "name": item.name, "poster": item.poster, "rawPoster": item.raw_poster_url,
        "background": item.banner.clone().or_else(|| item.landscape_poster.clone()), "logo": item.logo,
        "description": item.description, "releaseInfo": item.release_info,
        "rating": item.imdb_rating, "genres": item.genres,
        "runtime": item.runtime, "status": item.status,
        "ageRating": item.age_rating, "language": item.language,
        "externalRatings": item.external_ratings.iter().map(|r| json!({"source": r.source, "value": r.value})).collect::<Vec<_>>(),
    })
}

fn media_details_json(meta: &crate::content::MetaDetails) -> Value {
    json!({
        "id": meta.id, "type": meta.type_, "name": meta.name, "poster": meta.poster,
        "background": meta.background, "logo": meta.logo, "description": meta.description,
        "releaseInfo": meta.release_info, "rating": meta.imdb_rating,
        "genres": meta.genres,
    })
}

fn shelf_json(section: &crate::home::HomeCatalogSection) -> Value {
    json!({
        "key": section.key, "title": section.title, "subtitle": section.subtitle,
        "items": section.items.iter().map(media_preview_json).collect::<Vec<_>>(),
        "hasMore": section.has_more || section.available_item_count as usize > section.items.len(),
    })
}

/// Kotlin `isHomeContentLoading` (BridgeHomeLoadingState.kt), with the Kids filter applied to the add-ons.
fn is_home_content_loading(app: &App, catalogs_loading: bool, addons: &crate::content::AddonsUiState) -> bool {
    let for_kids = crate::account::for_kids_catalogs(&addons.addons, active_profile(app).as_ref());
    crate::home::bridge::is_home_content_loading(catalogs_loading, addons, &for_kids)
}

/// Kotlin `homeContentError` (BridgeHomeLoadingState.kt), with the Kids filter applied to the add-ons.
fn home_content_error(app: &App, catalog_error: Option<String>, addons: &crate::content::AddonsUiState, has_content: bool) -> Option<String> {
    let for_kids = crate::account::for_kids_catalogs(&addons.addons, active_profile(app).as_ref());
    crate::home::bridge::home_content_error(catalog_error, addons, &for_kids, has_content)
}

/// Kotlin `homeJson()`.
pub fn home_json(app: &App) -> Value {
    let state = app.home.home_repository.ui_state.value();
    let addons = app.content.addon_repository.ui_state.value();
    let ratings = app.metadata.mdb_list_settings_repository.ui_state.value();
    let show_rating = app.content.meta_screen_settings_repository.ui_state.with(|s| s.show_overall_ratings);
    let metas = app.home.home_hero_meta_repository.metas.value();
    let hero: Vec<Value> = state
        .hero_items
        .iter()
        .map(|item| {
            let mut enriched = metas.get(&item.stable_key()).map(|meta| crate::home::with_hero_meta(item, meta)).unwrap_or_else(|| item.clone());
            if !show_rating {
                enriched.imdb_rating = None;
            }
            if !(ratings.is_active() && ratings.show_on_hero) {
                enriched.external_ratings = Vec::new();
            }
            media_preview_json(&enriched)
        })
        .collect();
    let continue_watching: Vec<Value> = app
        .watch
        .watch_progress_repository
        .continue_watching()
        .iter()
        .map(|entry| {
            json!({
                "id": entry.parent_meta_id, "type": entry.parent_meta_type,
                "name": entry.episode_title.clone().unwrap_or_else(|| entry.title.clone()),
                "poster": entry.episode_thumbnail.clone().or_else(|| entry.poster.clone()), "background": entry.background,
                "logo": entry.logo, "description": entry.pause_description, "releaseInfo": Value::Null,
                "rating": Value::Null, "genres": [],
            })
        })
        .collect();
    let has_content = !state.sections.is_empty() || !state.hero_items.is_empty();
    json!({
        "loading": is_home_content_loading(app, state.is_loading, &addons),
        "error": home_content_error(app, state.error_message.clone(), &addons, has_content),
        "hero": hero,
        "shelves": state.sections.iter().map(shelf_json).collect::<Vec<_>>(),
        "continueWatching": continue_watching,
    })
}

/// Kotlin `libraryJson()`.
pub fn library_json(app: &App) -> Value {
    let state = app.library.library_repository.ui_state.value();
    json!({
        "loading": state.is_loading, "error": state.error_message,
        "items": state.items.iter().map(|item| json!({
            "id": item.id, "type": item.r#type, "name": item.name, "poster": item.poster, "rawPoster": item.raw_poster_url,
            "background": item.banner.clone().or_else(|| item.landscape_poster.clone()), "logo": item.logo,
            "description": item.description, "releaseInfo": item.release_info,
            "rating": item.imdb_rating, "genres": item.genres,
        })).collect::<Vec<_>>(),
    })
}

fn addon_json(addon: &crate::content::ManagedAddon) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(addon.manifest_url));
    out.insert("name".into(), json!(addon.display_title()));
    out.insert("manifestUrl".into(), json!(addon.manifest_url));
    out.insert("enabled".into(), json!(addon.enabled));
    out.insert("description".into(), json!(addon.manifest.as_ref().map(|m| m.description.clone())));
    out.insert("logo".into(), json!(addon.manifest.as_ref().and_then(|m| m.logo_url.clone())));
    out.insert("refreshing".into(), json!(addon.is_refreshing));
    out.insert("error".into(), json!(addon.error_message));
    out.insert(
        "configurable".into(),
        json!(addon.manifest.as_ref().map(|m| m.behavior_hints.configurable || m.behavior_hints.configuration_required).unwrap_or(false)),
    );
    if let Some(manifest) = &addon.manifest {
        out.insert("version".into(), json!(manifest.version));
        out.insert(
            "resources".into(),
            Value::Array(
                manifest
                    .resources
                    .iter()
                    .map(|r| json!({"name": r.name, "types": r.types, "idPrefixes": r.id_prefixes}))
                    .collect(),
            ),
        );
        out.insert("catalogCount".into(), json!(manifest.catalogs.len()));
        out.insert("types".into(), json!(manifest.types));
    }
    Value::Object(out)
}

/// Kotlin `addonsJson()`.
pub fn addons_json(app: &App) -> Value {
    json!({ "items": app.content.addon_repository.ui_state.with(|s| s.addons.iter().map(addon_json).collect::<Vec<_>>()) })
}

/// Kotlin `ThemeColorPalette` (core/ui/ThemeColors.kt), colours as 0xRRGGBB.
pub(crate) struct Palette {
    pub(crate) secondary: u32,
    pub(crate) secondary_variant: u32,
    pub(crate) accent_gradient: Vec<u32>,
    native_accent: String,
    pub(crate) on_secondary: u32,
    on_secondary_variant: u32,
    pub(crate) focus_ring: u32,
    focus_background: u32,
    background: u32,
    pub(crate) background_elevated: u32,
    pub(crate) background_card: u32,
}

pub(crate) fn color_palette(theme: crate::social::AppTheme, custom: &crate::social::CustomThemeColors) -> Palette {
    use crate::social::AppTheme as T;
    match theme {
        T::CUSTOM => custom_palette(custom),
        T::GOLD => Palette {
            secondary: 0xE8A91C, secondary_variant: 0x9A6200, accent_gradient: vec![0x8A5700, 0xE8A91C, 0xFFF1A8, 0xFFD45C, 0x9A6200],
            native_accent: "#FFD45C".to_string(), on_secondary: 0x111111, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xFFD45C, focus_background: 0x3D2D1A,
            background: 0x0F0E0B, background_elevated: 0x1D1A14, background_card: 0x262116,
        },
        T::JADE => Palette {
            secondary: 0x22D37C, secondary_variant: 0x0BBF9A, accent_gradient: vec![0x7BF08D, 0x22D37C, 0x0BBF9A],
            native_accent: "#7BF08D".to_string(), on_secondary: 0x111111, on_secondary_variant: 0x111111,
            focus_ring: 0x7BF08D, focus_background: 0x153A2C,
            background: 0x0B0F0D, background_elevated: 0x141D18, background_card: 0x16251D,
        },
        T::ROSE_GOLD => Palette {
            secondary: 0xEC70A9, secondary_variant: 0xB75AFF, accent_gradient: vec![0xB75AFF, 0xEC70A9, 0xFFB37A],
            native_accent: "#FFB37A".to_string(), on_secondary: 0x111111, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xFFB37A, focus_background: 0x442037,
            background: 0x100C0F, background_elevated: 0x1F161D, background_card: 0x281A24,
        },
        T::ARCTIC_BLUE => Palette {
            secondary: 0x3185F5, secondary_variant: 0x4D55E8, accent_gradient: vec![0x4DE3FF, 0x3185F5, 0x4D55E8],
            native_accent: "#4DE3FF".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0x4DE3FF, focus_background: 0x172844,
            background: 0x0B0E14, background_elevated: 0x141A24, background_card: 0x161E2A,
        },
        T::GRAPHITE => Palette {
            secondary: 0xAAB2BE, secondary_variant: 0x687381, accent_gradient: vec![0xF3F5F7, 0xAAB2BE, 0x687381],
            native_accent: "#F3F5F7".to_string(), on_secondary: 0x111111, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xF3F5F7, focus_background: 0x30343A,
            background: 0x0C0D0F, background_elevated: 0x17191D, background_card: 0x20242A,
        },
        T::CRIMSON => Palette {
            secondary: 0xE53935, secondary_variant: 0xC62828, accent_gradient: vec![0xE53935],
            native_accent: "#E53935".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xFF5252, focus_background: 0x3D1A1A,
            background: 0x0D0D0D, background_elevated: 0x1A1A1A, background_card: 0x241A1A,
        },
        T::OCEAN => Palette {
            secondary: 0x1E88E5, secondary_variant: 0x1565C0, accent_gradient: vec![0x1E88E5],
            native_accent: "#1E88E5".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0x42A5F5, focus_background: 0x1A2D3D,
            background: 0x0D0D0F, background_elevated: 0x1A1A1E, background_card: 0x1A1F24,
        },
        T::VIOLET => Palette {
            secondary: 0x8E24AA, secondary_variant: 0x6A1B9A, accent_gradient: vec![0x8E24AA],
            native_accent: "#8E24AA".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xAB47BC, focus_background: 0x2D1A3D,
            background: 0x0D0D0F, background_elevated: 0x1A1A1E, background_card: 0x1F1A24,
        },
        T::EMERALD => Palette {
            secondary: 0x43A047, secondary_variant: 0x2E7D32, accent_gradient: vec![0x43A047],
            native_accent: "#43A047".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0x66BB6A, focus_background: 0x1A3D1E,
            background: 0x0D0D0D, background_elevated: 0x1A1A1A, background_card: 0x1A241A,
        },
        T::AMBER => Palette {
            secondary: 0xFB8C00, secondary_variant: 0xEF6C00, accent_gradient: vec![0xFB8C00],
            native_accent: "#FB8C00".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xFFA726, focus_background: 0x3D2D1A,
            background: 0x0F0D0D, background_elevated: 0x1E1A1A, background_card: 0x24201A,
        },
        T::ROSE => Palette {
            secondary: 0xD81B60, secondary_variant: 0xC2185B, accent_gradient: vec![0xD81B60],
            native_accent: "#D81B60".to_string(), on_secondary: 0xFFFFFF, on_secondary_variant: 0xFFFFFF,
            focus_ring: 0xEC407A, focus_background: 0x3D1A2D,
            background: 0x0D0D0D, background_elevated: 0x1A1A1A, background_card: 0x241A1F,
        },
        T::WHITE => Palette {
            secondary: 0xF5F5F5, secondary_variant: 0xE0E0E0, accent_gradient: vec![0xF5F5F5],
            native_accent: "#F5F5F5".to_string(), on_secondary: 0x111111, on_secondary_variant: 0x111111,
            focus_ring: 0xFFFFFF, focus_background: 0x303030,
            background: 0x0D0D0D, background_elevated: 0x1A1A1A, background_card: 0x222222,
        },
    }
}

fn linear(channel: u32) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_rgb(color: u32) -> [f32; 3] {
    [linear((color >> 16) & 0xFF), linear((color >> 8) & 0xFF), linear(color & 0xFF)]
}

/// Compose `Color.luminance()`.
fn luminance(color: u32) -> f32 {
    let [r, g, b] = linear_rgb(color);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn oklab(color: u32) -> [f32; 3] {
    let [r, g, b] = linear_rgb(color);
    let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28183763 * g + 0.6299787 * b).cbrt();
    [
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    ]
}

/// Compose `lerp(Color, Color, fraction)`: mixed in Oklab.
fn mix(from: u32, to: u32, t: f32) -> u32 {
    let (a, b) = (oklab(from), oklab(to));
    let [lab_l, lab_a, lab_b] = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let l = (lab_l + 0.39633778 * lab_a + 0.21580376 * lab_b).powi(3);
    let m = (lab_l - 0.105561346 * lab_a - 0.06385417 * lab_b).powi(3);
    let s = (lab_l - 0.08948418 * lab_a - 1.2914855 * lab_b).powi(3);
    let encode = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u32
    };
    let r = encode(4.0767417 * l - 3.3077116 * m + 0.23096994 * s);
    let g = encode(-1.268438 * l + 2.6097574 * m - 0.34131938 * s);
    let blue = encode(-0.0041960863 * l - 0.7034186 * m + 1.7076147 * s);
    (r << 16) | (g << 8) | blue
}

/// Kotlin `CustomThemeColors.toColorPalette()`.
fn custom_palette(custom: &crate::social::CustomThemeColors) -> Palette {
    let gradient = [custom.first, custom.second, custom.third].map(|c| c as u32 & 0xFFFFFF);
    let accent = gradient[1];
    let focus_ring = gradient.into_iter().max_by(|a, b| luminance(*a).total_cmp(&luminance(*b))).unwrap_or(accent);
    let foreground = |color: u32| if luminance(color) > 0.179 { 0x000000 } else { 0xFFFFFF };
    let solid = custom.first == custom.second && custom.second == custom.third;
    Palette {
        secondary: accent,
        secondary_variant: gradient[2],
        on_secondary: foreground(accent),
        on_secondary_variant: foreground(gradient[2]),
        accent_gradient: if solid { vec![accent] } else { gradient.to_vec() },
        native_accent: hex_color(focus_ring),
        focus_ring,
        focus_background: mix(0x242424, accent, 0.18),
        background: mix(0x0C0D0F, accent, 0.025),
        background_elevated: mix(0x17191D, accent, 0.045),
        background_card: mix(0x20242A, accent, 0.06),
    }
}

fn hex_color(color: u32) -> String {
    format!("#{:06X}", color & 0xFFFFFF)
}

/// Kotlin `settingsJson()`.
pub fn settings_json(app: &App) -> Value {
    let theme = app.account.theme_settings_repository.selected_theme.value();
    let custom = app.account.theme_settings_repository.custom_theme_colors.value();
    let access = app.account.member_access_repository.access.value();
    let themes: Vec<Value> = crate::account::available_app_themes(&access)
        .into_iter()
        .map(|choice| {
            let palette = color_palette(choice, &custom);
            let name = format!("{choice:?}");
            let mut label = name.replace('_', " ").to_lowercase();
            if let Some(first) = label.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            json!({
                "id": name.to_lowercase(), "label": label,
                "background": hex_color(palette.background), "accent": hex_color(palette.secondary),
                "surface": hex_color(palette.background_card), "settingsSurface": hex_color(palette.background_elevated),
                "accentVariant": hex_color(palette.secondary_variant),
                "onAccent": hex_color(palette.on_secondary), "onAccentVariant": hex_color(palette.on_secondary_variant),
                "focusRing": hex_color(palette.focus_ring), "focusBackground": hex_color(palette.focus_background),
                "accentGradient": palette.accent_gradient.iter().map(|c| hex_color(*c)).collect::<Vec<_>>(),
                "nativeAccent": palette.native_accent.to_uppercase(),
            })
        })
        .collect();
    json!({ "theme": format!("{theme:?}").to_lowercase(), "themes": themes })
}

/// Kotlin `searchJson(requestId, query)`.
fn search_json(app: &App, request_id: Option<&str>, query: &str) -> Value {
    let state = app.home.search_repository.ui_state.value();
    json!({
        "requestId": request_id.map(str::to_string).unwrap_or_else(|| format!("idle-{}", app.core.bridge.epoch())),
        "query": query,
        "loading": state.is_loading, "error": state.error_message,
        "shelves": state.sections.iter().map(shelf_json).collect::<Vec<_>>(),
    })
}

/// Kotlin `detailsJson(requestId)` (also remembers the meta as `lastDetails`).
fn details_json(app: &App, request_id: Option<&str>) -> Value {
    let state = app.content.meta_details_repository.ui_state.value();
    *app.runtime.desktop_bridge_runtime.last_details.lock() = state.meta.clone();
    let meta = state.meta.as_ref();
    json!({
        "requestId": request_id.map(str::to_string).unwrap_or_else(|| format!("idle-{}", app.core.bridge.epoch())),
        "loading": state.is_loading, "error": state.error_message,
        "loadingSections": state.loading_sections.iter().map(|s| serde_json::to_value(s).unwrap_or(Value::Null)).collect::<Vec<_>>(),
        "media": meta.map(media_details_json),
        "episodes": meta.map(|m| m.videos.iter().map(|v| json!({
            "id": v.id, "title": v.title, "season": v.season, "episode": v.episode,
            "thumbnail": v.thumbnail, "overview": v.overview,
        })).collect::<Vec<_>>()).unwrap_or_default(),
        "cast": meta.map(|m| m.cast.iter().map(|p| json!({"name": p.name, "photo": p.photo})).collect::<Vec<_>>()).unwrap_or_default(),
        "related": meta.map(|m| m.more_like_this.iter().map(media_preview_json).collect::<Vec<_>>()).unwrap_or_default(),
    })
}

// ---- helpers shared by handlers -----------------------------------------------------------------

/// Kotlin `requireParam`: "`key` is required" when missing, null or blank.
fn require_param(params: &Params, key: &str) -> Result<(), BridgeError> {
    let blank = match params.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
        Some(_) => false,
    };
    if blank { Err(BridgeError::failed(format!("{key} is required"))) } else { Ok(()) }
}

/// Kotlin `requireOwnAddons()`.
fn require_own_addons(app: &App) -> Result<(), BridgeError> {
    if app.content.addon_repository.uses_primary_profile_addons() {
        return Err(BridgeError::failed("This profile uses the main profile's add-ons. Switch to the main profile to change them."));
    }
    if matches!(app.account.auth_repository.state.value(), AuthState::Authenticated { session_pending: true, .. }) {
        return Err(BridgeError::failed("Your sign-in has not been renewed yet. Try changing add-ons again in a moment."));
    }
    Ok(())
}

/// Kotlin `awaitAuthTransition()`.
async fn await_auth_transition(app: &App) {
    for _ in 0..40 {
        if matches!(app.account.auth_repository.state.value(), AuthState::Authenticated { .. }) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Kotlin `syncHomeCatalogsAndRefresh()`.
async fn sync_home_catalogs_and_refresh(app: &Arc<App>) {
    let enabled = kids_enabled_addons(app);
    app.home.home_catalog_settings_repository.sync_catalogs(&enabled, None).await;
    let collections = app.home.collection_repository.collections.value();
    app.home.home_catalog_settings_repository.sync_collections(&collections, Some(&enabled)).await;
    app.home.home_repository.refresh(&enabled, false);
}

/// Kotlin `refreshHomeAfterAddonChange()`.
async fn refresh_home_after_addon_change(app: &Arc<App>) {
    app.content.addon_repository.initialize();
    sync_home_catalogs_and_refresh(app).await;
}

fn auth_user_id(app: &App) -> Option<String> {
    match app.account.auth_repository.state.value() {
        AuthState::Authenticated { user_id, .. } => Some(user_id),
        _ => None,
    }
}

/// Runs `work` in its own task so a panic in another area's code (still `todo!()` while the port is in
/// progress) only drops this one value, like a failed Kotlin collector, instead of killing the caller.
async fn guarded<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Option<T> {
    tokio::spawn(work).await.ok()
}

/// Registers one Kotlin `dispatch` branch (Kids and Plex art rules are applied by [`RuntimeFilters`]).
fn reg<F, Fut>(bridge: &Bridge, app: &Arc<App>, method: &'static str, options: MethodOptions, handler: F)
where
    F: Fn(Arc<App>, Params, CallContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BridgeResult> + Send + 'static,
{
    let app = app.clone();
    let handler = Arc::new(handler);
    bridge.register(method, options, move |params: Params, ctx: CallContext| {
        let app = app.clone();
        let handler = handler.clone();
        async move {
            handler(app.clone(), params, ctx).await
        }
    });
}

// ---- registration -------------------------------------------------------------------------------

/// Kotlin `start(token)` minus the server (foundation): startup order, observers and the dispatch branches.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    register_methods(app, bridge);
    register_snapshots(app, bridge);
    start_runtime(app);
}

fn register_snapshots(app: &Arc<App>, bridge: &Bridge) {
    // Kotlin `sendInitialSnapshots`: the areas register their own topics; the order is set here.
    bridge.set_snapshot_order(&INITIAL_TOPICS);
    if !bridge.has_snapshot("profiles") {
        let a = app.clone();
        bridge.register_snapshot("profiles", move || {
            let app = a.clone();
            async move { Some(crate::account::profiles_snapshot_json(&app)) }
        });
    }
    if !bridge.has_snapshot("authOptions") {
        let a = app.clone();
        bridge.register_snapshot("authOptions", move || {
            let app = a.clone();
            async move { Some(crate::account::auth_snapshot_json(&app)) }
        });
    }
    let a = app.clone();
    bridge.register_snapshot("session", move || {
        let app = a.clone();
        async move {
            let inner = app.clone();
            guarded(async move { inner.runtime.desktop_bridge_runtime.session_json(&inner) }).await
        }
    });
    let a = app.clone();
    bridge.register_snapshot("home", move || {
        let app = a.clone();
        async move {
            // A newly connected screen has not been sent anything yet.
            *app.runtime.desktop_bridge_runtime.sent_home.lock() = None;
            let inner = app.clone();
            guarded(async move {
                let data = home_json(&inner);
                if active_profile(&inner).is_some_and(|p| p.kids_enabled) {
                    // Checked titles are sent as they are decided, not after the whole list.
                    inner.runtime.desktop_bridge_runtime.emit_home(&inner, data);
                    None
                } else {
                    Some(data)
                }
            })
            .await
            .flatten()
        }
    });
    for (topic, build) in [("library", library_json as fn(&App) -> Value), ("addons", addons_json), ("settings", settings_json)] {
        let a = app.clone();
        bridge.register_snapshot(topic, move || {
            let app = a.clone();
            async move {
                let inner = app.clone();
                guarded(async move { KidsBridge::sanitize_topic(&inner, topic, build(&inner)) }).await.flatten()
            }
        });
    }
}

fn register_methods(app: &Arc<App>, bridge: &Bridge) {
    let optional = MethodOptions::SERIAL.epoch_optional();

    reg(bridge, app, "session.snapshot", optional.answer_when_stale(), |app, _params, _ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let session = runtime.session_json(&app);
        if session.get("status").and_then(Value::as_str) != Some("loading") {
            runtime.screens_have_session.set(true);
        }
        Ok(session)
    });
    reg(bridge, app, "session.signIn", optional.epoch_changing(), |app, params, _ctx| async move {
        require_param(&params, "email")?;
        require_param(&params, "password")?;
        app.account.auth_repository.sign_in_with_email(&params.str("email")?, &params.str("password")?).await?;
        await_auth_transition(&app).await;
        Ok(app.runtime.desktop_bridge_runtime.session_json(&app))
    });
    reg(bridge, app, "session.signUp", optional.epoch_changing(), |app, params, _ctx| async move {
        require_param(&params, "email")?;
        require_param(&params, "password")?;
        app.account.auth_repository.sign_up_with_email(&params.str("email")?, &params.str("password")?).await?;
        await_auth_transition(&app).await;
        Ok(app.runtime.desktop_bridge_runtime.session_json(&app))
    });
    reg(bridge, app, "session.guest", optional.epoch_changing(), |app, _params, _ctx| async move {
        app.account.auth_repository.sign_in_anonymously();
        Ok(app.runtime.desktop_bridge_runtime.session_json(&app))
    });
    reg(bridge, app, "session.signOut", MethodOptions::SERIAL.epoch_changing(), |app, _params, _ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let _ = runtime.stop_playback().await;
        // Local sign-out is authoritative: AuthRepository clears the local session and wipes account
        // data even when it reports a remote failure (e.g. offline).
        let _ = app.account.auth_repository.sign_out().await;
        {
            let mut session = runtime.session.lock();
            session.profiles_ready = false;
            session.status = "signedOut".to_string();
            session.error = None;
        }
        runtime.advance_epoch(&app);
        Ok(runtime.session_json(&app))
    });
    reg(bridge, app, "profiles.select", MethodOptions::SERIAL.epoch_changing(), |app, params, _ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let selected = bridge_params::int(&params.0, "id")?;
        if !app.account.profile_repository.state.with(|s| s.profiles.iter().any(|p| p.profile_index == selected)) {
            return Err(BridgeError::failed("Profile does not exist"));
        }
        crate::account::authorize_selection(&app, selected, params.opt_str("pin").as_deref()).await?;
        runtime.stop_playback().await?;
        app.content.meta_details_repository.clear();
        app.streams.streams_repository.clear();
        *runtime.last_details.lock() = None;
        runtime.advance_epoch(&app);
        // Returning from the editor and choosing the current profile must not clear loaded repositories.
        if app.account.profile_repository.active_profile_id() != selected {
            app.account.profile_repository.switch_to_profile(selected).await?;
        }
        runtime.update_profile_sync(&app);
        refresh_home_after_addon_change(&app).await;
        // Pull this profile's add-ons from the cloud in the background.
        let background = app.clone();
        tokio::spawn(async move {
            let _ = background.content.addon_repository.pull_from_server(selected).await;
            let inner = background.clone();
            let _ = guarded(async move { inner.content.addon_repository.seed_default_addons_if_empty(selected).await }).await;
        });
        startup_marks::mark("profile-selected");
        Ok(runtime.session_json(&app))
    });
    reg(bridge, app, "home.snapshot", MethodOptions::SERIAL, |app, _params, _ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let data = home_json(&app);
        {
            // The screens take this reply as their list, so a different earlier one no longer counts as sent.
            let mut sent = runtime.sent_home.lock();
            if sent.as_ref().map(|(_, d)| d) != Some(&data) {
                *sent = None;
            }
        }
        runtime.emit(&app, "home", data.clone());
        Ok(data)
    });
    reg(bridge, app, "home.refresh", MethodOptions::SERIAL, |app, _params, _ctx| async move {
        if app.content.addon_repository.ui_state.with(|s| s.profile_load_error.is_some()) {
            app.content.addon_repository.pull_from_server(app.account.profile_repository.active_profile_id()).await?;
        }
        let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
        app.home.home_repository.refresh(&addons, true);
        Ok(home_json(&app))
    });
    reg(bridge, app, "addons.snapshot", MethodOptions::SERIAL, |app, _params, _ctx| async move { Ok(addons_json(&app)) });
    reg(bridge, app, "addons.install", MethodOptions::SERIAL, |app, params, _ctx| async move {
        use crate::content::AddAddonResult;
        require_own_addons(&app)?;
        let raw = params.str("url")?;
        let accept_tracking = params.opt_bool("acceptTracking") == Some(true);
        let mut consent_needed = None;
        match app.content.addon_repository.add_addon(&raw).await {
            AddAddonResult::Success(_) => {}
            AddAddonResult::Error(message) => return Err(BridgeError::failed(message)),
            AddAddonResult::TrackingConsentRequired(manifest) => {
                if accept_tracking {
                    if let AddAddonResult::Error(message) = app.content.addon_repository.install_with_tracking_consent(manifest).await {
                        return Err(BridgeError::failed(message));
                    }
                } else {
                    consent_needed = Some(manifest);
                }
            }
        }
        refresh_home_after_addon_change(&app).await;
        let mut snapshot = addons_json(&app);
        // The install is held until the user accepts; the frontend repeats the call with acceptTracking.
        if let (Some(manifest), Some(map)) = (consent_needed, snapshot.as_object_mut()) {
            map.insert("trackingConsent".into(), json!({"name": manifest.name, "manifestUrl": manifest.transport_url}));
        }
        Ok(snapshot)
    });
    reg(bridge, app, "addons.toggle", MethodOptions::SERIAL, |app, params, _ctx| async move {
        require_own_addons(&app)?;
        let id = params.str("id")?;
        let enabled = params.opt_bool("enabled").ok_or_else(|| BridgeError::failed("enabled must be a boolean"))?;
        app.content.addon_repository.set_addon_enabled(&id, enabled);
        refresh_home_after_addon_change(&app).await;
        Ok(addons_json(&app))
    });
    reg(bridge, app, "addons.remove", MethodOptions::SERIAL, |app, params, _ctx| async move {
        require_own_addons(&app)?;
        app.content.addon_repository.remove_addon(&params.str("id")?);
        refresh_home_after_addon_change(&app).await;
        Ok(addons_json(&app))
    });
    reg(bridge, app, "addons.refresh", MethodOptions::SERIAL, |app, params, _ctx| async move {
        app.content.addon_repository.refresh_addon(&params.str("id")?, true);
        refresh_home_after_addon_change(&app).await;
        Ok(addons_json(&app))
    });
    reg(bridge, app, "addons.refreshAll", MethodOptions::SERIAL, |app, _params, _ctx| async move {
        app.content.addon_repository.refresh_all();
        refresh_home_after_addon_change(&app).await;
        Ok(addons_json(&app))
    });
    reg(bridge, app, "addons.move", MethodOptions::SERIAL, |app, params, _ctx| async move {
        require_own_addons(&app)?;
        let from = bridge_params::int(&params.0, "from")?;
        let to = bridge_params::int(&params.0, "to")?;
        // Kotlin passes Ints; a negative index finds no add-on there and the move does nothing.
        if from >= 0 && to >= 0 {
            app.content.addon_repository.move_addon(from as usize, to as usize);
        }
        refresh_home_after_addon_change(&app).await;
        Ok(addons_json(&app))
    });
    reg(bridge, app, "library.snapshot", MethodOptions::SERIAL, |app, _params, _ctx| async move { Ok(library_json(&app)) });
    reg(bridge, app, "library.add", MethodOptions::SERIAL, |app, params, _ctx| async move {
        let media_id = params.str("id")?;
        let media_type = params.str("type")?;
        let details = app
            .content
            .meta_details_repository
            .fetch(&media_type, &media_id, true)
            .await
            .ok_or_else(|| BridgeError::failed("Media was not found"))?;
        if !app.library.library_repository.is_saved(&media_id, Some(&media_type)) {
            let item = crate::library::meta_details_to_library_item(&details, crate::core::time::now_millis());
            let result = app.library.library_repository.toggle_saved(item, Default::default()).await?;
            if result.requires_removal_confirmation() {
                return Err(BridgeError::failed("This item requires removal confirmation"));
            }
        }
        Ok(library_json(&app))
    });
    reg(bridge, app, "library.remove", MethodOptions::SERIAL, |app, params, _ctx| async move {
        let media_id = params.str("id")?;
        let media_type = params.str("type")?;
        let matches: Vec<_> = app.library.library_repository.ui_state.with(|s| s.items.iter().filter(|i| i.id == media_id).cloned().collect());
        let item = matches.iter().find(|i| i.r#type == media_type).cloned().or_else(|| if matches.len() == 1 { matches.first().cloned() } else { None });
        if matches.is_empty() {
            app.library.library_repository.remove(&media_id);
        } else if let Some(item) = item {
            let result = app.library.library_repository.toggle_saved(item, Default::default()).await?;
            if result.requires_removal_confirmation() {
                return Err(BridgeError::failed("This item requires removal confirmation"));
            }
        }
        Ok(library_json(&app))
    });
    reg(bridge, app, "settings.snapshot", MethodOptions::SERIAL, |app, _params, _ctx| async move { Ok(settings_json(&app)) });
    reg(bridge, app, "search.start", MethodOptions::SERIAL, |app, params, ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let query = params.str("query")?;
        let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
        app.home.search_repository.search(&query, &addons, false);
        runtime.request_queries.lock().insert("search".into(), query.clone());
        runtime.latest_request.lock().insert("search".into(), ctx.id.clone());
        Ok(search_json(&app, Some(&ctx.id), &query))
    });
    // Beside other calls, unlike Kotlin: a clicked title must not wait behind a slow lookup.
    reg(bridge, app, "details.load", MethodOptions::CONCURRENT, |app, params, ctx| async move {
        let type_ = params.str("type")?;
        let id = params.str("id")?;
        let _order = app.runtime.desktop_bridge_runtime.details_order.lock();
        app.content.meta_details_repository.load(&type_, &id);
        // Loads what the progress provider needs to mark this show's episodes correctly.
        if type_ == "series" {
            app.watch.watch_progress_repository.refresh_episode_progress(&id, false);
        }
        app.runtime.desktop_bridge_runtime.latest_request.lock().insert("details".into(), ctx.id.clone());
        Ok(details_json(&app, Some(&ctx.id)))
    });
    reg(bridge, app, "streams.load", MethodOptions::SERIAL, streams_load);
    reg(bridge, app, "random.pick", MethodOptions::CONCURRENT, random_pick);
    reg(bridge, app, "app.openExternal", MethodOptions::SERIAL, |_app, params, _ctx| async move {
        let raw = params.str("url")?;
        let uri = url::Url::parse(&raw).map_err(|e| BridgeError::failed(e.to_string()))?;
        let web = matches!(uri.scheme().to_lowercase().as_str(), "http" | "https");
        let has_host = uri.host_str().is_some_and(|h| !h.trim().is_empty());
        let has_user_info = !uri.username().is_empty() || uri.password().is_some();
        if !(web && has_host && !has_user_info) {
            return Err(BridgeError::failed("Expected a web URL"));
        }
        // Kotlin UserBrowser.open(uri) (desktop-bridge root, not in this area's list).
        let target = uri.to_string();
        tokio::task::spawn_blocking(move || open_in_browser(&target)).await.map_err(|e| BridgeError::failed(e.to_string()))??;
        Ok(json!({"opened": true}))
    });
    reg(bridge, app, "posters.resolve", MethodOptions::SERIAL, posters_resolve);
    reg(bridge, app, "downloads.enqueue", MethodOptions::SERIAL, downloads_enqueue);
    reg(bridge, app, "downloads.qualityOptions", MethodOptions::CONCURRENT, downloads_quality_options);
    reg(bridge, app, "downloads.startQuality", MethodOptions::SERIAL, downloads_start_quality);
    reg(bridge, app, "downloads.play", MethodOptions::SERIAL, downloads_play);
    reg(bridge, app, "cloud.play", MethodOptions::SERIAL, cloud_play);
    reg(bridge, app, "app.visibility", optional, |app, params, _ctx| async move {
        let runtime = &app.runtime.desktop_bridge_runtime;
        let visible = params.opt_bool("visible").ok_or_else(|| BridgeError::failed("visible must be a boolean"))?;
        *runtime.app_visible.lock() = visible;
        if visible {
            // Kotlin notifyDesktopWindowGainedFocus(): the player takes the keyboard again.
            if let Some(player) = app.native.current() {
                player.request_focus();
            }
            app.core.network_status.request_foreground_refresh();
            let registration = app.clone();
            tokio::spawn(async move {
                registration.account.device_session_registration.register_if_authenticated(false).await;
            });
            app.account.member_access_repository.refresh_if_stale();
        }
        runtime.update_profile_sync(&app);
        Ok(json!({"visible": visible}))
    });
    reg(bridge, app, "app.shutdown", MethodOptions::CONCURRENT.epoch_optional(), |app, _params, _ctx| async move {
        crate::player_runtime::session_host::shutdown_playback(&app).await?;
        // The shell kills this process as soon as it gets the answer, and waits 3 seconds for it.
        let inner = app.clone();
        let _ = tokio::time::timeout(Duration::from_millis(1_500), guarded(async move { inner.watch.watch_progress_repository.await_pending_writes().await })).await;
        let later = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            later.runtime.desktop_bridge_runtime.stop(&later).await;
            later.core.bridge.request_shutdown();
        });
        Ok(json!({}))
    });
}

/// Kotlin `UserBrowser.open(uri)`: hands a checked web address to the system browser.
fn open_in_browser(url: &str) -> Result<(), BridgeError> {
    #[cfg(windows)]
    let status = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).status();
    #[cfg(not(any(windows, target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(BridgeError::failed("Could not open the browser")),
    }
}

// ---- startup and observers ----------------------------------------------------------------------

/// Kotlin `later { block }`: waits (at most 5 s) until the screens have their session.
fn later<F, Fut>(app: &Arc<App>, block: F)
where
    F: FnOnce(Arc<App>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let app = app.clone();
    tokio::spawn(async move {
        app.runtime.desktop_bridge_runtime.wait_for_screens().await;
        block(app).await;
    });
}

/// Calls `f` in a guarded task (so another area's `todo!()` cannot kill the observer loop).
fn observe<T, F>(app: &Arc<App>, flow: &StateFlow<T>, f: F) -> tokio::task::JoinHandle<()>
where
    T: Clone + Send + Sync + 'static,
    F: Fn(Arc<App>, T) + Send + Sync + 'static,
{
    let app = app.clone();
    let f = Arc::new(f);
    flow.collect(move |value| {
        let app = app.clone();
        let f = f.clone();
        async move {
            let _ = guarded(async move { f(app, value) }).await;
        }
    })
}

/// A panic drops only the step or event it happened in, not the startup or the observer.
fn contained(what: &str, work: impl FnOnce()) -> bool {
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_ok();
    if !done {
        crate::core::log::line("DesktopBridge", &format!("{what} failed"));
    }
    done
}

fn start_runtime(app: &Arc<App>) {
    let runtime = &app.runtime.desktop_bridge_runtime;
    app.core.bridge.set_filters(Arc::new(RuntimeFilters(app.clone())));
    // Home queue: conflated; after a sent list wait HOME_EVENT_INTERVAL_MS so a loading Home sends a few
    // lists instead of one for every catalogue.
    let a = app.clone();
    runtime.home_queue.collect(move |pending| {
        let app = a.clone();
        async move {
            let Some(pending) = pending else { return };
            let runtime = &app.runtime.desktop_bridge_runtime;
            let current = || runtime.is_current("home", pending.epoch, pending.version);
            if !current() {
                return;
            }
            let mut sent = false;
            contained("Home event", || {
                kids_publish::publish_home(&app, &pending.data, &current, &mut |safe| {
                    if runtime.deliver_event(&app, "home", safe, pending.epoch, pending.version) {
                        sent = true;
                    }
                })
            });
            if sent {
                tokio::time::sleep(Duration::from_millis(HOME_EVENT_INTERVAL_MS)).await;
            }
        }
    });

    startup_marks::mark("runtime-start");
    // Match AppGate/MainAppContent initialization while keeping ownership in one runtime.
    start_network_status(app);
    *runtime.playback_adapter.lock() = Some(Arc::new(crate::player_runtime::session_host::AppPlayback::new(app)));
    // Loaded before the server accepts calls, as in Kotlin.
    contained("auth", || app.account.auth_repository.initialize());
    contained("profiles", || {
        app.account.profile_repository.load_cached_profiles();
    });
    contained("autoSync", || app.subsync_load.auto_sync_preferences_repository.initialize());
    contained("theme", || app.account.theme_settings_repository.ensure_loaded());
    contained("discord", || app.social.discord_presence_manager.start());
    contained("searchHistory", || app.home.search_history_repository.ensure_loaded());
    contained("downloads", || app.library.downloads_repository.ensure_loaded());
    contained("library", || app.library.library_repository.ensure_loaded());
    contained("addons", || app.content.addon_repository.initialize());
    contained("collections", || app.home.collection_repository.initialize());
    contained("plugins", || app.streams.plugin_repository.initialize());
    // Once, before any thread asks: a second caller does not wait for the first to finish loading.
    contained("audioSync", || app.audiosync.ensure_audio_sync_initialized());
    startup_marks::mark("repositories-loaded");
    observe_authentication(app);
    start_observers(app);
    startup_marks::mark("observers-started");
}

/// Kotlin's NetworkStatusRepository observers and startOfflinePlaybackSync.
fn start_network_status(app: &Arc<App>) {
    use crate::core::network::status::NetworkCondition;
    app.core.network_status.ensure_started();
    let contexts = StateFlow::new(crate::watch::OfflinePlaybackSyncContext::default());
    let publish = {
        let contexts = contexts.clone();
        move |app: &Arc<App>| {
            let online = app.core.network_status.ui_state.value().condition == NetworkCondition::Online;
            let account_id = match app.account.auth_repository.state.value() {
                crate::account::AuthState::Authenticated { user_id, is_anonymous: false, session_pending: false, .. } => Some(user_id),
                _ => None,
            }
            .filter(|id| app.account.profile_repository.has_loaded_profiles_for(id));
            let mut profile_ids: Vec<i32> =
                app.account.profile_repository.state.with(|s| s.profiles.iter().map(|p| p.profile_index).collect());
            profile_ids.dedup();
            contexts.set(crate::watch::OfflinePlaybackSyncContext { online, account_id, profile_ids });
        }
    };
    let network = publish.clone();
    observe(app, &app.core.network_status.ui_state, move |app, state| {
        if !matches!(state.condition, NetworkCondition::Unknown | NetworkCondition::Checking) {
            startup_marks::once("network-checked");
        }
        let runtime = &app.runtime.desktop_bridge_runtime;
        runtime.emit(&app, "session", runtime.session_json(&app));
        network(&app);
    });
    let auth = publish.clone();
    observe(app, &app.account.auth_repository.state, move |app, _| auth(&app));
    observe(app, &app.account.profile_repository.state, move |app, _| publish(&app));
    crate::watch::start_offline_playback_sync(app, contexts, 30_000);
    let core = app.core.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if core.network_status.ui_state.value().is_offline_like() {
                core.network_status.request_refresh(false, false);
            }
        }
    });
}

fn start_observers(app: &Arc<App>) {
    observe(app, &app.streams.streams_repository.ui_state, |app, _| publish_streams(&app, true));
    observe(app, &app.home.home_repository.ui_state, |app, _| app.runtime.desktop_bridge_runtime.emit(&app, "home", home_json(&app)));
    observe(app, &app.home.home_hero_meta_repository.metas, |app, _| app.runtime.desktop_bridge_runtime.emit(&app, "home", home_json(&app)));
    observe(app, &app.content.meta_screen_settings_repository.ui_state, |app, _| {
        app.runtime.desktop_bridge_runtime.emit(&app, "home", home_json(&app))
    });
    observe(app, &app.watch.watch_progress_repository.ui_state, |app, _| app.runtime.desktop_bridge_runtime.emit(&app, "home", home_json(&app)));
    // The add-on, collection and media server effect (BridgeHomeCatalogLifecycle) runs in the home area;
    // Home is also re-published on every add-on change, so a failed or disabled add-on shows at once.
    observe(app, &app.content.addon_repository.ui_state, |app, _| {
        app.runtime.desktop_bridge_runtime.emit(&app, "home", home_json(&app));
    });
    let a = app.clone();
    app.home.home_catalog_settings_repository.ui_state.collect(move |_| {
        let app = a.clone();
        async move {
            let _calls = app.core.bridge.lock_calls().await;
            contained("Home settings", || {
                app.home.home_repository.apply_current_settings();
                let runtime = &app.runtime.desktop_bridge_runtime;
                runtime.emit(&app, "home", home_json(&app));
                runtime.emit(&app, "appearance", crate::social::appearance_bridge::snapshot(&app));
            });
        }
    });
    // Hero enrichment: collectLatest over (hero items, ratings, tmdb, active profile).
    start_hero_meta_loader(app);
    start_profile_observer(app);

    later(app, |app| async move {
        observe(&app, &app.library.library_repository.ui_state, |app, _| app.runtime.desktop_bridge_runtime.emit(&app, "library", library_json(&app)));
        observe(&app, &app.content.addon_repository.ui_state, |app, _| app.runtime.desktop_bridge_runtime.emit(&app, "addons", addons_json(&app)));
        observe(&app, &app.account.theme_settings_repository.selected_theme, |app, _| {
            app.runtime.desktop_bridge_runtime.emit(&app, "settings", settings_json(&app))
        });
        observe(&app, &app.home.search_repository.ui_state, |app, _| {
            let runtime = &app.runtime.desktop_bridge_runtime;
            let id = runtime.latest_request.lock().get("search").cloned();
            if let Some(id) = id {
                let query = runtime.request_queries.lock().get("search").cloned().unwrap_or_default();
                runtime.emit(&app, "search", search_json(&app, Some(&id), &query));
            }
        });
        observe(&app, &app.content.meta_details_repository.ui_state, |app, _| {
            let runtime = &app.runtime.desktop_bridge_runtime;
            let id = runtime.latest_request.lock().get("details").cloned();
            if let Some(id) = id {
                runtime.emit(&app, "details", details_json(&app, Some(&id)));
            }
        });
        observe(&app, &app.account.server_connection_controller.state, |app, _| publish_auth_options(&app));
        observe(&app, &app.account.device_link_auth_repository.state, |app, _| publish_auth_options(&app));
        observe(&app, &app.account.avatar_repository.avatars, |app, _| {
            app.runtime.desktop_bridge_runtime.emit(&app, "profiles", crate::account::profiles_snapshot_json(&app))
        });
        observe(&app, &app.account.profile_background_repository.catalog, |app, _| {
            app.runtime.desktop_bridge_runtime.emit(&app, "profiles", crate::account::profiles_snapshot_json(&app))
        });
        // The host's link can arrive after the streams page opened: show it and let auto-play pick it up.
        observe(&app, &app.social.party_repository.shared_stream, |app, _| publish_streams(&app, true));
        // Data Saver mode filters the open streams list by its rules.
        observe(&app, &app.social.data_saver_playback_repository.ui_state, |app, _| publish_streams(&app, false));
        observe(&app, &app.social.data_saver_settings_repository.ui_state, |app, _| publish_streams(&app, false));
        // The other `later` topics (homeExtras, playbackSettings, integrations, collections, servers,
        // catalog, downloads, ...) are followed by the areas that build them.
    });
}

fn publish_auth_options(app: &Arc<App>) {
    app.runtime.desktop_bridge_runtime.emit(app, "authOptions", crate::account::auth_snapshot_json(app));
}

/// Re-sends the open streams list, if the streams page has asked for one.
fn publish_streams(app: &Arc<App>, with_selection: bool) {
    let runtime = &app.runtime.desktop_bridge_runtime;
    let id = runtime.latest_request.lock().get("streams").cloned();
    let Some(id) = id else { return };
    let sent = contained("Streams snapshot", || {
        runtime.emit(app, "streams", streams_json(app, Some(&id)));
        if with_selection {
            runtime.emit(app, "streamSelection", stream_selection_json(app));
        }
    });
    if !sent {
        runtime.emit(
            app,
            "streams",
            json!({ "requestId": id, "loading": false, "error": "Could not display stream results. Please try again.", "groups": [] }),
        );
    }
}

fn start_hero_meta_loader(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut home = app.home.home_repository.ui_state.subscribe();
        let mut ratings = app.metadata.mdb_list_settings_repository.ui_state.subscribe();
        let mut tmdb = app.metadata.tmdb_settings_repository.ui_state.subscribe();
        let mut profiles = app.account.profile_repository.state.subscribe();
        let mut previous: Option<(Vec<crate::home::MetaPreview>, crate::metadata::MdbListSettings, crate::metadata::TmdbSettings, Option<i32>)> = None;
        let mut job: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            let input = (
                home.borrow_and_update().hero_items.clone(),
                ratings.borrow_and_update().clone(),
                tmdb.borrow_and_update().clone(),
                profiles.borrow_and_update().active_profile.as_ref().map(|p| p.profile_index),
            );
            if previous.as_ref() != Some(&input) {
                previous = Some(input.clone());
                if let Some(old) = job.take() {
                    old.abort();
                }
                let inner = app.clone();
                job = Some(tokio::spawn(async move {
                    inner.home.home_hero_meta_repository.clear();
                    let (items, ratings, _tmdb, profile_id) = input;
                    if profile_id.is_some() && !items.is_empty() {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        let ratings = ratings.clone();
                        let rating_settings = if ratings.is_active() && ratings.show_on_hero { Some(&ratings) } else { None };
                        inner.home.home_hero_meta_repository.load(&items, rating_settings).await;
                    }
                }));
            }
            tokio::select! {
                r = home.changed() => if r.is_err() { break },
                r = ratings.changed() => if r.is_err() { break },
                r = tmdb.changed() => if r.is_err() { break },
                r = profiles.changed() => if r.is_err() { break },
            }
        }
    });
}

fn start_profile_observer(app: &Arc<App>) {
    let previous: Arc<Mutex<(Option<i32>, Option<String>)>> = Arc::new(Mutex::new((None, None)));
    let a = app.clone();
    app.account.profile_repository.state.collect(move |profiles| {
        let app = a.clone();
        let previous = previous.clone();
        async move {
            let runtime = &app.runtime.desktop_bridge_runtime;
            let profile = profiles.active_profile.clone();
            let policy = profile.as_ref().map(|p| {
                format!(
                    "{}|{}|{}|{}",
                    p.kids_enabled,
                    p.kids_max_rating,
                    p.kids_config_id.as_deref().unwrap_or("null"),
                    p.kids_service_url.as_deref().unwrap_or("null")
                )
            });
            let index = profile.as_ref().map(|p| p.profile_index);
            let (previous_profile, previous_policy) = previous.lock().clone();
            if previous_profile == index && previous_policy.is_some() && previous_policy != policy {
                let _calls = app.core.bridge.lock_calls().await;
                let _ = runtime.stop_playback().await;
                runtime.advance_epoch(&app);
                let inner = app.clone();
                let _ = guarded(async move {
                    inner.content.meta_details_repository.clear();
                    inner.streams.streams_repository.clear();
                    *inner.runtime.desktop_bridge_runtime.last_details.lock() = None;
                    inner.home.home_repository.clear(false);
                    refresh_home_after_addon_change(&inner).await;
                })
                .await;
            }
            if let Some(index) = index.filter(|i| previous_profile != Some(*i)) {
                let inner = app.clone();
                let _ = guarded(async move {
                    inner.streams.plugin_repository.on_profile_changed(index);
                    inner.streams.plugin_repository.initialize();
                })
                .await;
            }
            if previous_profile != index {
                contained("Auto sync preferences", || {
                    app.subsync_load.auto_sync_preferences_repository.ensure_loaded();
                    let settings = crate::player_settings::playback_settings_bridge::snapshot(&app);
                    runtime.emit(&app, "playbackSettings", settings);
                });
            }
            *previous.lock() = (index, policy);
            let inner = app.clone();
            if let Some(snapshot) = guarded(async move { crate::account::profiles_snapshot_json(&inner) }).await {
                runtime.emit(&app, "profiles", snapshot);
            }
            // The picker uses session profiles; publish cloud changes there too.
            let publish = {
                let s = runtime.session.lock();
                s.status == "signedIn" && s.profiles_ready
            };
            if publish {
                runtime.emit(&app, "session", runtime.session_json(&app));
            }
        }
    });
}

/// Kotlin `observeAuthentication()`.
fn observe_authentication(app: &Arc<App>) {
    let a = app.clone();
    app.account.auth_repository.state.collect(move |state| {
        let app = a.clone();
        async move {
            let inner = app.clone();
            let _ = guarded(async move { on_auth_state(&inner, state).await }).await;
            let runtime = &app.runtime.desktop_bridge_runtime;
            runtime.emit(&app, "session", runtime.session_json(&app));
        }
    });
}

async fn on_auth_state(app: &Arc<App>, state: AuthState) {
    let runtime = &app.runtime.desktop_bridge_runtime;
    let current_user_id = match &state {
        AuthState::Authenticated { user_id, .. } => Some(user_id.clone()),
        _ => None,
    };
    let user_changed = {
        let mut session = runtime.session.lock();
        session.profiles_ready = false;
        session.status = match state {
            AuthState::Loading => "loading",
            AuthState::Unauthenticated => "signedOut",
            AuthState::Authenticated { .. } => "signedIn",
        }
        .to_string();
        let changed = session.has_observed_auth_user && current_user_id != session.observed_auth_user_id;
        session.observed_auth_user_id = current_user_id.clone();
        session.has_observed_auth_user = true;
        changed
    };
    if user_changed {
        runtime.advance_epoch(app);
        app.home.home_repository.clear(false);
    }
    let AuthState::Authenticated { user_id, session_pending, .. } = state else {
        runtime.update_profile_sync(app);
        return;
    };
    let result: anyhow::Result<()> = async {
        app.account.profile_repository.ensure_loaded(&user_id);
        // Publish the account's local profiles before cloud requests.
        startup_marks::once("signed-in");
        if app.account.profile_repository.state.with(|s| !s.profiles.is_empty()) {
            startup_marks::once("profiles-ready");
            runtime.session.lock().profiles_ready = true;
            runtime.emit(app, "session", runtime.session_json(app));
        }
        // Cached profile state is sufficient to schedule cloud sync.
        runtime.update_profile_sync(app);
        app.account.profile_repository.pull_profiles().await;
        if auth_user_id(app).as_deref() != Some(user_id.as_str()) {
            return Ok(());
        }
        startup_marks::once("profiles-pulled");
        runtime.session.lock().profiles_ready = true;
        runtime.emit(app, "session", runtime.session_json(app));
        let active_id = app.account.profile_repository.active_profile_id();
        let active = app.account.profile_repository.state.with(|s| {
            s.active_profile
                .clone()
                .or_else(|| s.profiles.iter().find(|p| p.profile_index == active_id).cloned())
                .or_else(|| s.profiles.first().cloned())
        });
        if let Some(active) = &active {
            if active.profile_index != active_id {
                runtime.advance_epoch(app);
                app.account.profile_repository.switch_to_profile(active.profile_index).await?;
            }
        }
        let profile_id = active.map(|p| p.profile_index).unwrap_or_else(|| app.account.profile_repository.active_profile_id());
        runtime.update_profile_sync(app);
        {
            let _calls = app.core.bridge.lock_calls().await;
            if app.account.profile_repository.active_profile_id() != profile_id || auth_user_id(app).as_deref() != Some(user_id.as_str()) {
                return Ok(());
            }
            app.content.addon_repository.on_profile_changed(profile_id);
        }
        app.content.addon_repository.pull_from_server(profile_id).await?;
        // Selection can now happen while startup sync is in flight.
        if app.account.profile_repository.active_profile_id() != profile_id || auth_user_id(app).as_deref() != Some(user_id.as_str()) {
            return Ok(());
        }
        // A brand-new main profile has no add-ons yet; install the built-in defaults.
        if !session_pending {
            app.content.addon_repository.seed_default_addons_if_empty(profile_id).await;
        }
        app.streams.plugin_repository.on_profile_changed(profile_id);
        app.streams.plugin_repository.initialize();
        // Load the profile's home catalog settings before refreshing home.
        sync_home_catalogs_and_refresh(app).await;
        app.library.library_repository.ensure_loaded();
        runtime.session.lock().error = None;
        // Once the active profile has settled, warm every profile's manifest cache.
        let warm = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ADDON_MANIFEST_PREFETCH_DELAY_MS)).await;
            let ids: Vec<i32> = warm.account.profile_repository.state.with(|s| s.profiles.iter().map(|p| p.profile_index).collect());
            let inner = warm.clone();
            let _ = guarded(async move { inner.content.addon_repository.prefetch_manifests(&ids).await }).await;
        });
        Ok(())
    }
    .await;
    if let Err(error) = result {
        let mut session = runtime.session.lock();
        session.profiles_ready = true;
        session.error = Some(safe_message(&error));
    }
}

// ---- bridge filters -----------------------------------------------------------------------------

/// What the Kotlin /rpc route and event sender do around every call: Plex art links and Kids rules.
struct RuntimeFilters(Arc<App>);

#[async_trait::async_trait]
impl crate::bridge::BridgeFilters for RuntimeFilters {
    fn request(&self, method: &str, params: Params) -> Result<Params, BridgeError> {
        let port = self.0.core.bridge.port();
        let params = match self.0.servers.plex_art_proxy.from_screens(port, Value::Object(params.0)) {
            Value::Object(map) => Params(map),
            _ => Params(Map::new()),
        };
        KidsBridge::authorize(&self.0, method, &Value::Object(params.0.clone()))?;
        Ok(params)
    }

    fn reply(&self, method: &str, result: Value) -> Value {
        KidsBridge::sanitize_reply(&self.0, method, result)
    }

    fn screen_links(&self, value: Value) -> Value {
        self.0.servers.plex_art_proxy.for_screens(self.0.core.bridge.port(), value)
    }

    fn event(&self, topic: &str, data: Value) -> Option<Value> {
        KidsBridge::sanitize_topic(&self.0, topic, data).map(|safe| self.screen_links(safe))
    }

    async fn before_call(&self, method: &str, params: &Params) -> Option<i32> {
        feature_publish::before_feature(&self.0, method, params).await
    }

    async fn after_call(&self, method: &str, beside: bool, before: Option<i32>) {
        feature_publish::after_feature(&self.0, method, beside, before).await
    }
}

// ---- dispatch branches --------------------------------------------------------------------------

/// Kotlin `KidsBridge.requireMedia`: the same check "library.add" makes.
fn require_media(app: &App, type_: &str, id: &str) -> Result<(), BridgeError> {
    KidsBridge::authorize(app, "library.add", &json!({ "type": type_, "id": id }))
}

fn playback(app: &App) -> Result<Arc<dyn BridgePlaybackAdapter>, BridgeError> {
    let adapter = app.runtime.desktop_bridge_runtime.playback_adapter.lock().clone();
    adapter.ok_or_else(|| BridgeError::failed("Native playback is unavailable"))
}

async fn streams_load(app: Arc<App>, params: Params, ctx: CallContext) -> BridgeResult {
    let runtime = &app.runtime.desktop_bridge_runtime;
    let type_ = params.str("type")?;
    let video_id = params.str("videoId")?;
    let parent_id = params.opt_str("parentMetaId");
    runtime.clear_stream_request();
    let mut meta = None;
    if let Some(parent) = &parent_id {
        let details = &app.content.meta_details_repository;
        meta = match details.peek(&type_, parent) {
            Some(meta) => Some(meta),
            None => details.fetch(&type_, parent, true).await,
        };
        if meta.is_none() {
            meta = runtime.last_details.lock().clone().filter(|m| m.id == *parent && m.type_ == type_);
        }
    }
    let video = meta.as_ref().and_then(|m| m.videos.iter().find(|v| v.id == video_id));
    let season = params.opt_i64("season").map(|n| n as i32).or_else(|| video.and_then(|v| v.season));
    let episode = params.opt_i64("episode").map(|n| n as i32).or_else(|| video.and_then(|v| v.episode));
    let title = meta.as_ref().map(|m| m.name.clone());
    runtime.stream_context.lock().insert(ctx.id.clone(), (meta, Some(video_id.clone())));
    if let Some(parent) = &parent_id {
        runtime.stream_authorized.lock().insert(ctx.id.clone(), (type_.clone(), parent.clone()));
    }
    // Every rewrite entry (manual or autoplay) starts a new source search.
    let manual = params.opt_bool("manualSelection").unwrap_or(false);
    app.streams.streams_repository.reload(&type_, &video_id, parent_id.as_deref(), season, episode, manual, title.as_deref());
    runtime.latest_request.lock().insert("streams".into(), ctx.id.clone());
    // Publish after activation so early repository events cannot leave the screens waiting.
    let snapshot = streams_json(&app, Some(&ctx.id));
    runtime.emit_now(&app, "streams", snapshot.clone());
    runtime.emit_now(&app, "streamSelection", stream_selection_json(&app));
    Ok(snapshot)
}

/// The meta and video id the streams of `request_id` belong to.
fn stream_request_context(app: &App, request_id: Option<&str>) -> (Option<crate::content::MetaDetails>, Option<String>) {
    let runtime = &app.runtime.desktop_bridge_runtime;
    let known = request_id.and_then(|id| runtime.stream_context.lock().get(id).cloned());
    known.unwrap_or_else(|| (runtime.last_details.lock().clone(), None))
}

/// Kotlin `partySharedStreamFor`: the host's own link, when this device is a guest of a party watching it.
fn party_shared_stream_for(app: &App, meta_id: Option<&str>, video_id: Option<&str>) -> Option<(String, crate::streams::StreamItem)> {
    let party = app.social.party_repository.state.value().party?;
    if party.is_host() {
        return None;
    }
    let shared = app.social.party_repository.shared_stream.value()?;
    if shared.media_key != party.media.key() || meta_id != Some(party.media.meta_id.as_str()) {
        return None;
    }
    if video_id.is_some_and(|v| v != party.media.video_id.as_deref().unwrap_or(&party.media.meta_id)) {
        return None;
    }
    let host = party.members.iter().find(|m| Some(m.id.as_str()) == party.host_member_id.as_deref()).map(|m| m.display_name.clone());
    Some((format!("Shared by {}", host.unwrap_or_else(|| "the host".to_string())), shared.to_stream_item()))
}

/// Kotlin `streamsJson(requestId)`: also rebuilds the registry of playable streams.
fn streams_json(app: &App, request_id: Option<&str>) -> Value {
    let runtime = &app.runtime.desktop_bridge_runtime;
    let epoch = app.core.bridge.epoch();
    let state = app.streams.streams_repository.ui_state.value();
    let (meta, video_id) = stream_request_context(app, request_id);
    let groups = if state.download_filter_mode == crate::library::DownloadStreamFilterMode::DATA_SAVER {
        // Data Saver's own rules, with bitrate limits taken from its targets (as on mobile).
        crate::library::DownloadStreamFilter::apply(
            &state.groups,
            &app.social.data_saver_desktop_access.stream_list_rules(),
            crate::library::DownloadRuntimeResolver::runtime_seconds(meta.as_ref(), video_id.as_deref()),
        )
        .groups
    } else {
        state.groups.clone()
    };
    let authorized = request_id.and_then(|id| runtime.stream_authorized.lock().get(id).cloned());
    let shared = party_shared_stream_for(app, meta.as_ref().map(|m| m.id.as_str()), video_id.as_deref());
    let mut rows: Vec<(String, String, bool, Value, Vec<crate::streams::StreamItem>)> = Vec::new();
    if let Some((name, stream)) = shared {
        rows.push(("party-shared".to_string(), name, false, Value::Null, vec![stream]));
    }
    for group in groups {
        rows.push((group.addon_id.clone(), group.addon_name.clone(), group.is_loading, json!(group.error), group.streams.clone()));
    }
    let record = |stream: &crate::streams::StreamItem| StreamRecord {
        stream: stream.clone(),
        meta: meta.clone(),
        video_id: video_id.clone(),
        authorized: authorized.clone(),
    };
    let mut registry: HashMap<String, StreamRecord> = HashMap::new();
    // Auto-play picks from every add-on's results, but Data Saver mode lists only what its rules allow:
    // register the pick and its fallbacks even when hidden.
    for stream in state.auto_play_stream.iter().chain(state.auto_play_candidates.iter()) {
        registry.insert(stream_record_id(request_id, stream, epoch), record(stream));
    }
    let groups: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, loading, error, streams)| {
            let streams: Vec<Value> = streams
                .iter()
                .map(|stream| {
                    let stream_id = stream_record_id(request_id, stream, epoch);
                    registry.insert(stream_id.clone(), record(stream));
                    let debrid = app.debrid.direct_debrid_playback_resolver.should_resolve_to_playable_stream(stream);
                    let (playable, downloadable) = stream_row_actions(stream, debrid);
                    json!({
                        "id": stream_id, "name": stream.stream_label(),
                        "description": stream.description.clone().unwrap_or_default(),
                        "url": Value::Null, "source": stream.addon_name, "headers": {},
                        "playable": playable,
                        "downloadable": downloadable,
                        "infoHash": stream.p2p_info_hash(), "fileIndex": stream.p2p_file_idx(),
                        "presentation": crate::streams::present_stream(app, &stream_id, stream),
                    })
                })
                .collect();
            json!({ "id": id, "name": name, "loading": loading, "error": error, "streams": streams })
        })
        .collect();
    *runtime.stream_registry.lock() = registry;
    json!({
        "requestId": request_id.map(str::to_string).unwrap_or_else(|| format!("idle-{epoch}")),
        "loading": state.is_any_loading, "error": Value::Null, "groups": groups,
    })
}

/// Whether a row offers Play and Download. A media server row has no link until it is played, so it
/// can be played but not downloaded.
fn stream_row_actions(stream: &crate::streams::StreamItem, debrid: bool) -> (bool, bool) {
    let playable = stream.playable_direct_url().is_some() || debrid || stream.server_target.is_some()
        || stream.you_tube_id_to_resolve().is_some() || stream.should_open_externally();
    let downloadable = (stream.p2p_info_hash().is_none() || debrid) && !stream.needs_server_preparation();
    (playable, downloadable)
}

/// Kotlin `streamSelectionJson()`.
pub fn stream_selection_json(app: &App) -> Value {
    let runtime = &app.runtime.desktop_bridge_runtime;
    // The streams page's own title: it can be opened without loading details first.
    let latest = runtime.latest_request.lock().get("streams").cloned();
    let (meta, video_id) = stream_request_context(app, latest.as_deref());
    let candidate = party_shared_stream_for(app, meta.as_ref().map(|m| m.id.as_str()), video_id.as_deref())
        .map(|(_, stream)| stream)
        .or_else(|| app.streams.streams_repository.ui_state.with(|s| s.auto_play_stream.clone()));
    let id = candidate.and_then(|c| runtime.stream_registry.lock().iter().find(|(_, r)| r.stream == c).map(|(id, _)| id.clone()));
    let mut snapshot = app.streams.streams_snapshot_json();
    if let Value::Object(map) = &mut snapshot {
        map.insert("autoPlayStreamId".into(), json!(id));
    }
    snapshot
}

async fn random_pick(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let type_ = params.opt_str("type");
    let catalogs = crate::content::pickable_catalogs(&kids_enabled_addons(&app), type_.as_deref());
    let exclude: std::collections::HashSet<String> =
        params.opt_array("exclude").map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let core = app.core.clone();
    let item = crate::content::pick_random_title(&catalogs, &exclude, 5, |catalog| {
        crate::content::load_pickable_catalog(core.clone(), catalog)
    })
    .await;
    Ok(json!({ "item": item.as_ref().map(media_preview_json) }))
}

async fn posters_resolve(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let key = params.str("screen")?;
    let screen = crate::home::CustomPosterScreen::ALL
        .into_iter()
        .find(|s| s.key() == key)
        .ok_or_else(|| BridgeError::failed("Unknown poster screen"))?;
    let id = params.str("id")?;
    let type_ = params.str("type")?;
    let imdb_id = app
        .library
        .library_repository
        .ui_state
        .with(|s| s.items.iter().find(|i| i.id == id && i.r#type == type_).and_then(|i| i.imdb_id.clone()))
        .or_else(|| {
            app.runtime.desktop_bridge_runtime.last_details.lock().as_ref().filter(|m| m.id == id && m.type_ == type_).and_then(|m| m.imdb_id.clone())
        });
    let pattern = app.home.custom_poster_url_repository.pattern_for_screen(screen);
    let shape = params.opt_str("shape").unwrap_or_else(|| "poster".to_string());
    let url = crate::social::resolve_poster_pattern(&pattern, &id, &type_, &shape, imdb_id.as_deref());
    let mut out = Map::new();
    if let Some(url) = url {
        out.insert("url".into(), json!(url));
    }
    Ok(Value::Object(out))
}

async fn downloads_enqueue(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let record = app
        .runtime
        .desktop_bridge_runtime
        .stream(&params.str("streamId")?)
        .ok_or_else(|| BridgeError::failed("Stream is no longer available"))?;
    enqueue_record(&app, record, params.opt_bool("replaceConfirmed") == Some(true)).await
}

/// Streams chosen for the details-page Download button, keyed by the option ids returned to the screens.
static QUALITY_REGISTRY: std::sync::LazyLock<Mutex<HashMap<String, StreamRecord>>> = std::sync::LazyLock::new(Default::default);

async fn downloads_quality_options(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let type_ = params.str("type")?;
    let id = params.str("id")?;
    let video_id = params.opt_str("videoId").unwrap_or_else(|| id.clone());
    require_media(&app, &type_, &id)?;
    let start_epoch = app.core.bridge.epoch();
    let guard = app.clone();
    let loaded = crate::library::load_quality_download_options(&app, &type_, &id, &video_id, move |search| {
        Box::pin(async move {
            // The wait for add-ons runs beside other calls (Kotlin outside rpcMutex); taking over the
            // shared search does not.
            let _calls = guard.core.bridge.lock_calls().await;
            if start_epoch != guard.core.bridge.epoch() {
                anyhow::bail!(BridgeError::stale());
            }
            search();
            Ok(())
        })
    })
    .await?;
    let mut registry = QUALITY_REGISTRY.lock();
    if start_epoch != app.core.bridge.epoch() {
        return Err(BridgeError::stale());
    }
    registry.clear();
    let options: Vec<Value> = loaded
        .options
        .iter()
        .map(|option| {
            let tier = format!("{:?}", option.tier).to_lowercase();
            let option_id = format!("q-{start_epoch}-{tier}");
            registry.insert(
                option_id.clone(),
                StreamRecord { stream: option.stream.clone(), meta: Some(loaded.meta.clone()), video_id: Some(video_id.clone()), authorized: None },
            );
            json!({
                "id": option_id, "tier": tier, "sizeBytes": option.size_bytes, "bitrateKbps": option.bitrate_kbps,
                "codec": format!("{:?}", option.codec).to_lowercase(), "source": format!("{:?}", option.source).to_lowercase(),
                "hdr": option.hdr, "overBudget": option.over_budget,
            })
        })
        .collect();
    Ok(json!({ "loadedStreams": loaded.loaded_streams, "runtimeKnown": loaded.runtime_known, "options": options }))
}

async fn downloads_start_quality(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let option_id = params.str("optionId")?;
    let record = QUALITY_REGISTRY.lock().get(&option_id).cloned();
    let record = record.ok_or_else(|| BridgeError::failed("This download option is no longer available. Open the download menu again."))?;
    enqueue_record(&app, record, params.opt_bool("replaceConfirmed") == Some(true)).await
}

async fn enqueue_record(app: &Arc<App>, record: StreamRecord, replace_confirmed: bool) -> BridgeResult {
    let meta = record.meta.as_ref().ok_or_else(|| BridgeError::failed("Load title details before downloading"))?;
    require_media(app, &record.kids_type().unwrap_or_else(|| meta.type_.clone()), &record.kids_id().unwrap_or_else(|| meta.id.clone()))?;
    let video = meta.videos.iter().find(|v| Some(v.id.as_str()) == record.video_id.as_deref());
    let resolver = &app.debrid.direct_debrid_playback_resolver;
    let stream = if !resolver.should_resolve_to_playable_stream(&record.stream) {
        record.stream.clone()
    } else {
        let result = resolver
            .resolve_to_playable_stream(&record.stream, video.and_then(|v| v.season), video.and_then(|v| v.episode), false)
            .await;
        match result {
            crate::debrid::DirectDebridPlayableResult::Success(stream) => stream,
            _ => return Err(BridgeError::failed("The stream could not be resolved for download")),
        }
    };
    match app.library.downloads_bridge.enqueue(&stream, meta, video, replace_confirmed) {
        crate::library::DownloadEnqueueBridgeResult::RequiresReplacementConfirmation { existing_download } => {
            Ok(json!({ "requiresConfirmation": true, "existing": existing_download }))
        }
        crate::library::DownloadEnqueueBridgeResult::Enqueued { result, snapshot } => {
            match result {
                crate::library::DownloadEnqueueResult::MissingUrl => return Err(BridgeError::failed("This stream has no downloadable URL")),
                crate::library::DownloadEnqueueResult::UnsupportedFormat => {
                    return Err(BridgeError::failed("This stream format does not support downloads"))
                }
                _ => {}
            }
            app.runtime.desktop_bridge_runtime.emit(app, "downloads", snapshot.clone());
            Ok(json!({ "requiresConfirmation": false, "snapshot": snapshot }))
        }
    }
}

async fn downloads_play(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    let unavailable = || BridgeError::failed("Downloaded file is unavailable");
    let item = app.library.downloads_bridge.get_playable_item(&params.str("id")?).ok_or_else(unavailable)?;
    require_media(&app, &item.parent_meta_type, &item.parent_meta_id)?;
    let uri = app.library.downloads_repository.playable_local_file_uri(&item).ok_or_else(unavailable)?;
    let meta: crate::content::MetaDetails = match app.content.meta_details_repository.peek(&item.parent_meta_type, &item.parent_meta_id) {
        Some(meta) => meta,
        None => serde_json::from_value(json!({
            "id": item.parent_meta_id, "type": item.parent_meta_type, "name": item.title,
            "poster": item.poster, "background": item.background,
            "videos": [{
                "id": item.video_id, "title": item.episode_title.clone().unwrap_or_else(|| item.title.clone()),
                "season": item.season_number, "episode": item.episode_number, "thumbnail": item.episode_thumbnail,
            }],
        }))?,
    };
    let stream: crate::streams::StreamItem =
        serde_json::from_value(json!({ "url": uri, "addonName": item.provider_name, "addonId": "local-download" }))?;
    let result = playback(&app)?
        .start(stream, Some(meta), Some(item.video_id.clone()), false, params.opt_i64("tauriHostWindow"), params.opt_bool("tauriHostFullscreen").unwrap_or(false))
        .await?;
    Ok(result)
}

async fn cloud_play(app: Arc<App>, params: Params, _ctx: CallContext) -> BridgeResult {
    // Continue Watching knows the saved video, not the file.
    let item_key = params.str("itemKey")?;
    let (item, file) = match params.opt_str("fileKey") {
        Some(file_key) => app.library.library_extras_bridge.target(&item_key, &file_key)?,
        None => app.library.library_extras_bridge.resume_target(&item_key, &params.str("videoId")?).await?,
    };
    // Cloud files have no verified movie/series identity: keep the fail-closed content rule.
    require_media(&app, "cloud", &item.stable_key())?;
    let url = match app.library.cloud_library_repository.resolve_playback(&item, &file).await {
        crate::library::CloudLibraryPlaybackResult::Success { url, .. } => url,
        _ => return Err(BridgeError::failed("Cloud file could not be resolved")),
    };
    let video_id = format!("{}:{}", item.stable_key(), file.stable_key());
    let meta: crate::content::MetaDetails = serde_json::from_value(json!({
        "id": item.stable_key(), "type": "cloud", "name": item.name,
        "videos": [{ "id": video_id, "title": file.name }],
    }))?;
    let stream: crate::streams::StreamItem = serde_json::from_value(
        json!({ "url": url, "addonName": item.provider_name, "addonId": format!("cloud:{}", item.provider_id) }),
    )?;
    let result = playback(&app)?
        .start(
            stream,
            Some(meta),
            Some(video_id),
            params.opt_bool("startFromBeginning").unwrap_or(false),
            params.opt_i64("tauriHostWindow"),
            params.opt_bool("tauriHostFullscreen").unwrap_or(false),
        )
        .await?;
    Ok(result)
}

/// Kotlin `BridgeHomeLoadingStateTest`: the rules behind this runtime's `home` loading flag and error.
#[cfg(test)]
mod home_loading_tests {
    use crate::content::{AddonsUiState, ManagedAddon};
    use crate::home::bridge::{home_content_error, is_home_content_loading};

    fn addon(url: &str) -> ManagedAddon {
        ManagedAddon {
            manifest_url: url.to_string(),
            manifest: None,
            user_set_name: None,
            enabled: true,
            is_refreshing: false,
            error_message: None,
        }
    }

    fn loading(catalogs_loading: bool, addons: Vec<ManagedAddon>) -> bool {
        let state = AddonsUiState { addons, ..Default::default() };
        is_home_content_loading(catalogs_loading, &state, &state.addons)
    }

    fn error(state: AddonsUiState) -> Option<String> {
        home_content_error(None, &state, &state.addons, false)
    }

    #[test]
    fn empty_local_snapshot_waits_for_profile_inventory() {
        let pending = AddonsUiState { profile_load_pending: true, ..Default::default() };
        assert!(is_home_content_loading(false, &pending, &pending.addons));
        assert!(!loading(false, Vec::new()));
    }

    #[test]
    fn a_loaded_stream_provider_does_not_settle_another_pending_catalog() {
        let manifest = serde_json::from_value(serde_json::json!({
            "id": "stream", "name": "Streams", "description": "", "version": "1",
            "resources": [], "types": ["movie"], "transportUrl": "https://stream/manifest.json",
        }))
        .unwrap();
        let stream = ManagedAddon { manifest: Some(manifest), ..addon("https://stream/manifest.json") };
        let pending = ManagedAddon { is_refreshing: true, ..addon("https://catalog/manifest.json") };
        let failed = ManagedAddon { is_refreshing: false, error_message: Some("Unavailable".into()), ..pending.clone() };
        let disabled = ManagedAddon { enabled: false, ..pending.clone() };
        assert!(loading(false, vec![stream.clone(), pending]));
        assert!(!loading(false, vec![stream.clone(), failed]));
        assert!(!loading(false, vec![stream, disabled]));
    }

    #[test]
    fn catalog_requests_keep_loading_after_manifests_settle() {
        assert!(loading(true, Vec::new()));
        let failed = AddonsUiState { profile_load_error: Some("Unavailable".into()), ..Default::default() };
        assert!(!is_home_content_loading(false, &failed, &failed.addons));
    }

    #[test]
    fn source_failures_report_an_error_rather_than_an_install_addons_empty_state() {
        let failed = ManagedAddon { error_message: Some("Manifest unavailable".into()), ..addon("https://failed/manifest.json") };
        assert_eq!(error(AddonsUiState { addons: vec![failed], ..Default::default() }).as_deref(), Some("Manifest unavailable"));
        let profile = AddonsUiState { profile_load_error: Some("Profile unavailable".into()), ..Default::default() };
        assert_eq!(error(profile).as_deref(), Some("Profile unavailable"));
        assert_eq!(error(AddonsUiState::default()), None);
    }
}

/// Kotlin `HomeBridgeUpNextTest`: which finished episode seeds each Up Next card on the `home` topic.
#[cfg(test)]
mod home_up_next_tests {
    use serde_json::json;

    use crate::home::bridge::up_next_seeds;
    use crate::watch::{WatchProgressEntry, WatchedItem};

    fn seeds(provider_owns_history: bool, excluded: &str) -> Vec<(String, i32)> {
        let finished: WatchProgressEntry = serde_json::from_value(json!({
            "contentType": "series", "parentMetaId": "tt1", "parentMetaType": "series", "videoId": "tt1:1:1",
            "title": "Show", "seasonNumber": 1, "episodeNumber": 1, "lastPositionMs": 100, "durationMs": 100,
            "lastUpdatedEpochMs": 10, "isCompleted": true,
        }))
        .unwrap();
        let watched: Vec<WatchedItem> = serde_json::from_value(json!([
            { "id": "tt1", "type": "series", "name": "Show", "season": 2, "episode": 1, "markedAtEpochMs": 20 },
            { "id": "tt2", "type": "series", "name": "Dropped", "season": 1, "episode": 1, "markedAtEpochMs": 30 },
        ]))
        .unwrap();
        up_next_seeds(&[finished], &watched, provider_owns_history, true, &|id| id == excluded)
            .into_iter()
            .map(|seed| (seed.id, seed.season))
            .collect()
    }

    #[test]
    fn excluded_shows_seed_nothing() {
        assert_eq!(seeds(false, "tt2"), vec![("tt1".to_string(), 2)]);
    }

    #[test]
    fn watched_list_is_ignored_when_the_tracker_owns_history() {
        assert_eq!(seeds(true, ""), vec![("tt1".to_string(), 1)]);
    }
}

#[cfg(test)]
mod stream_row_tests {
    use serde_json::json;

    use super::stream_row_actions;
    use crate::streams::StreamItem;

    #[test]
    fn media_server_rows_can_be_played_but_not_downloaded() {
        let server: StreamItem = serde_json::from_value(json!({
            "addonName": "Jellyfin", "addonId": "server:1",
            "serverTarget": { "item": { "connectionId": "c1", "itemId": "42" }, "mediaSourceId": null },
        }))
        .unwrap();
        assert_eq!(stream_row_actions(&server, false), (true, false));
        let direct = StreamItem { url: Some("https://cdn.example/film.mkv".into()), server_target: None, ..server.clone() };
        assert_eq!(stream_row_actions(&direct, false), (true, true));
        let empty = StreamItem { server_target: None, ..server };
        assert!(!stream_row_actions(&empty, false).0);
    }
}
