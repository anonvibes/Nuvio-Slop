//! Port of ServerRepository.kt.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rand::Rng;

use crate::core::{log, Core, StateFlow};

use super::server_models::*;
use super::server_provider::{ServerProvider, ServerResult};
use super::server_sync::{server_key, to_connection, to_synced, ServerSyncSnapshot, ServerSyncState, SyncedServer};

const MAX_ACCOUNT_TOKEN_LENGTH: usize = 1024;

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
    if profile_id == 1 {
        client_id.to_string()
    } else {
        format!("{client_id}-p{profile_id}")
    }
}

#[derive(Default)]
struct Inner {
    loaded_profile_id: Option<i32>,
    tokens: HashMap<String, String>,
    sync_state: ServerSyncState,
    local_version: i64,
    renewals: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}

pub struct ServerRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<ServersUiState>,
    /// Kotlin `localChanges`: profile id of a change made on this device.
    pub local_changes: tokio::sync::broadcast::Sender<i32>,
    generation: AtomicU64,
    revision: AtomicI64,
    inner: Mutex<Inner>,
}

impl ServerRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(ServersUiState::default()),
            local_changes: tokio::sync::broadcast::channel(8).0,
            generation: AtomicU64::new(0),
            revision: AtomicI64::new(0),
            inner: Mutex::new(Inner::default()),
        }
    }

    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    fn loaded_profile_id(&self) -> Option<i32> {
        self.inner.lock().loaded_profile_id
    }

    fn next_revision(&self) -> i32 {
        (self.revision.fetch_add(1, Ordering::SeqCst) + 1) as i32
    }

    pub fn ensure_loaded(&self) {
        let profile_id = self.active_profile_id();
        if self.loaded_profile_id() != Some(profile_id) {
            self.load(profile_id);
        }
    }

    pub fn on_profile_changed(&self) {
        self.load(self.active_profile_id());
    }

    pub fn profile_device_id(&self, client_id: &str) -> String {
        let profile_id = self.loaded_profile_id().unwrap_or_else(|| self.active_profile_id());
        profile_scoped_device_id(client_id, profile_id)
    }

    pub fn clear_local_state(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        {
            let mut inner = self.inner.lock();
            inner.tokens.clear();
            inner.loaded_profile_id = None;
            inner.sync_state = ServerSyncState::default();
        }
        self.core.app().servers.server_storage.clear();
        let revision = self.next_revision();
        self.ui_state.set(ServersUiState { revision, ..Default::default() });
        self.core.app().servers.server_matcher.clear();
    }

    fn read_key(&self, key: &str) -> Option<String> {
        self.core.app().servers.server_storage.read(key)
    }

    /// A failed save is only logged (Kotlin `runCatching`); false then.
    fn write_key(&self, key: &str, value: Option<&str>) -> bool {
        self.core.app().servers.server_storage.try_write(key, value)
    }

    pub fn remove_profile(&self, profile_id: i32) {
        for connection in self.read_connections(profile_id) {
            self.delete_credential(&connection.credential_ref);
        }
        self.write_key(&connections_key(profile_id), None);
        self.write_key(&sync_key(profile_id), None);
        if self.loaded_profile_id() == Some(profile_id) {
            self.load(profile_id);
        }
    }

    pub fn connection(&self, connection_id: &str) -> Option<ServerConnection> {
        self.ensure_loaded();
        self.ui_state.with(|s| s.connections.iter().find(|c| c.id == connection_id).cloned())
    }

    pub fn enabled_connections(&self) -> Vec<ServerConnection> {
        self.ensure_loaded();
        self.ui_state.with(|s| s.enabled_connections())
    }

    pub fn provider(&self, connection: &ServerConnection) -> Option<Arc<dyn ServerProvider>> {
        self.core.app().servers.server_providers.for_id(Some(&connection.provider_id))
    }

    pub fn source_label(&self, connection: &ServerConnection) -> String {
        let name = self
            .provider(connection)
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| connection.provider_id.clone());
        format!("{name} \u{b7} {}", connection.name)
    }

    pub fn session(&self, connection_id: &str) -> Option<ServerSession> {
        let connection = self.connection(connection_id).filter(|c| c.enabled)?;
        let token = self.token(&connection.credential_ref)?;
        Some(ServerSession { connection, token })
    }

    /// Kotlin `withSession`-style call: runs `block` with a session, renewing the token once on auth failure.
    pub async fn call<T, F, Fut>(&self, connection_id: &str, block: F) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let started_generation = self.generation.load(Ordering::SeqCst);
        let connection =
            self.connection(connection_id).ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        if !connection.enabled {
            return Err(ServerException::new(ServerFailure::Unreachable, None));
        }
        let session = self.session(connection_id).ok_or_else(|| ServerException::new(ServerFailure::AuthRequired, None))?;
        let provider =
            self.provider(&session.connection).ok_or_else(|| ServerException::new(ServerFailure::Unsupported, None))?;
        match self.run_renewing(provider, session, &block).await {
            Ok(value) => {
                if started_generation != self.generation.load(Ordering::SeqCst) {
                    // Kotlin CancellationException: the answer belongs to another server list.
                    return Err(scope_changed());
                }
                self.set_failure(connection_id, None);
                Ok(value)
            }
            Err(error) => {
                if started_generation == self.generation.load(Ordering::SeqCst)
                    && matches!(error.failure, ServerFailure::AuthRequired | ServerFailure::Unreachable)
                {
                    self.set_failure(connection_id, Some(error.failure));
                }
                Err(error)
            }
        }
    }

    /// For a play already running (by connection id): renews like `call`, leaves the failure state alone.
    pub async fn call_for_playback<T, F, Fut>(&self, connection_id: &str, block: F) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let session = self.session(connection_id).ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        self.call_started(&session, block).await
    }

    /// Kotlin `callForPlayback(started, block)`: carries on when the server list changes and uses `started`
    /// when its connection is gone.
    pub async fn call_started<T, F, Fut>(&self, started: &ServerSession, block: F) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let session = self.session(&started.connection.id).unwrap_or_else(|| started.clone());
        let provider =
            self.provider(&session.connection).ok_or_else(|| ServerException::new(ServerFailure::Unsupported, None))?;
        self.run_renewing(provider, session, &block).await
    }

    /// Renews ahead of time when due, and once more if the server still rejects the token.
    async fn run_renewing<T, F, Fut>(
        &self,
        provider: Arc<dyn ServerProvider>,
        session: ServerSession,
        block: &F,
    ) -> ServerResult<T>
    where
        F: Fn(Arc<dyn ServerProvider>, ServerSession) -> Fut + Send + Sync,
        Fut: Future<Output = ServerResult<T>> + Send,
        T: Send,
    {
        let current = if provider.renewal_due(&session) {
            // The current token is kept when the server can't be asked right now.
            match self.renewed(&provider, &session, None).await {
                Ok(renewed) => renewed.unwrap_or(session),
                Err(error) if error.failure == ServerFailure::AuthRequired => return Err(error),
                Err(_) => session,
            }
        } else {
            session
        };
        match block(provider.clone(), current.clone()).await {
            Err(error) if error.failure == ServerFailure::AuthRequired => {
                match self.renewed(&provider, &current, Some(&error)).await? {
                    Some(renewed) => block(provider, renewed).await,
                    None => Err(error),
                }
            }
            other => other,
        }
    }

    /// One renewal at a time per connection: a call that waited gets the token the first one saved.
    async fn renewed(
        &self,
        provider: &Arc<dyn ServerProvider>,
        session: &ServerSession,
        failure: Option<&ServerException>,
    ) -> ServerResult<Option<ServerSession>> {
        let connection_id = session.connection.id.clone();
        let mutex = self.inner.lock().renewals.entry(connection_id.clone()).or_default().clone();
        let _guard = mutex.lock().await;
        let Some(latest) = self.session(&connection_id) else { return Ok(None) };
        if latest.token != session.token {
            return Ok(Some(latest));
        }
        let Some(profile_id) = self.loaded_profile_id() else { return Ok(None) };
        let Some(token) = provider.renew_token(&latest, failure).await? else { return Ok(None) };
        if !self.replace_token(profile_id, &latest.connection, &latest.token, &token) {
            return Ok(None);
        }
        Ok(Some(ServerSession { connection: latest.connection, token }))
    }

    /// Saves `token` only while `profile_id` is loaded and the connection still holds `previous`.
    fn replace_token(&self, profile_id: i32, connection: &ServerConnection, previous: &str, token: &str) -> bool {
        let stored = self.read_credential(&connection.credential_ref);
        {
            let mut inner = self.inner.lock();
            let current = inner.tokens.get(&connection.credential_ref).cloned().or(stored);
            if inner.loaded_profile_id != Some(profile_id) || current.as_deref() != Some(previous) {
                return false;
            }
            log::add_secret(token);
            // Memory changes only once the new token is on disk.
            if !self.write_key(&credential_key(&connection.credential_ref), Some(token)) {
                return false;
            }
            inner.tokens.insert(connection.credential_ref.clone(), token.to_string());
        }
        if self.provider(connection).map_or(true, |p| p.renewal_changes_account(previous, token)) {
            {
                let mut inner = self.inner.lock();
                inner.sync_state.pending_push = true;
                inner.local_version += 1;
            }
            self.persist_sync_state();
            let _ = self.local_changes.send(profile_id);
        }
        true
    }

    /// Kotlin `connect(provider, address, username, password)`.
    pub async fn connect_with_password(
        &self,
        provider: Arc<dyn ServerProvider>,
        address: &str,
        username: &str,
        password: &str,
    ) -> ServerResult<ServerConnection> {
        let signer = provider.clone();
        self.connect(provider, move || async move { signer.sign_in(address, username, password).await }).await
    }

    /// Kotlin `connect(provider, signIn)`.
    pub async fn connect<F, Fut>(&self, provider: Arc<dyn ServerProvider>, sign_in: F) -> ServerResult<ServerConnection>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = ServerResult<ServerSignIn>> + Send,
    {
        self.ensure_loaded();
        let started_generation = self.generation.load(Ordering::SeqCst);
        let profile_id = self.loaded_profile_id().unwrap_or_else(|| self.active_profile_id());
        let sign_in = sign_in().await?;
        let existing = self.ui_state.with(|s| {
            s.connections
                .iter()
                .find(|c| {
                    c.provider_id == provider.id()
                        && c.remote_server_id == sign_in.server_id
                        && c.remote_user_id == sign_in.user_id
                })
                .cloned()
        });
        let mut draft = ServerConnection {
            id: existing.as_ref().map(|c| c.id.clone()).unwrap_or_else(|| new_id("c")),
            provider_id: provider.id().to_string(),
            name: sign_in.server_name.clone(),
            address: sign_in.address.clone(),
            remote_server_id: sign_in.server_id.clone(),
            remote_user_id: sign_in.user_id.clone(),
            user_name: sign_in.user_name.clone(),
            credential_ref: new_id("k"),
            libraries: existing.as_ref().map(|c| c.libraries.clone()).unwrap_or_default(),
            enabled: true,
            use_catalog_metadata: existing.as_ref().is_some_and(|c| c.use_catalog_metadata),
            import_watch_state: existing.as_ref().is_some_and(|c| c.import_watch_state),
        };
        let libraries =
            provider.libraries(&ServerSession { connection: draft.clone(), token: sign_in.token.clone() }).await?;
        if started_generation != self.generation.load(Ordering::SeqCst) || Some(profile_id) != self.loaded_profile_id() {
            return Err(scope_changed());
        }
        draft.libraries = merge_libraries(existing.as_ref().map(|c| c.libraries.as_slice()).unwrap_or(&[]), libraries);
        self.store(draft.clone(), &sign_in.token);
        if let Some(existing) = existing {
            self.delete_credential(&existing.credential_ref);
        }
        Ok(draft)
    }

    pub(crate) fn store(&self, connection: ServerConnection, token: &str) {
        self.ensure_loaded();
        self.write_credential(&connection.credential_ref, token);
        let id = connection.id.clone();
        let mut connections = self.ui_state.value().connections;
        connections.retain(|c| c.id != id);
        connections.push(connection);
        self.save_connections(connections, true);
        self.set_failure(&id, None);
    }

    pub async fn refresh_libraries(&self, connection_id: &str) -> ServerResult<()> {
        let libraries = self
            .call(connection_id, |provider, session| async move { provider.libraries(&session).await })
            .await?;
        self.update_connection(connection_id, |c| {
            c.libraries = merge_libraries(&c.libraries, libraries.clone());
        });
        Ok(())
    }

    pub fn set_library_selected(&self, connection_id: &str, library_id: &str, selected: bool) {
        self.update_connection(connection_id, |c| {
            for library in c.libraries.iter_mut().filter(|l| l.id == library_id) {
                library.selected = selected;
            }
        });
    }

    pub fn set_catalog_metadata(&self, connection_id: &str, enabled: bool) {
        self.update_connection(connection_id, |c| c.use_catalog_metadata = enabled);
    }

    pub fn set_import_watch_state(&self, connection_id: &str, enabled: bool) {
        self.update_connection(connection_id, |c| c.import_watch_state = enabled);
    }

    pub fn set_enabled(&self, connection_id: &str, enabled: bool) {
        self.update_connection(connection_id, |c| c.enabled = enabled);
    }

    pub fn remove(&self, connection_id: &str) {
        let Some(connection) = self.connection(connection_id) else { return };
        let session = self.session(connection_id);
        let mut connections = self.ui_state.value().connections;
        connections.retain(|c| c.id != connection_id);
        self.save_connections(connections, true);
        self.delete_credential(&connection.credential_ref);
        self.set_failure(connection_id, None);
        if let (Some(session), Some(provider)) = (session, self.provider(&connection)) {
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(5), provider.sign_out(&session)).await;
            });
        }
    }

    pub fn sync_snapshot(&self, profile_id: i32) -> Option<ServerSyncSnapshot> {
        self.ensure_loaded();
        if self.loaded_profile_id() != Some(profile_id) {
            return None;
        }
        let servers = self
            .ui_state
            .value()
            .connections
            .iter()
            .filter_map(|connection| {
                let token = self.token(&connection.credential_ref)?;
                let token = self.provider(connection).map(|p| p.token_for_account(&token)).unwrap_or(token);
                (token.encode_utf16().count() <= MAX_ACCOUNT_TOKEN_LENGTH).then(|| to_synced(connection, &token))
            })
            .collect();
        let inner = self.inner.lock();
        Some(ServerSyncSnapshot {
            profile_id,
            version: inner.local_version,
            servers,
            pending_push: inner.sync_state.pending_push,
            synced_keys: inner.sync_state.synced_keys.as_ref().map(|k| k.iter().cloned().collect()),
        })
    }

    pub fn apply_sync(&self, snapshot: &ServerSyncSnapshot, servers: &[SyncedServer], keys: &BTreeSet<String>) -> bool {
        {
            let inner = self.inner.lock();
            if inner.loaded_profile_id != Some(snapshot.profile_id) || inner.local_version != snapshot.version {
                return false;
            }
        }
        let current = self.ui_state.value().connections;
        let current_by_key: HashMap<String, &ServerConnection> = current
            .iter()
            .map(|c| (server_key(&c.provider_id, &c.remote_server_id, &c.remote_user_id), c))
            .collect();
        let mut used_ids: HashSet<String> = HashSet::new();
        let mut changed = false;
        let mut connections: Vec<ServerConnection> = Vec::new();
        for server in servers {
            let local = current_by_key.get(&server.key()).copied();
            let credential_ref = local.map(|l| l.credential_ref.clone()).unwrap_or_else(|| new_id("k"));
            let id = match local {
                Some(local) => local.id.clone(),
                None if !current.iter().any(|c| c.id == server.id) && !used_ids.contains(&server.id) => server.id.clone(),
                None => new_id("c"),
            };
            used_ids.insert(id.clone());
            let local_token = local.and_then(|_| self.token(&credential_ref));
            let chosen = local_token
                .filter(|t| local.and_then(|l| self.provider(l)).is_some_and(|p| p.keeps_local_token(t, &server.token)))
                .unwrap_or_else(|| server.token.clone());
            if self.token(&credential_ref).as_deref() != Some(chosen.as_str()) {
                self.write_credential(&credential_ref, &chosen);
                if let Some(local) = local {
                    self.set_failure(&local.id, None);
                }
                changed = true;
            }
            connections.push(to_connection(server, &id, &credential_ref));
        }
        let offered: HashSet<String> = snapshot.servers.iter().map(|s| s.key()).collect();
        let device_only: Vec<ServerConnection> = current
            .iter()
            .filter(|c| {
                !used_ids.contains(&c.id)
                    && !offered.contains(&server_key(&c.provider_id, &c.remote_server_id, &c.remote_user_id))
            })
            .cloned()
            .collect();
        used_ids.extend(device_only.iter().map(|c| c.id.clone()));
        connections.extend(device_only);
        for removed in current.iter().filter(|c| !used_ids.contains(&c.id)) {
            self.delete_credential(&removed.credential_ref);
            self.set_failure(&removed.id, None);
        }
        self.inner.lock().sync_state =
            ServerSyncState { pending_push: false, synced_keys: Some(keys.iter().cloned().collect()) };
        if changed || connections != current {
            self.save_connections(connections, false);
        }
        self.persist_sync_state();
        true
    }

    pub fn mark_pushed(&self, snapshot: &ServerSyncSnapshot) {
        {
            let mut inner = self.inner.lock();
            if inner.loaded_profile_id != Some(snapshot.profile_id) {
                return;
            }
            inner.sync_state = ServerSyncState {
                pending_push: inner.sync_state.pending_push && inner.local_version != snapshot.version,
                synced_keys: Some(snapshot.servers.iter().map(|s| s.key()).collect()),
            };
        }
        self.persist_sync_state();
    }

    fn load(&self, profile_id: i32) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let sync_state = self.read_sync_state(profile_id);
        {
            let mut inner = self.inner.lock();
            inner.tokens.clear();
            inner.loaded_profile_id = Some(profile_id);
            inner.sync_state = sync_state;
        }
        self.core.app().servers.server_matcher.clear();
        let connections = self.read_connections(profile_id);
        let revision = self.next_revision();
        self.ui_state.set(ServersUiState { connections, revision, failures: BTreeMap::new() });
    }

    fn update_connection(&self, connection_id: &str, transform: impl Fn(&mut ServerConnection)) {
        self.ensure_loaded();
        let mut connections = self.ui_state.value().connections;
        for connection in connections.iter_mut().filter(|c| c.id == connection_id) {
            transform(connection);
        }
        self.save_connections(connections, true);
    }

    fn save_connections(&self, connections: Vec<ServerConnection>, local: bool) {
        let Some(profile_id) = self.loaded_profile_id() else { return };
        if local {
            {
                let mut inner = self.inner.lock();
                inner.sync_state.pending_push = true;
                inner.local_version += 1;
            }
            self.persist_sync_state();
        }
        match serde_json::to_string(&connections) {
            Ok(text) => {
                self.write_key(&connections_key(profile_id), Some(&text));
            }
            Err(_) => log::line("ServerRepository", "Unable to save server connections"),
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        let revision = self.next_revision();
        self.ui_state.modify(|s| {
            s.connections = connections;
            s.revision = revision;
        });
        if local {
            let _ = self.local_changes.send(profile_id);
        }
    }

    fn persist_sync_state(&self) {
        let (profile_id, state) = {
            let inner = self.inner.lock();
            let Some(profile_id) = inner.loaded_profile_id else { return };
            (profile_id, inner.sync_state.clone())
        };
        // Kotlin's Json leaves defaults out.
        let mut object = serde_json::Map::new();
        if state.pending_push {
            object.insert("pendingPush".into(), true.into());
        }
        if let Some(keys) = state.synced_keys {
            object.insert("syncedKeys".into(), keys.into());
        }
        self.write_key(&sync_key(profile_id), Some(&serde_json::Value::Object(object).to_string()));
    }

    fn read_sync_state(&self, profile_id: i32) -> ServerSyncState {
        self.read_key(&sync_key(profile_id)).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn token(&self, reference: &str) -> Option<String> {
        if let Some(token) = self.inner.lock().tokens.get(reference) {
            return Some(token.clone());
        }
        let token = self.read_credential(reference)?;
        log::add_secret(&token);
        self.inner.lock().tokens.insert(reference.to_string(), token.clone());
        Some(token)
    }

    fn set_failure(&self, connection_id: &str, failure: Option<ServerFailure>) {
        if self.ui_state.with(|s| s.failures.get(connection_id).copied()) == failure {
            return;
        }
        self.ui_state.modify(|s| match failure {
            Some(failure) => {
                s.failures.insert(connection_id.to_string(), failure);
            }
            None => {
                s.failures.remove(connection_id);
            }
        });
    }

    fn read_connections(&self, profile_id: i32) -> Vec<ServerConnection> {
        self.read_key(&connections_key(profile_id)).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn read_credential(&self, reference: &str) -> Option<String> {
        self.read_key(&credential_key(reference))
    }

    fn write_credential(&self, reference: &str, token: &str) {
        log::add_secret(token);
        // Unlike the rest, a sign-in that cannot save its key is reported to the screen.
        self.core.app().servers.server_storage.write(&credential_key(reference), Some(token));
        self.inner.lock().tokens.insert(reference.to_string(), token.to_string());
    }

    fn delete_credential(&self, reference: &str) {
        self.inner.lock().tokens.remove(reference);
        self.write_key(&credential_key(reference), None);
    }
}

fn scope_changed() -> ServerException {
    ServerException::new(ServerFailure::Failed, Some(ServerException::SCOPE_CHANGED.into()))
}

fn merge_libraries(previous: &[ServerLibrary], current: Vec<ServerLibrary>) -> Vec<ServerLibrary> {
    let selection: HashMap<&str, bool> = previous.iter().map(|l| (l.id.as_str(), l.selected)).collect();
    current
        .into_iter()
        .map(|library| {
            let selected = selection.get(library.id.as_str()).copied().unwrap_or(true);
            ServerLibrary { selected, ..library }
        })
        .collect()
}

fn connections_key(profile_id: i32) -> String {
    format!("profile.{profile_id}.connections")
}

fn sync_key(profile_id: i32) -> String {
    format!("profile.{profile_id}.sync")
}

fn credential_key(reference: &str) -> String {
    format!("credential.{reference}")
}

fn new_id(prefix: &str) -> String {
    let mut rng = rand::thread_rng();
    let mut id = prefix.to_string();
    for _ in 0..15 {
        id.push(std::char::from_digit(rng.gen_range(0..16), 16).unwrap_or('0'));
    }
    id
}

/// Port of ServerProfileDeviceIdTest.
#[cfg(test)]
mod device_id_tests {
    use super::profile_scoped_device_id;

    #[test]
    fn only_secondary_profiles_get_their_own_device_id() {
        assert_eq!(profile_scoped_device_id("device-1", 1), "device-1");
        assert_eq!(profile_scoped_device_id("device-1", 2), "device-1-p2");
        assert_eq!(profile_scoped_device_id("device-1", 3), "device-1-p3");
    }
}
