//! Port of p2p/P2pStreaming.kt, P2pSettingsStorage.desktop.kt, P2pStreamingEngine.desktop.kt,
//! DesktopEngineConfig.kt, DesktopEngineLibrary.kt. The C library itself is in `p2p_engine_ffi`.
//! P2pConsentDialog.kt and P2pPlayerOverlays.kt are drawing only and are not ported.
use std::collections::HashSet;
use std::ffi::CString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures::future::{BoxFuture, FutureExt, Shared};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::p2p_engine_ffi::{Engine, EngineEvent, EngineRuntime, NativeStats, EVENT_STREAM_STOPPED, EVENT_TORRENT_ERROR};
use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum P2pTorrentProfile { SOFT, BALANCED, FAST }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum P2pCacheSize { MEMORY_ONLY, NONE, GB_2, GB_5, GB_10 }
impl P2pCacheSize {
    pub fn bytes(&self) -> i64 {
        const GIB: i64 = 1024 * 1024 * 1024;
        match self {
            Self::MEMORY_ONLY | Self::NONE => 0,
            Self::GB_2 => 2 * GIB,
            Self::GB_5 => 5 * GIB,
            Self::GB_10 => 10 * GIB,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct P2pSettingsUiState {
    pub p2p_enabled: bool,
    pub enable_upload: bool,
    pub hide_torrent_stats: bool,
    pub torrent_profile: P2pTorrentProfile,
    pub cache_size: P2pCacheSize,
}
impl Default for P2pSettingsUiState {
    fn default() -> Self { Self { p2p_enabled: false, enable_upload: true, hide_torrent_stats: false, torrent_profile: P2pTorrentProfile::BALANCED, cache_size: P2pCacheSize::GB_2 } }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct P2pCacheUiState { pub used_bytes: i64, pub protected_bytes: i64, pub is_clearing: bool, pub has_measurement: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct P2pCacheClearResult { pub reclaimed_bytes: i64, pub remaining_bytes: i64, pub protected_bytes: i64 }

#[derive(Clone, Debug, PartialEq)]
pub struct P2pStreamRequest { pub info_hash: String, pub file_idx: Option<i32>, pub filename: Option<String>, pub trackers: Vec<String> }

#[derive(Clone, Debug, PartialEq)]
pub enum P2pStreamingState {
    Idle,
    Connecting { phase: String, download_speed: i64, upload_speed: i64, peers: i32, seeds: i32 },
    Streaming { download_speed: i64, upload_speed: i64, peers: i32, seeds: i32, buffer_progress: f32, total_progress: f32, downloaded_bytes: i64, delivered_bytes: i64 },
    Error { message: String },
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct P2pStreamingException(pub String);

const SETTINGS_STORE: &str = "torrent_settings";

/// Kotlin `object P2pSettingsRepository` (with `P2pSettingsStorage`).
pub struct P2pSettingsRepository { core: Arc<Core>, pub ui_state: StateFlow<P2pSettingsUiState>, has_loaded: Mutex<bool> }
impl P2pSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(P2pSettingsUiState::default()), has_loaded: Mutex::new(false) }
    }

    /// Kotlin `isVisible` = `AppFeaturePolicy.p2pEnabled`, true on desktop.
    pub fn is_visible(&self) -> bool { true }

    fn key(&self, key: &str) -> String {
        profile_key(key, self.core.app().account.profile_repository.active_profile_id())
    }

    pub fn ensure_loaded(&self) {
        if !*self.has_loaded.lock() {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) { self.load_from_disk() }
    pub fn clear_local_state(&self) {
        *self.has_loaded.lock() = false;
        self.ui_state.set(P2pSettingsUiState::default());
    }

    fn load_from_disk(&self) {
        *self.has_loaded.lock() = true;
        let store = self.core.storage.store(SETTINGS_STORE);
        let profile = store.get_string(&self.key("torrent_profile"));
        let cache = store.get_string(&self.key("cache_size"));
        self.ui_state.set(P2pSettingsUiState {
            p2p_enabled: store.get_boolean(&self.key("p2p_enabled")).unwrap_or(false),
            enable_upload: store.get_boolean(&self.key("enable_upload")).unwrap_or(true),
            hide_torrent_stats: store.get_boolean(&self.key("hide_torrent_stats")).unwrap_or(false),
            torrent_profile: match profile.as_deref() {
                Some("SOFT") => P2pTorrentProfile::SOFT,
                Some("FAST") => P2pTorrentProfile::FAST,
                _ => P2pTorrentProfile::BALANCED,
            },
            cache_size: match cache.as_deref() {
                Some("MEMORY_ONLY") => P2pCacheSize::MEMORY_ONLY,
                Some("NONE") => P2pCacheSize::NONE,
                Some("GB_5") => P2pCacheSize::GB_5,
                Some("GB_10") => P2pCacheSize::GB_10,
                _ => P2pCacheSize::GB_2,
            },
        });
    }

    /// Applies `change`; false when nothing changed (nothing is then saved).
    fn change(&self, change: impl FnOnce(&mut P2pSettingsUiState)) -> bool {
        self.ensure_loaded();
        let before = self.ui_state.value();
        let mut next = before.clone();
        change(&mut next);
        if next == before {
            return false;
        }
        self.ui_state.set(next);
        true
    }

    fn save_boolean(&self, key: &str, value: bool) {
        self.core.storage.store(SETTINGS_STORE).put_boolean(&self.key(key), value);
    }

    fn save_string(&self, key: &str, value: &str) {
        self.core.storage.store(SETTINGS_STORE).put_string(&self.key(key), Some(value));
    }

    pub fn set_p2p_enabled(&self, enabled: bool) {
        if self.change(|s| s.p2p_enabled = enabled) { self.save_boolean("p2p_enabled", enabled) }
    }
    pub fn set_enable_upload(&self, enabled: bool) {
        if self.change(|s| s.enable_upload = enabled) { self.save_boolean("enable_upload", enabled) }
    }
    pub fn set_hide_torrent_stats(&self, enabled: bool) {
        if self.change(|s| s.hide_torrent_stats = enabled) { self.save_boolean("hide_torrent_stats", enabled) }
    }
    pub fn set_torrent_profile(&self, profile: P2pTorrentProfile) {
        if self.change(|s| s.torrent_profile = profile) { self.save_string("torrent_profile", &format!("{profile:?}")) }
    }
    pub fn set_cache_size(&self, size: P2pCacheSize) {
        if self.change(|s| s.cache_size = size) { self.save_string("cache_size", &format!("{size:?}")) }
    }
}

const SAMPLE_INTERVAL: Duration = Duration::from_millis(1_000);
const STATS_INTERVAL: Duration = Duration::from_millis(250);
const UNKNOWN_TORRENT_ERROR: &str = "Unknown torrent error";
const CANCELLED: &str = "P2P stream start was cancelled";

const DEFAULT_TRACKERS: [&str; 20] = [
    "udp://zer0day.ch:1337/announce",
    "udp://tracker.publictracker.xyz:6969/announce",
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://open.stealth.si:80/announce",
    "http://tracker.renfei.net:8080/announce",
    "udp://udp.tracker.projectk.org:23333/announce",
    "udp://tracker.tryhackx.org:6969/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://tracker.theoks.net:6969/announce",
    "udp://tracker.startwork.cv:1337/announce",
    "udp://tracker.qu.ax:6969/announce",
    "udp://tracker.plx.im:6969/announce",
    "udp://tracker.nyaa.vc:6969/announce",
    "udp://tracker.iperson.xyz:6969/announce",
    "udp://tracker.gmi.gd:6969/announce",
    "udp://tracker.fnix.net:6969/announce",
    "udp://tracker.flatuslifir.is:6969/announce",
    "udp://tracker.ducks.party:1984/announce",
    "udp://tracker.bluefrog.pw:2710/announce",
];

#[derive(Clone, Copy, PartialEq)]
struct ConfigurationKey { upload_enabled: bool, torrent_profile: P2pTorrentProfile, cache_size: P2pCacheSize }

#[derive(Default)]
struct Lifecycle {
    generation: u64,
    stats_job: Option<tokio::task::AbortHandle>,
    torrent_id: Option<String>,
    stream_id: Option<String>,
}

impl Lifecycle {
    fn abort_stats(&mut self) {
        if let Some(job) = self.stats_job.take() {
            job.abort();
        }
    }
}

struct Detached { engine: Option<Arc<Engine>>, stream_id: Option<String> }

struct Inner {
    core: Arc<Core>,
    state: StateFlow<P2pStreamingState>,
    cache_state: StateFlow<P2pCacheUiState>,
    lifecycle: Mutex<Lifecycle>,
    engine: Mutex<Option<(Arc<Engine>, ConfigurationKey)>>,
    runtime: Mutex<Option<EngineRuntime>>,
    known_torrent_ids: Mutex<HashSet<String>>,
    start_mutex: tokio::sync::Mutex<()>,
    cleanup: Mutex<Option<Shared<BoxFuture<'static, ()>>>>,
}

/// Runs a future to its end on the current runtime, or on its own thread when there is none.
fn run_detached(future: impl Future<Output = ()> + Send + 'static) {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn(future);
        }
        Err(_) => {
            std::thread::spawn(move || futures::executor::block_on(future));
        }
    }
}

/// Kotlin `object P2pStreamingEngine` (desktop actual).
pub struct P2pStreamingEngine {
    pub state: StateFlow<P2pStreamingState>,
    pub cache_state: StateFlow<P2pCacheUiState>,
    inner: Arc<Inner>,
}
impl P2pStreamingEngine {
    pub fn new(core: Arc<Core>) -> Self {
        let state = StateFlow::new(P2pStreamingState::Idle);
        let cache_state = StateFlow::new(P2pCacheUiState::default());
        let inner = Arc::new(Inner {
            core,
            state: state.clone(),
            cache_state: cache_state.clone(),
            lifecycle: Mutex::default(),
            engine: Mutex::default(),
            runtime: Mutex::default(),
            known_torrent_ids: Mutex::default(),
            start_mutex: tokio::sync::Mutex::new(()),
            cleanup: Mutex::default(),
        });
        Self { state, cache_state, inner }
    }

    /// Returns the local address to play. Dropping the future cancels the start.
    pub async fn start_stream(&self, request: P2pStreamRequest) -> Result<String, P2pStreamingException> {
        let _guard = self.inner.start_mutex.lock().await;
        self.inner.start_stream_locked(request).await
    }

    pub async fn clear_cache(&self) -> anyhow::Result<P2pCacheClearResult> {
        let inner = &self.inner;
        let _guard = inner.start_mutex.lock().await;
        if matches!(inner.state.value(), P2pStreamingState::Streaming { .. } | P2pStreamingState::Connecting { .. }) {
            anyhow::bail!("Torrent cache cannot be cleared during active playback");
        }
        inner.cache_state.modify(|s| s.is_clearing = true);
        let result = async {
            let engine = inner.ensure_engine()?;
            let before = engine.stats();
            engine.reclaim_disk_cache(0).await?;
            tokio::time::sleep(SAMPLE_INTERVAL + Duration::from_millis(100)).await;
            let after = engine.stats();
            inner.update_cache_state(after.disk_cache_used, after.disk_cache_protected);
            anyhow::Ok(P2pCacheClearResult {
                reclaimed_bytes: (after.disk_cache_reclaimed - before.disk_cache_reclaimed).max(0),
                remaining_bytes: after.disk_cache_used,
                protected_bytes: after.disk_cache_protected,
            })
        }
        .await;
        inner.cache_state.modify(|s| s.is_clearing = false);
        result
    }

    pub fn stop_stream(&self) { self.inner.schedule_stop(false) }
    pub fn shutdown(&self) { self.inner.schedule_stop(true) }
}

/// What a start must undo when it fails or is dropped.
struct StartGuard {
    inner: Arc<Inner>,
    generation: u64,
    prepared: Option<(Arc<Engine>, String)>,
    attached: bool,
    startup_stats: Option<tokio::task::JoinHandle<()>>,
    done: bool,
}

impl StartGuard {
    async fn clean_up(&mut self, terminal: P2pStreamingState) {
        if self.attached {
            if let Some(detached) = self.inner.detach_stream(Some(self.generation), terminal) {
                self.inner.cleanup_detached(detached, false).await;
            }
        } else {
            if let Some((engine, stream_id)) = self.prepared.take() {
                stop_prepared_stream(Some(&engine), &stream_id).await;
            }
            self.inner.detach_stream(Some(self.generation), terminal);
        }
        self.done = true;
    }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        if let Some(job) = self.startup_stats.take() {
            job.abort();
        }
        if self.done {
            return;
        }
        // Cancelled: the same clean-up, ending idle.
        let detached = self.inner.detach_stream(Some(self.generation), P2pStreamingState::Idle);
        let inner = self.inner.clone();
        let attached = self.attached;
        let prepared = self.prepared.take();
        run_detached(async move {
            if attached {
                if let Some(detached) = detached {
                    inner.cleanup_detached(detached, false).await;
                }
            } else if let Some((engine, stream_id)) = prepared {
                stop_prepared_stream(Some(&engine), &stream_id).await;
            }
        });
    }
}

async fn stop_prepared_stream(engine: Option<&Arc<Engine>>, stream_id: &str) {
    if let Some(engine) = engine {
        if let Err(error) = engine.stop_stream(stream_id).await {
            tracing::warn!("Error stopping Nuvio Engine stream route: {error}");
        }
    }
}

fn ratio(part: i64, size: i64) -> f32 {
    if size <= 0 { 0.0 } else { (part as f32 / size as f32).clamp(0.0, 1.0) }
}

impl Inner {
    async fn start_stream_locked(self: &Arc<Self>, request: P2pStreamRequest) -> Result<String, P2pStreamingException> {
        // Kotlin `stopStreamNow`.
        let previous = self.cleanup.lock().clone();
        if let Some(previous) = previous {
            previous.await;
        }
        let detached = self.detach_active_stream();
        self.cleanup_detached(detached, false).await;

        let generation = self.begin_stream_generation();
        let mut guard = StartGuard {
            inner: self.clone(),
            generation,
            prepared: None,
            attached: false,
            startup_stats: None,
            done: false,
        };
        match self.run_start(&request, &mut guard).await {
            Ok(url) => {
                guard.done = true;
                Ok(url)
            }
            Err(error) => {
                let message = error.to_string();
                let terminal = if message == CANCELLED {
                    P2pStreamingState::Idle
                } else {
                    tracing::error!("P2P stream start failed: {message}");
                    P2pStreamingState::Error { message: message.clone() }
                };
                guard.clean_up(terminal).await;
                Err(P2pStreamingException(message))
            }
        }
    }

    async fn run_start(self: &Arc<Self>, request: &P2pStreamRequest, guard: &mut StartGuard) -> anyhow::Result<String> {
        let generation = guard.generation;
        let phase = Arc::new(Mutex::new("ensure_engine"));
        let mut trackers: Vec<String> = Vec::new();
        for tracker in DEFAULT_TRACKERS.iter().map(|t| t.to_string()).chain(request.trackers.iter().cloned()) {
            if !trackers.contains(&tracker) {
                trackers.push(tracker);
            }
        }
        let magnet = build_p2p_magnet_uri(&request.info_hash, &trackers)?;
        let engine = self.ensure_engine()?;
        let baseline = engine.stats().total_payload_download;
        self.ensure_current_generation(generation)?;
        guard.startup_stats = Some(self.start_startup_stats_polling(engine.clone(), generation, phase.clone()));

        *phase.lock() = "add_magnet";
        let canonical = canonical_p2p_info_hash(&request.info_hash)?;
        let reused = self.known_torrent_ids.lock().contains(&canonical);
        let torrent_id = if reused {
            canonical
        } else {
            let id = engine.add_magnet(&magnet).await?;
            self.known_torrent_ids.lock().insert(id.clone());
            id
        };
        self.ensure_current_generation(generation)?;

        *phase.lock() = "prepare_stream";
        let (stream_id, url) = engine.prepare_stream(&torrent_id, request.file_idx, request.filename.as_deref()).await?;
        guard.prepared = Some((engine.clone(), stream_id.clone()));

        *phase.lock() = "attach_route";
        {
            let mut lifecycle = self.lifecycle.lock();
            if lifecycle.generation != generation {
                // The guard stops the prepared route.
                anyhow::bail!(CANCELLED);
            }
            lifecycle.torrent_id = Some(torrent_id);
            lifecycle.stream_id = Some(stream_id.clone());
        }
        guard.attached = true;

        self.start_stats_polling(engine.clone(), stream_id, generation, baseline);
        let initial = engine.stats();
        let lifecycle = self.lifecycle.lock();
        if lifecycle.generation != generation || lifecycle.stream_id.is_none() {
            anyhow::bail!(CANCELLED);
        }
        self.state.set(P2pStreamingState::Streaming {
            download_speed: initial.download_rate,
            upload_speed: initial.upload_rate,
            peers: initial.connected_peers,
            seeds: initial.connected_seeds,
            buffer_progress: 0.0,
            total_progress: 0.0,
            downloaded_bytes: (initial.total_payload_download - baseline).max(0),
            delivered_bytes: 0,
        });
        Ok(url)
    }

    fn schedule_stop(self: &Arc<Self>, shutdown_engine: bool) {
        let detached = self.detach_active_stream();
        let inner = self.clone();
        let mut cleanup = self.cleanup.lock();
        let previous = cleanup.clone();
        let next = async move {
            if let Some(previous) = previous {
                previous.await;
            }
            inner.cleanup_detached(detached, shutdown_engine).await;
        }
        .boxed()
        .shared();
        *cleanup = Some(next.clone());
        drop(cleanup);
        run_detached(next);
    }

    fn detach_active_stream(&self) -> Detached {
        self.detach_stream(None, P2pStreamingState::Idle)
            .unwrap_or(Detached { engine: None, stream_id: None })
    }

    /// Detaches only while `expected_generation` is still current; None detaches whatever is active.
    fn detach_stream(&self, expected_generation: Option<u64>, terminal: P2pStreamingState) -> Option<Detached> {
        let engine = self.engine.lock().as_ref().map(|(engine, _)| engine.clone());
        let mut lifecycle = self.lifecycle.lock();
        if expected_generation.is_some_and(|expected| lifecycle.generation != expected) {
            return None;
        }
        lifecycle.generation += 1;
        let detached = Detached { engine, stream_id: lifecycle.stream_id.take() };
        lifecycle.torrent_id = None;
        lifecycle.abort_stats();
        self.state.set(terminal);
        Some(detached)
    }

    async fn cleanup_detached(&self, detached: Detached, shutdown_engine: bool) {
        if let Some(stream_id) = detached.stream_id.as_deref() {
            stop_prepared_stream(detached.engine.as_ref(), stream_id).await;
        }
        if shutdown_engine {
            if let Some(engine) = detached.engine.as_ref() {
                self.close_engine(engine);
            }
        }
    }

    fn ensure_engine(self: &Arc<Self>) -> anyhow::Result<Arc<Engine>> {
        let app = self.core.app();
        app.debrid.p2p_settings_repository.ensure_loaded();
        let settings = app.debrid.p2p_settings_repository.ui_state.value();
        let key = ConfigurationKey {
            upload_enabled: settings.enable_upload,
            torrent_profile: settings.torrent_profile,
            cache_size: settings.cache_size,
        };
        let existing = self.engine.lock().clone();
        if let Some((engine, existing_key)) = existing {
            if existing_key == key {
                return Ok(engine);
            }
            self.close_engine(&engine);
        }

        // Kotlin `removeLegacyTorrServerData`.
        let legacy = self.core.storage.root_dir().join("torrserver");
        if legacy.exists() {
            let _ = std::fs::remove_dir_all(&legacy);
        }
        let state_directory = self.core.storage.root_dir().join("nuvio-engine").join("state");
        let cache_directory = self.core.storage.cache_dir().join("nuvio-engine");
        if std::fs::create_dir_all(&state_directory).is_err() && !state_directory.is_dir() {
            anyhow::bail!("Could not create the Nuvio Engine state directory");
        }
        if std::fs::create_dir_all(&cache_directory).is_err() && !cache_directory.is_dir() {
            anyhow::bail!("Could not create the Nuvio Engine cache directory");
        }
        migrate_nested_payload_directory(&cache_directory);

        let runtime = {
            let mut loaded = self.runtime.lock();
            match loaded.as_ref() {
                Some(runtime) => runtime.clone(),
                None => {
                    let runtime = EngineRuntime::load(&DesktopEngineLibrary::resolve()?)?;
                    *loaded = Some(runtime.clone());
                    runtime
                }
            }
        };

        let data = CString::new(state_directory.to_string_lossy().into_owned())?;
        let cache = CString::new(cache_directory.to_string_lossy().into_owned())?;
        let mut config = runtime.default_config();
        config.data_directory = data.as_ptr();
        config.cache_directory = cache.as_ptr();
        // Kotlin `buildNuvioEngineConfig` and the `NuvioEngineConfig` defaults.
        config.memory_cache_capacity_bytes = 64 * 1024 * 1024;
        config.disk_cache_capacity_bytes = key.cache_size.bytes();
        config.listen_port = 0;
        config.upload_mode = if key.upload_enabled { 1 } else { 0 };
        config.upload_limit_bytes_per_second = 0;
        config.stream_inactivity_timeout_ms = 0;
        config.warm_torrent_timeout_ms = 60_000;
        config.tls_ca_bundle_path = std::ptr::null();
        config.torrent_profile = match key.torrent_profile {
            P2pTorrentProfile::SOFT => 0,
            P2pTorrentProfile::BALANCED => 1,
            P2pTorrentProfile::FAST => 2,
        };
        config.storage_mode = if key.cache_size == P2pCacheSize::MEMORY_ONLY { 1 } else { 0 };
        config.memory_storage_capacity_bytes = desktop_p2p_memory_storage_capacity_bytes(total_memory_bytes());

        let weak: Weak<Inner> = Arc::downgrade(self);
        let weak_stats = weak.clone();
        let engine = Engine::create(
            &runtime,
            &config,
            move |engine, event| {
                if let Some(inner) = weak.upgrade() {
                    inner.on_event(engine, event);
                }
            },
            move |engine, stats: &NativeStats| {
                if let Some(inner) = weak_stats.upgrade() {
                    if inner.is_active_engine(engine) {
                        inner.update_cache_state(stats.disk_cache_used, stats.disk_cache_protected);
                    }
                }
            },
        )?;
        *self.engine.lock() = Some((engine.clone(), key));
        Ok(engine)
    }

    fn is_active_engine(&self, engine: &Arc<Engine>) -> bool {
        self.engine.lock().as_ref().is_some_and(|(active, _)| Arc::ptr_eq(active, engine))
    }

    fn close_engine(&self, target: &Arc<Engine>) {
        {
            let mut engine = self.engine.lock();
            if engine.as_ref().is_some_and(|(active, _)| Arc::ptr_eq(active, target)) {
                *engine = None;
                self.known_torrent_ids.lock().clear();
            }
        }
        target.shutdown();
    }

    fn on_event(&self, engine: &Arc<Engine>, event: &EngineEvent) {
        if !self.is_active_engine(engine) {
            return;
        }
        let mut lifecycle = self.lifecycle.lock();
        match event.type_ {
            EVENT_TORRENT_ERROR => {
                let Some(error) = unexpected_error(event.request_id, event.torrent_id.as_deref(), lifecycle.torrent_id.as_deref(), event.message.as_deref()) else { return };
                lifecycle.generation += 1;
                lifecycle.abort_stats();
                self.state.set(error);
            }
            EVENT_STREAM_STOPPED => {
                let Some(error) = unexpected_error(event.request_id, event.stream_id.as_deref(), lifecycle.stream_id.as_deref(), event.message.as_deref()) else { return };
                lifecycle.generation += 1;
                lifecycle.torrent_id = None;
                lifecycle.stream_id = None;
                lifecycle.abort_stats();
                self.state.set(error);
            }
            _ => {}
        }
    }

    fn start_stats_polling(self: &Arc<Self>, engine: Arc<Engine>, stream_id: String, generation: u64, baseline: i64) {
        let inner = self.clone();
        let job = tokio::spawn(async move {
            loop {
                if inner.lifecycle.lock().generation != generation {
                    return;
                }
                if matches!(inner.state.value(), P2pStreamingState::Streaming { .. }) {
                    let route = engine
                        .stream_stats(&stream_id)
                        .map_err(|error| tracing::warn!("Error sampling Nuvio Engine stream progress: {error}"))
                        .ok();
                    let total = engine.stats();
                    let lifecycle = inner.lifecycle.lock();
                    if lifecycle.generation != generation {
                        return;
                    }
                    if let P2pStreamingState::Streaming { buffer_progress, total_progress, delivered_bytes, .. } = inner.state.value() {
                        inner.state.set(P2pStreamingState::Streaming {
                            download_speed: total.download_rate,
                            upload_speed: total.upload_rate,
                            peers: total.connected_peers,
                            seeds: total.connected_seeds,
                            buffer_progress: route.map_or(buffer_progress, |r| ratio(r.contiguous_ready_bytes, r.file_size)),
                            total_progress: route.map_or(total_progress, |r| ratio(r.verified_file_bytes, r.file_size)),
                            downloaded_bytes: (total.total_payload_download - baseline).max(0),
                            delivered_bytes: route.map_or(delivered_bytes, |r| r.delivered_bytes),
                        });
                    }
                }
                tokio::time::sleep(STATS_INTERVAL).await;
            }
        });
        let mut lifecycle = self.lifecycle.lock();
        lifecycle.abort_stats();
        lifecycle.stats_job = Some(job.abort_handle());
    }

    fn start_startup_stats_polling(self: &Arc<Self>, engine: Arc<Engine>, generation: u64, phase: Arc<Mutex<&'static str>>) -> tokio::task::JoinHandle<()> {
        let inner = self.clone();
        tokio::spawn(async move {
            loop {
                let total = engine.stats();
                {
                    let lifecycle = inner.lifecycle.lock();
                    if lifecycle.generation == generation && matches!(inner.state.value(), P2pStreamingState::Connecting { .. }) {
                        inner.state.set(P2pStreamingState::Connecting {
                            phase: phase.lock().to_string(),
                            download_speed: total.download_rate,
                            upload_speed: total.upload_rate,
                            peers: total.connected_peers,
                            seeds: total.connected_seeds,
                        });
                    }
                }
                tokio::time::sleep(SAMPLE_INTERVAL).await;
            }
        })
    }

    fn update_cache_state(&self, used: i64, protected: i64) {
        self.cache_state.modify(|s| {
            s.used_bytes = used;
            s.protected_bytes = protected;
            s.has_measurement = true;
        });
    }

    fn begin_stream_generation(&self) -> u64 {
        let mut lifecycle = self.lifecycle.lock();
        lifecycle.generation += 1;
        self.state.set(P2pStreamingState::Connecting {
            phase: "starting_engine".to_string(),
            download_speed: 0,
            upload_speed: 0,
            peers: 0,
            seeds: 0,
        });
        lifecycle.generation
    }

    fn ensure_current_generation(&self, generation: u64) -> anyhow::Result<()> {
        if self.lifecycle.lock().generation != generation {
            anyhow::bail!(CANCELLED);
        }
        Ok(())
    }
}

/// Kotlin `unexpectedTorrentError` / `unexpectedStreamStopError`.
fn unexpected_error(request_id: i64, event_id: Option<&str>, current_id: Option<&str>, message: Option<&str>) -> Option<P2pStreamingState> {
    if request_id != 0 || current_id.is_none() || event_id != current_id {
        return None;
    }
    let message = message.map(str::trim).filter(|m| !m.is_empty()).unwrap_or(UNKNOWN_TORRENT_ERROR);
    Some(P2pStreamingState::Error { message: message.to_string() })
}

const MIN_P2P_MEMORY_STORAGE_BYTES: i64 = 128 * 1024 * 1024;
const MAX_DESKTOP_P2P_MEMORY_STORAGE_BYTES: i64 = 2 * 1024 * 1024 * 1024;

fn desktop_p2p_memory_storage_capacity_bytes(total_memory_bytes: i64) -> i64 {
    (total_memory_bytes / 8).clamp(MIN_P2P_MEMORY_STORAGE_BYTES, MAX_DESKTOP_P2P_MEMORY_STORAGE_BYTES)
}

#[cfg(windows)]
fn total_memory_bytes() -> i64 {
    #[repr(C)]
    struct MemoryStatusEx { length: u32, load: u32, total_physical: u64, rest: [u64; 6] }
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
    }
    let mut status = MemoryStatusEx { length: std::mem::size_of::<MemoryStatusEx>() as u32, load: 0, total_physical: 0, rest: [0; 6] };
    // SAFETY: the struct has the documented layout and its length is set.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 { 0 } else { status.total_physical as i64 }
}

#[cfg(target_os = "macos")]
fn total_memory_bytes() -> i64 {
    use std::ffi::{c_char, c_void};
    extern "C" {
        fn sysctlbyname(name: *const c_char, old: *mut c_void, old_len: *mut usize, new: *mut c_void, new_len: usize) -> i32;
    }
    let mut value: u64 = 0;
    let mut length = std::mem::size_of::<u64>();
    // SAFETY: hw.memsize writes one u64.
    let status = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), (&mut value as *mut u64).cast(), &mut length, std::ptr::null_mut(), 0) };
    if status == 0 { value as i64 } else { 0 }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn total_memory_bytes() -> i64 { 0 }

fn migrate_nested_payload_directory(cache_directory: &Path) {
    let payload = cache_directory.join("payload");
    let nested = payload.join("payload");
    let Ok(entries) = std::fs::read_dir(&nested) else { return };
    for entry in entries.flatten() {
        let target = payload.join(entry.file_name());
        if target.exists() || std::fs::rename(entry.path(), &target).is_err() {
            let path = entry.path();
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(path);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&nested);
}

/// Kotlin `object DesktopEngineLibrary`.
pub struct DesktopEngineLibrary;
impl DesktopEngineLibrary {
    pub fn resolve() -> anyhow::Result<PathBuf> {
        let (directory, name) = if cfg!(target_os = "macos") {
            ("macos", "libnuvio_engine.dylib")
        } else if cfg!(windows) {
            ("windows", "nuvio_engine.dll")
        } else {
            ("linux", "libnuvio_engine.so")
        };
        if !cfg!(target_os = "macos") && !cfg!(target_arch = "x86_64") {
            anyhow::bail!(P2pStreamingException(format!("P2P streaming is not available for {}", std::env::consts::ARCH)));
        }
        // The packaged copy next to the program, then the source tree.
        let mut candidates = Vec::new();
        if let Some(folder) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
            candidates.push(folder.join("native").join(directory).join(name));
            candidates.push(folder.join("resources").join("native").join(directory).join(name));
        }
        let source = PathBuf::from("src/desktopMain/native").join(directory).join("engine").join(name);
        candidates.push(source.clone());
        candidates.push(Path::new("composeApp").join(source));
        candidates.into_iter().find(|path| path.is_file()).ok_or_else(|| {
            P2pStreamingException(format!("The torrent engine library is not bundled for {directory}")).into()
        })
    }
}

pub fn format_p2p_speed(bytes_per_sec: i64) -> String {
    if bytes_per_sec >= 1_048_576 {
        format!("{} MB/s", one_decimal(bytes_per_sec as f64 / 1_048_576.0))
    } else if bytes_per_sec >= 1_024 {
        format!("{} KB/s", (bytes_per_sec as f64 / 1_024.0).round_ties_even() as i64)
    } else {
        format!("{bytes_per_sec} B/s")
    }
}

pub fn format_p2p_megabytes(bytes: i64) -> String {
    format!("{} MB", one_decimal(bytes as f64 / 1_048_576.0))
}

/// Counted in tenths: subtracting doubles turned 2.3 into 2.2.
fn one_decimal(value: f64) -> String {
    // Kotlin `round` sends halves to the even neighbour.
    let tenths = (value * 10.0).round_ties_even() as i64;
    format!("{}.{}", tenths / 10, tenths % 10)
}

pub fn canonical_p2p_info_hash(info_hash: &str) -> Result<String, P2pStreamingException> {
    let canonical = info_hash.trim().to_lowercase();
    if matches!(canonical.len(), 40 | 64) && canonical.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(canonical)
    } else {
        Err(P2pStreamingException("Torrent info hash must be 40 or 64 hexadecimal characters".to_string()))
    }
}

pub fn build_p2p_magnet_uri(info_hash: &str, trackers: &[String]) -> Result<String, P2pStreamingException> {
    let hash = canonical_p2p_info_hash(info_hash)?;
    let mut magnet = if hash.len() == 40 {
        format!("magnet:?xt=urn:btih:{hash}")
    } else {
        format!("magnet:?xt=urn:btmh:1220{hash}")
    };
    let mut seen = HashSet::new();
    for tracker in trackers.iter().filter(|t| !t.trim().is_empty()) {
        if seen.insert(tracker.as_str()) {
            magnet.push_str("&tr=");
            magnet.push_str(&crate::content::encode_addon_path_segment(tracker));
        }
    }
    Ok(magnet)
}
