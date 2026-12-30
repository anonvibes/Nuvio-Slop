//! Port of ServerSync.kt.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::server_models::{default_true, ServerConnection};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncedServer {
    pub id: String,
    #[serde(rename = "provider_id")]
    pub provider_id: String,
    pub name: String,
    pub address: String,
    #[serde(rename = "remote_server_id")]
    pub remote_server_id: String,
    #[serde(rename = "remote_user_id")]
    pub remote_user_id: String,
    #[serde(rename = "user_name")]
    pub user_name: String,
    pub token: String,
    #[serde(default)]
    pub libraries: Vec<SyncedLibrary>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(rename = "use_catalog_metadata", default)]
    pub use_catalog_metadata: bool,
    #[serde(rename = "import_watch_state", default)]
    pub import_watch_state: Option<bool>,
}

impl SyncedServer {
    pub fn key(&self) -> String {
        server_key(&self.provider_id, &self.remote_server_id, &self.remote_user_id)
    }
}

impl std::fmt::Debug for SyncedServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SyncedServer(id={}, provider={})", self.id, self.provider_id)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncedLibrary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSyncState {
    #[serde(default)]
    pub pending_push: bool,
    #[serde(default)]
    pub synced_keys: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerSyncSnapshot {
    pub profile_id: i32,
    pub version: i64,
    pub servers: Vec<SyncedServer>,
    pub pending_push: bool,
    pub synced_keys: Option<std::collections::BTreeSet<String>>,
}

/// Kotlin `RefusedServerTypes`: provider ids the account backend refused, left out for a while.
pub struct RefusedServerTypes {
    now: Box<dyn Fn() -> i64 + Send + Sync>,
    refused_at: parking_lot::Mutex<std::collections::HashMap<String, i64>>,
}

impl RefusedServerTypes {
    pub fn new(now: Box<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self { now, refused_at: Default::default() }
    }

    pub fn is_refused(&self, provider_id: &str) -> bool {
        let _ = (&self.now, &self.refused_at);
        todo!("{provider_id}")
    }

    pub async fn upload<F, Fut>(&self, snapshot: ServerSyncSnapshot, send: F) -> anyhow::Result<ServerSyncSnapshot>
    where
        F: Fn(ServerSyncSnapshot) -> Fut + Send + Sync,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send,
    {
        let _ = (&snapshot, &send);
        todo!()
    }
}

/// Kotlin `List<SyncedServer>.toSyncPayload()`.
pub fn to_sync_payload(servers: &[SyncedServer]) -> Value {
    todo!("{}", servers.len())
}

pub fn server_key(provider_id: &str, remote_server_id: &str, remote_user_id: &str) -> String {
    todo!("{provider_id} {remote_server_id} {remote_user_id}")
}

pub fn merge_synced_servers(local: &[SyncedServer], remote: &[SyncedServer], synced_keys: Option<&std::collections::BTreeSet<String>>) -> Vec<SyncedServer> {
    todo!("{} {} {:?}", local.len(), remote.len(), synced_keys)
}

/// Kotlin `ServerConnection.toSynced(token)`.
pub fn to_synced(connection: &ServerConnection, token: &str) -> SyncedServer {
    todo!("{} {}", connection.id, token.len())
}

/// Kotlin `SyncedServer.toConnection(id, credentialRef)`.
pub fn to_connection(server: &SyncedServer, id: &str, credential_ref: &str) -> ServerConnection {
    todo!("{} {id} {credential_ref}", server.id)
}
