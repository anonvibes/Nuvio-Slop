//! Port of SiloProviderTest.kt. Silo is a FakeServer on 127.0.0.1; the clock is the provider's test clock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::app::App;
use crate::servers::silo::silo_mapper::{content_id_external_ids, episode_content_id};
use crate::testing::{test_app, FakeServer, Recorded};
use crate::tracking::TrackingExternalIds;

const START: i64 = 1_000_000;

struct Silo {
    _app: Arc<App>,
    silo: Arc<SiloProvider>,
    http: FakeServer,
}

impl Silo {
    fn advance(&self, by: i64) {
        *self.silo.test_now.lock() = Some(self.clock() + by);
    }

    fn clock(&self) -> i64 {
        self.silo.test_now.lock().unwrap_or(START)
    }

    fn requests(&self, path: &str) -> Vec<Recorded> {
        self.http.requests().into_iter().filter(|r| r.path == path).collect()
    }

    fn single(&self, path: &str) -> Recorded {
        let mut found = self.requests(path);
        assert_eq!(found.len(), 1, "{path}");
        found.remove(0)
    }

    fn session(&self) -> ServerSession {
        self.session_with(credential())
    }

    fn session_with(&self, credential: SiloCredential) -> ServerSession {
        ServerSession {
            connection: ServerConnection {
                id: "c1".into(),
                provider_id: SILO_PROVIDER_ID.into(),
                name: "Silo".into(),
                address: self.http.url.clone(),
                remote_server_id: "server-1".into(),
                remote_user_id: "u1".into(),
                user_name: "viewer".into(),
                credential_ref: "k1".into(),
                libraries: Vec::new(),
                enabled: true,
                use_catalog_metadata: false,
                import_watch_state: false,
            },
            token: encode_credential(&credential),
        }
    }

    fn server(&self, code_sign_in: bool, cancels_codes: bool) -> SiloServer {
        SiloServer {
            address: self.http.url.clone(),
            server_id: "server-1".into(),
            name: "Silo".into(),
            password_sign_in: true,
            code_sign_in,
            cancels_codes,
        }
    }
}

async fn silo(route: impl Fn(&Recorded) -> (u16, Value) + Send + Sync + 'static) -> Silo {
    let http = FakeServer::start(route).await;
    let app = test_app(None);
    let silo = app.servers.silo_provider.clone();
    *silo.test_now.lock() = Some(START);
    Silo { _app: app, silo, http }
}

async fn silent() -> Silo {
    silo(|request| panic!("No request expected: {}", request.path)).await
}

fn ok(body: Value) -> (u16, Value) {
    (200, body)
}

fn problem(status: u16, code: &str) -> (u16, Value) {
    (status, json!({ "type": format!("https://silo.example/problems/{code}"), "title": "x" }))
}

fn credential() -> SiloCredential {
    SiloCredential {
        access: "access-1".into(),
        refresh: "refresh-1".into(),
        issued_at_ms: START,
        access_expires_at_ms: START + 8 * 3_600_000,
        profile_id: "p1".into(),
        profile_token: Some("pin-token".into()),
        sign_in_id: String::new(),
        synced_at_ms: 0,
    }
}

fn saved(token: &str) -> SiloCredential {
    credential_or_none(token).expect("credential")
}

fn param(request: &Recorded, name: &str) -> Option<String> {
    url::form_urlencoded::parse(request.query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn reference(item_id: &str) -> ServerItemRef {
    ServerItemRef { connection_id: "c1".into(), item_id: item_id.into() }
}

fn movies() -> ServerLibrary {
    ServerLibrary { id: "l1".into(), name: "Movies".into(), kind: ServerMediaKind::Movie, selected: true }
}

fn playback_route(request: &Recorded) -> (u16, Value) {
    match request.path.as_str() {
        "/api/v2/playback/capabilities" => ok(json!({
            "installation_id": "inst-1", "state": "available", "allowed": true,
            "protocol_versions": [3], "features": ["sequenced_progress_v1"],
        })),
        "/api/v2/watch/movie-tmdb-603" => ok(json!({
            "content_id": "movie-tmdb-603",
            "versions": [{
                "file_id": "f1", "resolution": "2160p", "codec_video": "hevc", "container": "mkv",
                "video_tracks": [{ "dv_profile": 7, "dv_bl_compat_id": 6 }],
                "audio_tracks": [{
                    "codec": "truehd", "profile": "Dolby TrueHD + Dolby Atmos", "layout": "7.1",
                    "language": "eng", "default": true,
                }],
            }],
        })),
        "/api/v2/playback/start" => ok(json!({
            "outcome": "playable", "session_id": "s1",
            "playback_plan": {
                "plan_id": "p", "plan_attempt_key": "k", "delivery": "original_http",
                "stream": { "url": "/api/v2/stream/s1/original" },
                "selected_tracks": { "audio": { "id": "a0", "index": 0 } },
                "subtitle": { "inventory": [{
                    "track_id": "t1", "combined_index": 3, "source": "sidecar", "language": "eng",
                    "label": "English", "delivery": "sidecar", "url": "/api/v2/subs/t1.vtt",
                }] },
                "timeline": { "timeline_offset_seconds": 0, "can_seek_anywhere": true },
            },
        })),
        _ => ok(json!({})),
    }
}

fn playback_request() -> ServerPlaybackRequest {
    ServerPlaybackRequest {
        target: ServerPlaybackTarget { item: reference("movie-tmdb-603"), media_source_id: Some("f1".into()) },
        capabilities: ServerPlayerCapabilities { direct_play_all: true, allow_direct_play: true },
        audio_stream_index: None,
        subtitle_stream_index: None,
    }
}

fn event(kind: ServerPlaybackEventType, position_ms: i64, is_paused: bool) -> ServerPlaybackEvent {
    ServerPlaybackEvent { kind, position_ms, is_paused }
}

#[tokio::test]
async fn finds_the_server_and_how_it_signs_in() {
    let s = silo(|request| match request.path.as_str() {
        "/api/v2/system/info" => ok(json!({ "api_major": 2 })),
        "/api/v2/system/identity" => ok(json!({ "server_id": "server-1" })),
        "/api/v2/auth/providers" => ok(json!({ "password_login": true, "items": [] })),
        "/api/v2/theme/branding" => ok(json!({ "server_name": "Paul's Silo" })),
        "/api/v2/auth/device/capability" => ok(json!({ "state": "available", "cancel": true })),
        other => panic!("Unexpected {other}"),
    })
    .await;

    let typed = format!("{}/", s.http.url.trim_start_matches("http://"));
    let server = s.silo.find_server(&typed).await.unwrap();

    assert_eq!(server.address, s.http.url);
    assert_eq!(server.server_id, "server-1");
    assert_eq!(server.name, "Paul's Silo");
    assert!(server.password_sign_in);
    assert!(server.code_sign_in);
}

#[tokio::test]
async fn a_website_that_is_not_silo_says_so() {
    let s = silo(|_| ok(Value::String("<html>Welcome</html>".into()))).await;

    let error = s.silo.find_server(&s.http.url).await.unwrap_err();

    assert_eq!(SiloProvider::sign_in_problem(&error), Some(SiloSignInProblem::NotSilo));
}

#[tokio::test]
async fn a_code_moves_its_deadline_while_someone_has_it_open() {
    let s = silo(|request| match request.path.as_str() {
        "/api/v2/auth/device/start" => ok(json!({
            "device_code": "dev", "user_code": "48217730",
            "verification_uri": "https://silo.example.com/activate",
            "verification_uri_complete": "https://silo.example.com/activate?code=48217730",
            "expires_in": 900, "expires_at": "2026-11-08T10:15:00Z", "interval": 3,
        })),
        _ => ok(json!({ "status": "pending", "opened": true, "expires_at": "2026-11-08T10:20:00Z", "poll_after": 5 })),
    })
    .await;
    let server = s.server(true, true);

    let code = s.silo.start_code(&server).await.unwrap();
    let status = s.silo.poll_code(&server, &code).await.unwrap();

    let started = s.single("/api/v2/auth/device/start").json();
    assert!(["windows", "macos"].contains(&started["device_platform"].as_str().unwrap()));
    assert_eq!(code.shown_code(), "4821 7730");
    let SiloCodeStatus::Waiting { opened, expires_at_ms, poll_after_ms } = status else { panic!("waiting") };
    assert_eq!(expires_at_ms, s.clock() + 900_000 + 300_000);
    assert!(opened);
    assert_eq!(poll_after_ms, 5_000);
}

#[tokio::test]
async fn an_approved_code_hands_over_the_tokens() {
    let s = silo(|_| {
        ok(json!({ "status": "approved", "tokens": {
            "access_token": "a", "refresh_token": "r", "expires_in": 3600,
            "user": { "id": "u1", "username": "paul" },
        } }))
    })
    .await;
    let server = s.server(true, true);
    let code = SiloCode {
        device_code: "dev".into(),
        user_code: "48217730".into(),
        link: String::new(),
        link_with_code: String::new(),
        expires_at_ms: s.clock() + 1_000,
        server_expires_at: None,
        poll_every_ms: 3_000,
    };

    let SiloCodeStatus::Approved { tokens } = s.silo.poll_code(&server, &code).await.unwrap() else {
        panic!("approved")
    };

    assert_eq!(tokens.user_name, "paul");
    assert_eq!(tokens.access_expires_at_ms, s.clock() + 3_600_000);
}

#[tokio::test]
async fn a_temporary_password_is_refused_and_the_sign_in_ended() {
    let s = silo(|request| match request.path.as_str() {
        "/api/v2/auth/login" => ok(json!({
            "access_token": "a", "refresh_token": "r", "expires_in": 3600,
            "user": { "id": "u1", "username": "paul", "password_change_required": true },
        })),
        _ => ok(Value::Null),
    })
    .await;
    let server = s.server(false, false);

    let error = s.silo.password_sign_in(&server, "paul", "secret").await.unwrap_err();

    assert_eq!(SiloProvider::sign_in_problem(&error), Some(SiloSignInProblem::TemporaryPassword));
    assert_eq!(s.single("/api/v2/auth/logout").header("Authorization"), Some("Bearer a"));
}

#[tokio::test]
async fn password_sign_in_switched_off_is_named() {
    let s = silo(|_| problem(403, "local_login_disabled")).await;
    let server = s.server(true, true);

    let error = s.silo.password_sign_in(&server, "paul", "secret").await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::Forbidden);
    assert_eq!(SiloProvider::sign_in_problem(&error), Some(SiloSignInProblem::PasswordSignInOff));
}

#[tokio::test]
async fn the_saved_token_holds_the_profile() {
    let s = silent().await;
    let mut server = s.server(true, true);
    server.name = "Paul's Silo".into();
    let tokens = SiloTokens {
        access: "a".into(),
        refresh: "r".into(),
        issued_at_ms: s.clock(),
        access_expires_at_ms: s.clock() + 3_600_000,
        user_id: "u1".into(),
        user_name: "paul".into(),
        password_change_needed: false,
    };
    let kids = SiloProfile { id: "p2".into(), name: "Kids".into(), has_pin: true, is_child: true, is_primary: false };

    let sign_in = s.silo.sign_in_with(&server, &tokens, &kids, Some("pin-token"), 2);

    assert_eq!(sign_in.user_name, "paul \u{b7} Kids");
    assert_eq!(sign_in.user_id, "u1/p2");
    let saved = saved(&sign_in.token);
    assert_eq!(saved.profile_id, "p2");
    assert_eq!(saved.profile_token.as_deref(), Some("pin-token"));
    assert_eq!(saved.refresh, "r");
}

#[tokio::test]
async fn requests_carry_the_token_and_profile() {
    let s = silo(|_| {
        ok(json!({ "items": [
            { "id": "l1", "name": "Movies", "type": "movies", "sort_order": 2 },
            { "id": "l2", "name": "Shows", "type": "series", "sort_order": 1 },
            { "id": "l3", "name": "Everything", "type": "mixed", "sort_order": 3 },
            { "id": "l4", "name": "Music", "type": "music", "sort_order": 4 },
        ] }))
    })
    .await;

    let libraries = s.silo.libraries(&s.session()).await.unwrap();

    assert_eq!(libraries.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["l2", "l1", "l3"]);
    assert_eq!(libraries.last().unwrap().kind, ServerMediaKind::Mixed);
    let requests = s.http.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("Authorization"), Some("Bearer access-1"));
    assert_eq!(requests[0].header("X-Profile-Id"), Some("p1"));
    assert_eq!(requests[0].header("X-Profile-Token"), Some("pin-token"));
}

#[tokio::test]
async fn pages_through_a_library_with_silos_cursors() {
    let s = silo(|request| {
        let number = if param(request, "cursor").is_none() { 1 } else { 2 };
        ok(json!({
            "items": [{
                "content_id": format!("movie-tmdb-{number}"), "type": "movie", "title": "T",
                "poster_url": "/api/v2/artwork/p.jpg?exp=2000000000&sig=x",
            }],
            "page": { "has_more": true, "next_cursor": "next-1" },
            "total": 2, "total_exact": true, "window_cursor": "w",
        }))
    })
    .await;

    let first = s.silo.library_page(&s.session(), &movies(), 0, 1).await.unwrap();
    let second = s.silo.library_page(&s.session(), &movies(), 1, 1).await.unwrap();

    let requests = s.http.requests();
    assert_eq!(first.total_count, Some(2));
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].preview.id, reference("movie-tmdb-1").encode());
    assert_eq!(first.items[0].external_ids, TrackingExternalIds { tmdb: Some(1), ..Default::default() });
    assert_eq!(param(&requests[1], "cursor").as_deref(), Some("next-1"));
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].preview.id, reference("movie-tmdb-2").encode());
    assert_eq!(param(&requests[0], "type").as_deref(), Some("movie"));
    assert_eq!(param(&requests[0], "sort").as_deref(), Some("-added_at"));
    let poster = first.items[0].preview.poster.clone().unwrap_or_default();
    assert!(poster.starts_with(&format!("{}/api/v2/artwork/p.jpg?exp=2000000000", s.http.url)), "{poster}");
    assert!(poster.ends_with("#nuvio-silo=c1.movie-tmdb-1.poster"), "{poster}");
}

#[tokio::test]
async fn a_title_named_after_its_id_is_one_read_away() {
    let s = silo(|request| match request.path.as_str() {
        "/api/v2/catalog/items/movie-tmdb-603" => ok(json!({
            "content_id": "movie-tmdb-603", "type": "movie", "title": "The Matrix", "year": 1999, "imdb_id": "tt0133093",
        })),
        _ => (404, Value::Null),
    })
    .await;
    let query = ServerTitleQuery {
        ids: TrackingExternalIds { tmdb: Some(603), ..Default::default() },
        name: Some("The Matrix".into()),
        year: Some(1999),
        original_name: None,
    };

    let found = s.silo.lookup_title(&s.session(), &movies(), &query).await.unwrap().unwrap();

    assert_eq!(found.iter().map(|e| e.item_id.as_str()).collect::<Vec<_>>(), ["movie-tmdb-603"]);
    assert_eq!(found[0].ids.imdb.as_deref(), Some("tt0133093"));
    assert_eq!(s.http.requests().len(), 1);
}

#[tokio::test]
async fn finds_an_episode_under_a_series_named_after_its_id() {
    let s = silo(|request| match request.path.as_str() {
        "/api/v2/catalog/items/episode-tvdb-121361-1-2" => ok(json!({
            "content_id": "episode-tvdb-121361-1-2", "type": "episode", "season_number": 1, "episode_number": 2,
            "air_date": "2011-04-24",
        })),
        _ => (404, Value::Null),
    })
    .await;

    let episode = s.silo.find_episode(&s.session(), "series-tvdb-121361", 1, 2).await.unwrap().unwrap();

    assert_eq!(episode.item_id, "episode-tvdb-121361-1-2");
    assert_eq!(episode.premiere_date.as_deref(), Some("2011-04-24"));
}

#[tokio::test]
async fn describes_each_version() {
    let s = silo(playback_route).await;

    let candidates = s.silo.candidates(&s.session(), "movie-tmdb-603").await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].title, "2160p");
    assert_eq!(
        candidates[0].description.as_deref(),
        Some("HEVC \u{2022} DV P7.6 \u{2022} eng TrueHD Atmos 7.1 \u{2022} MKV")
    );
}

#[tokio::test]
async fn leaves_out_language_codes_that_are_not_a_language() {
    let s = silo(|request| {
        if request.path == "/api/v2/watch/movie-tmdb-603" {
            ok(json!({
                "content_id": "movie-tmdb-603",
                "versions": [{
                    "file_id": "f1", "resolution": "1080p", "codec_video": "h264", "container": "mkv",
                    "audio_tracks": [{ "codec": "eac3", "layout": "5.1(side)", "language": "mul", "default": true }],
                }],
            }))
        } else {
            playback_route(request)
        }
    })
    .await;

    let candidates = s.silo.candidates(&s.session(), "movie-tmdb-603").await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].description.as_deref(), Some("AVC \u{2022} EAC3 5.1 \u{2022} MKV"));
}

#[tokio::test]
async fn starts_playback_from_silos_plan() {
    let s = silo(playback_route).await;

    let playback = s.silo.prepare_playback(&s.session(), &playback_request()).await.unwrap();

    assert_eq!(playback.play_method, ServerPlayMethod::DirectPlay);
    assert_eq!(playback.url, format!("{}/api/v2/stream/s1/original", s.http.url));
    assert_eq!(playback.headers.get("Authorization").map(String::as_str), Some("Bearer access-1"));
    assert_eq!(playback.subtitles.len(), 1);
    assert_eq!(playback.subtitles[0].url, format!("{}/api/v2/subs/t1.vtt", s.http.url));
    assert_eq!(playback.audio_tracks.iter().map(|t| (t.index, t.selected)).collect::<Vec<_>>(), [(0, true)]);
    let start = s.single("/api/v2/playback/start").json();
    assert_eq!(start["installation_id"], "inst-1");
    assert_eq!(start["file_id"], "f1");
    assert_eq!(start["profile_id"], "p1");
    assert_eq!(start["quality_preference"], "auto");
}

#[tokio::test]
async fn stops_the_play_with_its_sequence_and_position() {
    let s = silo(playback_route).await;
    let session = s.session();
    let playback = s.silo.prepare_playback(&session, &playback_request()).await.unwrap();

    s.silo.report(&session, &playback, &event(ServerPlaybackEventType::Progress, 10_000, false)).await.unwrap();
    s.silo.report(&session, &playback, &event(ServerPlaybackEventType::Stop, 20_000, true)).await.unwrap();

    let progress = s.single("/api/v2/playback/s1/progress").json();
    let stop = s.single("/api/v2/playback/s1");
    let stop_body = stop.json();
    assert_eq!(progress["sequence"], 1);
    assert_eq!(stop.method, "DELETE");
    assert_eq!(stop_body["sequence"], 2);
    assert_eq!(stop_body["position"].as_f64(), Some(20.0));
}

#[tokio::test]
async fn a_refused_play_fails() {
    let s = silo(|request| {
        if request.path == "/api/v2/playback/start" {
            ok(json!({ "outcome": "terminal", "terminal": { "reason": "stream_limit_reached", "message": "Too many streams" } }))
        } else {
            playback_route(request)
        }
    })
    .await;

    let error = s.silo.prepare_playback(&s.session(), &playback_request()).await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::Unsupported);
}

#[tokio::test]
async fn renews_the_token_once_half_its_life_has_passed() {
    let s = silent().await;

    assert!(!s.silo.renewal_due(&s.session()));
    s.advance(4 * 3_600_000);
    assert!(s.silo.renewal_due(&s.session()));
}

#[tokio::test]
async fn renewal_keeps_the_profile_and_stores_the_new_pair() {
    let s = silo(|_| ok(json!({ "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 28800 }))).await;

    let renewed = saved(&s.silo.renew_token(&s.session(), None).await.unwrap().unwrap());

    assert_eq!(renewed.access, "access-2");
    assert_eq!(renewed.refresh, "refresh-2");
    assert_eq!(renewed.profile_id, "p1");
    assert_eq!(renewed.profile_token.as_deref(), Some("pin-token"));
    assert_eq!(renewed.access_expires_at_ms, s.clock() + 28_800_000);
    let requests = s.http.requests();
    assert_eq!(requests.len(), 1);
    assert!(String::from_utf8_lossy(&requests[0].body).contains("refresh-1"));
}

#[tokio::test]
async fn a_stop_that_meets_an_expired_token_is_sent_again() {
    let stops = AtomicUsize::new(0);
    let s = silo(move |request| {
        if request.method == "DELETE" && stops.fetch_add(1, Ordering::SeqCst) == 0 {
            problem(401, "authentication_required")
        } else {
            playback_route(request)
        }
    })
    .await;
    let session = s.session();
    let playback = s.silo.prepare_playback(&session, &playback_request()).await.unwrap();
    let stop = event(ServerPlaybackEventType::Stop, 20_000, true);

    let error = s.silo.report(&session, &playback, &stop).await.unwrap_err();
    s.silo.report(&session, &playback, &stop).await.unwrap();

    assert_eq!(error.failure, ServerFailure::AuthRequired);
    assert_eq!(s.requests("/api/v2/playback/s1").iter().filter(|r| r.method == "DELETE").count(), 2);
}

#[tokio::test]
async fn any_auth_answer_is_worth_one_renewal() {
    let s = silo(|request| {
        if request.path.ends_with("/auth/refresh") {
            ok(json!({ "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 3600 }))
        } else {
            problem(401, "authentication_required")
        }
    })
    .await;
    let failure = s.silo.libraries(&s.session()).await.unwrap_err();

    let renewed = s.silo.renew_token(&s.session(), Some(&failure)).await.unwrap();

    assert_eq!(failure.failure, ServerFailure::AuthRequired);
    assert!(renewed.is_some());
    assert_eq!(s.http.requests().iter().filter(|r| r.path.ends_with("/auth/refresh")).count(), 1);
}

#[tokio::test]
async fn an_ended_sign_in_cannot_be_renewed() {
    let s = silo(|_| problem(401, "session_expired")).await;

    let error = s.silo.renew_token(&s.session(), None).await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::AuthRequired);
}

#[tokio::test]
async fn a_profile_that_needs_its_pin_again_asks_for_a_new_sign_in() {
    let s = silo(|_| problem(403, "profile_verification_required")).await;

    let error = s.silo.libraries(&s.session()).await.unwrap_err();

    assert_eq!(error.failure, ServerFailure::AuthRequired);
}

#[tokio::test]
async fn the_account_copy_leaves_out_the_access_token() {
    let s = silent().await;

    let copy = saved(&s.silo.token_for_account(&s.session().token));

    assert_eq!(copy.access, "");
    assert_eq!(copy.refresh, "refresh-1");
    assert_eq!(copy.profile_id, "p1");
    assert_eq!(copy.profile_token.as_deref(), Some("pin-token"));
}

#[tokio::test]
async fn a_copy_without_an_access_token_renews_straight_away() {
    let s = silent().await;
    let mut session = s.session();
    session.token = s.silo.token_for_account(&session.token);

    assert!(s.silo.renewal_due(&session));
}

#[tokio::test]
async fn the_device_keeps_its_own_token_for_the_same_sign_in() {
    let s = silent().await;
    let local = encode_credential(&SiloCredential { sign_in_id: "a".into(), ..credential() });
    let same = encode_credential(&SiloCredential { access: String::new(), sign_in_id: "a".into(), ..credential() });
    let newer = encode_credential(&SiloCredential { sign_in_id: "b".into(), ..credential() });

    assert!(s.silo.keeps_local_token(&local, &same));
    assert!(!s.silo.keeps_local_token(&local, &newer));
}

#[tokio::test]
async fn renewals_reach_the_account_about_once_a_week() {
    let s = silo(|_| ok(json!({ "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 28800 }))).await;
    let before = s.session_with(SiloCredential { synced_at_ms: s.clock(), ..credential() });

    let soon = s.silo.renew_token(&before, None).await.unwrap().unwrap();
    assert!(!s.silo.renewal_changes_account(&before.token, &soon));

    s.advance(8 * 24 * 3_600_000);
    let later = s.silo.renew_token(&before, None).await.unwrap().unwrap();
    assert!(s.silo.renewal_changes_account(&before.token, &later));
}

#[test]
fn reads_ids_from_content_ids() {
    let none = TrackingExternalIds::default;
    assert_eq!(content_id_external_ids("movie-tmdb-603"), TrackingExternalIds { tmdb: Some(603), ..none() });
    assert_eq!(content_id_external_ids("series-tvdb-121361"), TrackingExternalIds { tvdb: Some("121361".into()), ..none() });
    assert_eq!(content_id_external_ids("movie-imdb-tt0133093"), TrackingExternalIds { imdb: Some("tt0133093".into()), ..none() });
    assert_eq!(content_id_external_ids("movie-local-42"), none());
    assert_eq!(episode_content_id("movie-tmdb-603", 1, 1), None);
}

#[tokio::test]
async fn asks_silo_as_a_desktop_computer() {
    let s = silo(playback_route).await;

    s.silo.prepare_playback(&s.session(), &playback_request()).await.unwrap();

    let context = s.single("/api/v2/playback/start").json()["client_playback_context"].clone();
    assert_eq!(context["form_factor"], "desktop");
    assert!(["windows", "macos"].contains(&context["device"]["platform"].as_str().unwrap()));
}

#[tokio::test]
async fn exo_player_only_claims_what_it_plays() {
    let s = silo(playback_route).await;
    let mut request = playback_request();
    request.capabilities = ServerPlayerCapabilities { direct_play_all: false, allow_direct_play: true };

    s.silo.prepare_playback(&s.session(), &request).await.unwrap();

    let start = s.single("/api/v2/playback/start").json();
    let audio = start["client_capabilities"]["codecs_audio"].to_string();
    assert!(audio.contains("eac3"));
    assert!(!audio.contains("truehd"));
    assert!(!audio.contains("dts"));
}
