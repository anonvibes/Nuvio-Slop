//! Port of PlexProviderTest.kt. The Plex server is a FakeServer on 127.0.0.1.

use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::app::App;
use crate::servers::plex::plex_mapper::legacy_guid_ids;
use crate::testing::{test_app, FakeServer, Recorded};
use crate::tracking::TrackingExternalIds;

struct Plex {
    app: Arc<App>,
    plex: Arc<PlexProvider>,
    http: FakeServer,
}

impl Plex {
    fn session(&self) -> ServerSession {
        ServerSession {
            connection: ServerConnection {
                id: "c1".into(),
                provider_id: PLEX_PROVIDER_ID.into(),
                name: "Home".into(),
                address: self.http.url.clone(),
                remote_server_id: "machine-1".into(),
                remote_user_id: "1".into(),
                user_name: "viewer".into(),
                credential_ref: "k1".into(),
                libraries: vec![movies(), shows()],
                enabled: true,
                use_catalog_metadata: false,
                import_watch_state: false,
            },
            token: "server-token".into(),
        }
    }

    fn requests(&self, path: &str) -> Vec<Recorded> {
        self.http.requests().into_iter().filter(|r| r.path == path).collect()
    }

    fn single(&self, path: &str) -> Recorded {
        let mut found = self.requests(path);
        assert_eq!(found.len(), 1, "{path}");
        found.remove(0)
    }
}

async fn provider(route: impl Fn(&Recorded) -> (u16, Value) + Send + Sync + 'static) -> Plex {
    let http = FakeServer::start(route).await;
    let app = test_app(None);
    let plex = app.servers.plex_provider.clone();
    Plex { app, plex, http }
}

fn movies() -> ServerLibrary {
    ServerLibrary { id: "1".into(), name: "Movies".into(), kind: ServerMediaKind::Movie, selected: true }
}

fn shows() -> ServerLibrary {
    ServerLibrary { id: "2".into(), name: "TV Shows".into(), kind: ServerMediaKind::Series, selected: true }
}

fn ok(body: Value) -> (u16, Value) {
    (200, body)
}

fn param(request: &Recorded, name: &str) -> Option<String> {
    url::form_urlencoded::parse(request.query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn reference(item_id: &str) -> ServerItemRef {
    ServerItemRef { connection_id: "c1".into(), item_id: item_id.into() }
}

fn movie_item_with(audio_codec: &str, channels: i32) -> Value {
    json!({ "MediaContainer": { "Metadata": [{
        "ratingKey": "10", "key": "/library/metadata/10", "type": "movie", "title": "Heat", "duration": 600000,
        "Media": [{ "id": 1, "videoResolution": "4k", "videoCodec": "hevc", "audioCodec": audio_codec,
            "audioChannels": channels, "container": "mkv",
            "Part": [{ "id": 5, "key": "/library/parts/5/123/file.mkv", "file": "/media/Heat.mkv", "size": 1000,
                "Stream": [
                    { "id": 100, "streamType": 2, "codec": "truehd", "languageCode": "eng", "displayTitle": "English (TRUEHD 7.1)", "selected": true },
                    { "id": 101, "streamType": 3, "codec": "srt", "key": "/library/streams/101", "languageCode": "eng", "displayTitle": "English (SRT External)" },
                    { "id": 102, "streamType": 3, "codec": "pgs", "languageCode": "fre", "displayTitle": "Fran\u{e7}ais (PGS)" },
                ] }] }],
    }] } })
}

fn movie_item() -> Value {
    movie_item_with("truehd", 8)
}

fn request() -> ServerPlaybackRequest {
    ServerPlaybackRequest {
        target: ServerPlaybackTarget { item: reference("10"), media_source_id: Some("5".into()) },
        capabilities: ServerPlayerCapabilities { direct_play_all: true, allow_direct_play: true },
        audio_stream_index: None,
        subtitle_stream_index: None,
    }
}

fn request_with(direct_play_all: bool, allow_direct_play: bool) -> ServerPlaybackRequest {
    ServerPlaybackRequest {
        capabilities: ServerPlayerCapabilities { direct_play_all, allow_direct_play },
        ..request()
    }
}

fn event(kind: ServerPlaybackEventType, position_ms: i64, is_paused: bool) -> ServerPlaybackEvent {
    ServerPlaybackEvent { kind, position_ms, is_paused }
}

const DECISION: &str = "/video/:/transcode/universal/decision";
const STOP: &str = "/video/:/transcode/universal/stop";

/// A server that converts: the decision, the stream choice, the timeline and the stop.
fn converting(request: &Recorded) -> (u16, Value) {
    match request.path.as_str() {
        DECISION => ok(json!({ "MediaContainer": { "generalDecisionCode": 1001, "transcodeDecisionText": "Video is transcoding" } })),
        "/library/parts/5" | "/:/timeline" | STOP => ok(Value::Null),
        _ => ok(movie_item()),
    }
}

#[tokio::test]
async fn lists_movie_and_show_libraries_only() {
    let p = provider(|_| {
        ok(json!({ "MediaContainer": { "Directory": [
            { "key": "1", "title": "Movies", "type": "movie" },
            { "key": "2", "title": "TV Shows", "type": "show" },
            { "key": "3", "title": "Music", "type": "artist" },
        ] } }))
    })
    .await;

    let libraries = p.plex.libraries(&p.session()).await.unwrap();

    assert_eq!(libraries, vec![movies(), shows()]);
    let requests = p.http.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("X-Plex-Token"), Some("server-token"));
    let device = p.app.account.sync_client_identity.current_client_id();
    assert_eq!(requests[0].header("X-Plex-Client-Identifier"), Some(device.as_str()));
}

#[tokio::test]
async fn reads_library_pages_with_numeric_tag_ids_and_unsigned_artwork() {
    let p = provider(|_| {
        ok(json!({ "MediaContainer": { "totalSize": 120, "Metadata": [{
            "ratingKey": "10", "type": "movie", "title": "The Matrix", "year": 1999, "thumb": "/library/metadata/10/thumb/1",
            "art": "/library/metadata/10/art/1", "audienceRating": 8.66,
            "Genre": [{ "id": 7, "tag": "Action" }],
            "Guid": [{ "id": "imdb://tt0133093" }, { "id": "tmdb://603" }, { "id": "tvdb://169" }],
        }] } }))
    })
    .await;

    let page = p.plex.library_page(&p.session(), &movies(), 50, 50).await.unwrap();

    assert_eq!(page.items.len(), 1);
    let title = &page.items[0];
    assert_eq!(page.total_count, Some(120));
    assert_eq!(title.preview.id, reference("10").encode());
    assert_eq!(title.preview.r#type, "movie");
    assert_eq!(title.preview.genres, vec!["Action".to_string()]);
    assert_eq!(title.preview.imdb_rating.as_deref(), Some("8.7"));
    assert_eq!(
        title.external_ids,
        TrackingExternalIds { imdb: Some("tt0133093".into()), tmdb: Some(603), tvdb: Some("169".into()), ..Default::default() }
    );
    let poster = title.preview.poster.clone().unwrap_or_default();
    assert!(poster.starts_with(&format!("{}/photo/:/transcode?", p.http.url)), "{poster}");
    assert!(poster.ends_with("#nuvio-plex=c1"), "{poster}");
    assert!(!poster.contains("server-token"));
    let url = p.single("/library/sections/1/all");
    assert_eq!(param(&url, "type").as_deref(), Some("1"));
    assert_eq!(param(&url, "X-Plex-Container-Start").as_deref(), Some("50"));
    assert_eq!(param(&url, "sort").as_deref(), Some("addedAt:desc"));
}

#[tokio::test]
async fn show_details_carry_every_episode_and_its_watch_state() {
    let p = provider(|request| match request.path.as_str() {
        "/library/metadata/20" => ok(json!({ "MediaContainer": { "Metadata": [{ "ratingKey": "20", "type": "show", "title": "Severance" }] } })),
        "/library/metadata/20/allLeaves" => ok(json!({ "MediaContainer": { "Metadata": [
            { "ratingKey": "21", "type": "episode", "title": "Good News", "parentIndex": 1, "index": 1, "duration": 3000000, "viewCount": 1 },
            { "ratingKey": "22", "type": "episode", "title": "Half Loop", "parentIndex": 1, "index": 2, "duration": 3000000, "viewOffset": 60000, "lastViewedAt": 1700000000 },
        ] } })),
        other => panic!("Unexpected {other}"),
    })
    .await;

    let details = p.plex.details(&p.session(), "20").await.unwrap();

    assert_eq!(details.meta.type_, "series");
    assert_eq!(
        details.meta.videos.iter().map(|v| (v.season, v.episode)).collect::<Vec<_>>(),
        [(Some(1), Some(1)), (Some(1), Some(2))]
    );
    let (first, second) = (&details.user_states[0], &details.user_states[1]);
    assert!(first.played);
    assert!(!second.played);
    assert_eq!(second.position_ms, 60_000);
    assert_eq!(second.last_played_epoch_ms, Some(1_700_000_000_000));
}

#[tokio::test]
async fn resume_row_shows_started_items_from_chosen_libraries() {
    let p = provider(|_| {
        ok(json!({ "MediaContainer": { "Metadata": [
            { "ratingKey": "31", "type": "episode", "title": "Pilot", "grandparentRatingKey": "30", "grandparentTitle": "Lost", "viewOffset": 5000, "librarySectionID": 2 },
            { "ratingKey": "40", "type": "movie", "title": "Heat", "viewOffset": 0, "librarySectionID": 1 },
            { "ratingKey": "50", "type": "movie", "title": "Other", "viewOffset": 9000, "librarySectionID": 9 },
        ] } }))
    })
    .await;

    let resume = p.plex.resume_items(&p.session(), 10).await.unwrap();

    assert_eq!(resume.iter().map(|t| t.preview.id.clone()).collect::<Vec<_>>(), [reference("30").encode()]);
    assert_eq!(resume[0].preview.name, "Lost");
}

#[tokio::test]
async fn finds_a_title_by_name_and_checks_its_ids() {
    let p = provider(|_| {
        ok(json!({ "MediaContainer": { "Metadata": [
            { "ratingKey": "10", "type": "movie", "title": "The Matrix", "year": 1999, "Guid": [{ "id": "tmdb://603" }] },
            { "ratingKey": "11", "type": "movie", "title": "The Matrix Reloaded", "year": 2003, "Guid": [{ "id": "tmdb://604" }] },
        ] } }))
    })
    .await;
    let query = ServerTitleQuery {
        ids: TrackingExternalIds { tmdb: Some(603), ..Default::default() },
        name: Some("The Matrix".into()),
        year: Some(1999),
        original_name: None,
    };

    let found = p.plex.lookup_title(&p.session(), &movies(), &query).await.unwrap().unwrap();

    assert_eq!(found.iter().map(|e| e.item_id.as_str()).collect::<Vec<_>>(), ["10", "11"]);
    assert_eq!(param(&p.single("/library/sections/1/all"), "year").as_deref(), Some("1999"));
}

#[tokio::test]
async fn finds_an_episode_by_its_numbers() {
    let p = provider(|_| {
        ok(json!({ "MediaContainer": { "Metadata": [
            { "ratingKey": "21", "type": "episode", "parentIndex": 1, "index": 1, "originallyAvailableAt": "2022-02-18" },
            { "ratingKey": "22", "type": "episode", "parentIndex": 1, "index": 2 },
        ] } }))
    })
    .await;
    let session = p.session();

    let first = p.plex.find_episode(&session, "20", 1, 1).await.unwrap().unwrap();
    assert_eq!(first.item_id, "21");
    assert_eq!(first.premiere_date.as_deref(), Some("2022-02-18"));
    assert_eq!(p.plex.find_episode(&session, "20", 2, 1).await.unwrap(), None);
}

#[tokio::test]
async fn marks_watched_with_the_library_scrobble() {
    let p = provider(|_| ok(Value::Null)).await;
    let session = p.session();

    p.plex.set_played(&session, "10", true).await.unwrap();
    p.plex.set_played(&session, "10", false).await.unwrap();

    let requests = p.http.requests();
    assert_eq!(requests.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), ["/:/scrobble", "/:/unscrobble"]);
    assert_eq!(param(&requests[0], "key").as_deref(), Some("10"));
    assert_eq!(param(&requests[0], "identifier").as_deref(), Some("com.plexapp.plugins.library"));
}

#[tokio::test]
async fn describes_each_version() {
    let p = provider(|_| ok(movie_item())).await;

    let candidates = p.plex.candidates(&p.session(), "10").await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].target.media_source_id.as_deref(), Some("5"));
    assert_eq!(candidates[0].title, "4K");
    assert_eq!(candidates[0].description.as_deref(), Some("HEVC \u{2022} TrueHD 7.1 \u{2022} MKV"));
    assert_eq!(candidates[0].filename.as_deref(), Some("Heat.mkv"));
}

#[tokio::test]
async fn names_dts_by_its_usual_name() {
    let p = provider(|_| ok(movie_item_with("dca", 6))).await;

    let candidates = p.plex.candidates(&p.session(), "10").await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].description.as_deref(), Some("HEVC \u{2022} DTS 5.1 \u{2022} MKV"));
}

#[tokio::test]
async fn direct_play_streams_the_part_with_the_token_in_headers() {
    let p = provider(|request| {
        if request.path.starts_with("/library/parts/") {
            (206, Value::String("x".into()))
        } else {
            ok(movie_item())
        }
    })
    .await;

    let playback = p.plex.prepare_playback(&p.session(), &request()).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::DirectPlay);
    let base = &p.http.url;
    assert!(playback.url.starts_with(&format!("{base}/library/parts/5/123/file.mkv?")), "{}", playback.url);
    let session_in_url = url::Url::parse(&playback.url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "X-Plex-Session-Identifier")
        .map(|(_, v)| v.into_owned());
    assert_eq!(playback.play_session_id, session_in_url);
    assert_eq!(playback.play_session_id.as_ref().map(String::len), Some(32));
    assert_eq!(playback.headers.get("X-Plex-Token").map(String::as_str), Some("server-token"));
    assert!(!playback.url.contains("server-token"));
    assert_eq!(playback.subtitles.len(), 1);
    let subtitle = &playback.subtitles[0];
    assert_eq!(subtitle.url, format!("{base}/library/streams/101"));
    assert_eq!(subtitle.language, "eng");
    assert_eq!(subtitle.headers.as_ref().and_then(|h| h.get("X-Plex-Token")).map(String::as_str), Some("server-token"));
    assert_eq!(p.single("/library/parts/5/123/file.mkv").header("Range"), Some("bytes=0-0"));
}

#[tokio::test]
async fn a_format_exo_player_cannot_play_goes_straight_to_plexs_conversion() {
    let p = provider(|request| match request.path.as_str() {
        DECISION => ok(json!({ "MediaContainer": { "generalDecisionCode": 1001, "transcodeDecisionText": "Audio is transcoding" } })),
        _ => ok(movie_item()),
    })
    .await;

    let playback = p.plex.prepare_playback(&p.session(), &request_with(false, true)).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::Transcode);
    assert!(!p.http.requests().iter().any(|r| r.path.starts_with("/library/parts/")));
}

#[tokio::test]
async fn a_format_exo_player_can_play_is_played_directly() {
    let p = provider(|request| {
        if request.path.starts_with("/library/parts/") {
            (206, Value::String("x".into()))
        } else {
            ok(movie_item_with("eac3", 8))
        }
    })
    .await;

    let playback = p.plex.prepare_playback(&p.session(), &request_with(false, true)).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::DirectPlay);
}

#[tokio::test]
async fn a_refused_file_means_plex_blocks_playing_away_from_home() {
    let p = provider(|request| {
        if request.path.starts_with("/library/parts/") {
            (403, Value::Null)
        } else {
            ok(movie_item())
        }
    })
    .await;

    let error = p.plex.prepare_playback(&p.session(), &request()).await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::RemotePlaybackBlocked);
}

#[tokio::test]
async fn fallback_asks_plex_to_convert_and_stops_the_conversion_at_the_end() {
    let p = provider(converting).await;
    let session = p.session();
    let mut wanted = request_with(true, false);
    wanted.subtitle_stream_index = Some(102);

    let playback = p.plex.prepare_playback(&session, &wanted).await.unwrap();
    p.plex.report(&session, &playback, &event(ServerPlaybackEventType::Start, 60_000, false)).await.unwrap();
    p.plex.report(&session, &playback, &event(ServerPlaybackEventType::Stop, 120_000, true)).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::Transcode);
    assert!(playback.url.starts_with(&format!("{}/video/:/transcode/universal/start.m3u8?", p.http.url)), "{}", playback.url);
    assert_eq!(playback.transcode_reasons, vec!["Video is transcoding".to_string()]);
    assert_eq!(
        playback.burn_in_subtitles.iter().map(|t| (t.index, t.selected)).collect::<Vec<_>>(),
        [(101, false), (102, true)]
    );
    let choice = p.single("/library/parts/5");
    assert_eq!(choice.method, "PUT");
    assert_eq!(param(&choice, "subtitleStreamID").as_deref(), Some("102"));
    let timeline = p.requests("/:/timeline");
    assert_eq!(
        timeline.iter().map(|r| param(r, "state").unwrap_or_default()).collect::<Vec<_>>(),
        ["playing", "stopped"]
    );
    let last = timeline.last().unwrap();
    assert_eq!(param(last, "state").as_deref(), Some("stopped"));
    assert_eq!(param(last, "time").as_deref(), Some("120000"));
    assert_eq!(param(&p.single(STOP), "session"), playback.play_session_id);
}

#[tokio::test]
async fn a_play_that_never_started_leaves_the_resume_point_alone() {
    let p = provider(converting).await;
    let session = p.session();
    let playback = p.plex.prepare_playback(&session, &request_with(true, false)).await.unwrap();

    p.plex.report(&session, &playback, &event(ServerPlaybackEventType::Stop, 0, true)).await.unwrap();

    assert!(p.requests("/:/timeline").is_empty());
    assert_eq!(p.requests(STOP).len(), 1);
}

#[tokio::test]
async fn a_conversion_that_copies_the_video_is_a_direct_stream() {
    let p = provider(|request| {
        if request.path == DECISION {
            ok(json!({ "MediaContainer": { "generalDecisionCode": 1001, "transcodeDecisionText": "Direct play not available; Conversion OK.",
                "Metadata": [{ "Media": [{ "Part": [{ "Stream": [{ "streamType": 1, "decision": "copy" }, { "streamType": 2, "decision": "transcode" }] }] }] }] } }))
        } else {
            ok(movie_item())
        }
    })
    .await;

    let playback = p.plex.prepare_playback(&p.session(), &request_with(true, false)).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::DirectStream);
    assert!(playback.transcode_reasons.is_empty());
}

#[tokio::test]
async fn a_refused_conversion_fails() {
    let p = provider(|request| {
        if request.path == DECISION {
            ok(json!({ "MediaContainer": { "generalDecisionCode": 2000, "generalDecisionText": "Not allowed" } }))
        } else {
            ok(movie_item())
        }
    })
    .await;

    let error = p.plex.prepare_playback(&p.session(), &request_with(true, false)).await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::Unsupported);
}

#[test]
fn reads_ids_from_older_agents() {
    let none = TrackingExternalIds::default;
    assert_eq!(legacy_guid_ids(Some("com.plexapp.agents.imdb://tt0133093?lang=en")), TrackingExternalIds { imdb: Some("tt0133093".into()), ..none() });
    assert_eq!(legacy_guid_ids(Some("com.plexapp.agents.themoviedb://603?lang=en")), TrackingExternalIds { tmdb: Some(603), ..none() });
    assert_eq!(legacy_guid_ids(Some("com.plexapp.agents.thetvdb://121361?lang=en")), TrackingExternalIds { tvdb: Some("121361".into()), ..none() });
    assert_eq!(legacy_guid_ids(Some("com.plexapp.agents.hama://anidb-23?lang=en")), TrackingExternalIds { anidb: Some(23), ..none() });
    assert_eq!(legacy_guid_ids(Some("plex://movie/5d776825880197001ec967c6")), none());
}
