//! Port of MediaBrowserProvider.kt, MediaBrowserClient.kt, MediaBrowserMapper.kt, MediaBrowserModels.kt,
//! plus emby/EmbyProvider.kt and jellyfin/JellyfinProvider.kt (they only configure this provider).

use std::sync::Arc;

use crate::core::Core;
use crate::servers::server_models::*;
use crate::servers::server_provider::ServerResult;

pub const JELLYFIN_PROVIDER_ID: &str = "jellyfin";
pub const EMBY_PROVIDER_ID: &str = "emby";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaBrowserFlavor {
    Jellyfin,
    Emby,
}

pub fn server_failure_for(status: u16) -> ServerFailure {
    todo!("{status}")
}

pub struct MediaBrowserProvider {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub flavor: MediaBrowserFlavor,
    id: &'static str,
}

impl MediaBrowserProvider {
    pub fn jellyfin(core: Arc<Core>) -> Self {
        Self { core, flavor: MediaBrowserFlavor::Jellyfin, id: JELLYFIN_PROVIDER_ID }
    }

    pub fn emby(core: Arc<Core>) -> Self {
        Self { core, flavor: MediaBrowserFlavor::Emby, id: EMBY_PROVIDER_ID }
    }
}

/// Kotlin `object JellyfinProvider`.
pub type JellyfinProvider = MediaBrowserProvider;
/// Kotlin `object EmbyProvider`.
pub type EmbyProvider = MediaBrowserProvider;

#[async_trait::async_trait]
impl crate::servers::server_provider::ServerProvider for MediaBrowserProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        match self.flavor { MediaBrowserFlavor::Jellyfin => "Jellyfin", MediaBrowserFlavor::Emby => "Emby" }
    }
    fn capabilities(&self) -> &[crate::servers::server_provider::ServerCapability] {
        todo!()
    }
    fn minimum_version(&self) -> &str {
        todo!()
    }
    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        todo!("{:?}", session)
    }
    async fn library_page(&self, session: &ServerSession, library: &ServerLibrary, start: i32, limit: i32) -> ServerResult<ServerPage<ServerTitle>> {
        todo!("{:?} {} {start} {limit}", session, library.id)
    }
    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        todo!("{:?} {item_id}", session)
    }
    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        todo!("{:?} {item_id}", session)
    }
    async fn prepare_playback(&self, session: &ServerSession, request: &ServerPlaybackRequest) -> ServerResult<ServerPlaybackSession> {
        todo!("{:?} {:?}", session, request)
    }
}
