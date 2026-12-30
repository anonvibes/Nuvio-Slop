//! Port of `DesktopBridgeRuntime.kt`. The HTTP/WebSocket server, token check, epoch gate and rpc mutex
//! live in the foundation (`crate::bridge`); this file keeps the runtime's own state and the dispatch
//! branches the Kotlin runtime answers itself (registered in `super::register`):
//! session.snapshot/signIn/signUp/guest/signOut, profiles.select, home.snapshot/refresh,
//! addons.snapshot/install/toggle/remove/refresh/refreshAll/move, library.snapshot/add/remove,
//! settings.snapshot, search.start, details.load, streams.load, random.pick, app.openExternal,
//! posters.resolve, downloads.enqueue/qualityOptions/startQuality/play, cloud.play, app.visibility, app.shutdown.
//! (playback.* belong to `player_runtime` per PORTING.md.)

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::app::App;
use crate::core::Core;

/// Delay before warming other profiles' manifest caches after the active profile settles.
pub const ADDON_MANIFEST_PREFETCH_DELAY_MS: u64 = 2_000;
/// Shortest gap between two Home events.
pub const HOME_EVENT_INTERVAL_MS: u64 = 500;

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
        todo!()
    }
    pub fn kids_id(&self) -> Option<String> {
        todo!()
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

pub struct DesktopBridgeRuntime {
    #[allow(dead_code)]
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
    pub request_jobs: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    pub request_queries: Mutex<HashMap<String, String>>,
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
            request_jobs: Mutex::new(HashMap::new()),
            request_queries: Mutex::new(HashMap::new()),
        }
    }

    /// Kotlin `epoch` (delegates to `core.bridge.epoch()`).
    pub fn epoch(&self) -> u64 {
        todo!()
    }

    /// Kotlin `updateProfileSync()`: starts collection/settings upload observers for a signed-in
    /// non-guest account and drives the sync lifecycle (watch source, profile pull, periodic pull).
    pub fn update_profile_sync(&self, app: &Arc<App>) {
        let _ = app;
        todo!()
    }

    /// Kotlin `sessionJson()`: the `session` topic / `session.snapshot` result.
    pub fn session_json(&self, app: &Arc<App>) -> Value {
        let _ = app;
        todo!()
    }

    /// Kotlin home coalescing: queue a Home payload; at most one event per HOME_EVENT_INTERVAL_MS,
    /// dropped if the epoch or source version changed, skipped if equal to the last one sent.
    pub fn emit_home(&self, app: &Arc<App>, data: Value) {
        let _ = (app, data);
        todo!()
    }

    /// Kotlin `emit(topic, data)` with Kids sanitizing and Plex art rewriting applied.
    pub fn emit(&self, app: &Arc<App>, topic: &str, data: Value) {
        let _ = (app, topic, data);
        todo!()
    }

    /// Registers a stream the screens may later play; returns its bridge id.
    pub fn register_stream(&self, record: StreamRecord) -> String {
        let _ = record;
        todo!()
    }

    /// Looks up a stream registered by `streams.load`.
    pub fn stream(&self, id: &str) -> Option<StreamRecord> {
        let _ = id;
        todo!()
    }

    /// Kotlin `appVisible`.
    pub fn is_app_visible(&self) -> bool {
        todo!()
    }
}
