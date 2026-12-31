//! Ports of MediaBrowserRequestTest, MediaBrowserPlaybackTest, MediaBrowserMapperTest and the rest of
//! MediaBrowserConnectionTest. Requests only ever go to a FakeServer on this machine.

use serde_json::{json, Value};

use super::*;
use crate::app::App;
use crate::servers::server_messages::readable_transcode_reason;
use crate::testing::{test_app, FakeServer, Recorded};

fn param(request: &Recorded, name: &str) -> Option<String> {
    url::form_urlencoded::parse(request.query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn text(request: &Recorded) -> String {
    String::from_utf8_lossy(&request.body).into_owned()
}

fn session(provider_id: &str, address: String) -> ServerSession {
    ServerSession {
        connection: ServerConnection {
            id: "cabc".into(),
            provider_id: provider_id.into(),
            name: "Home".into(),
            address,
            remote_server_id: "s1".into(),
            remote_user_id: "u1".into(),
            user_name: "viewer".into(),
            credential_ref: "k1".into(),
            libraries: vec![library("lib1", "Movies", ServerMediaKind::Movie)],
            enabled: true,
            use_catalog_metadata: false,
            import_watch_state: false,
        },
        token: "secret".into(),
    }
}

fn library(id: &str, name: &str, kind: ServerMediaKind) -> ServerLibrary {
    ServerLibrary { id: id.into(), name: name.into(), kind, selected: true }
}

fn jellyfin(app: &App) -> Arc<MediaBrowserProvider> {
    app.servers.jellyfin_provider.clone()
}

fn emby(app: &App) -> Arc<MediaBrowserProvider> {
    app.servers.emby_provider.clone()
}

fn ids(imdb: &str) -> TrackingExternalIds {
    TrackingExternalIds { imdb: Some(imdb.into()), ..Default::default() }
}

fn title_query(ids: TrackingExternalIds, name: Option<&str>, year: Option<i32>, original: Option<&str>) -> ServerTitleQuery {
    ServerTitleQuery { ids, name: name.map(str::to_string), year, original_name: original.map(str::to_string) }
}

fn entry(item_id: &str, ids: TrackingExternalIds, year: i32) -> ServerIndexEntry {
    ServerIndexEntry { item_id: item_id.into(), ids, year: Some(year) }
}

fn capabilities(direct_play_all: bool, allow_direct_play: bool) -> ServerPlayerCapabilities {
    ServerPlayerCapabilities { direct_play_all, allow_direct_play }
}

fn playback_request(item_id: &str, capabilities: ServerPlayerCapabilities) -> ServerPlaybackRequest {
    ServerPlaybackRequest {
        target: ServerPlaybackTarget {
            item: ServerItemRef { connection_id: "cabc".into(), item_id: item_id.into() },
            media_source_id: Some("ms1".into()),
        },
        capabilities,
        audio_stream_index: None,
        subtitle_stream_index: None,
    }
}

fn names(titles: &[ServerTitle]) -> Vec<String> {
    titles.iter().map(|t| t.preview.name.clone()).collect()
}

fn count_ending(requests: &[Recorded], suffix: &str) -> usize {
    requests.iter().filter(|r| r.path.ends_with(suffix)).count()
}

// MediaBrowserRequestTest

#[tokio::test]
async fn emby_looks_up_a_title_by_its_provider_ids_in_one_request() {
    let server = FakeServer::start(|_| {
        (200, json!({"Items": [{"Id": "m1", "Name": "Apocalypse Now", "Type": "Movie", "ProductionYear": 1979,
            "ProviderIds": {"Imdb": "tt0078788", "Tmdb": "28"}}]}))
    })
    .await;
    let app = test_app(None);
    let wanted = TrackingExternalIds { imdb: Some("tt0078788".into()), tmdb: Some(28), ..Default::default() };
    let query = title_query(wanted.clone(), Some("Apocalypse Now"), Some(1979), None);
    let found = emby(&app)
        .lookup_title(&session("emby", server.url.clone()), &library("lib1", "Movies", ServerMediaKind::Movie), &query)
        .await
        .unwrap();
    assert_eq!(found, Some(vec![entry("m1", wanted, 1979)]));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.path, "/emby/Users/u1/Items");
    assert_eq!(param(request, "anyProviderIdEquals").as_deref(), Some("imdb.tt0078788,tmdb.28"));
    assert_eq!(param(request, "parentId").as_deref(), Some("lib1"));
    assert_eq!(param(request, "includeItemTypes").as_deref(), Some("Movie"));
    assert_eq!(param(request, "recursive").as_deref(), Some("true"));
    assert_eq!(param(request, "fields").as_deref(), Some("ProviderIds,ProductionYear"));
    assert_eq!(param(request, "searchTerm"), None);
}

#[tokio::test]
async fn emby_cannot_look_up_a_title_without_imdb_tmdb_or_tvdb_ids() {
    let server = FakeServer::start(|_| (500, Value::Null)).await;
    let app = test_app(None);
    let query = title_query(TrackingExternalIds { kitsu: Some(1), ..Default::default() }, Some("Show"), None, None);
    let found = emby(&app)
        .lookup_title(&session("emby", server.url.clone()), &library("lib1", "Shows", ServerMediaKind::Series), &query)
        .await
        .unwrap();
    assert_eq!(found, None);
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn jellyfin_looks_up_a_title_by_name() {
    let server = FakeServer::start(|_| {
        (200, json!({"Items": [{"Id": "m1", "ProductionYear": 1979, "ProviderIds": {"Imdb": "tt0078788"}}]}))
    })
    .await;
    let app = test_app(None);
    let session = session("jellyfin", server.url.clone());
    let movies = library("lib1", "Movies", ServerMediaKind::Movie);
    let query = title_query(ids("tt0078788"), Some("Apocalypse Now"), Some(1979), None);
    let found = jellyfin(&app).lookup_title(&session, &movies, &query).await.unwrap();
    assert_eq!(found, Some(vec![entry("m1", ids("tt0078788"), 1979)]));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.path, "/Items");
    assert_eq!(param(request, "userId").as_deref(), Some("u1"));
    assert_eq!(param(request, "searchTerm").as_deref(), Some("Apocalypse Now"));
    assert_eq!(param(request, "parentId").as_deref(), Some("lib1"));
    assert_eq!(param(request, "limit").as_deref(), Some("20"));
    assert_eq!(param(request, "anyProviderIdEquals"), None);

    let nameless = title_query(ids("tt0078788"), None, None, None);
    assert_eq!(jellyfin(&app).lookup_title(&session, &movies, &nameless).await.unwrap(), None);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn jellyfin_tries_the_original_title_once_when_the_name_finds_nothing() {
    let server = FakeServer::start(|request| {
        if param(request, "searchTerm").as_deref() == Some("Intouchables") {
            (200, json!({"Items": [{"Id": "m1", "ProductionYear": 2011, "ProviderIds": {"Imdb": "tt1675434"}}]}))
        } else {
            (200, json!({"Items": [{"Id": "m9", "ProductionYear": 2011, "ProviderIds": {"Imdb": "tt0000009"}}]}))
        }
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", server.url.clone());
    let movies = library("lib1", "Movies", ServerMediaKind::Movie);
    let wanted = ids("tt1675434");

    let query = title_query(wanted.clone(), Some("The Intouchables"), Some(2011), Some("Intouchables"));
    let found = provider.lookup_title(&session, &movies, &query).await.unwrap().unwrap();
    assert!(found.contains(&entry("m1", wanted.clone(), 2011)));
    let terms: Vec<Option<String>> = server.requests().iter().map(|r| param(r, "searchTerm")).collect();
    assert_eq!(terms, vec![Some("The Intouchables".to_string()), Some("Intouchables".to_string())]);

    let query = title_query(wanted.clone(), Some("Intouchables"), Some(2011), Some("The Intouchables"));
    provider.lookup_title(&session, &movies, &query).await.unwrap();
    assert_eq!(server.requests().len(), 3);
    let query = title_query(wanted.clone(), Some("The Intouchables"), Some(2011), None);
    provider.lookup_title(&session, &movies, &query).await.unwrap();
    assert_eq!(server.requests().len(), 4);
    let query = title_query(wanted, Some("The Intouchables"), Some(2011), Some(" the intouchables "));
    provider.lookup_title(&session, &movies, &query).await.unwrap();
    assert_eq!(server.requests().len(), 5);
}

#[tokio::test]
async fn emby_asks_once_whatever_the_original_title() {
    let server = FakeServer::start(|_| (200, json!({"Items": []}))).await;
    let app = test_app(None);
    let query = title_query(ids("tt1675434"), Some("The Intouchables"), Some(2011), Some("Intouchables"));
    let found = emby(&app)
        .lookup_title(&session("emby", server.url.clone()), &library("lib1", "Movies", ServerMediaKind::Movie), &query)
        .await
        .unwrap();
    assert!(found.unwrap().is_empty());
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn searches_aio_streams_once_across_its_catalogs() {
    let server = FakeServer::start(|request| match request.path.as_str() {
        "/jellyfin/System/Info/Public" => {
            (200, json!({"ServerName": "Den", "Version": "10.10.7", "aiostreams": {"features": {}}}))
        }
        _ => (200, json!({"Items": [{"Id": "m1", "Name": "Heat", "Type": "Movie"}]})),
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    let libraries =
        [library("lib1", "Popular", ServerMediaKind::Movie), library("lib2", "Trending", ServerMediaKind::Movie)];
    let first = provider.search(&session, ServerMediaKind::Movie, &libraries, "heat", 30).await.unwrap();
    provider.search(&session, ServerMediaKind::Movie, &libraries, "heat", 30).await.unwrap();

    assert_eq!(names(&first), ["Heat"]);
    let requests = server.requests();
    assert_eq!(count_ending(&requests, "/System/Info/Public"), 1);
    assert_eq!(count_ending(&requests, "/Items"), 2);
    for request in requests.iter().filter(|r| r.path.ends_with("/Items")) {
        assert_eq!(param(request, "parentId"), None);
        assert_eq!(param(request, "searchTerm").as_deref(), Some("heat"));
        assert_eq!(param(request, "includeItemTypes").as_deref(), Some("Movie"));
    }
}

#[tokio::test]
async fn opens_libraries_that_need_a_genre_on_their_first_one() {
    let server = FakeServer::start(|request| {
        if request.path.ends_with("/Genres") {
            (200, json!({"Items": [{"Id": "g1", "Name": "Action"}]}))
        } else if param(request, "genreIds").as_deref() == Some("g1") {
            (200, json!({"Items": [{"Id": "m1", "Name": "Heat", "Type": "Movie"}], "TotalRecordCount": 60}))
        } else {
            (200, json!({"Items": [], "TotalRecordCount": 0}))
        }
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    let by_genre = library("lib1", "By genre", ServerMediaKind::Movie);
    let first = provider.library_page(&session, &by_genre, 0, 50).await.unwrap();
    provider.library_page(&session, &by_genre, 50, 50).await.unwrap();

    assert_eq!(names(&first.items), ["Heat"]);
    assert_eq!(first.total_count, Some(60));
    let requests = server.requests();
    assert_eq!(count_ending(&requests, "/Genres"), 1);
    let genres = requests.iter().find(|r| r.path.ends_with("/Genres")).unwrap();
    assert_eq!(param(genres, "parentId").as_deref(), Some("lib1"));
    assert_eq!(param(requests.last().unwrap(), "genreIds").as_deref(), Some("g1"));
}

#[tokio::test]
async fn lists_mixed_libraries_with_movies_and_shows() {
    let server = FakeServer::start(|request| {
        if request.path.ends_with("/UserViews") {
            (200, json!({"Items": [
                {"Id": "lib1", "Name": "Movies", "Type": "CollectionFolder", "CollectionType": "movies"},
                {"Id": "lib2", "Name": "Everything", "Type": "CollectionFolder"},
                {"Id": "lib3", "Name": "Music", "Type": "CollectionFolder", "CollectionType": "music"}]}))
        } else {
            (200, json!({"Items": [{"Id": "m1", "Name": "Heat", "Type": "Movie"}], "TotalRecordCount": 1}))
        }
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    let libraries = provider.libraries(&session).await.unwrap();
    provider.library_page(&session, libraries.last().unwrap(), 0, 50).await.unwrap();

    let kinds: Vec<ServerMediaKind> = libraries.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [ServerMediaKind::Movie, ServerMediaKind::Mixed]);
    let requests = server.requests();
    assert_eq!(param(requests.last().unwrap(), "includeItemTypes").as_deref(), Some("Movie,Series"));
}

#[tokio::test]
async fn searches_each_selected_library_on_jellyfin() {
    let server = FakeServer::start(|request| match request.path.as_str() {
        "/jellyfin/System/Info/Public" => (200, json!({"ServerName": "Den", "Version": "10.10.7"})),
        _ => (200, json!({"Items": [{"Id": "m1", "Name": "Heat", "Type": "Movie"}]})),
    })
    .await;
    let app = test_app(None);
    let libraries =
        [library("lib1", "Movies", ServerMediaKind::Movie), library("lib2", "4K", ServerMediaKind::Movie)];
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    let results = jellyfin(&app).search(&session, ServerMediaKind::Movie, &libraries, "heat", 30).await.unwrap();

    assert_eq!(names(&results), ["Heat"]);
    let parents: std::collections::BTreeSet<String> =
        server.requests().iter().filter(|r| r.path.ends_with("/Items")).filter_map(|r| param(r, "parentId")).collect();
    assert_eq!(parents.into_iter().collect::<Vec<_>>(), ["lib1", "lib2"]);
}

#[tokio::test]
async fn emby_sign_in_uses_api_root_and_emby_header() {
    let server = FakeServer::start(|request| match request.path.as_str() {
        "/emby/System/Info/Public" => (200, json!({"ServerName": "Den", "Version": "4.8.10.0", "Id": "srv"})),
        "/emby/Users/AuthenticateByName" => {
            (200, json!({"User": {"Id": "u1", "Name": "viewer"}, "AccessToken": "tok", "ServerId": "srv"}))
        }
        _ => (500, Value::Null),
    })
    .await;
    let app = test_app(None);
    let address = format!("{}/emby/web/index.html", server.url);
    let signed = emby(&app).sign_in(&address, "viewer", "pw").await.unwrap();

    assert_eq!(signed.address, server.url);
    assert_eq!(signed.server_name, "Den");
    assert_eq!(signed.server_id, "srv");
    assert_eq!(signed.user_id, "u1");
    assert_eq!(signed.token, "tok");
    let requests = server.requests();
    let auth = requests.last().unwrap();
    assert_eq!(auth.method, "POST");
    assert!(text(auth).contains("\"Pw\":\"pw\""));
    let header = auth.header("X-Emby-Authorization").unwrap_or("");
    assert!(header.starts_with("MediaBrowser Client=\"Nuvio\""));
    assert!(!header.contains("Token="));
    assert_eq!(auth.header("Authorization"), None);
}

#[tokio::test]
async fn emby_rejects_jellyfin_servers() {
    let server = FakeServer::start(|_| {
        (200, json!({"ServerName": "Den", "Version": "10.10.7", "ProductName": "Jellyfin Server", "Id": "srv"}))
    })
    .await;
    let app = test_app(None);
    let error = emby(&app).sign_in(&server.url, "viewer", "pw").await.unwrap_err();
    assert_eq!(error.failure, ServerFailure::Unsupported);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn emby_uses_user_scoped_routes() {
    let server = FakeServer::start(|request| {
        if request.path.ends_with("/Views") {
            (200, json!({"Items": [{"Id": "lib1", "Name": "Movies", "CollectionType": "movies"},
                {"Id": "m", "Name": "Music", "CollectionType": "music"}]}))
        } else if request.path.ends_with("/Items/Resume") {
            (200, json!({"Items": []}))
        } else {
            (200, Value::Null)
        }
    })
    .await;
    let app = test_app(None);
    let provider = emby(&app);
    let session = session("emby", server.url.clone());
    let libraries = provider.libraries(&session).await.unwrap();
    provider.resume_items(&session, 10).await.unwrap();
    provider.set_played(&session, "i1", true).await.unwrap();
    provider.set_played(&session, "i1", false).await.unwrap();

    assert_eq!(libraries, vec![library("lib1", "Movies", ServerMediaKind::Movie)]);
    let requests = server.requests();
    let calls: Vec<String> = requests.iter().map(|r| format!("{} {}", r.method, r.path)).collect();
    assert_eq!(
        calls,
        [
            "GET /emby/Users/u1/Views",
            "GET /emby/Users/u1/Items/Resume",
            "POST /emby/Users/u1/PlayedItems/i1",
            "DELETE /emby/Users/u1/PlayedItems/i1",
        ]
    );
    for request in &requests {
        assert!(request.header("X-Emby-Authorization").unwrap_or("").ends_with("Token=\"secret\""));
        assert_eq!(param(request, "userId"), None);
    }
}

#[tokio::test]
async fn jellyfin_uses_query_scoped_routes() {
    let server = FakeServer::start(|request| {
        if request.path.ends_with("/UserViews") {
            (200, json!({"Items": []}))
        } else {
            (200, Value::Null)
        }
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    provider.libraries(&session).await.unwrap();
    provider.set_played(&session, "i1", true).await.unwrap();

    let requests = server.requests();
    let calls: Vec<String> = requests.iter().map(|r| format!("{} {}?{}", r.method, r.path, r.query)).collect();
    assert_eq!(calls, ["GET /jellyfin/UserViews?userId=u1", "POST /jellyfin/UserPlayedItems/i1?userId=u1"]);
    for request in &requests {
        assert!(request.header("Authorization").unwrap_or("").ends_with("Token=\"secret\""));
        assert_eq!(request.header("X-Emby-Authorization"), None);
    }
}

#[tokio::test]
async fn offers_every_format_only_to_players_that_decode_everything() {
    let server = FakeServer::start(|_| {
        (200, json!({"PlaySessionId": "ps1", "MediaSources": [
            {"Id": "ms1", "SupportsDirectPlay": true, "TranscodingUrl": "/videos/i1/master.m3u8"}]}))
    })
    .await;
    let app = test_app(None);
    let provider = jellyfin(&app);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    for caps in [capabilities(true, true), capabilities(true, false), capabilities(false, true)] {
        provider.prepare_playback(&session, &playback_request("i1", caps)).await.unwrap();
    }

    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    let (direct, fallback, limited) = (&requests[0], &requests[1], &requests[2]);
    let every_format = "\"DirectPlayProfiles\":[{\"Type\":\"Video\"}]";
    assert_eq!(param(direct, "maxStreamingBitrate").as_deref(), Some("1000000000"));
    assert!(text(direct).contains("\"MaxStreamingBitrate\":1000000000"));
    assert!(text(direct).contains(every_format));
    assert!(!text(fallback).contains(every_format));
    assert!(!text(limited).contains(every_format));
    assert!(text(limited).contains("\"AudioCodec\":\"aac,mp3,ac3,eac3,flac,opus,vorbis\""));
}

#[tokio::test]
async fn transcodes_hevc_and_burns_in_image_subtitles() {
    let server = FakeServer::start(|_| {
        (200, json!({"PlaySessionId": "ps1", "MediaSources": [
            {"Id": "ms1", "TranscodingUrl": "/videos/i1/master.m3u8"}]}))
    })
    .await;
    let app = test_app(None);
    let session = session("jellyfin", format!("{}/jellyfin", server.url));
    let mut wanted = playback_request("i1", capabilities(true, false));
    wanted.subtitle_stream_index = Some(3);
    jellyfin(&app).prepare_playback(&session, &wanted).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(param(request, "subtitleStreamIndex").as_deref(), Some("3"));
    let body = text(request);
    assert!(body.contains("\"SubtitleStreamIndex\":3"));
    assert!(body.contains("\"VideoCodec\":\"hevc,h264\",\"AudioCodec\":\"aac,mp3,ac3\""));
    assert!(body.contains("\"BreakOnNonKeyFrames\":false"));
    assert!(body.contains("{\"Format\":\"pgssub\",\"Method\":\"Encode\"}"));
}

#[tokio::test]
async fn emby_prepares_and_reports_playback_through_api_root() {
    let server = FakeServer::start(|request| {
        if request.path.ends_with("/PlaybackInfo") {
            (200, json!({"PlaySessionId": "ps1", "MediaSources": [{"Id": "ms1", "SupportsDirectPlay": true}]}))
        } else {
            (200, Value::Null)
        }
    })
    .await;
    let app = test_app(None);
    let provider = emby(&app);
    let session = session("emby", server.url.clone());
    let mut wanted = playback_request("i1", capabilities(true, true));
    wanted.audio_stream_index = Some(2);
    let playback = provider.prepare_playback(&session, &wanted).await.unwrap();
    let progress =
        ServerPlaybackEvent { kind: ServerPlaybackEventType::Progress, position_ms: 1_500, is_paused: false };
    provider.report(&session, &playback, &progress).await.unwrap();

    let requests = server.requests();
    let info = &requests[0];
    assert_eq!(info.path, "/emby/Items/i1/PlaybackInfo");
    assert_eq!(param(info, "userId").as_deref(), Some("u1"));
    assert_eq!(param(info, "mediaSourceId").as_deref(), Some("ms1"));
    assert_eq!(param(info, "audioStreamIndex").as_deref(), Some("2"));
    let body = text(info);
    assert!(body.contains("\"AudioStreamIndex\":2"));
    assert!(body.contains("\"IsPlayback\":true"));
    assert!(body.contains("{\"Format\":\"subrip\",\"Method\":\"Embed\"}"));
    assert!(body.contains("{\"Format\":\"subrip\",\"Method\":\"External\"}"));
    assert!(playback.url.starts_with(&format!("{}/emby/Videos/i1/stream?static=true", server.url)));
    let report = &requests[1];
    assert_eq!(report.path, "/emby/Sessions/Playing/Progress");
    let body = text(report);
    assert!(body.contains("\"PositionTicks\":15000000"));
    assert!(body.contains("\"EventName\":\"TimeUpdate\""));
    assert!(body.contains("\"PlaySessionId\":\"ps1\""));
}

// MediaBrowserPlaybackTest (no requests are made: the answer is parsed here)

fn providers() -> (MediaBrowserProvider, MediaBrowserProvider) {
    let core = Core::for_tests(None);
    (MediaBrowserProvider::jellyfin(core.clone()), MediaBrowserProvider::emby(core))
}

fn jellyfin_session() -> ServerSession {
    session("jellyfin", "https://media.example.com/jellyfin".into())
}

fn emby_session() -> ServerSession {
    session("emby", "https://media.example.com".into())
}

fn request() -> ServerPlaybackRequest {
    playback_request("item1", capabilities(true, true))
}

fn transcode_only(direct_play_all: bool) -> ServerPlaybackRequest {
    playback_request("item1", capabilities(direct_play_all, false))
}

fn info(source: &str) -> PlaybackInfoResult {
    serde_json::from_str(&format!("{{\"PlaySessionId\": \"ps1\", \"MediaSources\": [{source}]}}")).unwrap()
}

fn played(
    provider: &MediaBrowserProvider,
    session: &ServerSession,
    request: &ServerPlaybackRequest,
    source: &str,
) -> ServerPlaybackSession {
    provider.playback_session(session, request, info(source), "d1").unwrap()
}

fn indexed(tracks: &[ServerTrack]) -> Vec<(i32, Option<String>, bool)> {
    tracks.iter().map(|t| (t.index, t.language.clone(), t.selected)).collect()
}

#[test]
fn direct_play_uses_static_stream_on_owning_server() {
    let (jellyfin, _) = providers();
    let playback = played(&jellyfin, &jellyfin_session(), &request(), r#"{"Id": "ms1", "SupportsDirectPlay": true, "ETag": "e1",
        "MediaStreams": [{"Type": "Subtitle", "Language": "eng", "DisplayTitle": "English", "DeliveryMethod": "External",
                          "DeliveryUrl": "/Videos/item1/ms1/Subtitles/3/0/Stream.srt"}]}"#);
    assert_eq!(playback.play_method, ServerPlayMethod::DirectPlay);
    assert!(playback.url.starts_with(
        "https://media.example.com/jellyfin/Videos/item1/stream?static=true&mediaSourceId=ms1&playSessionId=ps1"
    ));
    assert_eq!(playback.play_session_id.as_deref(), Some("ps1"));
    assert_eq!(playback.subtitles.len(), 1);
    assert_eq!(
        playback.subtitles[0].url,
        "https://media.example.com/jellyfin/Videos/item1/ms1/Subtitles/3/0/Stream.srt?api_key=secret"
    );
    assert_eq!(playback.subtitles[0].language, "eng");
}

#[test]
fn falls_back_to_server_transcode_without_duplicating_key() {
    let (jellyfin, _) = providers();
    let playback = played(&jellyfin, &jellyfin_session(), &transcode_only(false), r#"{"Id": "ms1", "SupportsDirectPlay": true,
        "TranscodingUrl": "/videos/item1/master.m3u8?MediaSourceId=ms1&ApiKey=secret"}"#);
    assert_eq!(playback.play_method, ServerPlayMethod::Transcode);
    assert_eq!(playback.url, "https://media.example.com/jellyfin/videos/item1/master.m3u8?MediaSourceId=ms1&ApiKey=secret");
}

#[test]
fn marks_remux_as_direct_stream() {
    let (jellyfin, _) = providers();
    let playback = played(&jellyfin, &jellyfin_session(), &request(), r#"{"Id": "ms1", "SupportsDirectStream": true,
        "TranscodingUrl": "/videos/item1/master.m3u8?MediaSourceId=ms1"}"#);
    assert_eq!(playback.play_method, ServerPlayMethod::DirectStream);
    assert!(playback.url.ends_with("&api_key=secret"));
}

#[test]
fn reports_permission_and_compatibility_failures() {
    let (jellyfin, _) = providers();
    let refused: PlaybackInfoResult = serde_json::from_str(r#"{"ErrorCode": "NotAllowed"}"#).unwrap();
    let denied = jellyfin.playback_session(&jellyfin_session(), &request(), refused, "d1").unwrap_err();
    assert_eq!(denied.failure, ServerFailure::Forbidden);
    let unsupported =
        jellyfin.playback_session(&jellyfin_session(), &request(), info(r#"{"Id": "ms1"}"#), "d1").unwrap_err();
    assert_eq!(unsupported.failure, ServerFailure::Unsupported);
}

#[test]
fn emby_streams_through_api_root() {
    let (_, emby) = providers();
    let playback = played(&emby, &emby_session(), &request(), r#"{"Id": "ms1", "SupportsDirectPlay": true,
        "MediaStreams": [{"Type": "Subtitle", "Language": "eng", "DeliveryMethod": "External",
                          "DeliveryUrl": "/Videos/item1/ms1/Subtitles/3/Stream.srt"}]}"#);
    assert!(playback.url.starts_with(
        "https://media.example.com/emby/Videos/item1/stream?static=true&mediaSourceId=ms1&playSessionId=ps1"
    ));
    assert!(playback.url.ends_with("&api_key=secret"));
    assert_eq!(playback.subtitles.len(), 1);
    assert_eq!(
        playback.subtitles[0].url,
        "https://media.example.com/emby/Videos/item1/ms1/Subtitles/3/Stream.srt?api_key=secret"
    );
}

#[test]
fn emby_resolves_relative_transcode_urls_once() {
    let (_, emby) = providers();
    let relative = played(&emby, &emby_session(), &transcode_only(false), r#"{"Id": "ms1",
        "TranscodingUrl": "/videos/item1/master.m3u8?MediaSourceId=ms1&api_key=secret"}"#);
    let expected = "https://media.example.com/emby/videos/item1/master.m3u8?MediaSourceId=ms1&api_key=secret";
    assert_eq!(relative.url, expected);
    let prefixed = played(&emby, &emby_session(), &transcode_only(false), r#"{"Id": "ms1",
        "TranscodingUrl": "/emby/videos/item1/master.m3u8?MediaSourceId=ms1"}"#);
    assert_eq!(prefixed.url, expected);
}

#[test]
fn lists_source_audio_and_marks_the_one_in_the_stream() {
    let (jellyfin, _) = providers();
    let streams = r#"[{"Type": "Video", "Index": 0},
        {"Type": "Audio", "Index": 1, "Language": "eng", "DisplayTitle": "English - AC3 - 5.1 - Default"},
        {"Type": "Audio", "Index": 2, "Language": "jpn", "DisplayTitle": "Japanese - AAC - Stereo"}]"#;
    let source = |url: &str| {
        format!("{{\"Id\": \"ms1\", \"DefaultAudioStreamIndex\": 1, \"MediaStreams\": {streams}, \"TranscodingUrl\": \"{url}\"}}")
    };
    let chosen = played(
        &jellyfin,
        &jellyfin_session(),
        &transcode_only(false),
        &source("/videos/item1/master.m3u8?MediaSourceId=ms1&AudioStreamIndex=2"),
    );
    assert_eq!(
        indexed(&chosen.audio_tracks),
        vec![(1, Some("eng".to_string()), false), (2, Some("jpn".to_string()), true)]
    );
    assert_eq!(chosen.audio_tracks.last().unwrap().label, "Japanese - AAC - Stereo");
    let default =
        played(&jellyfin, &jellyfin_session(), &transcode_only(false), &source("/videos/item1/master.m3u8"));
    let selected: Vec<i32> = default.audio_tracks.iter().filter(|t| t.selected).map(|t| t.index).collect();
    assert_eq!(selected, [1]);
}

#[test]
fn lists_burn_in_subtitles_and_transcode_reasons() {
    let (jellyfin, _) = providers();
    let playback = played(&jellyfin, &jellyfin_session(), &transcode_only(true), r#"{"Id": "ms1",
        "MediaStreams": [
          {"Type": "Subtitle", "Index": 3, "Codec": "PGSSUB", "Language": "eng", "DisplayTitle": "English - PGSSUB", "DeliveryMethod": "Encode"},
          {"Type": "Subtitle", "Index": 4, "Codec": "subrip", "Language": "spa", "DeliveryMethod": "External",
           "DeliveryUrl": "/Videos/item1/ms1/Subtitles/4/0/Stream.srt"}],
        "TranscodingUrl": "/videos/item1/master.m3u8?SubtitleStreamIndex=3&SubtitleMethod=Encode&TranscodeReasons=AudioCodecNotSupported%2C%20SubtitleCodecNotSupported"}"#);
    let burned: Vec<(i32, &str, bool)> =
        playback.burn_in_subtitles.iter().map(|t| (t.index, t.label.as_str(), t.selected)).collect();
    assert_eq!(burned, [(3, "English - PGSSUB", true)]);
    let languages: Vec<&str> = playback.subtitles.iter().map(|s| s.language.as_str()).collect();
    assert_eq!(languages, ["spa"]);
    assert_eq!(playback.transcode_reasons, ["AudioCodecNotSupported", "SubtitleCodecNotSupported"]);
    assert_eq!(readable_transcode_reason(&playback.transcode_reasons[0]), "Audio codec not supported");
}

#[test]
fn leaves_embedded_subtitles_to_the_player() {
    let (jellyfin, _) = providers();
    let playback = played(&jellyfin, &jellyfin_session(), &request(), r#"{"Id": "ms1", "SupportsDirectPlay": true,
        "MediaStreams": [
          {"Type": "Subtitle", "Index": 2, "Codec": "subrip", "Language": "eng", "DeliveryMethod": "Embed"},
          {"Type": "Subtitle", "Index": 3, "Codec": "subrip", "Language": "spa", "IsExternal": true,
           "DeliveryMethod": "External", "DeliveryUrl": "/Videos/item1/ms1/Subtitles/3/0/Stream.srt"}]}"#);
    let languages: Vec<&str> = playback.subtitles.iter().map(|s| s.language.as_str()).collect();
    assert_eq!(languages, ["spa"]);
}

// MediaBrowserMapperTest

fn mapper() -> Mapper<'static> {
    Mapper { base_url: "https://media.example.com/jellyfin".to_string(), connection_id: "cabc" }
}

fn movie() -> BaseItem {
    serde_json::from_value(json!({
        "Id": "f1c9a0",
        "Name": "Director's Cut",
        "Type": "Movie",
        "ProductionYear": 2007,
        "CommunityRating": 7.84,
        "RunTimeTicks": 72000000000i64,
        "ProviderIds": {"Imdb": "tt0111161", "Tmdb": "278", "Tvdb": null},
        "ImageTags": {"Primary": "p1"},
        "BackdropImageTags": ["b1"],
        "MediaSources": [
            {"Id": "ms1", "Name": "4K Remux", "Path": "/media/movie.mkv", "Container": "mkv", "Size": 50000000000i64,
             "MediaStreams": [{"Type": "Video", "Width": 3840, "Height": 1600, "DisplayTitle": "4K HEVC HDR"}]},
            {"Id": "ms2", "Name": "1080p", "Path": "/media/movie-1080p.mp4", "Container": "mp4"}
        ]
    }))
    .unwrap()
}

fn of_type(kind: &str) -> BaseItem {
    BaseItem { kind: Some(kind.to_string()), ..movie() }
}

fn source_ids(candidates: &[ServerCandidate]) -> Vec<String> {
    candidates.iter().filter_map(|c| c.target.media_source_id.clone()).collect()
}

#[test]
fn maps_preview_with_native_identity_and_unauthenticated_artwork() {
    let preview = mapper().preview(&movie()).unwrap();
    assert_eq!(
        ServerItemRef::parse(Some(&preview.id)),
        Some(ServerItemRef { connection_id: "cabc".into(), item_id: "f1c9a0".into() })
    );
    assert_eq!(preview.r#type, "movie");
    assert_eq!(preview.name, "Director's Cut");
    assert_eq!(preview.release_info.as_deref(), Some("2007"));
    assert_eq!(preview.imdb_rating.as_deref(), Some("7.8"));
    let poster = preview.poster.clone().unwrap();
    assert!(poster.starts_with("https://media.example.com/jellyfin/Items/f1c9a0/Images/Primary?tag=p1"));
    assert!(!poster.contains("api_key"));
}

#[test]
fn keeps_external_ids_separate_from_native_id() {
    let found = external_ids(&movie());
    assert_eq!(found.imdb.as_deref(), Some("tt0111161"));
    assert_eq!(found.tmdb, Some(278));
    assert_eq!(found.tvdb, None);
    assert_eq!(mapper().details(&movie(), &[]).unwrap().imdb_id.as_deref(), Some("tt0111161"));
}

#[test]
fn lists_every_version_as_candidate() {
    let candidates = mapper().candidates(&movie());
    assert_eq!(source_ids(&candidates), ["ms1", "ms2"]);
    assert_eq!(candidates[0].title, "4K Remux");
    assert_eq!(candidates[0].filename.as_deref(), Some("movie.mkv"));
}

#[test]
fn skips_versions_that_cannot_play() {
    let notice: MediaSource =
        serde_json::from_str(r#"{"Id": "notice", "Type": "Placeholder", "Name": "Torrentio: rate limited"}"#).unwrap();
    let mut with_notices = movie();
    with_notices.media_sources.push(notice.clone());
    assert_eq!(source_ids(&mapper().candidates(&with_notices)), ["ms1", "ms2"]);

    let only_notice = BaseItem { media_sources: vec![notice], ..movie() };
    assert!(mapper().candidates(&only_notice).is_empty());
}

#[test]
fn missing_items_have_no_candidates() {
    let missing = BaseItem { location_type: Some("Virtual".into()), ..movie() };
    assert!(mapper().candidates(&missing).is_empty());
}

#[test]
fn maps_episodes_with_native_ids_and_availability() {
    let episode: BaseItem = serde_json::from_str(
        r#"{"Id": "e42", "Name": "Pilot", "Type": "Episode", "ParentIndexNumber": 0, "IndexNumber": 1, "LocationType": "Virtual"}"#,
    )
    .unwrap();
    let video = mapper().video(&episode).unwrap();
    assert_eq!(video.id, ServerItemRef { connection_id: "cabc".into(), item_id: "e42".into() }.encode());
    assert_eq!(video.season, Some(0));
    assert_eq!(video.episode, Some(1));
    assert!(!video.available);
}

#[test]
fn maps_collections_and_collection_libraries() {
    assert_eq!(mapper().preview(&of_type("BoxSet")).unwrap().r#type, "collection");
    assert_eq!(mapper().preview(&of_type("Folder")).unwrap().r#type, "collection");
    assert_eq!(library_kind(Some("boxsets"), None), Some(ServerMediaKind::Collection));
    assert_eq!(library_kind(Some("music"), None), None);
    assert_eq!(library_kind(None, Some("CollectionFolder")), Some(ServerMediaKind::Mixed));
    assert_eq!(library_kind(Some("mixed"), Some("CollectionFolder")), Some(ServerMediaKind::Mixed));
    assert_eq!(library_kind(None, Some("UserView")), None);
}

#[test]
fn reads_every_known_provider_id() {
    let mut item = movie();
    item.provider_ids = serde_json::from_value(
        json!({"Imdb": "tt1", "AniList": "21", "Kitsu": "7442", "MyAnimeList": "5114", "Zap2It": "EP1"}),
    )
    .unwrap();
    let found = external_ids(&item);
    assert_eq!(found.imdb.as_deref(), Some("tt1"));
    assert_eq!(found.anilist, Some(21));
    assert_eq!(found.kitsu, Some(7442));
    assert_eq!(found.mal, Some(5114));
    assert_eq!(found.trakt, None);
}

#[test]
fn ignores_unsupported_item_types() {
    assert!(mapper().preview(&of_type("MusicAlbum")).is_none());
}

// MediaBrowserConnectionTest (address normalising is tested in the parent file)

#[test]
fn preserves_reverse_proxy_base_path_in_requests() {
    let url = build_url(
        "https://media.example.com/jellyfin",
        &format!("/Items/{}", path_segment("abc")),
        &[("userId", Some("u1".to_string())), ("skip", None)],
    )
    .unwrap();
    assert_eq!(url, "https://media.example.com/jellyfin/Items/abc?userId=u1");
}

#[test]
fn requires_supported_jellyfin_version() {
    let (jellyfin, _) = providers();
    for version in ["10.9.0", "10.10.7", "10.11.0-rc1", "11.0.0"] {
        assert!(jellyfin.is_supported_version(Some(version)), "{version}");
    }
    assert!(!jellyfin.is_supported_version(Some("10.8.13")));
    assert!(!jellyfin.is_supported_version(Some("4.8.10.0")));
    assert!(!jellyfin.is_supported_version(None));
}

#[test]
fn requires_supported_emby_server() {
    let (_, emby) = providers();
    let info = |version: Option<&str>, product: Option<&str>| PublicInfo {
        version: version.map(str::to_string),
        product_name: product.map(str::to_string),
        ..Default::default()
    };
    for version in ["4.7.0.0", "4.8.10.0", "4.9.1.2"] {
        assert!(emby.is_supported(&info(Some(version), None)), "{version}");
    }
    assert!(!emby.is_supported(&info(Some("4.6.7.0"), None)));
    assert!(!emby.is_supported(&info(Some("10.10.7"), Some("Jellyfin Server"))));
    assert!(!emby.is_supported(&info(None, None)));
}
