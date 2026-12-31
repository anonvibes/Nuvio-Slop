//! Area `servers`. See engine-rs/PORTING.md before adding code here.
//! Kotlin: features/servers (+ emby, jellyfin, mediabrowser, plex, silo) and desktop-bridge
//! ServersBridge, ServerSignInBridge, PlexArtProxy.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub(crate) mod http_util;
pub mod mediabrowser;
pub mod plex;
pub mod plex_art_proxy;
pub mod server_catalog;
pub mod server_matcher;
pub mod server_messages;
pub mod server_models;
pub mod server_playback;
pub mod server_provider;
pub mod server_repository;
pub mod server_sign_in_bridge;
pub(crate) mod plex_sign_in_flow;
pub(crate) mod silo_sign_in_flow;
pub mod server_storage;
pub mod server_streams;
pub mod server_sync;
pub mod server_user_state_projection;
pub mod server_watched;
pub mod servers_bridge;
pub mod silo;

pub use mediabrowser::*;
pub use plex::*;
pub use plex_art_proxy::PlexArtProxy;
pub use server_catalog::*;
pub use server_matcher::*;
pub use server_messages::*;
pub use server_models::*;
pub use server_playback::*;
pub use server_provider::*;
pub use server_repository::*;
pub use server_sign_in_bridge::ServerSignInBridge;
pub use server_storage::ServerStorage;
pub use server_streams::*;
pub use server_sync::*;
pub use server_user_state_projection::*;
pub use server_watched::*;
pub use silo::*;

/// Every Kotlin `object` of the area, as `app.servers.<snake_case_name>`.
pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub server_repository: ServerRepository,
    pub server_storage: ServerStorage,
    pub server_providers: ServerProviders,
    pub server_catalog: ServerCatalog,
    pub server_playback: ServerPlayback,
    pub server_streams: ServerStreams,
    pub server_watched: ServerWatched,
    pub server_user_state_projection: ServerUserStateProjection,
    /// Kotlin `ServerMatcher.shared`.
    pub server_matcher: ServerMatcher,
    pub refused_server_types: RefusedServerTypes,
    pub plex_provider: Arc<PlexProvider>,
    pub silo_provider: Arc<SiloProvider>,
    pub jellyfin_provider: Arc<JellyfinProvider>,
    pub emby_provider: Arc<EmbyProvider>,
    pub server_sign_in_bridge: ServerSignInBridge,
    pub plex_art_proxy: PlexArtProxy,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        let plex_provider = Arc::new(PlexProvider::new(core.clone()));
        let silo_provider = Arc::new(SiloProvider::new(core.clone()));
        let jellyfin_provider = Arc::new(MediaBrowserProvider::jellyfin(core.clone()));
        let emby_provider = Arc::new(MediaBrowserProvider::emby(core.clone()));
        let registered: Vec<Arc<dyn ServerProvider>> = vec![
            jellyfin_provider.clone(),
            emby_provider.clone(),
            plex_provider.clone(),
            silo_provider.clone(),
        ];
        Self {
            server_repository: ServerRepository::new(core.clone()),
            server_storage: ServerStorage::new(core.clone()),
            server_providers: ServerProviders::new(registered),
            server_catalog: ServerCatalog::new(core.clone()),
            server_playback: ServerPlayback::new(core.clone()),
            server_streams: ServerStreams::new(core.clone()),
            server_watched: ServerWatched::new(core.clone()),
            server_user_state_projection: ServerUserStateProjection::new(core.clone()),
            server_matcher: ServerMatcher::new(core.clone()),
            refused_server_types: RefusedServerTypes::new(Box::new(crate::core::time::now_millis)),
            plex_provider,
            silo_provider,
            jellyfin_provider,
            emby_provider,
            server_sign_in_bridge: ServerSignInBridge::default(),
            plex_art_proxy: PlexArtProxy::default(),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    servers_bridge::register(app, bridge);
    plex_art_proxy::register(app, bridge);
}

#[cfg(test)]
mod provider_tests;
