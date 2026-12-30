//! Port of ServerRepository.kt.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::server_models::*;
use super::server_provider::{ServerProvider, ServerResult};
use super::server_sync::{ServerSyncSnapshot, SyncedServer};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ServersUiState {
    pub connections: Vec<ServerConnection>,
    pub failures: BTreeMap<String, ServerFailure>,
    pub revision: i32,
}

impl ServersUiState {
    pub fn enabled_connections(&self) -> Vec<ServerConnection> {
        self.connections.iter().filter(|c| c.enabled).cloned().collect()
    }
}

pub fn profile_scoped_device_id(client_id: &str, profile_id: i32) -> String {
    todo!("{client_id} {profile_id}")
}

pub struct ServerRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<ServersUiState>,
}

impl ServerRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(ServersUiState::default()) }
    }

    pub fn ensure_loaded(&self) {
        todo!()
    }

    pub fn on_profile_changed(&self) {
        todo!()
    }

    pub fn profile_device_id(&self, client_id: &str) -> String {
        todo!("{client_id}")
    }

    pub fn clear_local_state(&self) {
        todo!()
    }

    pub fn remove_profile(&self, profile_id: i32) {
        todo!("{profile_id}")
    }

    pub fn connection(&self, connection_id: &str) -> Option<ServerConnection> {
        todo!("{connection_id}")
    }

    pub fn enabled_connections(&self) -> Vec<ServerConnection> {
        todo!()
    }

    pub fn provider(&self, connection: &ServerConnection) -> Option<Arc<dyn ServerProvider>> {
        todo!("{}", connection.id)
    }

    pub fn source_label(&self, connection: &ServerConnection) -> String {
        todo!("{}", connection.id)
    }

    pub fn session(&self, connection_id: &str) -> Option<ServerSession> {
        todo!("{connection_id}")
    }

    /// Kotlin `withSession`-style call: runs `block` with a session, renewing the token once on auth failure.
    pub async fn call<T, F, Fut>(&self, connection_id: &str, block: F) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let _ = &block;
        todo!("{connection_id}")
    }

    pub async fn call_for_playback<T, F, Fut>(&self, connection_id: &str, block: F) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let _ = &block;
        todo!("{connection_id}")
    }

    /// Kotlin `connect(provider, address, username, password)`.
    pub async fn connect_with_password(&self, provider: Arc<dyn ServerProvider>, address: &str, username: &str, password: &str) -> ServerResult<ServerConnection> {
        todo!("{} {address} {username} {}", provider.id(), password.len())
    }

    /// Kotlin `connect(provider, signIn)`.
    pub async fn connect<F, Fut>(&self, provider: Arc<dyn ServerProvider>, sign_in: F) -> ServerResult<ServerConnection>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = ServerResult<ServerSignIn>> + Send,
    {
        let _ = sign_in;
        todo!("{}", provider.id())
    }

    pub async fn refresh_libraries(&self, connection_id: &str) -> ServerResult<()> {
        todo!("{connection_id}")
    }

    pub fn set_library_selected(&self, connection_id: &str, library_id: &str, selected: bool) {
        todo!("{connection_id} {library_id} {selected}")
    }

    pub fn set_catalog_metadata(&self, connection_id: &str, enabled: bool) {
        todo!("{connection_id} {enabled}")
    }

    pub fn set_import_watch_state(&self, connection_id: &str, enabled: bool) {
        todo!("{connection_id} {enabled}")
    }

    pub fn set_enabled(&self, connection_id: &str, enabled: bool) {
        todo!("{connection_id} {enabled}")
    }

    pub fn remove(&self, connection_id: &str) {
        todo!("{connection_id}")
    }

    pub fn sync_snapshot(&self, profile_id: i32) -> Option<ServerSyncSnapshot> {
        todo!("{profile_id}")
    }

    pub fn apply_sync(&self, snapshot: &ServerSyncSnapshot, servers: &[SyncedServer], keys: &BTreeSet<String>) -> bool {
        todo!("{} {} {}", snapshot.profile_id, servers.len(), keys.len())
    }

    pub fn mark_pushed(&self, snapshot: &ServerSyncSnapshot) {
        todo!("{}", snapshot.profile_id)
    }
}
