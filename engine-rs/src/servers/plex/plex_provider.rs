//! Port of PlexProvider.kt, PlexClient.kt, PlexMapper.kt.

use std::sync::Arc;

use async_trait::async_trait;

use crate::core::Core;
use crate::servers::server_models::*;
use crate::servers::server_provider::{ServerCapability, ServerProvider, ServerResult};

use super::plex_account_client::PlexAccountClient;
use super::plex_models::*;

pub const PLEX_PROVIDER_ID: &str = "plex";

pub struct PlexProvider {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub account: PlexAccountClient,
}

impl PlexProvider {
    pub fn new(core: Arc<Core>) -> Self {
        Self { account: PlexAccountClient::new(core.clone()), core }
    }

    pub async fn machine_id(&self, address: &str) -> Option<String> {
        todo!("{address}")
    }

    pub async fn reach(&self, server: &PlexServer) -> PlexServer {
        todo!("{:?}", server)
    }

    pub fn sign_in_with(&self, server: &PlexServer, user: &PlexAccount) -> ServerSignIn {
        todo!("{:?} {:?}", server, user)
    }

    pub async fn server_for(&self, user: &PlexAccount, owner: &PlexAccount, server: &PlexServer) -> ServerResult<PlexServer> {
        todo!("{:?} {:?} {:?}", user, owner, server)
    }
}

#[async_trait]
impl ServerProvider for PlexProvider {
    fn id(&self) -> &str {
        PLEX_PROVIDER_ID
    }
    fn display_name(&self) -> &str {
        "Plex"
    }
    fn capabilities(&self) -> &[ServerCapability] {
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
