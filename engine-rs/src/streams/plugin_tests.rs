//! Kotlin PluginPersistenceTest, PluginContentIdsTest, PluginMediaTypeTest, PluginDownloadTest,
//! PluginSyncTest and PluginRuntimeDesktopTest.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::app::App;
use crate::testing::{test_app, FakeServer, Recorded};

fn scraper(id: &str, repository_url: &str, code: &str) -> PluginScraper {
    PluginScraper {
        id: id.into(),
        repository_url: repository_url.into(),
        name: "Scraper".into(),
        description: String::new(),
        version: "1.0.0".into(),
        filename: "scraper.js".into(),
        supported_types: vec!["movie".into(), "tv".into()],
        enabled: true,
        manifest_enabled: true,
        has_settings: false,
        logo: None,
        content_language: Default::default(),
        formats: None,
        code: code.into(),
    }
}
fn example(code: &str) -> PluginScraper {
    scraper("https://plugins.example/manifest.json:scraper", "https://plugins.example/manifest.json", code)
}

// ---- PluginPersistenceTest ----

#[test]
fn recent_repository_does_not_require_refresh() {
    let now = 10 * PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS;
    assert!(!is_plugin_repository_refresh_due(now - PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS + 1, now));
}

#[test]
fn stale_or_uninitialized_repository_requires_refresh() {
    let now = 10 * PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS;
    assert!(is_plugin_repository_refresh_due(now - PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS, now));
    assert!(is_plugin_repository_refresh_due(0, now));
}

#[test]
fn metadata_state_does_not_serialize_scraper_source_code() {
    let source = format!("module.exports = {}", "x".repeat(4 * 1024 * 1024));
    let state = PluginsUiState { scrapers: vec![example(&source)], ..Default::default() };
    let stored = state.to_stored();
    let encoded = serde_json::to_string(&stored).unwrap();
    assert!(stored.scrapers[0].code.is_none());
    assert!(encoded.len() < 2_048);
    assert!(!encoded.contains(&source));
}

#[test]
fn cached_scraper_code_restores_offline_without_migration() {
    let source = "offline scraper source";
    let stored = example(source).to_stored();
    let (restored, migrate) = stored.restore(|id| (id == stored.id).then(|| source.to_string())).unwrap();
    assert_eq!(source, restored.code);
    assert!(!migrate);
}

#[test]
fn legacy_embedded_scraper_code_is_preserved_for_migration() {
    let source = "legacy scraper source";
    let mut stored = example(source).to_stored();
    stored.code = Some(source.into());
    let (restored, migrate) = stored.restore(|_| None).unwrap();
    assert_eq!(source, restored.code);
    assert!(migrate);
}

// ---- PluginContentIdsTest, PluginMediaTypeTest ----

#[test]
fn content_ids_match_the_kotlin_cases() {
    assert_eq!("tt2575988", plugin_content_id("tt2575988:5:8", Some(5), Some(8)));
    assert_eq!("12345", plugin_content_id("tmdb:12345:2:6", Some(2), Some(6)));
    assert_eq!("tt0133093", plugin_content_id("tt0133093", None, None));
    assert_eq!("999", plugin_content_id("tmdb/999/1/2", Some(1), Some(2)));
}

fn types(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}
fn js(media: &str, supported: &[&str], season: Option<i32>, episode: Option<i32>) -> String {
    js_plugin_media_type(media, &types(supported), season, episode)
}

#[test]
fn mobile_normalizer_feeds_series_correction_without_changing_legacy_plugins() {
    let normalized = normalize_plugin_type("series");
    assert_eq!("tv", normalized);
    assert_eq!("series", js(&normalized, &["series"], Some(1), Some(1)));
    assert_eq!("tv", js(&normalized, &["tv"], Some(1), Some(1)));
}

#[test]
fn episodic_tv_uses_declared_series_type_and_legacy_tv_only_plugins_retain_tv() {
    assert_eq!("series", js("tv", &["movie", "series"], Some(1), Some(1)));
    assert_eq!("series", js("TV", &["SERIES", "tv"], Some(0), Some(1)));
    assert_eq!("tv", js("tv", &["movie", "tv"], Some(1), Some(1)));
    assert_eq!("tv", js("tv", &[], Some(1), Some(1)));
}

#[test]
fn tv_without_season_and_episode_remains_tv() {
    assert_eq!("tv", js("tv", &["series", "tv"], None, None));
    assert_eq!("tv", js("tv", &["series"], Some(1), None));
    assert_eq!("tv", js("tv", &["series"], None, Some(1)));
}

#[test]
fn other_request_types_remain_unchanged() {
    for kind in ["movie", "series", "anime", "channel", "custom"] {
        assert_eq!(kind, js(kind, &["series", kind], Some(1), Some(1)));
        assert_eq!(kind, js(kind, &["series", kind], None, None));
    }
}

// ---- PluginDownloadTest ----

const MANIFEST: &str = r#"{"name":"Repo","version":"1","scrapers":[{"id":"a","name":"A","version":"1","filename":"a.js"},{"id":"b","name":"B","version":"1","filename":"b.js"}]}"#;

type Files = Arc<parking_lot::Mutex<BTreeMap<String, String>>>;

async fn file_server(files: &[(&str, &str)]) -> (FakeServer, Files) {
    let files: Files = Arc::new(parking_lot::Mutex::new(
        files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    ));
    let served = files.clone();
    let server = FakeServer::start(move |request: &Recorded| match served.lock().get(&request.path) {
        Some(text) => (200, Value::String(text.clone())),
        None => (404, Value::Null),
    })
    .await;
    (server, files)
}

async fn settled(app: &Arc<App>) -> PluginsUiState {
    for _ in 0..500 {
        let state = app.streams.plugin_repository.ui_state.value();
        if state.repositories.iter().all(|r| !r.is_refreshing) {
            return state;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the refresh never finished");
}

#[tokio::test]
async fn raw_responses_keep_binary_bytes() {
    let binary: Vec<u8> = vec![0, 255, 254, 65, 128];
    let served = binary.clone();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://127.0.0.1:{}/data.bin", listener.local_addr().unwrap().port());
    let router = axum::Router::new().fallback(move || {
        let body = served.clone();
        async move { body }
    });
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let app = test_app(None);
    let response = app.core.http.send(app.core.http.raw().get(&url)).await.unwrap();
    assert_eq!(binary, response.body.to_vec());
    server.abort();
}

#[tokio::test]
async fn a_partly_failed_add_is_reported_and_stays_due_for_a_retry() {
    let (server, files) = file_server(&[("/manifest.json", MANIFEST), ("/a.js", "a")]).await;
    let app = test_app(None);
    let repository = &app.streams.plugin_repository;
    let url = format!("{}/manifest.json", server.url);
    let AddPluginRepositoryResult::Success { repository: added } = repository.add_repository(&url).await else {
        panic!("the add failed");
    };
    assert!(added.error_message.is_some());
    assert_eq!(0, added.last_updated);
    files.lock().insert("/b.js".into(), "b".into());
    repository.refresh_repository(&url);
    let state = settled(&app).await;
    assert_eq!(2, state.scrapers.len());
    assert_eq!(1, state.repositories.len());
    assert!(state.repositories[0].error_message.is_none());
    assert!(state.repositories[0].last_updated > 0);
}

#[tokio::test]
async fn a_failed_provider_download_keeps_the_installed_provider_switched_off() {
    let (server, files) = file_server(&[("/manifest.json", MANIFEST), ("/a.js", "a"), ("/b.js", "b")]).await;
    let app = test_app(None);
    let repository = &app.streams.plugin_repository;
    let url = format!("{}/manifest.json", server.url);
    repository.add_repository(&url).await;
    let id = format!("{}:b", url.to_lowercase());
    repository.toggle_scraper(&id, false);
    files.lock().remove("/b.js");
    repository.refresh_repository(&url);
    let state = settled(&app).await;
    let kept: Vec<&PluginScraper> = state.scrapers.iter().filter(|s| s.id == id).collect();
    assert_eq!(1, kept.len());
    assert!(!kept[0].enabled);
}

// ---- PluginSyncTest ----

type Answers = Arc<parking_lot::Mutex<std::collections::VecDeque<(u16, Value)>>>;

async fn sync_server() -> (FakeServer, Answers) {
    let answers: Answers = Default::default();
    let queued = answers.clone();
    let server = FakeServer::start(move |request| {
        // The reachability check is not part of the sync: it must not use up a queued answer.
        if request.path == "/rest/v1/" { return (200, json!({})) }
        queued.lock().pop_front().unwrap_or((200, json!([])))
    }).await;
    (server, answers)
}
fn respond(answers: &Answers, status: u16, body: Value) {
    answers.lock().push_back((status, body));
}
fn manifest_url(server: &FakeServer) -> String {
    format!("{}/plugin/manifest.json", server.url)
}

fn seed(app: &Arc<App>, urls: &[String]) {
    let now = crate::core::time::now_millis();
    let state = PluginsUiState {
        repositories: urls.iter().map(|url| PluginRepositoryItem {
            manifest_url: url.clone(),
            name: "Cached plugin".into(),
            scraper_count: 1,
            last_updated: now,
            ..Default::default()
        }).collect(),
        scrapers: urls.iter().map(|url| PluginScraper {
            name: "Cached scraper".into(),
            supported_types: vec!["movie".into()],
            ..scraper(&format!("{url}:scraper"), url, "module.exports = {}")
        }).collect(),
        ..Default::default()
    };
    for scraper in &state.scrapers {
        app.streams.plugin_repository.save_scraper_code(1, &scraper.id, &scraper.code, true);
    }
    let payload = serde_json::to_string(&state.to_stored()).unwrap();
    app.core.storage.store(STORE).put_string(&format!("{STATE_KEY}_1"), Some(&payload));
    // The app may already have read the empty store: read it again, as after a restart.
    app.streams.plugin_repository.clear_local_state();
}
fn stored_urls(app: &Arc<App>) -> (Vec<String>, usize) {
    let payload = app.core.storage.store(STORE).get_string(&format!("{STATE_KEY}_1")).expect("stored state");
    let stored: StoredPluginsState = serde_json::from_str(&payload).unwrap();
    (stored.repositories.into_iter().map(|r| r.manifest_url).collect(), stored.scrapers.len())
}
fn urls_of(app: &Arc<App>) -> Vec<String> {
    app.streams.plugin_repository.ui_state.value().repositories.into_iter().map(|r| r.manifest_url).collect()
}
async fn assert_pulls_only(server: &FakeServer, table: &str, count: usize) {
    tokio::time::sleep(Duration::from_millis(750)).await;
    let requests: Vec<Recorded> = server.requests().into_iter().filter(|r| r.path != "/rest/v1/").collect();
    let paths: Vec<String> = requests.iter().map(|r| format!("{} {}", r.method, r.path)).collect();
    assert_eq!(count, requests.len(), "{paths:?}");
    for request in requests {
        assert_eq!("GET", request.method);
        assert_eq!(format!("/rest/v1/{table}"), request.path);
    }
}

#[tokio::test]
async fn empty_remote_removes_cached_plugins_without_uploading_and_stays_empty_after_reload() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    let repository = &app.streams.plugin_repository;
    seed(&app, &[manifest_url(&server)]);
    repository.initialize();
    assert_eq!(1, repository.ui_state.value().repositories.len());
    respond(&answers, 200, json!([]));
    repository.pull_from_server(1).await.unwrap();
    assert!(repository.ui_state.value().repositories.is_empty());
    assert!(repository.ui_state.value().scrapers.is_empty());
    assert_eq!((Vec::new(), 0), stored_urls(&app));
    repository.clear_local_state();
    repository.initialize();
    respond(&answers, 200, json!([]));
    repository.pull_from_server(1).await.unwrap();
    assert!(repository.ui_state.value().repositories.is_empty());
    assert_pulls_only(&server, "plugins", 2).await;
}

#[tokio::test]
async fn nonempty_remote_removes_only_deleted_plugins_without_uploading() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    let retained = format!("{}/retained/manifest.json", server.url);
    seed(&app, &[manifest_url(&server), retained.clone()]);
    respond(&answers, 200, json!([{ "url": retained }]));
    app.streams.plugin_repository.pull_from_server(1).await.unwrap();
    assert_eq!(vec![retained.clone()], urls_of(&app));
    let scrapers = app.streams.plugin_repository.ui_state.value().scrapers;
    assert_eq!(vec![retained], scrapers.into_iter().map(|s| s.repository_url).collect::<Vec<_>>());
    assert_pulls_only(&server, "plugins", 1).await;
}

#[tokio::test]
async fn failed_pull_preserves_cached_plugins_without_uploading() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    seed(&app, &[manifest_url(&server)]);
    respond(&answers, 403, json!({ "message": "Forbidden" }));
    app.streams.plugin_repository.pull_from_server(1).await.unwrap();
    assert_eq!(vec![manifest_url(&server)], urls_of(&app));
    assert_eq!(vec![manifest_url(&server)], stored_urls(&app).0);
    assert_pulls_only(&server, "plugins", 1).await;
}

#[tokio::test]
async fn automatic_refresh_does_not_upload_plugins() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    seed(&app, &[manifest_url(&server)]);
    respond(&answers, 200, json!({"name":"Refreshed plugin","version":"1","scrapers":[{"id":"scraper","name":"Scraper","version":"1","filename":"scraper.js"}]}));
    respond(&answers, 200, Value::String("module.exports = {}".into()));
    app.streams.plugin_repository.refresh_all();
    let state = settled(&app).await;
    assert_eq!(1, state.repositories.len());
    assert_eq!("Refreshed plugin", state.repositories[0].name);
    tokio::time::sleep(Duration::from_millis(750)).await;
    let methods: Vec<String> = server.requests().into_iter().filter(|r| r.path != "/rest/v1/").map(|r| r.method).collect();
    assert_eq!(vec!["GET", "GET"], methods);
}

#[tokio::test]
async fn a_damaged_plugin_list_is_not_uploaded_until_the_server_copy_is_back() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    let repository = &app.streams.plugin_repository;
    let uploads = || server.requests().iter().filter(|r| r.path.ends_with("/sync_push_plugins")).count();
    let store = app.core.storage.store(STORE);
    store.put_string(&format!("{STATE_KEY}_1"), Some("{damaged"));
    repository.clear_local_state();
    repository.remove_repository("http://127.0.0.1:1/any/manifest.json");
    // Also after a restart, when the damaged record has been replaced by the short list.
    repository.clear_local_state();
    repository.remove_repository("http://127.0.0.1:1/any/manifest.json");
    // And while the server does not answer.
    respond(&answers, 403, json!({ "message": "Forbidden" }));
    repository.pull_from_server(1).await.unwrap();
    repository.remove_repository("http://127.0.0.1:1/any/manifest.json");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(0, uploads());
    assert_eq!(Some("{damaged"), store.get_string(&format!("unreadable_{STATE_KEY}_1")).as_deref());

    respond(&answers, 200, json!([{ "url": "http://127.0.0.1:1/good/manifest.json" }]));
    repository.pull_from_server(1).await.unwrap();
    assert_eq!(vec!["http://127.0.0.1:1/good/manifest.json"], urls_of(&app));
    respond(&answers, 200, json!({}));
    repository.remove_repository("http://127.0.0.1:1/good/manifest.json");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(1, uploads());
}

#[tokio::test]
async fn explicit_removal_still_uploads_the_updated_plugins() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    seed(&app, &[manifest_url(&server)]);
    respond(&answers, 200, json!({}));
    app.streams.plugin_repository.remove_repository(&manifest_url(&server));
    tokio::time::sleep(Duration::from_millis(750)).await;
    let requests: Vec<Recorded> = server.requests().into_iter().filter(|r| r.path != "/rest/v1/").collect();
    let request = requests.first().expect("an upload");
    assert_eq!("POST", request.method);
    assert_eq!("/rest/v1/rpc/sync_push_plugins", request.path);
    assert!(String::from_utf8_lossy(&request.body).contains("\"p_plugins\":[]"));
    assert!(urls_of(&app).is_empty());
}

#[tokio::test]
async fn empty_remote_removes_cached_addons_without_uploading_and_stays_empty_after_reload() {
    let (server, answers) = sync_server().await;
    let app = test_app(Some(&server.url));
    let url = manifest_url(&server);
    let repository = &app.content.addon_repository;
    // A reply that arrives while the sign-in check is still settling is rightly thrown away: wait for it.
    tokio::time::sleep(Duration::from_millis(500)).await;
    crate::content::addon_platform::AddonStorage::save_installed_addon_urls(&app.core, 1, std::slice::from_ref(&url));
    crate::content::addon_platform::AddonStorage::save_addon_enabled_states(&app.core, 1, &[(url.clone(), false)]);
    repository.clear_local_state();
    repository.initialize();
    assert_eq!(1, repository.ui_state.value().addons.len());
    respond(&answers, 200, json!([]));
    repository.pull_from_server(1).await;
    assert!(repository.ui_state.value().addons.is_empty());
    assert!(crate::content::addon_platform::AddonStorage::load_installed_addon_urls(&app.core, 1).is_empty());
    assert!(crate::content::addon_platform::AddonStorage::load_addon_enabled_states(&app.core, 1).is_empty());
    repository.clear_local_state();
    repository.initialize();
    respond(&answers, 200, json!([]));
    repository.pull_from_server(1).await;
    assert!(repository.ui_state.value().addons.is_empty());
    assert_pulls_only(&server, "addons", 2).await;
}

// ---- PluginRuntimeDesktopTest ----

async fn execute(app: &Arc<App>, code: &str, tmdb_id: &str, scraper_id: &str) -> Vec<PluginRuntimeResult> {
    PluginRuntime::execute_plugin(app, code, tmdb_id, "movie", None, None, scraper_id, &BTreeMap::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn desktop_runtime_executes_scraper_code() {
    let app = test_app(None);
    let results = execute(&app, r#"
        module.exports.getStreams = async function(tmdbId, mediaType) {
            return [{
                title: "Desktop stream " + tmdbId + " " + mediaType,
                url: "https://example.test/movie.mp4",
                quality: "1080p",
                provider: "Desktop Test"
            }];
        };
    "#, "603", "desktop-runtime-test").await;
    assert_eq!(1, results.len());
    assert_eq!("Desktop stream 603 movie", results[0].title);
    assert_eq!("https://example.test/movie.mp4", results[0].url);
    assert_eq!(Some("1080p"), results[0].quality.as_deref());
    assert_eq!(Some("Desktop Test"), results[0].provider.as_deref());
}

#[tokio::test]
async fn standard_page_and_address_helpers_behave_like_the_real_ones() {
    let app = test_app(None);
    let results = execute(&app, r#"
        module.exports.getStreams = async function() {
            var $ = require('cheerio').load('<ul><li class="on"><a>one</a></li><li><a>two</a></li></ul>');
            var url = new URL('//cdn.test/api?token=abc==', 'https://base.test/x');
            url.searchParams.set('id', '5');
            var page = [
                $('li').filter('.on').length,
                $('ul').children().length,
                $('a').parent().length,
                $.html($('a').first())
            ].join(' ');
            return [
                { title: page, url: url.toString() },
                { title: 'odd', url: 'https://example.test/odd.mp4', size: { bytes: 1 } }
            ];
        };
    "#, "603", "desktop-runtime-helpers").await;
    assert_eq!(2, results.len());
    assert_eq!("1 2 2 <a>one</a>", results[0].title);
    assert_eq!("https://cdn.test/api?token=abc%3D%3D&id=5", results[0].url);
}

#[tokio::test]
async fn aborting_a_fetch_cancels_the_request() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = format!("http://127.0.0.1:{}/slow", listener.local_addr().unwrap().port());
    let router = axum::Router::new().fallback(|| std::future::pending::<String>());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let app = test_app(None);
    let code = format!(r#"
        module.exports.getStreams = async function() {{
            async function attempt(delay) {{
                var controller = new AbortController();
                if (delay !== null) setTimeout(function() {{ controller.abort(); }}, delay);
                var request = fetch('{address}', {{ signal: controller.signal }});
                if (delay === null) controller.abort();
                try {{ await request; return 'answered'; }} catch (e) {{ return e.name; }}
            }}
            var names = [await attempt(200), await attempt(null)];
            return [{{ title: names.join(' '), url: 'https://example.test/a.mp4' }}];
        }};
    "#);
    let results = tokio::time::timeout(Duration::from_secs(15), execute(&app, &code, "603", "desktop-runtime-abort"))
        .await
        .expect("the runtime returns once its requests ended");
    assert_eq!(1, results.len());
    assert_eq!("AbortError AbortError", results[0].title);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_runtime_handles_concurrent_scraper_executions() {
    let app = test_app(None);
    let code = r#"
        module.exports.getStreams = async function(tmdbId, mediaType) {
            await Promise.resolve();
            return [{
                title: "Concurrent stream " + tmdbId + " " + mediaType,
                url: "https://example.test/" + tmdbId + ".mp4",
                provider: "Desktop Stress Test"
            }];
        };
    "#;
    let ids: Vec<(String, String)> = (0..32).map(|i| (i.to_string(), format!("desktop-runtime-stress-{i}"))).collect();
    let results = futures::future::join_all(ids.iter().map(|(tmdb, scraper)| execute(&app, code, tmdb, scraper))).await;
    assert_eq!(32, results.len());
    for (index, streams) in results.iter().enumerate() {
        assert_eq!(1, streams.len());
        assert_eq!(format!("https://example.test/{index}.mp4"), streams[0].url);
    }
}
