//! Port of ServerSync.kt.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::server_models::{default_true, ServerConnection, ServerLibrary, ServerMediaKind};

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

const RETRY_AFTER_MS: i64 = 24 * 60 * 60_000;
const REFUSED_PREFIX: &str = "Unsupported media server provider: ";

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
        let mut refused = self.refused_at.lock();
        match refused.get(provider_id) {
            None => false,
            Some(at) if (self.now)() - at < RETRY_AFTER_MS => true,
            Some(_) => {
                refused.remove(provider_id);
                false
            }
        }
    }

    /// Sends `snapshot` without any refused type and returns what the backend accepted.
    pub async fn upload<F, Fut>(&self, snapshot: ServerSyncSnapshot, send: F) -> anyhow::Result<ServerSyncSnapshot>
    where
        F: Fn(ServerSyncSnapshot) -> Fut + Send + Sync,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send,
    {
        let mut allowed = self.accepted(snapshot);
        loop {
            match send(allowed.clone()).await {
                Ok(()) => return Ok(allowed),
                Err(error) => {
                    let Some(provider) =
                        refused_provider(&error).filter(|id| allowed.servers.iter().any(|s| &s.provider_id == id))
                    else {
                        return Err(error);
                    };
                    self.refused_at.lock().insert(provider, (self.now)());
                    allowed = self.accepted(allowed);
                }
            }
        }
    }

    fn accepted(&self, mut snapshot: ServerSyncSnapshot) -> ServerSyncSnapshot {
        snapshot.servers.retain(|s| !self.is_refused(&s.provider_id));
        snapshot
    }
}

fn refused_provider(error: &anyhow::Error) -> Option<String> {
    error.chain().find_map(|cause| {
        // Debug too: the server's message may not be part of Display.
        let text = format!("{cause} {cause:?}");
        let rest = &text[text.find(REFUSED_PREFIX)? + REFUSED_PREFIX.len()..];
        let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
        (!id.is_empty()).then_some(id)
    })
}

/// Kotlin `List<SyncedServer>.toSyncPayload()`.
pub fn to_sync_payload(servers: &[SyncedServer]) -> Value {
    serde_json::to_value(servers).unwrap_or_else(|_| Value::Array(Vec::new()))
}

pub fn server_key(provider_id: &str, remote_server_id: &str, remote_user_id: &str) -> String {
    format!("{provider_id}|{remote_server_id}|{remote_user_id}")
}

pub fn merge_synced_servers(
    local: &[SyncedServer],
    remote: &[SyncedServer],
    synced_keys: Option<&std::collections::BTreeSet<String>>,
) -> Vec<SyncedServer> {
    let local_by_key: std::collections::HashMap<String, &SyncedServer> = local.iter().map(|s| (s.key(), s)).collect();
    let remote_keys: std::collections::HashSet<String> = remote.iter().map(|s| s.key()).collect();
    let mut result: Vec<SyncedServer> = remote
        .iter()
        .map(|server| match local_by_key.get(&server.key()) {
            Some(local) => SyncedServer {
                id: local.id.clone(),
                import_watch_state: server.import_watch_state.or(local.import_watch_state),
                ..server.clone()
            },
            None => server.clone(),
        })
        .collect();
    result.extend(
        local
            .iter()
            .filter(|s| {
                let key = s.key();
                !remote_keys.contains(&key) && synced_keys.map_or(true, |keys| !keys.contains(&key))
            })
            .cloned(),
    );
    result
}

/// Kotlin `ServerConnection.toSynced(token)`.
pub fn to_synced(connection: &ServerConnection, token: &str) -> SyncedServer {
    SyncedServer {
        id: connection.id.clone(),
        provider_id: connection.provider_id.clone(),
        name: connection.name.clone(),
        address: connection.address.clone(),
        remote_server_id: connection.remote_server_id.clone(),
        remote_user_id: connection.remote_user_id.clone(),
        user_name: connection.user_name.clone(),
        token: token.to_string(),
        libraries: connection
            .libraries
            .iter()
            .map(|l| SyncedLibrary {
                id: l.id.clone(),
                name: l.name.clone(),
                kind: l.kind.content_type().to_string(),
                selected: l.selected,
            })
            .collect(),
        enabled: connection.enabled,
        use_catalog_metadata: connection.use_catalog_metadata,
        import_watch_state: Some(connection.import_watch_state),
    }
}

/// Kotlin `SyncedServer.toConnection(id, credentialRef)`.
pub fn to_connection(server: &SyncedServer, id: &str, credential_ref: &str) -> ServerConnection {
    const KINDS: [ServerMediaKind; 4] =
        [ServerMediaKind::Movie, ServerMediaKind::Series, ServerMediaKind::Collection, ServerMediaKind::Mixed];
    ServerConnection {
        id: id.to_string(),
        provider_id: server.provider_id.clone(),
        name: server.name.clone(),
        address: server.address.clone(),
        remote_server_id: server.remote_server_id.clone(),
        remote_user_id: server.remote_user_id.clone(),
        user_name: server.user_name.clone(),
        credential_ref: credential_ref.to_string(),
        libraries: server
            .libraries
            .iter()
            .filter_map(|library| {
                let kind = KINDS.into_iter().find(|k| k.content_type() == library.kind)?;
                Some(ServerLibrary { id: library.id.clone(), name: library.name.clone(), kind, selected: library.selected })
            })
            .collect(),
        enabled: server.enabled,
        use_catalog_metadata: server.use_catalog_metadata,
        import_watch_state: server.import_watch_state.unwrap_or(false),
    }
}

/// Port of RefusedServerTypesTest.
#[cfg(test)]
mod refused_tests {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    use parking_lot::Mutex;

    use super::*;

    fn server(provider: &str, id: &str) -> SyncedServer {
        SyncedServer {
            id: id.into(),
            provider_id: provider.into(),
            name: "Box".into(),
            address: format!("https://{id}.example"),
            remote_server_id: format!("server-{id}"),
            remote_user_id: "user".into(),
            user_name: "viewer".into(),
            token: format!("token-{id}"),
            libraries: Vec::new(),
            enabled: true,
            use_catalog_metadata: false,
            import_watch_state: None,
        }
    }

    fn snapshot(providers: &[(&str, &str)]) -> ServerSyncSnapshot {
        ServerSyncSnapshot {
            profile_id: 2,
            version: 7,
            servers: providers.iter().map(|(p, id)| server(p, id)).collect(),
            pending_push: true,
            synced_keys: None,
        }
    }

    type Sent = Arc<Mutex<Vec<Vec<String>>>>;

    fn providers(snapshot: &ServerSyncSnapshot) -> Vec<String> {
        snapshot.servers.iter().map(|s| s.provider_id.clone()).collect()
    }

    async fn send(
        refused: &RefusedServerTypes,
        list: ServerSyncSnapshot,
        backend_refuses: &'static [&'static str],
        sent: &Sent,
    ) -> anyhow::Result<ServerSyncSnapshot> {
        let sent = sent.clone();
        refused
            .upload(list, move |upload| {
                sent.lock().push(providers(&upload));
                let answer = match upload.servers.iter().find(|s| backend_refuses.contains(&s.provider_id.as_str())) {
                    Some(s) => Err(anyhow::anyhow!("Unsupported media server provider: {}\nURL: https://api.example", s.provider_id)),
                    None => Ok(()),
                };
                std::future::ready(answer)
            })
            .await
    }

    #[tokio::test]
    async fn a_refused_type_is_left_out_and_retried_after_a_day() {
        let clock = Arc::new(AtomicI64::new(1_000));
        let time = clock.clone();
        let refused = RefusedServerTypes::new(Box::new(move || time.load(Ordering::SeqCst)));
        let sent = Sent::default();
        let all = [("jellyfin", "a"), ("plex", "b"), ("silo", "c")];

        let uploaded = send(&refused, snapshot(&all), &["plex", "silo"], &sent).await.unwrap();
        assert_eq!(providers(&uploaded), ["jellyfin"]);
        assert_eq!((uploaded.profile_id, uploaded.version), (2, 7));
        assert_eq!(sent.lock().len(), 3);

        sent.lock().clear();
        clock.fetch_add(23 * 3_600_000, Ordering::SeqCst);
        assert!(refused.is_refused("plex"));
        send(&refused, snapshot(&all[..2]), &["plex"], &sent).await.unwrap();
        assert_eq!(*sent.lock(), vec![vec!["jellyfin".to_string()]]);

        sent.lock().clear();
        clock.fetch_add(2 * 3_600_000, Ordering::SeqCst);
        assert!(!refused.is_refused("plex"));
        send(&refused, snapshot(&all[..2]), &[], &sent).await.unwrap();
        assert_eq!(*sent.lock(), vec![vec!["jellyfin".to_string(), "plex".to_string()]]);
    }

    #[tokio::test]
    async fn an_accepted_list_is_sent_once() {
        let refused = RefusedServerTypes::new(Box::new(|| 1_000));
        let sent = Sent::default();
        let list = snapshot(&[("jellyfin", "a"), ("plex", "b")]);

        let uploaded = send(&refused, list.clone(), &[], &sent).await.unwrap();

        assert_eq!(*sent.lock(), vec![vec!["jellyfin".to_string(), "plex".to_string()]]);
        assert_eq!(uploaded.servers, list.servers);
    }

    #[tokio::test]
    async fn finds_the_name_in_a_cause() {
        let refused = RefusedServerTypes::new(Box::new(|| 1_000));
        let sent = Sent::default();
        let record = sent.clone();

        refused
            .upload(snapshot(&[("jellyfin", "a"), ("plex", "b")]), move |upload| {
                record.lock().push(providers(&upload));
                let answer = if upload.servers.iter().any(|s| s.provider_id == "plex") {
                    Err(anyhow::anyhow!("Unsupported media server provider: plex").context("Request failed"))
                } else {
                    Ok(())
                };
                std::future::ready(answer)
            })
            .await
            .unwrap();

        assert_eq!(*sent.lock(), vec![vec!["jellyfin".to_string(), "plex".to_string()], vec!["jellyfin".to_string()]]);
    }

    #[tokio::test]
    async fn other_failures_are_left_for_the_caller() {
        let refused = RefusedServerTypes::new(Box::new(|| 0));
        let too_many = refused
            .upload(snapshot(&[("plex", "b")]), |_| std::future::ready(Err(anyhow::anyhow!("Too many media servers"))))
            .await;
        assert_eq!(too_many.unwrap_err().to_string(), "Too many media servers");
        assert!(!refused.is_refused("plex"));

        // A refusal naming a type that was not sent is not swallowed.
        let unknown = refused
            .upload(snapshot(&[("jellyfin", "a")]), |_| {
                std::future::ready(Err(anyhow::anyhow!("Unsupported media server provider: plex")))
            })
            .await;
        assert!(unknown.is_err());
    }
}
