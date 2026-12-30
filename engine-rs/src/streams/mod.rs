//! Area `streams`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: features/streams, features/plugins (+ runtime), PluginsBridge, StreamSelectionBridge.
#![allow(non_camel_case_types)]

pub mod plugin_crypto;
pub mod plugin_dom;
pub mod plugin_models;
pub mod plugin_repository;
pub mod plugin_runtime;
pub mod stream_auto_play;
pub mod stream_badges;
pub mod stream_bridges;
pub mod stream_helpers;
pub mod stream_link_cache;
pub mod stream_models;
pub mod streams_repository;

pub use plugin_crypto::*;
pub use plugin_models::*;
pub use plugin_repository::*;
pub use plugin_runtime::*;
pub use stream_auto_play::*;
pub use stream_badges::*;
pub use stream_bridges::*;
pub use stream_helpers::*;
pub use stream_link_cache::*;
pub use stream_models::*;
pub use streams_repository::*;

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

/// Every Kotlin object of this area, as `app.streams.<object_name>`.
pub struct Service {
    core: Arc<Core>,
    pub streams_repository: StreamsRepository,
    pub stream_search_sessions: StreamSearchSessions,
    pub plugin_repository: PluginRepository,
    pub stream_badge_settings_repository: StreamBadgeSettingsRepository,
    pub stream_link_cache_repository: StreamLinkCacheRepository,
    pub binge_group_cache_repository: BingeGroupCacheRepository,
    pub stream_context_store: StreamContextStore,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            streams_repository: StreamsRepository::new(core.clone()),
            stream_search_sessions: StreamSearchSessions::new(core.clone()),
            plugin_repository: PluginRepository::new(core.clone()),
            stream_badge_settings_repository: StreamBadgeSettingsRepository::new(core.clone()),
            stream_link_cache_repository: StreamLinkCacheRepository::new(core.clone()),
            binge_group_cache_repository: BingeGroupCacheRepository::new(core.clone()),
            stream_context_store: StreamContextStore::default(),
            core,
        }
    }

    /// PluginsBridge snapshot (topic "plugins"); stage 2.
    pub fn plugins_snapshot_json(&self) -> serde_json::Value { plugins_snapshot(&self.plugin_repository.ui_state.value()) }
    /// StreamSelectionBridge snapshot (topic "streams"); stage 2.
    pub fn streams_snapshot_json(&self) -> serde_json::Value { selection_snapshot(&self.core.app()) }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Registers the PluginsBridge and StreamSelectionBridge methods and topics.
pub fn register(app: &Arc<App>, bridge: &Bridge) { register_bridges(app, bridge) }
