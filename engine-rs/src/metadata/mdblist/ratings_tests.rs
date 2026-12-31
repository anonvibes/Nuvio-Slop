//! Kotlin MdbListRatingsClientTest.
use super::super::auth::is_cancelled;
use super::super::settings::MdbListSettings;
use super::super::test_support::*;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use super::*;

const BODY: &str = r#"{"ids":["tt1234567","tt7654321"],"append_to_response":["keyword"]}"#;

fn ids() -> Vec<String> {
    vec!["tt1234567".into(), "tt7654321".into()]
}
fn client(h: &Harness) -> MdbListRatingsClient {
    MdbListRatingsClient { core: h.app.core.clone() }
}
fn settings_with(h: &Harness, api_key: &str) -> MdbListSettings {
    MdbListSettings { enabled: true, api_key: api_key.into(), ..Default::default() }
        .with_account(&h.store().state.value(), h.scope().profile_id)
}
fn settings(h: &Harness) -> MdbListSettings {
    settings_with(h, "")
}
fn credential(settings: &MdbListSettings) -> MdbListRatingsCredential {
    settings.credential().expect("a credential")
}

#[tokio::test]
async fn connected_account_fetches_ratings_and_metadata_without_an_api_key() {
    let h = Harness::new();
    h.connected();
    let credential = credential(&settings(&h));
    h.ok(RATINGS);
    h.ok(METADATA);
    assert_eq!(RATINGS, client(&h).media_batch("movie", &ids(), &credential).await.unwrap());
    let ratings = parse_mdb_list_ratings(&client(&h).media("movie", "tt1234567", &credential).await.unwrap()).unwrap();
    assert_eq!(1, ratings.len());
    assert_eq!(92.0, ratings[0].value);
    assert!(ratings[0].is_certified);
    assert_eq!(vec!["/imdb/movie/", "/imdb/movie/tt1234567/"], h.engine.paths());
    let requests = h.engine.requests.lock().clone();
    assert!(requests.iter().all(|r| r.access_token.as_deref() == Some("access-one")
        && r.query.iter().all(|(k, _)| k != "apikey")));
    assert_eq!(vec![("append_to_response".to_string(), "keyword".to_string())], h.engine.last().query);
    assert_eq!(BODY, h.engine.request(0).body);
    assert!(key_requests().is_empty());
}

#[tokio::test]
async fn explicit_api_key_overrides_the_connected_account_for_all_ratings_requests() {
    let h = Harness::new();
    h.connected();
    let credential = credential(&settings_with(&h, " separate+key "));
    assert_eq!(RATINGS, client(&h).media_batch("show", &ids(), &credential).await.unwrap());
    assert_eq!(METADATA, client(&h).media("show", "tt1234567", &credential).await.unwrap());
    assert_eq!(
        vec![
            ("https://api.mdblist.com/imdb/show/?apikey=separate%2Bkey".to_string(), Some(BODY.to_string())),
            ("https://api.mdblist.com/imdb/show/tt1234567/?apikey=separate%2Bkey&append_to_response=keyword".to_string(), None),
        ],
        key_requests()
    );
    assert_eq!(0, h.engine.count());
    assert!(h.store().state.value().is_authenticated);
}

#[tokio::test]
async fn clearing_the_key_restores_the_account_and_keeps_ratings_enabled() {
    let h = Harness::new();
    h.connected();
    let configured = settings_with(&h, "override");
    client(&h).media_batch("movie", &ids(), &credential(&configured)).await.unwrap();
    let cleared = MdbListSettings { api_key: " ".into(), ..configured };
    h.ok(RATINGS);
    client(&h).media_batch("movie", &ids(), &credential(&cleared)).await.unwrap();
    assert!(cleared.enabled);
    assert!(cleared.is_active());
    assert_eq!(1, key_requests().len());
    assert_eq!(1, h.engine.count());
    assert_eq!(Some("access-one"), h.engine.last().access_token.as_deref());
}

#[tokio::test]
async fn rejected_account_token_refreshes_and_replays_the_ratings_request() {
    let h = Harness::new();
    h.connected();
    h.reply(401, "{}");
    h.ok(TOKEN_RESPONSE);
    h.ok(RATINGS);
    let credential = credential(&settings(&h));
    assert_eq!(RATINGS, client(&h).media_batch("movie", &ids(), &credential).await.unwrap());
    assert_eq!(vec!["/imdb/movie/", "/oauth/token/", "/imdb/movie/"], h.engine.paths());
    assert_eq!(Some("access-two"), h.engine.last().access_token.as_deref());
    assert_eq!(BODY, h.engine.last().body);
}

#[tokio::test]
async fn failing_override_does_not_fall_back_to_or_disconnect_the_account() {
    let h = Harness::new();
    h.connected();
    fail_key_requests();
    let credential = credential(&settings_with(&h, "override"));
    assert!(client(&h).media_batch("movie", &ids(), &credential).await.is_err());
    assert_eq!(0, h.engine.count());
    assert!(h.store().state.value().is_authenticated);
}

#[tokio::test]
async fn account_changes_discard_stale_requests_and_use_separate_cache_identities() {
    let h = Harness::new();
    h.connected();
    let original = credential(&settings(&h));
    h.ok(RATINGS);
    let app = h.app.clone();
    h.engine.on_request(move |_| app.metadata.mdb_list_tracker.store.select_profile(2));
    let stale = client(&h).media_batch("movie", &ids(), &original).await;
    assert!(is_cancelled(&stale.err().unwrap()));
    assert!(settings(&h).credential().is_none());
    h.connected_with("profile-two", "refresh-one", 120_000);
    assert!(original != credential(&settings(&h)));
    assert!(is_cancelled(&client(&h).check(&original).err().unwrap()));
}

#[tokio::test]
async fn ratings_eligibility_includes_oauth_and_respects_disabled_providers() {
    let h = Harness::new();
    let service = MdbListMetadataService::new(h.app.core.clone());
    let meta: MetaDetails =
        serde_json::from_value(serde_json::json!({ "id": "tt1234567", "type": "movie", "name": "Movie" })).unwrap();
    let eligible = |s: &MdbListSettings| service.should_fetch_for_meta(&meta, &meta.id, s);
    assert!(!eligible(&settings(&h)));
    h.connected();
    let connected = settings(&h);
    assert!(eligible(&connected));
    assert!(!eligible(&MdbListSettings { enabled: false, ..connected.clone() }));
    assert!(!eligible(&MdbListSettings {
        use_imdb: false, use_tmdb: false, use_tomatoes: false, use_audience: false,
        use_metacritic: false, use_trakt: false, use_letterboxd: false, use_mal: false,
        ..connected.clone()
    }));
    assert!(!connected.with_account(&h.store().state.value(), 2).has_credentials());
    h.store().clear_auth(h.scope(), None, None);
    assert!(!settings(&h).is_active());
    assert!(settings_with(&h, "override").is_active());
}

// ---- MdbListRatingsRepositoryTest ----

const MEDIA: &str = r#"{
    "ids":{"imdb":"tt1234567","tmdb":123,"mal":null},
    "ratings":[
        {"source":"popcorn","value":89},
        {"source":"imdb","value":8.1,"score":81},
        {"source":"tmdb","value":78},
        {"source":"trakt","value":81},
        {"source":"tomatoes","value":92},
        {"source":"metacritic","value":75},
        {"source":"letterboxd","value":4.2,"score":84},
        {"source":"myanimelist","value":8.5}
    ],
    "keywords":["certified-fresh",{"name":"mdblist.certified-hot"}]
}"#;

fn request_ids(body: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(body).unwrap();
    value["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}
fn answer(text: String) -> futures::future::BoxFuture<'static, anyhow::Result<String>> {
    Box::pin(async move { Ok(text) })
}
/// The default fake: MEDIA for one item, the batch in reverse order otherwise.
fn default_answer(body: Option<String>) -> String {
    match body {
        None => MEDIA.to_string(),
        Some(body) => {
            let rows: Vec<String> = request_ids(&body).iter().rev()
                .map(|id| MEDIA.replace("tt1234567", id).replace("\"value\":4.2", "\"value\":8.4"))
                .collect();
            format!("[{}]", rows.join(", "))
        }
    }
}
fn repository(h: &Harness) -> Arc<MdbListRatingsRepository> {
    respond_to_keys(|body| answer(default_answer(body)));
    Arc::new(MdbListRatingsRepository { client: client(h), state: Mutex::default() })
}
fn key() -> MdbListRatingsCredential {
    MdbListRatingsCredential::ApiKey("test-key".into())
}
fn all() -> Vec<String> {
    MdbListMetadataService::PROVIDER_PRIORITY_ORDER.iter().map(|p| p.to_string()).collect()
}
fn only(providers: &[&str]) -> Vec<String> {
    providers.iter().map(|p| p.to_string()).collect()
}
async fn lookup(
    repository: &Arc<MdbListRatingsRepository>,
    media_type: &str,
    id: &str,
    credential: MdbListRatingsCredential,
    providers: Vec<String>,
) -> Option<Vec<MetaExternalRating>> {
    match repository.ratings(media_type, id, credential, &providers).await {
        Ok(RatingsOutcome::Ratings(ratings)) => Some(ratings),
        Ok(RatingsOutcome::Cancelled) => None,
        Err(error) => {
            assert!(is_cancelled(&error), "{error}");
            None
        }
    }
}
async fn movie_ratings(repository: &Arc<MdbListRatingsRepository>, id: &str, providers: Vec<String>) -> Option<Vec<MetaExternalRating>> {
    lookup(repository, "movie", id, key(), providers).await
}
fn sources(ratings: &[MetaExternalRating]) -> Vec<&str> {
    ratings.iter().map(|r| r.source.as_str()).collect()
}
fn values(ratings: &[MetaExternalRating]) -> Vec<f64> {
    ratings.iter().map(|r| r.value).collect()
}
fn posted(index: usize) -> Vec<String> {
    request_ids(key_requests()[index].1.as_deref().unwrap())
}

#[tokio::test]
async fn all_enabled_sources_and_certifications_use_one_request() {
    let h = Harness::new();
    let repository = repository(&h);
    let ratings = movie_ratings(&repository, "tt1234567", all()).await.unwrap();
    assert_eq!(all(), sources(&ratings));
    assert_eq!(vec![8.1, 78.0, 92.0, 75.0, 81.0, 4.2, 89.0, 8.5], values(&ratings));
    let certified: Vec<&str> = ratings.iter().filter(|r| r.is_certified).map(|r| r.source.as_str()).collect();
    assert_eq!(vec!["tomatoes", "audience"], certified);
    assert_eq!(1, key_requests().len());
    assert!(key_requests()[0].1.is_none());
}

#[tokio::test]
async fn changing_sources_reads_the_cached_response_in_the_requested_order() {
    let h = Harness::new();
    let repository = repository(&h);
    assert_eq!(
        vec![MetaExternalRating { source: "imdb".into(), value: 8.1, is_certified: false }],
        movie_ratings(&repository, "tt1234567", only(&["imdb"])).await.unwrap()
    );
    let ratings = movie_ratings(&repository, "tt1234567", only(&["mal", "audience", "tmdb"])).await.unwrap();
    assert_eq!(vec!["mal", "audience", "tmdb"], sources(&ratings));
    assert_eq!(vec![8.5, 89.0, 78.0], values(&ratings));
    assert_eq!(1, key_requests().len());
}

#[tokio::test]
async fn concurrent_requests_for_the_same_item_share_one_lookup() {
    let h = Harness::new();
    let repository = repository(&h);
    let (imdb, tmdb) = tokio::join!(
        movie_ratings(&repository, "tt1234567", only(&["imdb"])),
        movie_ratings(&repository, "tt1234567", only(&["tmdb"])),
    );
    assert_eq!(vec!["imdb"], sources(&imdb.unwrap()));
    assert_eq!(vec!["tmdb"], sources(&tmdb.unwrap()));
    assert_eq!(1, key_requests().len());
}

#[tokio::test]
async fn nearby_items_are_batched_and_matched_by_id_instead_of_response_order() {
    let h = Harness::new();
    let repository = repository(&h);
    respond_to_keys(|_| answer(r#"[
        {"ids":{"imdb":"tt7654321"},"ratings":[{"source":"imdb","value":6.5}]},
        {"imdb_id":"tt1234567","ratings":[{"source":"imdb","value":8.1}]}
    ]"#.to_string()));
    let (first, second) = tokio::join!(movie_ratings(&repository, "tt1234567", only(&["imdb"])), async {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        movie_ratings(&repository, "tt7654321", only(&["imdb"])).await
    });
    assert_eq!(vec![8.1], values(&first.unwrap()));
    assert_eq!(vec![6.5], values(&second.unwrap()));
    assert_eq!(1, key_requests().len());
    assert_eq!(vec!["tt1234567", "tt7654321"], posted(0));
    assert_eq!(vec![6.5], values(&movie_ratings(&repository, "tt7654321", only(&["imdb"])).await.unwrap()));
    assert_eq!(1, key_requests().len());
}

#[tokio::test]
async fn batches_respect_the_two_hundred_item_media_limit() {
    let h = Harness::new();
    let repository = repository(&h);
    let ids: Vec<String> = (1..=405).map(|i| format!("tt{i}")).collect();
    let ratings = futures::future::join_all(ids.iter().map(|id| movie_ratings(&repository, id, all()))).await;
    assert!(ratings.iter().all(|r| r.as_ref().is_some_and(|r| r.len() == 8)));
    let batches: Vec<Vec<String>> = (0..key_requests().len()).map(posted).collect();
    assert_eq!(vec![200, 200, 5], batches.iter().map(Vec::len).collect::<Vec<_>>());
    assert_eq!(ids, batches.concat());
}

#[tokio::test]
async fn different_media_types_and_credentials_use_separate_batches_and_caches() {
    let h = Harness::new();
    let repository = repository(&h);
    let other = MdbListRatingsCredential::ApiKey("other-key".into());
    let mut calls = Vec::new();
    for (media_type, credential) in [("movie", key()), ("show", key()), ("movie", other)] {
        for id in ["tt1234567", "tt7654321"] {
            calls.push(lookup(&repository, media_type, id, credential.clone(), all()));
        }
    }
    futures::future::join_all(calls).await;
    assert_eq!(
        vec![
            "https://api.mdblist.com/imdb/movie/?apikey=test-key",
            "https://api.mdblist.com/imdb/show/?apikey=test-key",
            "https://api.mdblist.com/imdb/movie/?apikey=other-key",
        ],
        key_requests().into_iter().map(|r| r.0).collect::<Vec<_>>()
    );
    assert!((0..3).all(|i| posted(i).len() == 2));
}

#[tokio::test]
async fn omitted_items_and_sources_stay_empty_without_individual_fallback_requests() {
    let h = Harness::new();
    let repository = repository(&h);
    respond_to_keys(|_| answer(r#"[{"imdb_id":"tt1234567","ratings":[{"source":"imdb","value":8.1}]}]"#.to_string()));
    let (found, missing) = tokio::join!(
        movie_ratings(&repository, "tt1234567", all()),
        movie_ratings(&repository, "tt7654321", all()),
    );
    assert_eq!(vec!["imdb"], sources(&found.unwrap()));
    assert!(missing.unwrap().is_empty());
    assert!(movie_ratings(&repository, "tt7654321", all()).await.unwrap().is_empty());
    assert!(movie_ratings(&repository, "tt1234567", only(&["tmdb"])).await.unwrap().is_empty());
    assert_eq!(1, key_requests().len());
}

#[tokio::test]
async fn failed_responses_can_be_retried_without_caching_an_empty_result() {
    let h = Harness::new();
    let repository = repository(&h);
    respond_to_keys(|_| Box::pin(async { Err(anyhow::anyhow!("Unavailable")) }));
    assert!(movie_ratings(&repository, "tt1234567", all()).await.unwrap().is_empty());
    respond_to_keys(|_| answer("invalid json".to_string()));
    assert!(movie_ratings(&repository, "tt1234567", all()).await.unwrap().is_empty());
    respond_to_keys(|_| answer(MEDIA.to_string()));
    assert_eq!(8, movie_ratings(&repository, "tt1234567", all()).await.unwrap().len());
    assert_eq!(3, key_requests().len());
}

#[tokio::test]
async fn cancelling_one_caller_keeps_the_shared_request_available() {
    let h = Harness::new();
    let repository = repository(&h);
    let mut cancelled = Box::pin(movie_ratings(&repository, "tt1234567", all()));
    assert!(futures::poll!(cancelled.as_mut()).is_pending());
    let mut waiting = Box::pin(movie_ratings(&repository, "tt1234567", all()));
    assert!(futures::poll!(waiting.as_mut()).is_pending());
    drop(cancelled);
    assert_eq!(8, waiting.await.unwrap().len());
    assert_eq!(1, key_requests().len());
}

#[tokio::test]
async fn clearing_the_cache_discards_old_requests_without_overwriting_new_results() {
    let h = Harness::new();
    let repository = repository(&h);
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    respond_to_keys(move |_| {
        if key_requests().len() == 1 {
            let held = held.clone();
            Box::pin(async move {
                held.notified().await;
                Ok(MEDIA.replace("8.1", "1.0"))
            })
        } else {
            answer(MEDIA.to_string())
        }
    });
    let mut old = Box::pin(movie_ratings(&repository, "tt1234567", only(&["imdb"])));
    assert!(futures::poll!(old.as_mut()).is_pending());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(1, key_requests().len());
    repository.clear_cache();
    assert_eq!(vec![8.1], values(&movie_ratings(&repository, "tt1234567", only(&["imdb"])).await.unwrap()));
    release.notify_one();
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(old.await.is_none());
    assert_eq!(vec![8.1], values(&movie_ratings(&repository, "tt1234567", only(&["imdb"])).await.unwrap()));
    assert_eq!(2, key_requests().len());
}

#[tokio::test]
async fn account_changes_reject_cached_ratings_from_the_previous_scope() {
    let h = Harness::new();
    h.connected();
    let repository = repository(&h);
    let original = MdbListRatingsCredential::Account(h.scope());
    h.ok(MEDIA);
    assert_eq!(8, lookup(&repository, "movie", "tt1234567", original.clone(), all()).await.unwrap().len());
    h.store().select_profile(2);
    let stale = repository.ratings("movie", "tt1234567", original, &all()).await;
    assert!(is_cancelled(&stale.err().unwrap()));
    h.connected_with("profile-two", "refresh-one", 120_000);
    let current = MdbListRatingsCredential::Account(h.scope());
    h.ok(&MEDIA.replace("8.1", "7.0"));
    assert_eq!(vec![7.0], values(&lookup(&repository, "movie", "tt1234567", current, only(&["imdb"])).await.unwrap()));
    assert_eq!(2, h.engine.count());
}

#[tokio::test]
async fn cancellation_from_the_client_propagates_and_allows_retry() {
    let h = Harness::new();
    let repository = repository(&h);
    respond_to_keys(|_| Box::pin(async { Err(super::super::auth::account_changed()) }));
    assert!(movie_ratings(&repository, "tt1234567", all()).await.is_none());
    respond_to_keys(|_| answer(MEDIA.to_string()));
    assert_eq!(8, movie_ratings(&repository, "tt1234567", all()).await.unwrap().len());
    assert_eq!(2, key_requests().len());
}

#[tokio::test]
async fn no_enabled_sources_does_not_make_a_request() {
    let h = Harness::new();
    let repository = repository(&h);
    assert!(movie_ratings(&repository, "tt1234567", Vec::new()).await.unwrap().is_empty());
    assert!(key_requests().is_empty());
}
