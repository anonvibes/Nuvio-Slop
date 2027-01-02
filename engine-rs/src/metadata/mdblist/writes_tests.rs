//! Kotlin MdbListHistoryServiceTest, MdbListScrobbleServiceTest and MdbListUserRatingsTest.
use serde_json::Value;

use super::auth::is_cancelled;
use super::http::{MdbListApiException, MdbListHttpResponse};
use super::library_tests::switch_on_request;
use super::sync::synchronize;
use super::sync_tests::{movie, playback, Remote, SyncHarness, TIME};
use super::values::*;
use super::writes::*;
use crate::tracking::{
    TrackingEpisode, TrackingExternalIds, TrackingHistoryItem, TrackingMediaKind, TrackingMediaReference,
    TrackingScrobbleAction, TrackingScrobbleEvent,
};

fn reference(kind: TrackingMediaKind, imdb: &str, title: Option<String>, episode: Option<TrackingEpisode>) -> TrackingMediaReference {
    TrackingMediaReference {
        kind,
        title,
        year: None,
        ids: TrackingExternalIds { imdb: Some(imdb.into()), ..Default::default() },
        episode,
        catalog: None,
        poster_url: None,
    }
}
fn number(season: i32, number: i32, tmdb_id: Option<i64>) -> TrackingEpisode {
    TrackingEpisode { season: Some(season), number, title: None, tmdb_id, tvdb_id: None, uses_tvdb_season_mapping: false }
}
fn item(id: i64) -> TrackingHistoryItem {
    TrackingHistoryItem::new(
        reference(TrackingMediaKind::Movie, &format!("tt{id}"), Some(format!("Movie {id}")), None),
        Some(timestamp_ms(TIME).unwrap()),
    )
}
fn writes(s: &SyncHarness) -> &MdbListWrites {
    &s.h.tracker().writes
}
fn current(s: &SyncHarness) -> std::sync::Arc<MdbListSyncSnapshot> {
    s.repository().current_snapshot().expect("a snapshot")
}
fn scope(s: &SyncHarness) -> super::auth::MdbListAuthScope {
    s.repository().current_scope().unwrap()
}
async fn add(s: &SyncHarness, items: Vec<TrackingHistoryItem>) -> anyhow::Result<crate::tracking::TrackingMutationResult> {
    writes(s).history_add(scope(s), items).await
}
fn movies_in(body: &str) -> usize {
    let root = response_element(body).unwrap();
    array(object(&root).unwrap(), "movies").unwrap().len()
}
fn imdb_of(records: &[MdbListWatchedRecord]) -> Vec<Option<String>> {
    records.iter().map(|r| r.media.ids.imdb.clone()).collect()
}
fn invalidated(s: &SyncHarness) -> Vec<MdbListSyncBucket> {
    current(s).invalidated_buckets.iter().copied().collect()
}

// ---- MdbListHistoryServiceTest ----

#[tokio::test]
async fn confirmed_history_is_saved_without_refreshing_unrelated_buckets() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":1},"plays":[{"type":"movie","ids":{"imdb":"tt1","tmdb":1,"mdblist":"public"},"watched_at":"2026-09-06T00:00:00Z","added":true}]}"#);
    let result = add(&s, vec![item(1)]).await.unwrap();
    assert_eq!(0, result.not_found_count);
    let watched = current(&s).watched.clone();
    assert_eq!(1, watched.len());
    assert_eq!(Some("public".to_string()), watched[0].media.ids.mdblist);
    assert_eq!(1, s.h.engine.count());
    assert_eq!(vec![("report_added".to_string(), "true".to_string())], s.h.engine.last().query);
    assert!(invalidated(&s).is_empty());
    assert!(s.remote.calls().is_empty());
}

#[tokio::test]
async fn large_history_batches_respect_receipt_and_show_entry_limits() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":100}}"#);
    s.h.ok(r#"{"updated":{"movies":100}}"#);
    s.h.ok(r#"{"updated":{"movies":1}}"#);
    let result = add(&s, (1..=201).map(item).collect()).await.unwrap();
    assert_eq!(0, result.not_found_count);
    assert_eq!(201, current(&s).watched.len());
    let sizes: Vec<usize> = s.h.engine.requests.lock().iter().map(|r| movies_in(&r.body)).collect();
    assert_eq!(vec![100, 100, 1], sizes);
}

#[tokio::test]
async fn duplicate_history_input_does_not_produce_duplicate_writes_or_false_failures() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":1}}"#);
    let result = add(&s, vec![item(1), item(1)]).await.unwrap();
    assert_eq!(0, result.not_found_count);
    assert_eq!(1, current(&s).watched.len());
    assert_eq!(1, s.h.engine.count());
    assert_eq!(1, movies_in(&s.h.engine.last().body));
}

#[tokio::test]
async fn partial_results_only_project_confirmed_items_and_request_reconciliation() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":1},"not_found":{"movies":[{"ids":{"imdb":"tt2"}}]},"plays":[{"type":"movie","ids":{"imdb":"tt1"},"watched_at":"2026-09-06T00:00:00Z","added":false}]}"#);
    let result = add(&s, vec![item(1), item(2)]).await.unwrap();
    assert_eq!(1, result.not_found_count);
    assert_eq!(vec![Some("tt1".to_string())], imdb_of(&current(&s).watched));
    assert!(current(&s).invalidated_buckets.contains(&MdbListSyncBucket::Watched));
}

#[tokio::test]
async fn removing_history_keeps_paused_playback_and_never_calls_clear_or_list_endpoints() {
    let s = SyncHarness::new();
    s.seed_with(MdbListSyncSnapshot { playback: vec![playback(40.0, "2026-09-06T01:00:00Z")], ..s.snapshot(42) });
    s.h.ok(r#"{"deleted":{"movies":1},"not_found":{}}"#);
    let result = writes(&s).history_remove(scope(&s), vec![item(1).media]).await.unwrap();
    assert_eq!(0, result.not_found_count);
    assert!(current(&s).watched.is_empty());
    assert_eq!(1, current(&s).playback.len());
    assert_eq!(vec!["/sync/watched/remove"], s.h.engine.paths());
}

#[tokio::test]
async fn a_later_failed_batch_preserves_already_confirmed_writes_and_is_not_retried() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":100}}"#);
    s.h.reply(503, "{}");
    let error = add(&s, (1..=101).map(item).collect()).await.err().unwrap();
    assert!(error.is::<MdbListApiException>());
    assert_eq!(100, current(&s).watched.len());
    assert_eq!(2, s.h.engine.count());
    assert!(current(&s).invalidated_buckets.contains(&MdbListSyncBucket::Watched));
}

#[tokio::test]
async fn malformed_success_cannot_fabricate_watched_items() {
    let s = SyncHarness::new();
    s.h.ok("{}");
    let error = add(&s, vec![item(1)]).await.err().unwrap();
    assert!(error.is::<MdbListDecodingException>());
    assert!(current(&s).watched.is_empty());
    assert_eq!(1, s.h.engine.count());
}

#[tokio::test]
async fn unsupported_ids_make_no_requests_and_report_unresolved_items() {
    let s = SyncHarness::new();
    let mut unresolved = item(1);
    unresolved.media.ids = TrackingExternalIds { mal: Some(100), ..Default::default() };
    let result = add(&s, vec![unresolved]).await.unwrap();
    assert_eq!(1, result.not_found_count);
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn late_history_response_cannot_write_into_another_profile() {
    let s = SyncHarness::new();
    s.h.ok(r#"{"updated":{"movies":1}}"#);
    switch_on_request(&s);
    let result = add(&s, vec![item(1)]).await;
    assert!(is_cancelled(&result.err().unwrap()));
    assert_eq!(1, s.h.engine.count());
    assert!(s.stored(2).is_none());
}

// ---- MdbListScrobbleServiceTest ----

fn event(progress: f64) -> TrackingScrobbleEvent {
    TrackingScrobbleEvent::new(reference(TrackingMediaKind::Movie, "tt1", Some("Movie".into()), None), progress)
}
async fn scrobble(s: &SyncHarness, action: TrackingScrobbleAction, event: TrackingScrobbleEvent) -> anyhow::Result<()> {
    writes(s).scrobble(scope(s), action, event).await
}
fn body_text(body: &str, key: &str) -> Option<String> {
    let root = response_element(body).unwrap();
    text(object(&root).unwrap(), &[key])
}

#[tokio::test]
async fn fractional_player_progress_survives_start_pause_resume_and_exit_for_movies_and_episodes() {
    let movie_media = event(0.0).media;
    let episode_media = TrackingMediaReference { kind: TrackingMediaKind::Show, episode: Some(number(1, 1, None)), ..movie_media.clone() };
    for media in [movie_media, episode_media] {
        let s = SyncHarness::new();
        let actions = [
            (TrackingScrobbleAction::Start, 0.20450681447982788, 0.20),
            (TrackingScrobbleAction::Pause, 64.321533203125, 64.32),
            (TrackingScrobbleAction::Start, 64.32167053222656, 64.32),
            (TrackingScrobbleAction::Stop, 64.38255310058594, 64.38),
        ];
        for (action, progress, expected) in actions {
            let start = action == TrackingScrobbleAction::Start;
            let response_action = if start { "start" } else { "pause" };
            let stamp = if start { "started_at" } else { "paused_at" };
            s.h.ok(&format!(r#"{{"action":"{response_action}","progress":{expected},"{stamp}":"{TIME}"}}"#));
            scrobble(&s, action, TrackingScrobbleEvent::new(media.clone(), progress)).await.unwrap();
            let request = s.h.engine.last();
            assert_eq!(format!("/v2/scrobble/{}", action.wire_value()), request.path);
            // The body nests nothing around progress.
            assert_eq!(expected, body_text(&request.body, "progress").unwrap().parse::<f64>().unwrap());
            assert!(current(&s).watched.is_empty());
            if start {
                assert!(current(&s).playback.is_empty());
            } else {
                assert_eq!(1, current(&s).playback.len());
                assert_eq!(expected as f32, current(&s).playback[0].progress);
            }
        }
        assert_eq!(4, s.h.engine.count());
        assert!(s.remote.calls().is_empty());
    }
}

#[tokio::test]
async fn start_replaces_paused_progress_without_marking_history_even_above_eighty_percent() {
    let s = SyncHarness::new();
    s.seed_with(MdbListSyncSnapshot { watched: Vec::new(), playback: vec![playback(40.0, TIME)], ..s.snapshot(42) });
    s.h.reply(201, r#"{"id":8,"action":"start","progress":90,"started_at":"2026-09-06T01:00:00Z"}"#);
    scrobble(&s, TrackingScrobbleAction::Start, event(90.0)).await.unwrap();
    assert!(current(&s).watched.is_empty());
    assert!(current(&s).playback.is_empty());
    assert_eq!(vec!["/v2/scrobble/start"], s.h.engine.paths());
}

#[tokio::test]
async fn both_pause_and_stop_save_below_eighty_and_mark_watched_at_eighty() {
    for action in [TrackingScrobbleAction::Pause, TrackingScrobbleAction::Stop] {
        for progress in [79.99, 80.0, 100.0] {
            let s = SyncHarness::new();
            s.h.ok(&if progress < 80.0 {
                format!(r#"{{"id":7,"action":"pause","progress":{progress},"paused_at":"2026-09-06T01:00:00Z"}}"#)
            } else {
                format!(r#"{{"action":"scrobble","progress":{progress},"watched_at":"2026-09-06T01:00:00Z"}}"#)
            });
            scrobble(&s, action, event(progress)).await.unwrap();
            assert_eq!(progress >= 80.0, !current(&s).watched.is_empty());
            assert_eq!(progress < 80.0, !current(&s).playback.is_empty());
            assert_eq!(1, s.h.engine.count());
            assert!(s.remote.calls().is_empty());
        }
    }
}

#[tokio::test]
async fn minimal_stop_response_still_saves_resumable_progress_without_inventing_a_playback_id() {
    let s = SyncHarness::new();
    s.h.engine.reply(200, r#"{"action":"pause","progress":35}"#, &[("Date", "Sun, 06 Sep 2026 01:00:00 GMT")]);
    scrobble(&s, TrackingScrobbleAction::Stop, event(35.0)).await.unwrap();
    let snapshot = current(&s);
    assert_eq!(1, snapshot.playback.len());
    assert_eq!(None, snapshot.playback[0].id);
    assert_eq!("2026-09-06T01:00:00Z", snapshot.playback[0].updated_at);
    assert_eq!(35.0, snapshot.playback[0].progress);
}

#[tokio::test]
async fn scrobbles_carry_the_threshold_and_the_app_name() {
    let s = SyncHarness::new();
    s.h.app.tracking.tracking_settings_repository.set_mdblist_watched_threshold_percent(90);
    s.h.ok(r#"{"action":"pause","progress":85,"paused_at":"2026-09-06T01:00:00Z"}"#);
    scrobble(&s, TrackingScrobbleAction::Stop, event(85.0)).await.unwrap();
    let request = s.h.engine.last();
    assert!(request.query.iter().any(|(k, v)| k == "min_progress" && v == "90"), "{:?}", request.query);
    assert_eq!(Some("NuvioMobile".to_string()), body_text(&request.body, "app_name"));
    assert!(body_text(&request.body, "app_version").is_some());
    assert_eq!(1, current(&s).playback.len());
    assert!(current(&s).watched.is_empty());
}

#[tokio::test]
async fn the_server_answer_decides_and_a_skip_changes_nothing() {
    for (answer, progress, watched) in [("pause", 95.0, false), ("scrobble", 60.0, true)] {
        let s = SyncHarness::new();
        s.h.ok(&format!(r#"{{"action":"{answer}","progress":{progress},"watched_at":"2026-09-06T01:00:00Z"}}"#));
        scrobble(&s, TrackingScrobbleAction::Stop, event(progress)).await.unwrap();
        assert_eq!(watched, !current(&s).watched.is_empty());
        assert_eq!(watched, current(&s).playback.is_empty());
    }
    let s = SyncHarness::new();
    s.seed_with(MdbListSyncSnapshot { playback: vec![playback(40.0, TIME)], ..s.snapshot(42) });
    s.h.ok(r#"{"action":"skip","progress":0.5}"#);
    scrobble(&s, TrackingScrobbleAction::Stop, event(0.5)).await.unwrap();
    assert_eq!(40.0, current(&s).playback[0].progress);
}

#[tokio::test]
async fn a_repeated_stop_counts_as_watched_but_a_conflicting_pause_fails() {
    let s = SyncHarness::new();
    s.h.reply(409, "{}");
    scrobble(&s, TrackingScrobbleAction::Stop, event(95.0)).await.unwrap();
    assert!(!current(&s).watched.is_empty());
    let s = SyncHarness::new();
    s.h.reply(409, "{}");
    assert!(scrobble(&s, TrackingScrobbleAction::Pause, event(95.0)).await.is_err());
    assert!(current(&s).watched.is_empty());
}

fn target(kind: MdbListItemType, season: Option<i32>, episode: Option<i32>) -> MdbListMutationTarget {
    MdbListMutationTarget {
        r#type: kind,
        media: movie().media,
        season,
        episode,
        episode_title: None,
        episode_tmdb_id: None,
        episode_tvdb_id: None,
        scrobble_coordinates_resolved: true,
    }
}
fn response(body: &str, date: Option<&str>) -> MdbListHttpResponse {
    MdbListHttpResponse {
        status: 200,
        body: body.into(),
        headers: date.map(|d| ("Date".to_string(), d.to_string())).into_iter().collect(),
    }
}

#[test]
fn paused_timestamp_never_falls_back_to_an_old_session_start_time() {
    let response = response(
        r#"{"action":"pause","progress":30,"started_at":"2026-09-05T00:00:00Z"}"#,
        Some("Sun, 06 Sep 2026 01:00:00 GMT"),
    );
    let receipt = decode_scrobble_receipt(&response, &target(MdbListItemType::Movie, None, None), TrackingScrobbleAction::Pause, 0, 80.0).unwrap();
    assert_eq!("2026-09-06T01:00:00Z", receipt.timestamp);
}

#[test]
fn server_resolved_episode_coordinates_and_ids_are_applied_to_local_history() {
    let response = response(
        r#"{"action":"scrobble","progress":95,"watched_at":"2026-09-06T01:00:00Z",
          "show":{"ids":{"tmdb":1,"imdb":"tt1"}},"episode":{"season":2,"number":3,"ids":{"tmdb":900},"title":"Resolved"}}"#,
        None,
    );
    let target = target(MdbListItemType::Episode, Some(1), Some(12));
    let receipt = decode_scrobble_receipt(&response, &target, TrackingScrobbleAction::Stop, 0, 80.0).unwrap();
    let snapshot = apply_scrobble(MdbListSyncSnapshot::new(42), &receipt);
    assert_eq!(1, snapshot.watched.len());
    let watched = &snapshot.watched[0];
    assert_eq!(Some(2), watched.season);
    assert_eq!(Some(3), watched.episode);
    assert_eq!(Some(900), watched.episode_tmdb_id);
    assert_eq!(Some("Resolved".to_string()), watched.episode_title);
}

#[tokio::test]
async fn malformed_or_unrelated_media_response_never_fabricates_progress() {
    for body in [
        "{}",
        r#"{"action":"pause","progress":101}"#,
        r#"{"action":"pause","progress":40,"movie":{"ids":{"imdb":"tt999"}}}"#,
    ] {
        let s = SyncHarness::new();
        s.h.ok(body);
        let error = scrobble(&s, TrackingScrobbleAction::Pause, event(40.0)).await.err().unwrap();
        assert!(error.is::<MdbListDecodingException>());
        assert!(current(&s).playback.is_empty());
        assert!(current(&s).watched.is_empty());
        assert_eq!(vec![MdbListSyncBucket::Watched, MdbListSyncBucket::Playback], invalidated(&s));
        assert_eq!(1, s.h.engine.count());
    }
}

#[tokio::test]
async fn clear_removes_paused_progress_and_retains_watched_history_for_true_false_and_absent_sessions() {
    for (status, body) in [
        (200, r#"{"action":"clear","deleted":true}"#),
        (200, r#"{"action":"clear","deleted":false}"#),
        (404, "{}"),
    ] {
        let s = SyncHarness::new();
        s.seed_with(MdbListSyncSnapshot { playback: vec![playback(40.0, TIME)], ..s.snapshot(42) });
        s.h.reply(status, body);
        writes(&s).clear_scrobble(scope(&s), "tmdb:1", None, None).await.unwrap();
        assert_eq!(vec![movie()], current(&s).watched);
        assert!(current(&s).playback.is_empty());
        assert_eq!(vec!["/scrobble/clear"], s.h.engine.paths());
    }
}

#[tokio::test]
async fn clearing_one_episode_leaves_other_episodes_untouched() {
    let s = SyncHarness::new();
    let first = MdbListPlayback { r#type: MdbListItemType::Episode, season: Some(1), episode: Some(1), ..playback(40.0, TIME) };
    let second = MdbListPlayback { id: Some(8), episode: Some(2), ..first.clone() };
    s.seed_with(MdbListSyncSnapshot { playback: vec![first, second.clone()], ..s.snapshot(42) });
    s.h.ok(r#"{"action":"clear","deleted":true}"#);
    writes(&s).clear_scrobble(scope(&s), "tt1", Some(1), Some(1)).await.unwrap();
    assert_eq!(vec![second], current(&s).playback);
    assert_eq!(1, s.h.engine.count());
}

#[tokio::test]
async fn cancellation_after_dispatch_records_pending_reconciliation_without_retrying_the_write() {
    let s = SyncHarness::new();
    s.h.engine.intercept(|_| Box::pin(std::future::pending()));
    let mut write = Box::pin(scrobble(&s, TrackingScrobbleAction::Stop, event(95.0)));
    assert!(futures::poll!(write.as_mut()).is_pending());
    assert_eq!(1, s.h.engine.count());
    drop(write);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(1, s.h.engine.count());
    assert!(current(&s).watched.is_empty());
    assert_eq!(vec![MdbListSyncBucket::Watched, MdbListSyncBucket::Playback], invalidated(&s));
}

#[tokio::test]
async fn unsupported_identifiers_and_nonfinite_progress_never_dispatch_requests() {
    let s = SyncHarness::new();
    scrobble(&s, TrackingScrobbleAction::Pause, event(f64::NAN)).await.unwrap();
    scrobble(&s, TrackingScrobbleAction::Pause, event(f64::INFINITY)).await.unwrap();
    let mut unsupported = event(40.0);
    unsupported.media.ids = TrackingExternalIds { mal: Some(100), ..Default::default() };
    scrobble(&s, TrackingScrobbleAction::Pause, unsupported).await.unwrap();
    assert_eq!(0, s.h.engine.count());
    assert!(!s.repository().state.value().has_loaded());
}

// ---- MdbListUserRatingsTest ----

#[test]
fn ratings_decode_every_type_with_precise_values_and_skip_unreadable_rows() {
    let result = decode_user_ratings(r#"{
      "movies":[{"rated_at":"2026-09-01T12:00:00Z","rating":9,"rating_precise":8.5,"movie":{"title":"Movie","ids":{"imdb":"tt1","tmdb":1}}}],
      "shows":[{"rated_at":"2026-09-01T12:00:00Z","rating":7,"show":{"ids":{"tmdb":2}}},{"rating":7,"show":{"ids":{"tmdb":3}}}],
      "episodes":[{"rated_at":"2026-09-01T12:00:00Z","rating":10,"rating_precise":null,"episode":{
        "season":1,"number":4,"ids":{"tmdb":500,"tvdb":600},"show":{"ids":{"imdb":"tt9","tmdb":9}}
      }}],
      "pagination":{"next_cursor":"next"}
    }"#).unwrap();
    assert_eq!(vec![8.5, 7.0, 10.0], result.items.iter().map(|r| r.rating).collect::<Vec<_>>());
    let episodes: Vec<_> = result.items.iter().filter(|r| r.r#type == MdbListItemType::Episode).collect();
    assert_eq!(1, episodes.len());
    assert_eq!(Some("tt9".to_string()), episodes[0].media.ids.imdb);
    assert_eq!(Some(1), episodes[0].season);
    assert_eq!(Some(4), episodes[0].episode);
    assert_eq!(Some(500), episodes[0].episode_tmdb_id);
    assert_eq!(Some("next".to_string()), result.next_cursor);
}

fn show(episode: Option<TrackingEpisode>) -> TrackingMediaReference {
    reference(TrackingMediaKind::Show, "tt9", None, episode)
}
fn rated_movie() -> TrackingMediaReference {
    reference(TrackingMediaKind::Movie, "tt1", None, None)
}
fn rating(kind: MdbListItemType, imdb: &str, tmdb: Option<i64>, rating: f64, season: Option<i32>, episode: Option<i32>) -> MdbListRatingRecord {
    MdbListRatingRecord {
        r#type: kind,
        media: MdbListMedia::of(MdbListIds { imdb: Some(imdb.into()), tmdb, ..Default::default() }),
        rating,
        rated_at: TIME.into(),
        season,
        episode,
        episode_tmdb_id: None,
        episode_tvdb_id: None,
    }
}

#[tokio::test]
async fn rating_lookup_matches_movies_by_ids_and_episodes_by_numbers() {
    let ratings = vec![
        rating(MdbListItemType::Movie, "tt1", Some(1), 8.0, None, None),
        rating(MdbListItemType::Show, "tt9", None, 6.0, None, None),
        rating(MdbListItemType::Episode, "tt9", None, 9.0, Some(2), Some(3)),
    ];
    {
        let s = SyncHarness::new();
        s.seed_with(MdbListSyncSnapshot { watched: Vec::new(), ratings: Some(ratings), ..s.snapshot(42) });
        s.repository().ensure_loaded().await.unwrap();
        let lookup = |media: &TrackingMediaReference| writes(&s).user_rating(media);
        assert_eq!(Some(8.0), lookup(&rated_movie()));
        assert_eq!(Some(6.0), lookup(&show(None)));
        assert_eq!(Some(9.0), lookup(&show(Some(number(2, 3, None)))));
        assert_eq!(None, lookup(&show(Some(number(2, 4, None)))));
    }
    let s = SyncHarness::new();
    s.seed_with(MdbListSyncSnapshot { watched: Vec::new(), ratings: None, ..s.snapshot(42) });
    s.repository().ensure_loaded().await.unwrap();
    assert_eq!(None, writes(&s).user_rating(&rated_movie()));
}

#[test]
fn payload_uses_episode_ids_when_known_and_show_numbers_otherwise() {
    let snapshot = MdbListSyncSnapshot::new(42);
    let payload = |media: TrackingMediaReference, rating: Option<i32>| -> Value {
        let target = mutation_target(&snapshot, &media).expect("a target");
        serde_json::from_str(&sync_payload(&[(&target, rating.map(Value::from))], "rating")).unwrap()
    };
    let by_ids = payload(show(Some(number(1, 2, Some(77)))), Some(8));
    let by_numbers = payload(show(Some(number(1, 2, None))), None);
    let movie = payload(rated_movie(), Some(10));
    assert_eq!(1, by_ids["episodes"].as_array().unwrap().len());
    assert_eq!(77, by_ids["episodes"][0]["ids"]["tmdb"]);
    assert_eq!(8, by_ids["episodes"][0]["rating"]);
    assert_eq!(1, by_numbers["shows"][0]["seasons"].as_array().unwrap().len());
    let season = &by_numbers["shows"][0]["seasons"][0];
    assert_eq!(1, season["number"]);
    assert_eq!(2, season["episodes"][0]["number"]);
    assert!(season["episodes"][0].get("rating").is_none());
    assert_eq!(10, movie["movies"][0]["rating"]);
}

#[test]
fn write_failures_count_not_found_items_and_errors() {
    assert_eq!(0, rating_failures(r#"{"updated":{"movies":1},"not_found":{"movies":[]}}"#).unwrap());
    assert_eq!(2, rating_failures(r#"{"updated":{},"not_found":{"movies":[{"ids":{"tmdb":1}}]},"errors":[{"error":"bad"}]}"#).unwrap());
    assert_eq!(1, rating_failures(r#"{"removed":{"movies":0},"not_found":{"movies":1}}"#).unwrap());
}

#[tokio::test]
async fn sync_fetches_ratings_only_when_enabled_and_they_changed() {
    let remote = Remote::default();
    *remote.activities.lock() = Some(MdbListActivities {
        values: [("journal_at".to_string(), None)].into_iter().collect(),
        server_time: TIME.into(),
    });
    let ratings = vec![MdbListRatingRecord {
        media: MdbListMedia::of(MdbListIds { tmdb: Some(1), ..Default::default() }),
        ..rating(MdbListItemType::Movie, "tt1", None, 8.0, None, None)
    }];
    *remote.ratings.lock() = ratings.clone();
    let base = MdbListSyncSnapshot {
        activities: remote.activities.lock().clone(),
        watermark: Some(TIME.into()),
        is_initialized: true,
        ..MdbListSyncSnapshot::new(42)
    };
    let count = || remote.calls().iter().filter(|c| *c == "ratings").count();
    let with_ratings = MdbListSyncSnapshot { ratings: Some(ratings.clone()), ..base.clone() };
    let disabled = synchronize(&remote, &with_ratings, false).await.unwrap();
    assert!(disabled.ratings.is_none());
    let loaded = synchronize(&remote, &base, true).await.unwrap();
    assert_eq!(Some(ratings), loaded.ratings);
    assert_eq!(1, count());
    let unchanged = synchronize(&remote, &loaded, true).await.unwrap();
    assert_eq!(loaded.ratings, unchanged.ratings);
    assert_eq!(1, count());
    remote.activities.lock().as_mut().unwrap().values.insert("rated_at".into(), Some(TIME.into()));
    synchronize(&remote, &unchanged, true).await.unwrap();
    assert_eq!(2, count());
}
