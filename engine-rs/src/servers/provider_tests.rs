//! Ports of the Kotlin server tests that use FakeServerProvider.kt: ServerCatalog, ServerMatcher, ServerPlayback,
//! ServerSync, ServerTitleLookup, ServerTokenRenewal,
//! ServerUserStateProjection and ServerWatched. Nothing leaves this machine: the provider is in memory and TMDB is
//! pointed at a FakeServer.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{json, Value};

use super::server_matcher::dates_compatible;
use super::server_watched::targets;
use super::*;
use crate::app::App;
use crate::content::{AddonManifest, MetaDetails, MetaVideo};
use crate::home::{CatalogTarget, MetaPreview};
use crate::streams::{AddonStreamGroup, StreamAutoPlayMode, StreamAutoPlaySelector, StreamAutoPlaySource, StreamItem};
use crate::testing::{test_app, FakeServer};
use crate::tracking::TrackingExternalIds;
use crate::watch::WatchedItem;

const SHOW_ID: &str = "500";
const FAKE: &str = "cfake";

type TitleLookup = Box<dyn Fn(&ServerLibrary, &ServerTitleQuery) -> Vec<ServerIndexEntry> + Send + Sync>;

#[derive(Default)]
struct Fake {
    transcodes: bool,
    indexed_ids: Mutex<BTreeMap<String, TrackingExternalIds>>,
    index_requests: AtomicUsize,
    title_lookup: Option<TitleLookup>,
    slow_library: Option<&'static str>,
    /// Kotlin's titleLookup answering null: without a name the title can't be looked up.
    lookup_needs_name: bool,
    lookup_delay_ms: u64,
    title_queries: Mutex<Vec<ServerTitleQuery>>,
    episodes: HashMap<(i32, i32), ServerEpisode>,
    reported: Mutex<Vec<ServerPlaybackEventType>>,
    playback_requests: Mutex<Vec<ServerPlaybackRequest>>,
    searches: Mutex<Vec<(ServerMediaKind, Vec<String>)>>,
    played_changes: Mutex<Vec<(String, bool)>>,
    user_states: HashMap<String, Vec<ServerUserState>>,
    failing_played: HashSet<String>,
    // Token behaviour (ServerTokenRenewalTest).
    renews: bool,
    due: bool,
    refuse: bool,
    renewals: AtomicUsize,
    renewal_stays_local: bool,
    keeps_local: bool,
    account_token: Option<String>,
}

fn item_ref(connection_id: &str, item_id: &str) -> ServerItemRef {
    ServerItemRef { connection_id: connection_id.into(), item_id: item_id.into() }
}

fn preview(id: String, kind: &str, name: &str) -> MetaPreview {
    serde_json::from_value(json!({ "id": id, "type": kind, "name": name })).unwrap()
}

fn title(connection_id: &str, fake: &Fake, item_id: &str) -> ServerTitle {
    ServerTitle {
        preview: preview(item_ref(connection_id, item_id).encode(), "movie", &format!("Item {item_id}")),
        external_ids: fake.indexed_ids.lock().get(item_id).cloned().unwrap_or_default(),
    }
}

fn movies() -> ServerLibrary {
    library("10", "Movies", ServerMediaKind::Movie)
}

fn shows() -> ServerLibrary {
    library("20", "Shows", ServerMediaKind::Series)
}

fn featured() -> ServerLibrary {
    library("30", "Featured", ServerMediaKind::Collection)
}

fn library(id: &str, name: &str, kind: ServerMediaKind) -> ServerLibrary {
    ServerLibrary { id: id.into(), name: name.into(), kind, selected: true }
}

fn playback(request: &ServerPlaybackRequest, url: String, method: ServerPlayMethod) -> ServerPlaybackSession {
    ServerPlaybackSession {
        target: request.target.clone(),
        media_source_id: request.target.media_source_id.clone().unwrap_or_else(|| "default".into()),
        url,
        headers: Default::default(),
        subtitles: Vec::new(),
        play_session_id: None,
        play_method: method,
        audio_tracks: Vec::new(),
        burn_in_subtitles: Vec::new(),
        transcode_reasons: Vec::new(),
    }
}

fn track(index: i32, label: &str, language: &str, selected: bool) -> ServerTrack {
    ServerTrack { index, label: label.into(), language: Some(language.into()), selected }
}

#[async_trait]
impl ServerProvider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
    fn display_name(&self) -> &str {
        "Fake"
    }
    fn minimum_version(&self) -> &str {
        "1.0"
    }
    fn capabilities(&self) -> &[ServerCapability] {
        &[ServerCapability::Search, ServerCapability::ExternalIdLookup, ServerCapability::UserStateWrite]
    }

    async fn libraries(&self, _session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        Ok(vec![movies(), shows()])
    }

    async fn library_page(
        &self,
        session: &ServerSession,
        _library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>> {
        let items = (start..(start + limit).min(120))
            .map(|i| title(&session.connection.id, self, &i.to_string()))
            .collect();
        Ok(ServerPage { items, total_count: Some(120) })
    }

    async fn collection_page(
        &self,
        session: &ServerSession,
        _collection_id: &str,
        _start: i32,
        _limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>> {
        let mut show = title(&session.connection.id, self, SHOW_ID);
        show.preview.r#type = "series".into();
        Ok(ServerPage { items: vec![title(&session.connection.id, self, "7"), show], total_count: Some(2) })
    }

    async fn search(
        &self,
        session: &ServerSession,
        kind: ServerMediaKind,
        libraries: &[ServerLibrary],
        _query: &str,
        _limit: i32,
    ) -> ServerResult<Vec<ServerTitle>> {
        self.searches.lock().push((kind, libraries.iter().map(|l| l.id.clone()).collect()));
        Ok(vec![title(&session.connection.id, self, "7")])
    }

    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        let connection = session.connection.id.clone();
        let videos: Vec<MetaVideo> = if item_id == SHOW_ID {
            vec![serde_json::from_value(
                json!({ "id": item_ref(&connection, "901").encode(), "title": "Pilot", "season": 1, "episode": 1 }),
            )
            .unwrap()]
        } else {
            Vec::new()
        };
        let mut meta: MetaDetails = serde_json::from_value(json!({
            "id": item_ref(&connection, item_id).encode(),
            "type": if item_id == SHOW_ID { "series" } else { "movie" },
            "name": format!("Item {item_id}"),
        }))
        .unwrap();
        meta.videos = videos;
        Ok(ServerItemDetails {
            meta,
            external_ids: self.indexed_ids.lock().get(item_id).cloned().unwrap_or_default(),
            user_states: self.user_states.get(item_id).cloned().unwrap_or_default(),
        })
    }

    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        Ok(vec![ServerCandidate {
            target: ServerPlaybackTarget {
                item: item_ref(&session.connection.id, item_id),
                media_source_id: Some(format!("src-{item_id}")),
            },
            title: "Original".into(),
            description: None,
            filename: Some(format!("item-{item_id}.mkv")),
            size_bytes: None,
        }])
    }

    async fn prepare_playback(
        &self,
        _session: &ServerSession,
        request: &ServerPlaybackRequest,
    ) -> ServerResult<ServerPlaybackSession> {
        self.playback_requests.lock().push(request.clone());
        let item = &request.target.item.item_id;
        if self.transcodes {
            let audio = request.audio_stream_index.unwrap_or(1);
            let subtitle = request.subtitle_stream_index;
            let url =
                format!("https://fake.example/{item}/master.m3u8?AudioStreamIndex={audio}&SubtitleStreamIndex={subtitle:?}");
            return Ok(ServerPlaybackSession {
                play_session_id: Some(format!("ps{audio}")),
                audio_tracks: vec![
                    track(1, "English", "eng", audio == 1),
                    track(2, "Japanese", "jpn", audio == 2),
                ],
                burn_in_subtitles: vec![track(3, "English PGS", "eng", subtitle == Some(3))],
                ..playback(request, url, ServerPlayMethod::Transcode)
            });
        }
        if !request.capabilities.allow_direct_play {
            return Err(ServerException::new(ServerFailure::Unsupported, None));
        }
        Ok(playback(request, format!("https://fake.example/{item}"), ServerPlayMethod::DirectPlay))
    }

    async fn set_played(&self, _session: &ServerSession, item_id: &str, played: bool) -> ServerResult<()> {
        self.played_changes.lock().push((item_id.to_string(), played));
        if self.failing_played.contains(item_id) {
            return Err(ServerException::new(ServerFailure::Forbidden, None));
        }
        Ok(())
    }

    async fn report(
        &self,
        _session: &ServerSession,
        _playback: &ServerPlaybackSession,
        event: &ServerPlaybackEvent,
    ) -> ServerResult<()> {
        self.reported.lock().push(event.kind);
        Ok(())
    }

    async fn external_id_index(
        &self,
        _session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerIndexEntry>> {
        self.index_requests.fetch_add(1, Ordering::SeqCst);
        let entries: Vec<ServerIndexEntry> = self
            .indexed_ids
            .lock()
            .iter()
            .filter(|(item, _)| (item.as_str() == SHOW_ID) == (library.kind == ServerMediaKind::Series))
            .map(|(item, ids)| ServerIndexEntry { item_id: item.clone(), ids: ids.clone(), year: None })
            .collect();
        let total = entries.len() as i32;
        let items = entries.into_iter().skip(start as usize).take(limit as usize).collect();
        Ok(ServerPage { items, total_count: Some(total) })
    }

    async fn lookup_title(
        &self,
        _session: &ServerSession,
        library: &ServerLibrary,
        query: &ServerTitleQuery,
    ) -> ServerResult<Option<Vec<ServerIndexEntry>>> {
        let Some(lookup) = &self.title_lookup else { return Ok(None) };
        self.title_queries.lock().push(query.clone());
        if self.lookup_needs_name && query.name.is_none() {
            return Ok(None);
        }
        if self.slow_library == Some(library.id.as_str()) {
            tokio::time::sleep(Duration::from_secs(20)).await;
        }
        if self.lookup_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.lookup_delay_ms)).await;
        }
        Ok(Some(lookup(library, query)))
    }

    async fn find_episode(
        &self,
        _session: &ServerSession,
        _series_item_id: &str,
        season: i32,
        episode: i32,
    ) -> ServerResult<Option<ServerEpisode>> {
        Ok(self.episodes.get(&(season, episode)).cloned())
    }

    fn renewal_due(&self, _session: &ServerSession) -> bool {
        self.due
    }

    async fn renew_token(
        &self,
        _session: &ServerSession,
        _failure: Option<&ServerException>,
    ) -> ServerResult<Option<String>> {
        if self.refuse {
            return Err(ServerException::new(ServerFailure::AuthRequired, None));
        }
        if !self.renews {
            return Ok(None);
        }
        let renewals = self.renewals.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Some(format!("token-{}", renewals + 1)))
    }

    fn renewal_changes_account(&self, _previous: &str, _renewed: &str) -> bool {
        !self.renewal_stays_local
    }

    fn keeps_local_token(&self, _local: &str, _from_account: &str) -> bool {
        self.keeps_local
    }

    fn token_for_account(&self, token: &str) -> String {
        self.account_token.clone().unwrap_or_else(|| token.to_string())
    }
}

struct World {
    app: Arc<App>,
    _tmdb: FakeServer,
}

async fn world() -> World {
    let tmdb = FakeServer::start(|_| (404, Value::Null)).await;
    let app = test_app(None);
    *app.metadata.tmdb_transport.base_url.write() = tmdb.url.clone();
    World { app, _tmdb: tmdb }
}

impl World {
    fn install(
        &self,
        provider: &Arc<Fake>,
        connection_id: &str,
        libraries: Vec<ServerLibrary>,
        token: &str,
    ) -> ServerConnection {
        {
            let mut registered = self.app.servers.server_providers.registered.write();
            registered.retain(|p| p.id() != "fake");
            registered.push(provider.clone());
        }
        let connection = ServerConnection {
            id: connection_id.into(),
            provider_id: "fake".into(),
            name: "Box".into(),
            address: "https://fake.example".into(),
            remote_server_id: "server-1".into(),
            remote_user_id: "user-1".into(),
            user_name: "viewer".into(),
            credential_ref: format!("k{connection_id}"),
            libraries,
            enabled: true,
            use_catalog_metadata: false,
            import_watch_state: false,
        };
        self.app.servers.server_repository.store(connection.clone(), token);
        connection
    }

    fn fake(&self, provider: &Arc<Fake>) -> ServerConnection {
        self.install(provider, FAKE, vec![movies(), shows()], "token")
    }

    fn profile(&self) -> i32 {
        self.app.account.profile_repository.active_profile_id()
    }

    fn snapshot(&self) -> ServerSyncSnapshot {
        self.app.servers.server_repository.sync_snapshot(self.profile()).expect("snapshot")
    }

    fn token(&self, connection_id: &str) -> Option<String> {
        self.app.servers.server_repository.session(connection_id).map(|s| s.token)
    }

    async fn stream(&self, connection_id: &str, item_id: &str) -> StreamItem {
        let mut streams = self.app.servers.server_streams.candidates(&item_ref(connection_id, item_id)).await.unwrap();
        assert_eq!(streams.len(), 1);
        streams.remove(0)
    }

    async fn prepared_url(&self, connection_id: &str, item_id: &str) -> String {
        let stream = self.stream(connection_id, item_id).await;
        let prepared = self.app.servers.server_playback.prepare(stream).await.unwrap();
        prepared.playable_direct_url().expect("url")
    }
}

async fn eventually(check: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("condition not reached");
}

fn imdb(value: &str) -> TrackingExternalIds {
    TrackingExternalIds { imdb: Some(value.into()), ..Default::default() }
}

fn both(imdb: &str, tmdb: i64) -> TrackingExternalIds {
    TrackingExternalIds { imdb: Some(imdb.into()), tmdb: Some(tmdb), ..Default::default() }
}

fn tmdb_only(tmdb: i64) -> TrackingExternalIds {
    TrackingExternalIds { tmdb: Some(tmdb), ..Default::default() }
}

fn indexed(entries: &[(&str, TrackingExternalIds)]) -> Mutex<BTreeMap<String, TrackingExternalIds>> {
    Mutex::new(entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
}

fn ids_of(items: &[MetaPreview]) -> Vec<String> {
    items.iter().map(|i| i.id.clone()).collect()
}

fn movie_target(connection_id: &str) -> CatalogTarget {
    CatalogTarget::Server {
        connection_id: connection_id.into(),
        library_id: Some("10".into()),
        content_type: "movie".into(),
        collection_id: None,
    }
}

// ServerCatalogTest

#[tokio::test]
async fn paginates_library_with_opaque_numeric_ids() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let catalog = &world.app.servers.server_catalog;
    let target = movie_target(&connection.id);

    let first = catalog.page(&target, 0, SERVER_CATALOG_PAGE_SIZE).await.unwrap();
    assert_eq!(first.items.len() as i32, SERVER_CATALOG_PAGE_SIZE);
    assert_eq!(first.next_skip, Some(SERVER_CATALOG_PAGE_SIZE));
    assert_eq!(ServerItemRef::parse(Some(&first.items[0].id)), Some(item_ref(FAKE, "0")));

    let last = catalog.page(&target, 100, SERVER_CATALOG_PAGE_SIZE).await.unwrap();
    assert_eq!(last.items.len(), 20);
    assert_eq!(last.next_skip, None);
}

#[tokio::test]
async fn searches_each_type_once() {
    let world = world().await;
    let provider = Arc::new(Fake::default());
    world.fake(&provider);
    let catalog = &world.app.servers.server_catalog;

    let found = catalog.search_targets();
    assert_eq!(found.iter().map(|t| t.kind).collect::<Vec<_>>(), [ServerMediaKind::Movie, ServerMediaKind::Series]);
    let items = catalog.search(&found[1], "item").await.unwrap();
    assert_eq!(ids_of(&items), [item_ref(FAKE, "7").encode()]);
    assert_eq!(*provider.searches.lock(), vec![(ServerMediaKind::Series, vec!["20".to_string()])]);
}

#[tokio::test]
async fn mixed_libraries_serve_both_searches() {
    let world = world().await;
    let provider = Arc::new(Fake::default());
    let mixed = library("90", "Everything", ServerMediaKind::Mixed);
    world.install(&provider, FAKE, vec![mixed], "token");
    let catalog = &world.app.servers.server_catalog;

    let found = catalog.search_targets();
    assert_eq!(found.iter().map(|t| t.kind).collect::<Vec<_>>(), [ServerMediaKind::Movie, ServerMediaKind::Series]);
    catalog.search(&found[0], "item").await.unwrap();
    assert_eq!(*provider.searches.lock(), vec![(ServerMediaKind::Movie, vec!["90".to_string()])]);
}

#[tokio::test]
async fn builds_attributed_home_rows_for_selected_libraries() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    world.app.servers.server_repository.set_library_selected(&connection.id, "20", false);

    let rows: Vec<_> = world
        .app
        .servers
        .server_catalog
        .home_definitions()
        .into_iter()
        .filter(|d| d.server_connection_id.as_deref() == Some(FAKE))
        .collect();
    assert_eq!(rows.iter().map(|r| r.default_title.as_str()).collect::<Vec<_>>(), ["Box \u{b7} Movies"]);
    assert_eq!(rows[0].addon_name, "Fake \u{b7} Box");
    assert!(ServerCatalog::is_server_key(&rows[0].key));
}

#[tokio::test]
async fn disabled_connections_provide_no_libraries() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    world.app.servers.server_repository.set_enabled(&connection.id, false);
    assert!(world.app.servers.server_catalog.libraries().iter().all(|r| r.connection.id != FAKE));
}

#[tokio::test]
async fn collection_cards_open_their_contents_as_a_catalog() {
    let world = world().await;
    let connection = world.install(&Arc::new(Fake::default()), FAKE, vec![movies(), featured()], "token");
    let catalog = &world.app.servers.server_catalog;
    assert!(catalog
        .home_definitions()
        .iter()
        .any(|d| d.default_title == "Box \u{b7} Featured" && d.r#type == "collection"));
    assert!(catalog.title_libraries().iter().all(|r| r.library.kind != ServerMediaKind::Collection));
    assert!(world.app.servers.server_matcher.supports(&connection, ServerMediaKind::Movie));

    let card = preview(item_ref(FAKE, "c-popular").encode(), "collection", "Popular");
    let target = catalog.collection_target(&card).expect("target");
    assert!(matches!(&target, CatalogTarget::Server { collection_id: Some(id), .. } if id == "c-popular"));
    assert_eq!(catalog.source_label(&target), "Fake \u{b7} Box");
    let mut movie_card = card.clone();
    movie_card.r#type = "movie".into();
    assert_eq!(catalog.collection_target(&movie_card), None);

    let page = catalog.page(&target, 0, SERVER_CATALOG_PAGE_SIZE).await.unwrap();
    assert_eq!(page.items.iter().map(|i| i.r#type.as_str()).collect::<Vec<_>>(), ["movie", "series"]);
    assert_eq!(page.next_skip, None);
}

#[tokio::test]
async fn catalog_details_setting_uses_compatible_ids_only() {
    let world = world().await;
    let provider = Arc::new(Fake {
        indexed_ids: indexed(&[("0", both("tt0111161", 278)), ("1", tmdb_only(550))]),
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let catalog = &world.app.servers.server_catalog;
    let target = movie_target(&connection.id);

    let native = catalog.page(&target, 0, SERVER_CATALOG_PAGE_SIZE).await.unwrap().items;
    assert!(native.iter().take(3).all(|i| ServerItemRef::is_server_id(Some(&i.id))));

    world.app.servers.server_repository.set_catalog_metadata(&connection.id, true);
    let shown = catalog.page(&target, 0, SERVER_CATALOG_PAGE_SIZE).await.unwrap().items;
    assert_eq!(ids_of(&shown[..3]), ["tmdb:278".to_string(), "tmdb:550".to_string(), item_ref(FAKE, "2").encode()]);
    assert_eq!(shown[0].name, "Item 0");
}

fn meta_addon(id: &str, prefixes: &[&str]) -> AddonManifest {
    serde_json::from_value(json!({
        "id": id,
        "name": id,
        "description": "",
        "version": "1",
        "resources": [{ "name": "meta", "types": ["movie", "series"], "idPrefixes": prefixes }],
        "types": ["movie", "series"],
        "idPrefixes": prefixes,
        "transportUrl": format!("https://{id}.example/manifest.json"),
    }))
    .unwrap()
}

#[test]
fn collections_keep_server_identity() {
    let collection = ServerTitle {
        preview: preview(item_ref("c1", "b1").encode(), "collection", "Popular"),
        external_ids: imdb("tt1"),
    };
    assert_eq!(catalog_preview(&collection, &[meta_addon("any", &[])]), collection.preview);
}

#[test]
fn catalog_id_follows_installed_meta_addons_in_order() {
    let show = ServerTitle {
        preview: preview(item_ref("c1", "7").encode(), "series", "Show"),
        external_ids: TrackingExternalIds { kitsu: Some(3), ..both("tt1", 2) },
    };
    let kitsu = meta_addon("kitsu", &["kitsu:"]);
    let cinemeta = meta_addon("cinemeta", &["tt"]);
    assert_eq!(catalog_preview(&show, &[kitsu.clone(), cinemeta.clone()]).id, "kitsu:3");
    assert_eq!(catalog_preview(&show, &[cinemeta, kitsu]).id, "tt1");
    assert_eq!(catalog_preview(&show, &[meta_addon("mal", &["mal:"])]).id, "tmdb:2");
    let kitsu_only = ServerTitle {
        external_ids: TrackingExternalIds { kitsu: Some(3), ..Default::default() },
        ..show.clone()
    };
    assert_eq!(catalog_preview(&kitsu_only, &[]).id, show.preview.id);
}

#[tokio::test]
async fn loads_native_details_without_external_ids() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let details = world.app.servers.server_catalog.details(&item_ref(&connection.id, SHOW_ID)).await.unwrap();
    assert_eq!(details.meta.type_, "series");
    assert!(!details.external_ids.has_any());
    assert_eq!(details.meta.videos.len(), 1);
    assert_eq!(ServerItemRef::parse(Some(&details.meta.videos[0].id)), Some(item_ref(FAKE, "901")));
}

// ServerPlaybackTest

#[tokio::test]
async fn desktop_asks_the_server_for_the_original_file() {
    let world = world().await;
    let provider = Arc::new(Fake::default());
    world.fake(&provider);
    world.prepared_url(FAKE, "42").await;
    assert!(provider.playback_requests.lock().last().unwrap().capabilities.direct_play_all);
}

#[tokio::test]
async fn native_requests_produce_one_attributed_group() {
    let world = world().await;
    world.fake(&Arc::new(Fake::default()));
    let video_id = item_ref(FAKE, "42").encode();
    let sources = world.app.servers.server_streams.sources("movie", &video_id, None, None, false);
    assert_eq!(sources.len(), 1);
    let group = sources[0].load().await;

    assert_eq!(group.addon_name, "Fake \u{b7} Box");
    assert!(ServerStreams::is_server_source_id(Some(&group.addon_id)));
    assert_eq!(group.streams.len(), 1);
    let stream = &group.streams[0];
    let target = ServerPlaybackTarget { item: item_ref(FAKE, "42"), media_source_id: Some("src-42".into()) };
    assert_eq!(stream.server_target, Some(target));
    assert_eq!(stream.playable_direct_url(), None);
    assert!(stream.has_playable_source());
    assert!(stream.needs_server_preparation());
    assert!(!stream.is_torrent_stream());
    assert!(stream.is_selectable_for_playback(false));
}

#[tokio::test]
async fn catalog_details_setting_lists_server_files_first() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let streams = &world.app.servers.server_streams;
    assert!(!streams.sources("movie", "tt0111161", None, None, false)[0].preferred);

    world.app.servers.server_repository.set_catalog_metadata(&connection.id, true);
    let source = streams.sources("movie", "tt0111161", None, None, false).remove(0);
    assert!(source.preferred);

    let addon = AddonStreamGroup {
        addon_name: "Addon".into(),
        addon_id: "addon:a".into(),
        streams: Vec::new(),
        is_loading: false,
        error: None,
    };
    let ordered = StreamAutoPlaySelector::order_addon_streams(
        &[addon, source.loading_group()],
        &["Addon".to_string()],
        &BTreeSet::from([source.addon_id.clone()]),
    );
    assert_eq!(
        ordered.iter().map(|g| g.addon_id.clone()).collect::<Vec<_>>(),
        [source.addon_id.clone(), "addon:a".to_string()]
    );
}

#[tokio::test]
async fn autoplay_can_choose_server_candidates() {
    let world = world().await;
    world.fake(&Arc::new(Fake::default()));
    let stream = world.stream(FAKE, "42").await;
    let selected = StreamAutoPlaySelector::select_auto_play_stream(
        std::slice::from_ref(&stream),
        StreamAutoPlayMode::FIRST_STREAM,
        "",
        StreamAutoPlaySource::INSTALLED_ADDONS_ONLY,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &BTreeSet::from(["Some plugin".to_string()]),
        None,
        false,
        false,
        false,
        None,
        None,
    );
    assert_eq!(selected, Some(stream));
}

#[tokio::test]
async fn reports_lifecycle_in_order_and_stops_once() {
    let world = world().await;
    let provider = Arc::new(Fake::default());
    world.fake(&provider);
    let url = world.prepared_url(FAKE, "42").await;
    let player = &world.app.servers.server_playback;
    assert!(player.is_server_source(Some(&url)));

    player.on_playback_snapshot(Some(&url), 0, false, true, false);
    player.on_playback_snapshot(Some(&url), 0, true, false, false);
    player.on_playback_snapshot(Some(&url), 1_000, false, false, false);
    player.on_playback_snapshot(Some(&url), 1_000, true, false, false);
    player.on_playback_snapshot(Some(&url), 2_000, false, false, true);
    player.stop(Some(&url));

    let expected = [
        ServerPlaybackEventType::Start,
        ServerPlaybackEventType::Pause,
        ServerPlaybackEventType::Resume,
        ServerPlaybackEventType::Stop,
    ];
    eventually(|| provider.reported.lock().len() >= expected.len()).await;
    assert_eq!(*provider.reported.lock(), expected.to_vec());
    assert!(!player.is_server_source(Some(&url)));
}

#[tokio::test]
async fn provider_without_transcoding_has_no_fallback() {
    let world = world().await;
    world.fake(&Arc::new(Fake::default()));
    let url = world.prepared_url(FAKE, "7").await;
    let player = &world.app.servers.server_playback;
    assert_eq!(player.fallback(&url).await, None);
    player.stop(Some(&url));
}

fn selection(tracks: &[ServerTrack]) -> Vec<(i32, bool)> {
    tracks.iter().map(|t| (t.index, t.selected)).collect()
}

#[tokio::test]
async fn switches_transcode_audio_by_restarting_the_session() {
    let world = world().await;
    let provider = Arc::new(Fake { transcodes: true, ..Default::default() });
    world.fake(&provider);
    let url = world.prepared_url(FAKE, "42").await;
    let player = &world.app.servers.server_playback;
    assert_eq!(selection(&player.audio_tracks(Some(&url))), [(1, true), (2, false)]);

    let switched = player.switch_audio(&url, 2).await.expect("switched");
    let request = provider.playback_requests.lock().last().cloned().unwrap();
    assert_eq!(request.audio_stream_index, Some(2));
    assert!(!request.capabilities.allow_direct_play);
    assert!(!player.is_server_source(Some(&url)));
    assert!(player.is_server_source(Some(&switched.url)));
    assert_eq!(selection(&player.audio_tracks(Some(&switched.url))), [(1, false), (2, true)]);
    eventually(|| provider.reported.lock().contains(&ServerPlaybackEventType::Stop)).await;
    player.stop(Some(&switched.url));
}

#[tokio::test]
async fn burns_in_subtitles_by_restarting_the_transcode() {
    let world = world().await;
    let provider = Arc::new(Fake { transcodes: true, ..Default::default() });
    world.fake(&provider);
    let url = world.prepared_url(FAKE, "42").await;
    let player = &world.app.servers.server_playback;
    let last = || provider.playback_requests.lock().last().cloned().unwrap();
    let japanese = player.switch_audio(&url, 2).await.expect("audio");

    let burned = player.switch_subtitle(&japanese.url, Some(3)).await.expect("subtitle");
    assert_eq!(last().subtitle_stream_index, Some(3));
    assert_eq!(last().audio_stream_index, Some(2));
    assert!(!last().capabilities.allow_direct_play);
    let chosen: Vec<i32> =
        player.burn_in_subtitles(Some(&burned.url)).iter().filter(|t| t.selected).map(|t| t.index).collect();
    assert_eq!(chosen, [3]);

    let english = player.switch_audio(&burned.url, 1).await.expect("english");
    assert_eq!(last().subtitle_stream_index, Some(3));

    let cleared = player.switch_subtitle(&english.url, None).await.expect("cleared");
    assert_eq!(last().subtitle_stream_index, None);
    assert!(player.burn_in_subtitles(Some(&cleared.url)).iter().all(|t| !t.selected));
    player.stop(Some(&cleared.url));
}

#[tokio::test]
async fn resumes_from_the_server_only_when_it_watched_more_recently() {
    let world = world().await;
    let state = ServerUserState {
        video_id: "v7".into(),
        position_ms: 30_000,
        duration_ms: 60_000,
        played: false,
        last_played_epoch_ms: Some(5_000),
        season: None,
        episode: None,
        title: None,
    };
    let provider = Arc::new(Fake { user_states: HashMap::from([("7".to_string(), vec![state])]), ..Default::default() });
    world.fake(&provider);
    let url = world.prepared_url(FAKE, "7").await;
    let player = &world.app.servers.server_playback;

    assert_eq!(player.newer_resume_position_ms(Some(&url), None).await, Some(30_000));
    assert_eq!(player.newer_resume_position_ms(Some(&url), Some(4_000)).await, Some(30_000));
    assert_eq!(player.newer_resume_position_ms(Some(&url), Some(5_000)).await, None);
    assert_eq!(player.newer_resume_position_ms(Some("https://other.example/7"), None).await, None);
    player.stop(Some(&url));
}

#[tokio::test]
async fn direct_play_leaves_tracks_to_the_player() {
    let world = world().await;
    world.fake(&Arc::new(Fake::default()));
    let url = world.prepared_url(FAKE, "7").await;
    let player = &world.app.servers.server_playback;

    assert!(player.audio_tracks(Some(&url)).is_empty());
    assert!(player.burn_in_subtitles(Some(&url)).is_empty());
    assert_eq!(player.switch_audio(&url, 2).await, None);
    assert_eq!(player.switch_subtitle(&url, Some(3)).await, None);
    assert!(player.is_server_source(Some(&url)));
    player.stop(Some(&url));
}

// ServerSyncTest

fn synced(id: &str, server: &str, token: &str) -> SyncedServer {
    SyncedServer {
        id: id.into(),
        provider_id: "fake".into(),
        name: "Box".into(),
        address: "https://fake.example".into(),
        remote_server_id: server.into(),
        remote_user_id: "user-1".into(),
        user_name: "viewer".into(),
        token: token.into(),
        libraries: vec![SyncedLibrary { id: "10".into(), name: "Movies".into(), kind: "movie".into(), selected: true }],
        enabled: true,
        use_catalog_metadata: false,
        import_watch_state: None,
    }
}

fn keys(servers: &[SyncedServer]) -> BTreeSet<String> {
    servers.iter().map(|s| s.key()).collect()
}

fn server_ids(servers: &[SyncedServer]) -> Vec<&str> {
    servers.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn payload_includes_every_field_even_when_default() {
    let payload = to_sync_payload(&[synced("a", "s1", "token-a")]);
    let found: BTreeSet<&str> = payload[0].as_object().unwrap().keys().map(String::as_str).collect();
    let expected = BTreeSet::from([
        "id", "provider_id", "name", "address", "remote_server_id", "remote_user_id", "user_name", "token",
        "libraries", "enabled", "use_catalog_metadata", "import_watch_state",
    ]);
    assert_eq!(found, expected);
}

#[test]
fn first_merge_keeps_local_ids_and_unsynced_local_servers() {
    let merged = merge_synced_servers(
        &[synced("local-a", "s1", "old"), synced("local-c", "s3", "token-c")],
        &[synced("remote-a", "s1", "new"), synced("remote-b", "s2", "token-b")],
        None,
    );
    assert_eq!(server_ids(&merged), ["local-a", "remote-b", "local-c"]);
    assert_eq!(merged[0].token, "new");
}

#[test]
fn keeps_local_import_setting_when_remote_has_none() {
    let local = SyncedServer { import_watch_state: Some(true), ..synced("local-a", "s1", "t") };
    let off = SyncedServer { import_watch_state: Some(false), ..synced("remote-b", "s2", "t") };
    let merged = merge_synced_servers(&[local], &[synced("remote-a", "s1", "t"), off], None);
    assert_eq!(merged.iter().map(|s| s.import_watch_state).collect::<Vec<_>>(), [Some(true), Some(false)]);
    assert!(!to_connection(&merged[1], "c", "k").import_watch_state);
}

#[test]
fn later_merges_drop_servers_removed_elsewhere() {
    let local = [synced("a", "s1", "t"), synced("b", "s2", "t"), synced("c", "s3", "t")];
    let synced_keys = keys(&local[..2]);
    let merged = merge_synced_servers(&local, &[synced("a", "s1", "t")], Some(&synced_keys));
    assert_eq!(server_ids(&merged), ["a", "c"]);
}

#[tokio::test]
async fn local_changes_are_queued_with_their_tokens() {
    let world = world().await;
    world.fake(&Arc::new(Fake::default()));
    let snapshot = world.snapshot();
    assert!(snapshot.pending_push);
    assert_eq!(snapshot.servers.len(), 1);
    assert_eq!(snapshot.servers[0].token, "token");
    assert_eq!(snapshot.servers[0].libraries.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["10", "20"]);

    world.app.servers.server_repository.mark_pushed(&snapshot);
    let pushed = world.snapshot();
    assert!(!pushed.pending_push);
    assert_eq!(pushed.synced_keys, Some(keys(&snapshot.servers)));
}

#[tokio::test]
async fn syncs_mixed_libraries() {
    let world = world().await;
    let mixed = library("90", "Everything", ServerMediaKind::Mixed);
    let connection = world.install(&Arc::new(Fake::default()), FAKE, vec![mixed.clone()], "token");
    let repository = &world.app.servers.server_repository;

    let snapshot = world.snapshot();
    let expected =
        SyncedLibrary { id: "90".into(), name: "Everything".into(), kind: "mixed".into(), selected: true };
    assert_eq!(snapshot.servers[0].libraries, vec![expected.clone()]);

    let remote = SyncedServer {
        libraries: vec![SyncedLibrary { selected: false, ..expected }],
        ..snapshot.servers[0].clone()
    };
    assert!(repository.apply_sync(&snapshot, std::slice::from_ref(&remote), &keys(std::slice::from_ref(&remote))));
    let updated = repository.connection(&connection.id).expect("connection");
    assert_eq!(updated.libraries, vec![ServerLibrary { selected: false, ..mixed }]);
}

#[tokio::test]
async fn applies_remote_servers_without_queueing_a_push() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let repository = &world.app.servers.server_repository;
    let snapshot = world.snapshot();
    let remote = SyncedServer {
        id: "remote-id".into(),
        token: "shared".into(),
        libraries: vec![SyncedLibrary { id: "10".into(), name: "Movies".into(), kind: "movie".into(), selected: false }],
        ..snapshot.servers[0].clone()
    };
    assert!(repository.apply_sync(&snapshot, std::slice::from_ref(&remote), &keys(std::slice::from_ref(&remote))));

    let updated = repository.connection(&connection.id).expect("connection");
    assert_eq!(world.token(&connection.id).as_deref(), Some("shared"));
    assert_eq!(updated.libraries.len(), 1);
    assert!(!updated.libraries[0].selected);
    assert!(!world.snapshot().pending_push);
}

#[tokio::test]
async fn skips_stale_remote_applies_after_local_edits() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let repository = &world.app.servers.server_repository;
    let snapshot = world.snapshot();
    repository.set_enabled(&connection.id, false);
    assert!(!repository.apply_sync(&snapshot, &[], &BTreeSet::new()));
    assert!(repository.connection(&connection.id).is_some());
}

// ServerMatcherTest

#[tokio::test]
async fn builds_requests_from_catalog_ids() {
    let world = world().await;
    let matcher = &world.app.servers.server_matcher;
    let movie = matcher.request("movie", "tt0111161", None, None).expect("movie");
    assert_eq!(movie.kind, ServerMediaKind::Movie);
    assert_eq!(movie.ids.imdb.as_deref(), Some("tt0111161"));

    let episode = matcher.request("series", "tmdb:1399:2:5", None, None).expect("episode");
    assert_eq!(episode.ids.tmdb, Some(1399));
    assert_eq!(episode.parent_id, "tmdb:1399");
    assert_eq!((episode.season, episode.episode), (Some(2), Some(5)));
}

#[tokio::test]
async fn accepts_every_catalog_id_namespace() {
    let world = world().await;
    let matcher = &world.app.servers.server_matcher;
    assert_eq!(matcher.request("movie", "kitsu:123", None, None).expect("movie").ids.kitsu, Some(123));
    assert_eq!(matcher.request("series", "kitsu:123:5", None, None), None);
    let episode = matcher.request("series", "kitsu:123:5", Some(1), Some(5)).expect("episode");
    assert_eq!((episode.season, episode.episode), (Some(1), Some(5)));
    let index = LibraryIndex::new(vec![ServerIndexEntry {
        item_id: "a".into(),
        ids: TrackingExternalIds { kitsu: Some(123), anilist: Some(9), ..Default::default() },
        year: None,
    }]);
    let kitsu = |anilist| TrackingExternalIds { kitsu: Some(123), anilist, ..Default::default() };
    assert_eq!(index.lookup(&kitsu(None)), ["a"]);
    assert!(index.lookup(&kitsu(Some(8))).is_empty());
}

#[tokio::test]
async fn skips_requests_without_exact_ids() {
    let world = world().await;
    let matcher = &world.app.servers.server_matcher;
    assert_eq!(matcher.request("movie", "someaddon:123", None, None), None);
    assert_eq!(matcher.request("movie", &item_ref("c1", "x").encode(), None, None), None);
    assert_eq!(matcher.request("channel", "tt0111161", None, None), None);
}

#[test]
fn rejects_conflicting_identifiers_but_keeps_duplicate_versions() {
    let entry = |id: &str, ids| ServerIndexEntry { item_id: id.into(), ids, year: None };
    let index = LibraryIndex::new(vec![
        entry("a", both("tt1", 10)),
        entry("b", both("tt1", 99)),
        entry("c", tmdb_only(10)),
        entry("d", imdb("tt2")),
    ]);
    let mut found = index.lookup(&both("tt1", 10));
    found.sort();
    assert_eq!(found, ["a", "c"]);
    assert!(index.lookup(&imdb("tt404")).is_empty());
}

#[test]
fn rejects_episodes_with_different_air_dates() {
    assert!(dates_compatible(Some("2011-04-17"), Some("2011-04-18T01:00:00.0000000Z")));
    assert!(dates_compatible(None, Some("2011-04-18")));
    assert!(!dates_compatible(Some("2011-04-17"), Some("2011-05-01")));
}

#[tokio::test]
async fn matches_movies_by_exact_id() {
    let world = world().await;
    let provider = Arc::new(Fake {
        indexed_ids: indexed(&[("42", imdb("tt0111161")), ("43", imdb("tt0068646"))]),
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let request = matcher.request("movie", "tt0111161", None, None).expect("request");

    assert!(matcher.supports(&connection, ServerMediaKind::Movie));
    assert_eq!(matcher.match_items(&connection, &request, false).await.unwrap(), vec![item_ref(FAKE, "42")]);
}

#[tokio::test]
async fn matches_episodes_through_the_matched_series() {
    let world = world().await;
    let episode = ServerEpisode { item_id: "901".into(), premiere_date: Some("2011-04-17".into()) };
    let provider = Arc::new(Fake {
        indexed_ids: indexed(&[(SHOW_ID, imdb("tt0944947"))]),
        episodes: HashMap::from([((1, 1), episode)]),
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;

    let hit = matcher.request("series", "tt0944947:1:1", Some(1), Some(1)).expect("hit");
    assert_eq!(matcher.match_items(&connection, &hit, false).await.unwrap(), vec![item_ref(FAKE, "901")]);
    let miss = matcher.request("series", "tt0944947:1:2", Some(1), Some(2)).expect("miss");
    assert!(matcher.match_items(&connection, &miss, false).await.unwrap().is_empty());
}

#[tokio::test]
async fn shared_lookup_adds_server_groups_for_catalog_items() {
    let world = world().await;
    let provider = Arc::new(Fake { indexed_ids: indexed(&[("42", imdb("tt0111161"))]), ..Default::default() });
    world.fake(&provider);
    let streams = &world.app.servers.server_streams;

    let group = streams.sources("movie", "tt0111161", None, None, false)[0].load().await;
    assert_eq!(group.streams.len(), 1);
    assert_eq!(group.streams[0].server_target.as_ref().map(|t| t.item.clone()), Some(item_ref(FAKE, "42")));

    let empty = streams.sources("movie", "tt0068646", None, None, false)[0].load().await;
    assert!(empty.streams.is_empty());
    assert_eq!(empty.error, None);
}

// ServerTitleLookupTest

fn wanted() -> TrackingExternalIds {
    both("tt0078788", 28)
}

fn movie_request(ids: TrackingExternalIds, name: Option<&str>) -> MatchRequest {
    MatchRequest {
        kind: ServerMediaKind::Movie,
        parent_id: "tt0078788".into(),
        ids,
        season: None,
        episode: None,
        name: name.map(str::to_string),
        year: None,
    }
}

fn found(item_id: &str, ids: TrackingExternalIds, year: Option<i32>) -> ServerIndexEntry {
    ServerIndexEntry { item_id: item_id.into(), ids, year }
}

fn lookup(results: impl Fn(&ServerTitleQuery) -> Vec<ServerIndexEntry> + Send + Sync + 'static) -> Option<TitleLookup> {
    Some(Box::new(move |_: &ServerLibrary, query: &ServerTitleQuery| results(query)))
}

#[tokio::test]
async fn finds_titles_without_indexing_and_caches_hits_and_misses() {
    let world = world().await;
    let provider = Arc::new(Fake {
        title_lookup: lookup(|query| if query.ids == wanted() { vec![found("42", wanted(), None)] } else { Vec::new() }),
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let movie = movie_request(wanted(), None);
    // A name, so that a miss asks for no metadata.
    let missing = movie_request(both("tt404", 404), Some("Missing"));
    for _ in 0..2 {
        assert_eq!(matcher.match_items(&connection, &movie, false).await.unwrap(), vec![item_ref(FAKE, "42")]);
        assert!(matcher.match_items(&connection, &missing, false).await.unwrap().is_empty());
    }
    assert_eq!(provider.title_queries.lock().len(), 2);
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
    matcher.match_items(&connection, &movie, true).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 3);
}

#[tokio::test]
async fn slow_lookup_times_out_without_blocking_another_connection() {
    let world = world().await;
    let provider = Arc::new(Fake {
        title_lookup: lookup(|_| vec![found("42", wanted(), None)]),
        slow_library: Some("slow"),
        ..Default::default()
    });
    let slow = world.install(&provider, FAKE, vec![library("slow", "Movies", ServerMediaKind::Movie)], "token");
    let quick = world.fake_at(&provider, "cother");
    let matcher = &world.app.servers.server_matcher;
    let movie = movie_request(wanted(), None);

    let started = std::time::Instant::now();
    let waiting = matcher.match_items(&slow, &movie, false);
    let answered = async {
        let matched = matcher.match_items(&quick, &movie, false).await.unwrap();
        (matched, started.elapsed())
    };
    let (waited, (matched, quick_after)) = tokio::join!(waiting, answered);
    assert_eq!(matched, vec![item_ref("cother", "42")]);
    assert!(quick_after < Duration::from_secs(3));
    let error = waited.unwrap_err();
    assert_eq!(error.downcast_ref::<ServerException>().map(|e| e.failure), Some(ServerFailure::Incomplete));
    assert!(started.elapsed() >= Duration::from_secs(6));
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_requests_share_one_lookup() {
    let world = world().await;
    let provider = Arc::new(Fake {
        title_lookup: lookup(|_| vec![found("42", wanted(), None)]),
        lookup_delay_ms: 100,
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let movie = movie_request(wanted(), None);
    let (first, second) = tokio::join!(
        matcher.match_items(&connection, &movie, false),
        matcher.match_items(&connection, &movie, false)
    );
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(provider.title_queries.lock().len(), 1);
}

#[test]
fn rejects_wrong_ids_and_uses_the_year_only_without_an_imdb_match() {
    let entries = [
        found("wrong", both("tt999", 28), Some(1979)),
        found("empty", TrackingExternalIds::default(), Some(1979)),
        found("right", tmdb_only(28), Some(1979)),
        found("remake", tmdb_only(28), Some(1985)),
        found("imdb", wanted(), Some(2001)),
        found("unknown", tmdb_only(28), None),
        found("near", tmdb_only(28), Some(1980)),
    ];
    let query = ServerTitleQuery {
        ids: wanted(),
        name: Some("Apocalypse Now".into()),
        year: Some(1979),
        original_name: None,
    };
    let mut matched = verified_title_matches(&entries, &query);
    matched.sort();
    assert_eq!(matched, ["imdb", "near", "right", "unknown"]);
}

#[tokio::test]
async fn verifies_search_results_before_matching() {
    let world = world().await;
    let provider = Arc::new(Fake {
        title_lookup: lookup(|_| vec![found("wrong", imdb("tt999"), None)]),
        ..Default::default()
    });
    let connection = world.fake(&provider);
    let request = movie_request(wanted(), Some("Apocalypse Now"));
    let matched = world.app.servers.server_matcher.match_items(&connection, &request, false).await.unwrap();
    assert!(matched.is_empty());
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn library_changes_invalidate_lookups_without_building_an_index() {
    let world = world().await;
    let provider = Arc::new(Fake { title_lookup: lookup(|_| Vec::new()), ..Default::default() });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let repository = &world.app.servers.server_repository;
    let movie = movie_request(wanted(), Some("Apocalypse Now"));
    assert!(matcher.supports(&connection, ServerMediaKind::Movie));
    assert_eq!(provider.title_queries.lock().len(), 0);
    matcher.match_items(&connection, &movie, false).await.unwrap();
    repository.set_library_selected(&connection.id, "10", false);
    repository.set_library_selected(&connection.id, "10", true);
    let changed = repository.connection(&connection.id).expect("connection");
    matcher.match_items(&changed, &movie, false).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 2);
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

// ServerTokenRenewalTest

const RENEW: &str = "crenew";

fn renewing() -> Fake {
    Fake { renews: true, ..Default::default() }
}

impl World {
    fn fake_at(&self, provider: &Arc<Fake>, connection_id: &str) -> ServerConnection {
        self.install(provider, connection_id, vec![movies(), shows()], "token")
    }

    fn renewal(&self, provider: Fake, token: &str) -> Arc<Fake> {
        let provider = Arc::new(provider);
        self.install(&provider, RENEW, Vec::new(), token);
        provider
    }

    /// One call that the server answers with its token.
    async fn call_token(&self) -> ServerResult<String> {
        self.app
            .servers
            .server_repository
            .call(RENEW, |_, session| async move { Ok(session.token) })
            .await
    }
}

#[tokio::test]
async fn an_expired_token_is_renewed_and_the_call_repeated() {
    let world = world().await;
    world.renewal(renewing(), "token-1");
    let seen: Arc<Mutex<Vec<String>>> = Default::default();
    let recorder = seen.clone();
    let result = world
        .app
        .servers
        .server_repository
        .call(RENEW, move |_, session| {
            let recorder = recorder.clone();
            async move {
                recorder.lock().push(session.token.clone());
                if session.token == "token-1" {
                    return Err(ServerException::new(ServerFailure::AuthRequired, None));
                }
                Ok("done")
            }
        })
        .await;
    assert_eq!(result.unwrap(), "done");
    assert_eq!(*seen.lock(), ["token-1", "token-2"]);
    assert_eq!(world.token(RENEW).as_deref(), Some("token-2"));
}

#[tokio::test]
async fn a_renewed_token_that_cannot_be_saved_is_not_used() {
    let world = world().await;
    world.renewal(Fake { due: true, ..renewing() }, "token-1");
    let file = world.app.core.storage.root_dir().join("server_credentials.properties");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(file.join("in-the-way")).unwrap();
    let (token, save_failed) = crate::core::storage::watch_writes(world.call_token()).await;
    assert_eq!(token.unwrap(), "token-1");
    assert_eq!(world.token(RENEW).as_deref(), Some("token-1"));
    assert!(!save_failed);
}

#[tokio::test]
async fn a_token_running_out_is_renewed_before_the_call() {
    let world = world().await;
    world.renewal(Fake { due: true, ..renewing() }, "token-1");
    assert_eq!(world.call_token().await.unwrap(), "token-2");
}

#[tokio::test]
async fn calls_at_the_same_time_share_one_renewal() {
    let world = world().await;
    let provider = world.renewal(renewing(), "token-1");
    let repository = &world.app.servers.server_repository;
    let calls = (0..5).map(|_| {
        repository.call(RENEW, |_, session| async move {
            tokio::task::yield_now().await;
            if session.token == "token-1" {
                return Err(ServerException::new(ServerFailure::AuthRequired, None));
            }
            Ok(session.token)
        })
    });
    let tokens: Vec<String> = futures::future::join_all(calls).await.into_iter().map(|r| r.unwrap()).collect();
    assert_eq!(tokens, vec!["token-2".to_string(); 5]);
    assert_eq!(provider.renewals.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_renewal_is_queued_for_the_account() {
    let world = world().await;
    world.renewal(Fake { due: true, ..renewing() }, "token-1");
    let before = world.snapshot();
    world.app.servers.server_repository.mark_pushed(&before);
    world.call_token().await.unwrap();
    let after = world.snapshot();
    assert!(after.pending_push);
    assert_eq!(after.servers.len(), 1);
    assert_eq!(after.servers[0].token, "token-2");
}

#[tokio::test]
async fn a_renewal_the_account_does_not_need_is_not_uploaded() {
    let world = world().await;
    world.renewal(Fake { due: true, renewal_stays_local: true, ..renewing() }, "token-1");
    let before = world.snapshot();
    world.app.servers.server_repository.mark_pushed(&before);
    world.call_token().await.unwrap();
    assert_eq!(world.token(RENEW).as_deref(), Some("token-2"));
    let after = world.snapshot();
    assert_eq!(after.version, before.version);
    assert!(!after.pending_push);
}

#[tokio::test]
async fn a_kept_token_survives_an_account_copy() {
    let world = world().await;
    world.renewal(Fake { keeps_local: true, account_token: Some("account-copy".into()), ..Default::default() }, "device-token");
    let snapshot = world.snapshot();
    assert_eq!(snapshot.servers.len(), 1);
    assert_eq!(snapshot.servers[0].token, "account-copy");
    assert!(world.app.servers.server_repository.apply_sync(&snapshot, &snapshot.servers, &keys(&snapshot.servers)));
    assert_eq!(world.token(RENEW).as_deref(), Some("device-token"));
}

#[tokio::test]
async fn an_account_copy_too_long_for_the_backend_stays_on_the_device() {
    let world = world().await;
    world.renewal(Fake { account_token: Some("x".repeat(1_025)), ..Default::default() }, "device-token");
    let repository = &world.app.servers.server_repository;
    let snapshot = world.snapshot();
    assert!(snapshot.servers.is_empty());
    assert!(repository.apply_sync(&snapshot, &[], &BTreeSet::new()));
    let ids: Vec<String> = repository.ui_state.value().connections.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids, [RENEW]);
    assert_eq!(world.token(RENEW).as_deref(), Some("device-token"));
}

#[tokio::test]
async fn a_playing_report_outlasts_a_server_list_change() {
    let world = world().await;
    world.renewal(renewing(), "token-1");
    let repository = &world.app.servers.server_repository;
    let started = repository.session(RENEW).expect("session");
    repository.remove(RENEW);
    let token = repository.call_started(&started, |_, session| async move { Ok(session.token) }).await;
    assert_eq!(token.unwrap(), "token-1");
}

#[tokio::test]
async fn a_playing_report_renews_once_after_an_expired_token() {
    let world = world().await;
    world.renewal(renewing(), "token-1");
    let repository = &world.app.servers.server_repository;
    let started = repository.session(RENEW).expect("session");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let token = repository
        .call_started(&started, move |_, session| {
            let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
            async move {
                if first {
                    return Err(ServerException::new(ServerFailure::AuthRequired, None));
                }
                Ok(session.token)
            }
        })
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(token.unwrap(), "token-2");
}

#[tokio::test]
async fn an_ended_sign_in_asks_to_sign_in_again() {
    let world = world().await;
    world.renewal(Fake { refuse: true, ..renewing() }, "token-1");
    let repository = &world.app.servers.server_repository;
    let result: ServerResult<()> = repository
        .call(RENEW, |_, _| async { Err(ServerException::new(ServerFailure::AuthRequired, None)) })
        .await;
    assert_eq!(result.unwrap_err().failure, ServerFailure::AuthRequired);
    assert_eq!(repository.ui_state.value().failures.get(RENEW), Some(&ServerFailure::AuthRequired));
}

// ServerUserStateProjectionTest

#[tokio::test]
async fn imports_server_progress_only_when_enabled() {
    let world = world().await;
    let connection = world.fake(&Arc::new(Fake::default()));
    let id = item_ref(FAKE, "7").encode();
    let details = ServerItemDetails {
        meta: serde_json::from_value(json!({ "id": id, "type": "movie", "name": "Item 7" })).unwrap(),
        external_ids: TrackingExternalIds::default(),
        user_states: vec![ServerUserState {
            video_id: id.clone(),
            position_ms: 30_000,
            duration_ms: 60_000,
            played: false,
            last_played_epoch_ms: Some(5_000),
            season: None,
            episode: None,
            title: None,
        }],
    };
    let projection = &world.app.servers.server_user_state_projection;
    let progress = &world.app.watch.watch_progress_repository;

    projection.apply(&details);
    assert!(progress.progress_for_video(&id, None, None, None).is_none());

    world.app.servers.server_repository.set_import_watch_state(&connection.id, true);
    projection.apply(&details);
    assert_eq!(progress.progress_for_video(&id, None, None, None).map(|p| p.last_position_ms), Some(30_000));
}

// ServerWatchedTest

fn watched(id: String, kind: &str, episode: Option<i32>, video_id: Option<String>) -> WatchedItem {
    serde_json::from_value(json!({
        "id": id,
        "type": kind,
        "name": "",
        "season": episode.map(|_| 1),
        "episode": episode,
        "videoId": video_id,
        "markedAtEpochMs": 0,
    }))
    .unwrap()
}

fn watched_movie(id: &str) -> WatchedItem {
    watched(id.to_string(), "movie", None, None)
}

fn watched_episode(number: i32) -> WatchedItem {
    watched(
        item_ref(FAKE, SHOW_ID).encode(),
        "series",
        Some(number),
        Some(item_ref(FAKE, &format!("ep{number}")).encode()),
    )
}

fn watched_provider() -> Fake {
    let episode = ServerEpisode { item_id: "501".into(), premiere_date: None };
    Fake {
        indexed_ids: indexed(&[("7", both("tt0111161", 278)), (SHOW_ID, both("tt0944947", 1399))]),
        episodes: HashMap::from([((1, 2), episode)]),
        ..Default::default()
    }
}

#[tokio::test]
async fn mirrors_catalog_marks_when_addon_metadata_is_on() {
    let world = world().await;
    let provider = Arc::new(watched_provider());
    let connection = world.fake(&provider);
    world.app.servers.server_repository.set_catalog_metadata(&connection.id, true);
    let episode = watched("tt0944947".into(), "series", Some(2), Some("tt0944947:1:2".into()));
    let mirror = &world.app.servers.server_watched;

    let marked = mirror
        .mirror(&[watched_movie("tt0111161"), episode, watched_movie("tt9999999")], true)
        .expect("mirrored");
    tokio::time::timeout(Duration::from_secs(15), marked).await.expect("in time").unwrap();
    let changes: BTreeSet<(String, bool)> = provider.played_changes.lock().iter().cloned().collect();
    assert_eq!(changes, BTreeSet::from([("7".to_string(), true), ("501".to_string(), true)]));

    let cleared = mirror.mirror(&[watched_movie("tt0111161")], false).expect("mirrored");
    tokio::time::timeout(Duration::from_secs(15), cleared).await.expect("in time").unwrap();
    assert_eq!(provider.played_changes.lock().last(), Some(&("7".to_string(), false)));
    assert_eq!(provider.played_changes.lock().len(), 3);
}

#[tokio::test]
async fn leaves_server_alone_when_addon_metadata_is_off() {
    let world = world().await;
    world.fake(&Arc::new(watched_provider()));
    assert!(world.app.servers.server_watched.mirror(&[watched_movie("tt0111161")], true).is_none());
}

#[tokio::test]
async fn server_items_keep_their_direct_path() {
    let world = world().await;
    let connection = world.fake(&Arc::new(watched_provider()));
    world.app.servers.server_repository.set_catalog_metadata(&connection.id, true);
    let own = watched_movie(&item_ref(FAKE, "7").encode());
    assert!(world.app.servers.server_watched.mirror(&[own], true).is_none());
}

#[tokio::test]
async fn stops_writing_after_a_failed_batch() {
    let world = world().await;
    let provider = Arc::new(Fake { failing_played: HashSet::from(["ep1".to_string()]), ..watched_provider() });
    world.fake(&provider);
    let episodes: Vec<WatchedItem> = (1..=8).map(watched_episode).collect();

    let failed = world.app.servers.server_watched.write(targets(&episodes), true).await;
    let failed_ids: Vec<String> = failed
        .iter()
        .filter_map(|i| ServerItemRef::parse(i.video_id.as_deref()))
        .map(|r| r.item_id)
        .collect();
    assert_eq!(failed_ids, ["ep1", "ep7", "ep8"]);
    let written: BTreeSet<String> = provider.played_changes.lock().iter().map(|(id, _)| id.clone()).collect();
    assert_eq!(written, (1..=6).map(|i| format!("ep{i}")).collect::<BTreeSet<_>>());
}

// ServerTitleLookupTest, the cases with an injected clock or injected metadata.

fn below() -> MetaDetails {
    let mut meta: MetaDetails =
        serde_json::from_value(json!({ "id": "tt0078788", "type": "series", "name": "Below" })).unwrap();
    meta.release_info = Some("2025".into());
    meta
}

fn name_provider() -> Arc<Fake> {
    Arc::new(Fake {
        indexed_ids: indexed(&[(SHOW_ID, wanted())]),
        episodes: HashMap::from([
            ((1, 3), ServerEpisode { item_id: "ep3".into(), premiere_date: None }),
            ((1, 4), ServerEpisode { item_id: "ep4".into(), premiere_date: None }),
        ]),
        title_lookup: lookup(|_| vec![found(SHOW_ID, wanted(), Some(2025))]),
        lookup_needs_name: true,
        ..Default::default()
    })
}

fn cached(world: &World, meta: &Arc<Mutex<Option<MetaDetails>>>) {
    let meta = meta.clone();
    world.app.servers.server_matcher.test_seams.lock().cached_meta = Some(Arc::new(move || meta.lock().clone()));
}

fn fetching(world: &World, delay: Duration, answer: Option<MetaDetails>) -> Arc<Mutex<Vec<(String, String)>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    world.app.servers.server_matcher.test_seams.lock().fetch_meta = Some(Arc::new(move |kind: String, id: String| -> futures::future::BoxFuture<'static, Option<MetaDetails>> {
        seen.lock().push((kind, id));
        let answer = answer.clone();
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            answer
        })
    }));
    asked
}

fn advance(world: &World, by: i64) {
    world.app.servers.server_matcher.test_seams.lock().clock_offset_ms += by;
}

fn episode_request(world: &World, video_id: &str) -> MatchRequest {
    let request = world.app.servers.server_matcher.request("series", video_id, None, None).expect("request");
    MatchRequest { ids: wanted(), ..request }
}

#[tokio::test]
async fn cached_lookups_expire_after_ten_minutes() {
    let world = world().await;
    let provider = Arc::new(Fake { title_lookup: lookup(|_| vec![found("42", wanted(), None)]), ..Default::default() });
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let movie = movie_request(wanted(), None);
    matcher.match_items(&connection, &movie, false).await.unwrap();
    matcher.match_items(&connection, &movie, false).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 1);
    advance(&world, 600_001);
    matcher.match_items(&connection, &movie, false).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 2);
}

#[tokio::test]
async fn remembers_the_show_after_cached_details_disappear() {
    let world = world().await;
    let meta = Arc::new(Mutex::new(Some(below())));
    cached(&world, &meta);
    let asked = fetching(&world, Duration::ZERO, None);
    let provider = name_provider();
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;

    let third = episode_request(&world, "tt0078788:1:3");
    assert_eq!(matcher.match_items(&connection, &third, false).await.unwrap(), vec![item_ref(FAKE, "ep3")]);
    *meta.lock() = None;
    let fourth = episode_request(&world, "tt0078788:1:4");
    assert_eq!(fourth.name.as_deref(), Some("Below"));
    assert_eq!(fourth.year, Some(2025));
    assert_eq!(matcher.match_items(&connection, &fourth, false).await.unwrap(), vec![item_ref(FAKE, "ep4")]);
    assert_eq!(provider.title_queries.lock().len(), 1);
    advance(&world, 600_001);
    matcher.match_items(&connection, &fourth, false).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 2);
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
    assert!(asked.lock().is_empty(), "Name should be remembered");
}

#[tokio::test]
async fn fetches_missing_details_and_reuses_the_name_for_later_episodes() {
    let world = world().await;
    cached(&world, &Arc::new(Mutex::new(None)));
    let asked = fetching(&world, Duration::ZERO, Some(below()));
    let provider = name_provider();
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;

    let third = episode_request(&world, "tt0078788:1:3");
    assert_eq!(third.name, None);
    assert_eq!(matcher.match_items(&connection, &third, false).await.unwrap(), vec![item_ref(FAKE, "ep3")]);
    let fourth = episode_request(&world, "tt0078788:1:4");
    assert_eq!(fourth.name.as_deref(), Some("Below"));
    assert_eq!(matcher.match_items(&connection, &fourth, false).await.unwrap(), vec![item_ref(FAKE, "ep4")]);
    assert_eq!(*asked.lock(), vec![("series".to_string(), "tt0078788".to_string())]);
    assert_eq!(provider.title_queries.lock().len(), 2);
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

fn fourth_episode() -> MatchRequest {
    MatchRequest {
        kind: ServerMediaKind::Series,
        season: Some(1),
        episode: Some(4),
        ..movie_request(wanted(), None)
    }
}

#[tokio::test]
async fn slow_metadata_falls_back_after_three_seconds() {
    let world = world().await;
    cached(&world, &Arc::new(Mutex::new(None)));
    fetching(&world, Duration::from_secs(20), Some(below()));
    let provider = name_provider();
    let connection = world.fake(&provider);

    let started = std::time::Instant::now();
    let matched = world.app.servers.server_matcher.match_items(&connection, &fourth_episode(), false).await.unwrap();

    assert_eq!(matched, vec![item_ref(FAKE, "ep4")]);
    assert!(started.elapsed() >= Duration::from_secs(3) && started.elapsed() < Duration::from_secs(10));
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 1);
}

/// Kotlin cancellationDoesNotStartAnIndex: here a cancelled caller is a dropped future.
#[tokio::test]
async fn cancellation_does_not_start_an_index() {
    let world = world().await;
    cached(&world, &Arc::new(Mutex::new(None)));
    let asked = fetching(&world, Duration::from_secs(20), Some(below()));
    let provider = name_provider();
    let connection = world.fake(&provider);
    let request = fourth_episode();

    tokio::select! {
        _ = world.app.servers.server_matcher.match_items(&connection, &request, false) => panic!("finished without details"),
        _ = async {
            while asked.lock().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        } => {}
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn missing_or_failed_metadata_uses_the_index() {
    let world = world().await;
    cached(&world, &Arc::new(Mutex::new(None)));
    let provider = name_provider();
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let blank = MetaDetails { name: " ".into(), ..below() };
    // A failed fetch is None here.
    for answer in [None, Some(blank)] {
        matcher.clear();
        fetching(&world, Duration::ZERO, answer);
        let matched = matcher.match_items(&connection, &fourth_episode(), false).await.unwrap();
        assert_eq!(matched, vec![item_ref(FAKE, "ep4")]);
    }
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn passes_the_cached_original_title_to_the_provider() {
    let world = world().await;
    world.app.servers.server_matcher.test_seams.lock().original_title = Some(Arc::new(|id: i64, kind: ServerMediaKind| {
        assert_eq!(id, 28);
        assert_eq!(kind, ServerMediaKind::Movie);
        Some("Original".into())
    }));
    let provider = Arc::new(Fake { title_lookup: lookup(|_| Vec::new()), ..Default::default() });
    let connection = world.fake(&provider);
    let request = movie_request(both("tt0078788", 28), Some("Localized"));

    world.app.servers.server_matcher.match_items(&connection, &request, false).await.unwrap();

    let queries = provider.title_queries.lock();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].original_name.as_deref(), Some("Original"));
    assert_eq!(provider.index_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn clear_discards_remembered_names_and_lookups() {
    let world = world().await;
    let meta = Arc::new(Mutex::new(Some(below())));
    cached(&world, &meta);
    let provider = name_provider();
    let connection = world.fake(&provider);
    let matcher = &world.app.servers.server_matcher;
    let request = episode_request(&world, "tt0078788:1:4");
    matcher.match_items(&connection, &request, false).await.unwrap();
    *meta.lock() = None;
    matcher.clear();
    assert_eq!(episode_request(&world, "tt0078788:1:4").name, None);
    matcher.match_items(&connection, &request, false).await.unwrap();
    assert_eq!(provider.title_queries.lock().len(), 2);
}
