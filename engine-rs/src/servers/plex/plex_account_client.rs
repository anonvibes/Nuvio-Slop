//! Port of PlexAccountClient.kt. Base URLs are fields so tests can point them at a FakeServer.

use std::future::Future;
use std::sync::Arc;

use crate::core::Core;

use super::plex_models::*;
use crate::servers::server_provider::ServerResult;

pub const PLEX_TV_URL: &str = "https://plex.tv";
pub const PLEX_APP_URL: &str = "https://app.plex.tv";

pub struct PlexAccountClient {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub base_url: String,
    pub auth_url: String,
}

impl PlexAccountClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, base_url: PLEX_TV_URL.to_string(), auth_url: PLEX_APP_URL.to_string() }
    }

    pub async fn start_pin(&self, strong: bool) -> ServerResult<PlexPin> {
        todo!("{strong}")
    }

    pub fn auth_page(&self, pin: &PlexPin) -> String {
        todo!("{}", pin.id)
    }

    pub async fn check_pin(&self, pin: &PlexPin) -> ServerResult<PlexPinStatus> {
        todo!("{}", pin.id)
    }

    pub async fn account(&self, token: &str) -> ServerResult<PlexAccount> {
        todo!("{}", token.len())
    }

    pub async fn servers(&self, token: &str) -> ServerResult<Vec<PlexServer>> {
        todo!("{}", token.len())
    }

    pub async fn home_users(&self, account: &PlexAccount) -> ServerResult<Vec<PlexHomeUser>> {
        todo!("{}", account.id)
    }

    pub async fn switch_user(&self, account: &PlexAccount, user: &PlexHomeUser, pin: Option<&str>) -> ServerResult<Option<PlexAccount>> {
        todo!("{} {} {}", account.id, user.id, pin.is_some())
    }

    pub async fn reach<F, Fut>(&self, server: &PlexServer, machine_id: F) -> PlexServer
    where
        F: Fn(String) -> Fut + Send + Sync,
        Fut: Future<Output = Option<String>> + Send,
    {
        let _ = &machine_id;
        todo!("{}", server.machine_id)
    }
}
