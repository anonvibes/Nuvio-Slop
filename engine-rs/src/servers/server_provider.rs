//! Port of ServerProvider.kt.

use std::sync::Arc;

use async_trait::async_trait;

use crate::tracking::TrackingExternalIds;

use super::server_models::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServerCapability {
    Search,
    ExternalIdLookup,
    UserStateRead,
    UserStateWrite,
    Transcoding,
}

pub type ServerResult<T> = Result<T, ServerException>;

fn unsupported<T>() -> ServerResult<T> {
    Err(ServerException::new(ServerFailure::Unsupported, None))
}

#[async_trait]
pub trait ServerProvider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn capabilities(&self) -> &[ServerCapability] {
        &[
            ServerCapability::Search,
            ServerCapability::ExternalIdLookup,
            ServerCapability::UserStateRead,
            ServerCapability::UserStateWrite,
            ServerCapability::Transcoding,
        ]
    }

    async fn sign_in(&self, _address: &str, _username: &str, _password: &str) -> ServerResult<ServerSignIn> {
        unsupported()
    }
    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>>;
    async fn library_page(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>>;
    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails>;
    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>>;
    async fn prepare_playback(&self, session: &ServerSession, request: &ServerPlaybackRequest) -> ServerResult<ServerPlaybackSession>;
    async fn report(&self, _session: &ServerSession, _playback: &ServerPlaybackSession, _event: &ServerPlaybackEvent) -> ServerResult<()> {
        Ok(())
    }
    async fn sign_out(&self, _session: &ServerSession) -> ServerResult<()> {
        Ok(())
    }
    fn renewal_due(&self, _session: &ServerSession) -> bool {
        false
    }
    async fn renew_token(&self, _session: &ServerSession, _failure: Option<&ServerException>) -> ServerResult<Option<String>> {
        Ok(None)
    }
    fn token_for_account(&self, token: &str) -> String {
        token.to_string()
    }
    fn keeps_local_token(&self, _local: &str, _from_account: &str) -> bool {
        false
    }
    fn renewal_changes_account(&self, _previous: &str, _renewed: &str) -> bool {
        true
    }
    async fn collection_page(&self, _session: &ServerSession, _collection_id: &str, _start: i32, _limit: i32) -> ServerResult<ServerPage<ServerTitle>> {
        unsupported()
    }
    async fn search(&self, _session: &ServerSession, _kind: ServerMediaKind, _libraries: &[ServerLibrary], _query: &str, _limit: i32) -> ServerResult<Vec<ServerTitle>> {
        unsupported()
    }
    async fn resume_items(&self, _session: &ServerSession, _limit: i32) -> ServerResult<Vec<ServerTitle>> {
        unsupported()
    }
    async fn set_played(&self, _session: &ServerSession, _item_id: &str, _played: bool) -> ServerResult<()> {
        unsupported()
    }
    async fn external_id_index(&self, _session: &ServerSession, _library: &ServerLibrary, _start: i32, _limit: i32) -> ServerResult<ServerPage<ServerIndexEntry>> {
        unsupported()
    }
    async fn lookup_title(&self, _session: &ServerSession, _library: &ServerLibrary, _query: &ServerTitleQuery) -> ServerResult<Option<Vec<ServerIndexEntry>>> {
        Ok(None)
    }
    async fn find_episode(&self, _session: &ServerSession, _series_item_id: &str, _season: i32, _episode: i32) -> ServerResult<Option<ServerEpisode>> {
        unsupported()
    }
}

pub fn supports(provider: &dyn ServerProvider, capability: ServerCapability) -> bool {
    provider.capabilities().contains(&capability)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerIndexEntry {
    pub item_id: String,
    pub ids: TrackingExternalIds,
    pub year: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerTitleQuery {
    pub ids: TrackingExternalIds,
    pub name: Option<String>,
    pub year: Option<i32>,
    pub original_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerEpisode {
    pub item_id: String,
    pub premiere_date: Option<String>,
}

/// Kotlin `object ServerProviders`: the registered providers (Jellyfin, Emby, Plex, Silo).
pub struct ServerProviders {
    pub registered: parking_lot::RwLock<Vec<Arc<dyn ServerProvider>>>,
}

impl ServerProviders {
    pub fn new(registered: Vec<Arc<dyn ServerProvider>>) -> Self {
        Self { registered: parking_lot::RwLock::new(registered) }
    }

    pub fn for_id(&self, id: Option<&str>) -> Option<Arc<dyn ServerProvider>> {
        let id = id?;
        self.registered.read().iter().find(|p| p.id() == id).cloned()
    }
}

pub fn verified_title_matches(entries: &[ServerIndexEntry], query: &ServerTitleQuery) -> Vec<String> {
    let by_item: std::collections::HashMap<&str, &ServerIndexEntry> =
        entries.iter().map(|e| (e.item_id.as_str(), e)).collect();
    super::server_matcher::LibraryIndex::new(entries.to_vec())
        .lookup(&query.ids)
        .into_iter()
        .filter(|item_id| {
            let Some(entry) = by_item.get(item_id.as_str()) else { return false };
            (entry.ids.imdb.is_some() && query.ids.imdb.is_some())
                || match (query.year, entry.year) {
                    (Some(a), Some(b)) => (a - b).abs() <= 1,
                    _ => true,
                }
        })
        .collect()
}
